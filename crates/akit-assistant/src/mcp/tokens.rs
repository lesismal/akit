//! The MCP tokens (fit's `assistant/mcp/tokens.go`): made by console users on the console's MCP
//! page, kept in the store's section [`SECTION`] as fit keeps them, never the token itself, only a
//! hash of its secret.

use std::net::IpAddr;
use std::sync::{Mutex, PoisonError};

use akit_config::assistant::{Level, Mcp, parse_addr_or_prefix};
use akit_config::value::Value;

use crate::json::{self, Obj};

/// The store's section the tokens are kept in.
pub const SECTION: &str = "assistant.mcp";

/// What starts every token akit makes, so that a leaked one is known for what it is; the token's
/// ID and its secret follow, joined by `_`.
pub const TOKEN_PREFIX: &str = "akitmcp_";

/// What starts a token fit made, which a store moved from fit keeps: taken as akit's own.
const FIT_PREFIX: &str = "fitmcp_";

/// A token's name, and its addresses.
const MAX_NAME: usize = 64;
const MAX_ALLOW: usize = 16;

/// How long an expired token stays listed, so that its user sees why it is refused, before a
/// write drops it.
const EXPIRED_KEPT_MS: i64 = 7 * 24 * 3_600_000;

/// The levels a token may have: read (the read tools, the resources and the prompts) or propose
/// (also the propose tools). edit adds only the page tools, which are not served, and apply is
/// never a token's.
pub const LEVELS: [Level; 2] = [Level::Read, Level::Propose];

/// An MCP token as the store keeps it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Token {
    /// Its ID, in the token itself.
    pub id: String,
    /// The console user it is for.
    pub user: String,
    /// Its name, the user's own.
    pub name: String,
    /// Its level.
    pub level: Level,
    /// The SHA-256 of the secret, in hex: the secret is 256 random bits, so a hash that cannot be
    /// reversed is enough, and a check is one hash.
    pub hash: String,
    /// When it was made, and when it expires, Unix milliseconds.
    pub created: i64,
    /// See [`created`](Token::created).
    pub expires: i64,
    /// When not empty, the addresses it is used from, within the settings' `allow`.
    pub allow: Vec<String>,
    /// The user's conversation its proposals are kept in, once it proposed.
    pub conversation: String,
    /// When and where from it was last used.
    pub last_used: i64,
    /// See [`last_used`](Token::last_used).
    pub last_addr: String,
}

impl Token {
    /// Whether it has expired at `now`, Unix milliseconds.
    #[must_use]
    pub fn expired(&self, now: i64) -> bool {
        now >= self.expires
    }

    /// Whether it may be used from `addr`.
    #[must_use]
    pub fn allows(&self, addr: IpAddr) -> bool {
        self.allow.is_empty()
            || self
                .allow
                .iter()
                .filter_map(|s| parse_addr_or_prefix(s))
                .any(|n| n.contains(addr))
    }

    fn json(&self) -> String {
        let mut o = Obj::new()
            .str("id", &self.id)
            .str("user", &self.user)
            .str("name", &self.name)
            .str("level", self.level.name())
            .str("hash", &self.hash)
            .num("created", self.created)
            .num("expires", self.expires);
        if !self.allow.is_empty() {
            o = o.raw("allow", &json::strings(&self.allow));
        }
        o = o.str_omit("conversation", &self.conversation);
        if self.last_used != 0 {
            o = o.num("last_used", self.last_used);
        }
        o.str_omit("last_addr", &self.last_addr).end()
    }

    fn from(v: &Value) -> Option<Token> {
        let int = |k: &str| match v.get(k) {
            Some(Value::Number(n)) => n.parse().unwrap_or(0),
            _ => 0,
        };
        let t = Token {
            id: json::str_of(v, "id").to_owned(),
            user: json::str_of(v, "user").to_owned(),
            name: json::str_of(v, "name").to_owned(),
            level: Level::ALL
                .into_iter()
                .find(|l| l.name() == json::str_of(v, "level"))
                .unwrap_or(Level::Off),
            hash: json::str_of(v, "hash").to_owned(),
            created: int("created"),
            expires: int("expires"),
            allow: match v.get("allow") {
                Some(Value::Array(a)) => a
                    .iter()
                    .filter_map(|x| match x {
                        Value::String(s) => Some(s.clone()),
                        _ => None,
                    })
                    .collect(),
                _ => Vec::new(),
            },
            conversation: json::str_of(v, "conversation").to_owned(),
            last_used: int("last_used"),
            last_addr: json::str_of(v, "last_addr").to_owned(),
        };
        (!t.id.is_empty() && !t.hash.is_empty()).then_some(t)
    }
}

/// The SHA-256 of `secret`, in hex.
#[must_use]
pub fn hash_of(secret: &str) -> String {
    akit_roles::linktoken::hex(&akio_crypto::hash::Sha256::digest(secret.as_bytes()))
}

/// A token's ID and secret, and the token as it is shown once.
#[must_use]
pub fn new_secret() -> (String, String, String) {
    let mut b = [0u8; 32];
    let _ = akio_crypto::rand::fill_random(&mut b);
    let secret = akio_crypto::base64::URL_SAFE_NO_PAD.encode(b);
    let mut i = [0u8; 8];
    let _ = akio_crypto::rand::fill_random(&mut i);
    let id = akit_roles::linktoken::hex(&i);
    let raw = format!("{TOKEN_PREFIX}{id}_{secret}");
    (id, secret, raw)
}

/// Why a token is refused.
pub const NO_TOKEN: &str = "the request carries no MCP token: send Authorization: Bearer <token>, as the console's MCP page made it";
/// See [`NO_TOKEN`].
pub const BAD_TOKEN: &str = "the MCP token is not valid: it was revoked, or never made here";
/// See [`NO_TOKEN`].
pub const EXPIRED: &str = "the MCP token has expired: make a new one on the console's MCP page";

/// A token asked for on the MCP page.
#[derive(Debug, Clone, Default)]
pub struct NewToken {
    /// See [`Token`].
    pub name: String,
    /// See [`Token`].
    pub level: String,
    /// How many days it lasts.
    pub days: u64,
    /// See [`Token`].
    pub allow: Vec<String>,
}

impl NewToken {
    /// What is wrong with it under `m`, and its level.
    ///
    /// # Errors
    ///
    /// Why it is refused.
    pub fn check(&mut self, m: &Mcp) -> Result<Level, String> {
        self.name = self.name.trim().to_owned();
        if self.name.is_empty()
            || self.name.len() > MAX_NAME
            || self.name.chars().any(|c| c < ' ' || c == '\u{7f}')
        {
            return Err(format!("name is 1 to {MAX_NAME} printable bytes"));
        }
        if self.level.is_empty() {
            Level::Read.name().clone_into(&mut self.level);
        }
        let Some(level) = LEVELS.into_iter().find(|l| l.name() == self.level) else {
            return Err("level is read or propose".to_owned());
        };
        if self.days < 1 || self.days > m.token_days() {
            return Err(format!("days is 1 to {}", m.token_days()));
        }
        if self.allow.len() > MAX_ALLOW {
            return Err(format!("at most {MAX_ALLOW} addresses"));
        }
        if let Some(s) = self
            .allow
            .iter()
            .find(|s| parse_addr_or_prefix(s).is_none())
        {
            return Err(format!(
                "{} is not an address, as 127.0.0.1, nor a prefix, as 10.0.0.0/8",
                json::quoted(s)
            ));
        }
        Ok(level)
    }
}

/// The tokens of every user, kept in the store, or in memory until akit restarts without one.
#[derive(Debug, Default)]
pub struct Tokens {
    list: Mutex<Vec<Token>>,
    /// Orders the writes, each on the pool.
    write: Mutex<()>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Tokens {
    /// The tokens a section keeps; why it does not load, when it does not.
    ///
    /// # Errors
    ///
    /// The section is not the tokens'.
    pub fn read(sec: &[u8]) -> Result<Tokens, String> {
        let text = std::str::from_utf8(sec).map_err(|_| "not UTF-8".to_owned())?;
        let v = akit_config::value::parse(text).map_err(|e| e.to_string())?;
        let list = match v.get("tokens") {
            Some(Value::Array(a)) => a.iter().filter_map(Token::from).collect(),
            Some(Value::Null) | None if matches!(v, Value::Object(_)) => Vec::new(),
            _ => return Err("not the MCP tokens".to_owned()),
        };
        Ok(Tokens {
            list: Mutex::new(list),
            write: Mutex::new(()),
        })
    }

    /// The section as the store keeps it, the tokens expired a week dropped; written by `save`,
    /// one write at a time. It writes a file: on the pool.
    ///
    /// # Errors
    ///
    /// `save`'s.
    pub fn write(
        &self,
        now: i64,
        save: impl FnOnce(&[u8]) -> Result<(), String>,
    ) -> Result<(), String> {
        let _order = lock(&self.write);
        let data = {
            let mut l = lock(&self.list);
            l.retain(|t| !t.expired(now.saturating_sub(EXPIRED_KEPT_MS)));
            let items: Vec<String> = l.iter().map(Token::json).collect();
            format!(r#"{{"tokens":[{}]}}"#, items.join(","))
        };
        save(data.as_bytes())
    }

    /// A copy of the token `raw` is, or why it is refused.
    ///
    /// # Errors
    ///
    /// [`NO_TOKEN`], [`BAD_TOKEN`] or [`EXPIRED`].
    pub fn find(&self, raw: &str, now: i64) -> Result<Token, &'static str> {
        if raw.is_empty() {
            return Err(NO_TOKEN);
        }
        let rest = raw
            .strip_prefix(TOKEN_PREFIX)
            .or_else(|| raw.strip_prefix(FIT_PREFIX))
            .ok_or(BAD_TOKEN)?;
        let (id, secret) = rest.split_once('_').ok_or(BAD_TOKEN)?;
        let want = hash_of(secret);
        let l = lock(&self.list);
        let t = l.iter().find(|t| t.id == id).ok_or(BAD_TOKEN)?;
        if !akio_crypto::ct_eq(t.hash.as_bytes(), want.as_bytes()) {
            return Err(BAD_TOKEN);
        }
        if t.expired(now) {
            return Err(EXPIRED);
        }
        Ok(t.clone())
    }

    /// Records that the token `id` was used, at `now`, from `addr`.
    pub fn used(&self, id: &str, now: i64, addr: &str) {
        if let Some(t) = lock(&self.list).iter_mut().find(|t| t.id == id) {
            t.last_used = now;
            addr.clone_into(&mut t.last_addr);
        }
    }

    /// Keeps the conversation the token `id`'s proposals are kept in; whether it changed.
    pub fn set_conversation(&self, id: &str, conv: &str) -> bool {
        match lock(&self.list).iter_mut().find(|t| t.id == id) {
            Some(t) if t.conversation != conv => {
                conv.clone_into(&mut t.conversation);
                true
            }
            _ => false,
        }
    }

    /// Makes the token `n` of `level` for `user`, at most `max` of the user's not expired: it and
    /// the token itself.
    ///
    /// # Errors
    ///
    /// The status and why.
    pub fn add(
        &self,
        user: &str,
        n: &NewToken,
        level: Level,
        max: u64,
        now: i64,
    ) -> Result<(Token, String), (u16, String)> {
        let (id, secret, raw) = new_secret();
        let days = i64::try_from(n.days).unwrap_or(i64::MAX);
        let t = Token {
            id,
            user: user.to_owned(),
            name: n.name.clone(),
            level,
            hash: hash_of(&secret),
            created: now,
            expires: now.saturating_add(days.saturating_mul(86_400_000)),
            allow: n.allow.clone(),
            ..Token::default()
        };
        let mut l = lock(&self.list);
        let mut mine = 0u64;
        for o in l.iter().filter(|o| o.user == user) {
            if o.name == n.name {
                return Err((409, format!("you have a token named {} already", n.name)));
            }
            if !o.expired(now) {
                mine = mine.saturating_add(1);
            }
        }
        if mine >= max {
            return Err((
                409,
                format!(
                    "you hold {mine} tokens, the most max_tokens_per_user lets you: revoke one first"
                ),
            ));
        }
        l.push(t.clone());
        Ok((t, raw))
    }

    /// Revokes the token `id`, if `by` may: its own user, or anyone when `anyone` (a user who
    /// applies). The token removed.
    pub fn remove(&self, id: &str, by: &str, anyone: bool) -> Option<Token> {
        let mut l = lock(&self.list);
        let i = l
            .iter()
            .position(|t| t.id == id && (t.user == by || anyone))?;
        Some(l.remove(i))
    }

    /// The tokens of `user`, or of everyone when `all`, the latest first, without their hashes.
    #[must_use]
    pub fn view(&self, user: &str, all: bool) -> Vec<Token> {
        let mut out: Vec<Token> = lock(&self.list)
            .iter()
            .filter(|t| all || t.user == user)
            .cloned()
            .map(|mut t| {
                t.hash.clear();
                t
            })
            .collect();
        out.sort_by_key(|t| std::cmp::Reverse(t.created));
        out
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    /// A section fit wrote reads back the same, and its tokens are found by their secret, fit's
    /// prefix taken too.
    #[test]
    fn fit_section() {
        let (_, secret, _) = new_secret();
        let fit = format!(
            r#"{{"tokens":[{{"id":"0011223344556677","user":"ada","name":"laptop","level":"propose","hash":"{}","created":1,"expires":9999999999999,"allow":["10.0.0.0/8"],"conversation":"c1","last_used":5,"last_addr":"127.0.0.1"}}]}}"#,
            hash_of(&secret)
        );
        let ts = Tokens::read(fit.as_bytes()).unwrap();
        let mut back = Vec::new();
        ts.write(2, |d| {
            back = d.to_vec();
            Ok(())
        })
        .unwrap();
        assert_eq!(String::from_utf8(back).unwrap(), fit);
        let t = ts
            .find(&format!("fitmcp_0011223344556677_{secret}"), 2)
            .unwrap();
        assert!(t.level == Level::Propose && t.allows("10.1.2.3".parse().unwrap()));
        assert!(!t.allows("192.168.0.1".parse().unwrap()));
        assert_eq!(
            ts.find(&format!("akitmcp_0011223344556677_{secret}x"), 2),
            Err(BAD_TOKEN)
        );
        assert_eq!(ts.find("", 2), Err(NO_TOKEN));
        assert_eq!(
            ts.find(
                &format!("akitmcp_0011223344556677_{secret}"),
                9_999_999_999_999
            ),
            Err(EXPIRED)
        );
        assert!(Tokens::read(b"[1]").is_err());
    }
}
