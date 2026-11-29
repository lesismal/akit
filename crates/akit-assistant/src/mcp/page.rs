//! The console's MCP page's endpoints (fit's `assistant/mcp/routes.go`), under `/api/m/ai/`:
//! `GET /api/mcp`, the server's state and the user's tokens (every user's for a user who
//! applies); `POST /api/mcp/tokens`, a token made, shown once; `DELETE /api/mcp/tokens/<id>`, one
//! revoked.

use akio_http::Context;
use akit_config::assistant::Level;
use akit_roles::pages;

use super::rpc::SUPPORTED_VERSIONS;
use super::tokens::{LEVELS, NewToken, SECTION, Token};
use super::{PATH, effective};
use crate::Assistant;
use crate::json::{self, Obj};

/// A token as the page shows it: never its hash.
fn token_view(t: &Token, effective: Level, now: i64) -> String {
    let mut o = Obj::new()
        .str("id", &t.id)
        .str("user", &t.user)
        .str("name", &t.name)
        .str("level", t.level.name())
        .num("created", t.created)
        .num("expires", t.expires)
        .bool("expired", t.expired(now));
    if !t.allow.is_empty() {
        o = o.raw("allow", &json::strings(&t.allow));
    }
    if t.last_used != 0 {
        o = o.num("last_used", t.last_used);
    }
    o.str_omit("last_addr", &t.last_addr)
        .str("effective", effective.name())
        .end()
}

/// The token a `POST /api/mcp/tokens` body asks for.
fn new_token(body: &pages::Body) -> Result<NewToken, Box<akio_http::Response>> {
    let mut allow = Vec::new();
    for b in body.list("allow")? {
        match b.0 {
            akit_config::value::Value::String(s) => allow.push(s),
            _ => {
                return Err(Box::new(pages::fail(
                    400,
                    "the body is not the JSON expected: allow is not a list of strings",
                )));
            }
        }
    }
    Ok(NewToken {
        name: body.str("name")?,
        level: body.str("level")?,
        days: u64::from(body.u32("days")?),
        allow,
    })
}

impl Assistant {
    /// `GET /api/mcp`'s answer for `user`.
    pub(crate) fn mcp_view(&self, user: &str) -> String {
        let s = self.settings();
        let level = self.level_in(&s, user);
        let all = level == Level::Apply;
        let m = s.mcp.clone().unwrap_or_default();
        let st = &self.0.mcp;
        let now = st.now();
        let settings = Obj::new()
            .raw("allow", &json::strings(&m.allow))
            .num("max_tokens_per_user", m.tokens_per_user())
            .num("max_token_days", m.token_days())
            .num("max_sessions", m.sessions())
            .str(
                "session_idle_timeout",
                &akit_config::duration::format(m.session_idle()),
            )
            .num("max_request_bytes", m.request_bytes())
            .num("max_concurrent_calls", m.concurrent_calls())
            .num("max_calls_per_minute", m.calls_per_minute())
            .end();
        let tokens: Vec<String> = st
            .tokens
            .view(user, all)
            .iter()
            .map(|t| token_view(t, effective(t.level, self.level_in(&s, &t.user)), now))
            .collect();
        let levels: Vec<&str> = LEVELS.iter().map(|l| l.name()).collect();
        Obj::new()
            .bool("enabled", s.mcp.is_some())
            .raw("settings", &settings)
            .str("endpoint", &format!("{}{PATH}", st.url()))
            .str("proposals", &self.proposals_url())
            .bool("store", self.0.o.store.is_some())
            .str("user", user)
            .str("level", level.name())
            .bool("all", all)
            .raw("levels", &json::strings(&levels))
            .raw("versions", &json::strings(SUPPORTED_VERSIONS))
            .raw("tokens", &format!("[{}]", tokens.join(",")))
            .raw("defaults", "null")
            .end()
    }

    /// `POST /api/mcp/tokens`: a token for the user, at the level asked (never above the
    /// user's), kept in the store on the pool.
    pub(crate) fn mcp_create(&self, ctx: &mut Context, user: &str) {
        let body = match pages::decode(ctx) {
            Ok(b) => b,
            Err(r) => return ctx.respond(r),
        };
        let mut n = match new_token(&body) {
            Ok(n) => n,
            Err(r) => return ctx.respond(*r),
        };
        let s = self.settings();
        let level = self.level_in(&s, user);
        let m = s.mcp.clone().unwrap_or_default();
        let asked = match n.check(&m) {
            Ok(l) => l,
            Err(msg) => return ctx.respond(pages::fail(400, &msg)),
        };
        if level == Level::Off {
            return ctx.respond(pages::fail(
                403,
                &format!("the assistant is off for {user}"),
            ));
        }
        if asked == Level::Propose && effective(asked, level) != Level::Propose {
            return ctx.respond(pages::fail(
                403,
                &format!(
                    "{user}'s level is {}: a token of the level propose needs the level propose or apply",
                    level.name()
                ),
            ));
        }
        let Some(d) = ctx.detach() else { return };
        let me = self.clone();
        let user = user.to_owned();
        self.run(d, move |d| {
            let st = &me.0.mcp;
            let now = st.now();
            let (t, raw) = match st.tokens.add(&user, &n, asked, m.tokens_per_user(), now) {
                Ok(x) => x,
                Err((status, msg)) => return d.respond(pages::fail(status, &msg)),
            };
            if let Err(e) = me.write_mcp_tokens() {
                st.tokens.remove(&t.id, &user, false);
                return d.respond(pages::fail(500, &format!("saving the token: {e}")));
            }
            (me.0.o.log)(format!(
                "console: {user:?} made the MCP token {:?} ({}, for {} days)",
                t.name,
                t.level.name(),
                n.days
            ));
            let body = Obj::new()
                .str("token", &raw)
                .raw("view", &token_view(&t, effective(t.level, level), now))
                .end();
            d.respond(pages::json(200, body));
        });
    }

    /// `DELETE /api/mcp/tokens/<id>`: the user's own token, or, for a user who applies, anyone's,
    /// removed from the store; its sessions end, and its next request is refused.
    pub(crate) fn mcp_revoke(&self, ctx: &mut Context, user: &str, id: &str) {
        let anyone = self.level(user) == Level::Apply;
        let Some(d) = ctx.detach() else { return };
        let me = self.clone();
        let user = user.to_owned();
        let id = id.to_owned();
        self.run(d, move |d| {
            let st = &me.0.mcp;
            let Some(t) = st.tokens.remove(&id, &user, anyone) else {
                return d.respond(pages::fail(404, &format!("no token {id} of yours")));
            };
            st.forget(&t.id);
            if let Err(e) = me.write_mcp_tokens() {
                // Revoked here all the same: refused until akit restarts.
                return d.respond(pages::fail(
                    500,
                    &format!(
                        "the token is refused from now on, but the store could not be written, so it comes back when akit restarts: {e}"
                    ),
                ));
            }
            if t.user == user {
                (me.0.o.log)(format!("console: {user:?} revoked the MCP token {:?}", t.name));
            } else {
                (me.0.o.log)(format!(
                    "console: {user:?} revoked the MCP token {:?} of {:?}",
                    t.name, t.user
                ));
            }
            d.respond(pages::json(200, Obj::new().str("revoked", &t.id).end()));
        });
    }

    /// Writes the tokens to the store, when there is one: on the pool.
    pub(crate) fn write_mcp_tokens(&self) -> Result<(), String> {
        let Some(store) = self.0.o.store.as_ref() else {
            return Ok(());
        };
        self.0
            .mcp
            .tokens
            .write(self.0.mcp.now(), |data| store.set_section(SECTION, data))
    }
}
