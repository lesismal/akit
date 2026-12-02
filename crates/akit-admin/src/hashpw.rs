//! `POST /hash-password` (I218, fit's `admin/hashpassword.go`): `{"password"}` answered with
//! `{"hash"}`, its bcrypt hash at the default cost, as `akit hash-password` makes it, for a page
//! that writes `basic_auth`'s users (the console's WebDAV page). The password is neither kept
//! nor logged. A hash takes the CPU for a while, so it is made on akio's logical pool, never on
//! the API's I/O thread (rule 1), at most two at once: past them, 503 with `Retry-After`.

use std::sync::atomic::{AtomicUsize, Ordering};

use akio_crypto::bcrypt;
use akio_http::{Context, Response};
use akit_config::value::Value;

use crate::server::{error, json};

/// The hashes made at once, at most [`SLOTS`].
static BUSY: AtomicUsize = AtomicUsize::new(0);
const SLOTS: usize = 2;

/// Answers `POST /hash-password`.
pub(crate) fn hash_password(ctx: &mut Context) {
    let text = String::from_utf8_lossy(&ctx.req().body).into_owned();
    let password = match akit_config::value::parse(&text) {
        Ok(Value::Object(members)) => members
            .into_iter()
            .find(|(k, _)| k == "password")
            .and_then(|(_, v)| match v {
                Value::String(s) => Some(s),
                _ => None,
            })
            .unwrap_or_default(),
        Ok(_) => {
            ctx.respond(error(400, "the body: not a JSON object"));
            return;
        }
        Err(e) => {
            ctx.respond(error(400, &format!("the body: {e}")));
            return;
        }
    };
    if password.is_empty() {
        ctx.respond(error(400, "no password"));
        return;
    }
    if password.len() > bcrypt::MAX_PASSWORD_LEN {
        ctx.respond(error(400, "bcrypt takes passwords of at most 72 bytes"));
        return;
    }
    if BUSY.fetch_add(1, Ordering::SeqCst) >= SLOTS {
        BUSY.fetch_sub(1, Ordering::SeqCst);
        ctx.respond(
            error(503, "other passwords are being hashed; try again").header("Retry-After", "1"),
        );
        return;
    }
    let queued = ctx.detach_to_pool(move |d| {
        let r = bcrypt::hash(password.as_bytes(), bcrypt::DEFAULT_COST);
        BUSY.fetch_sub(1, Ordering::SeqCst);
        let resp: Response = match r {
            Ok(hash) => {
                let mut b = String::from("{\"hash\":");
                akit_config::value::write_string(&mut b, &hash);
                b.push_str("}\n");
                json(200, b).header("Cache-Control", "no-store")
            }
            Err(e) => error(500, &e.to_string()),
        };
        d.respond(resp);
    });
    if !queued {
        // Answered 503 by akio; the slot is ours to give back.
        BUSY.fetch_sub(1, Ordering::SeqCst);
    }
}
