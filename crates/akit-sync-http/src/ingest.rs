//! The handler `sync_ingest` (fit's `handler/syncingest`): it hands the bodies posted to its
//! route to the `http` source of the sync pipeline it names, and answers each once every sink of
//! the pipeline has its records.
//!
//! On the I/O thread it only reads the body, as it comes, into a buffer bounded by
//! `max_body_bytes`, and offers it to the source, which never waits; the request is then
//! detached under a deadline (akio's `Detached::deadline`, ADR-195), and answered from the
//! pipeline's thread when its records are acknowledged, or 503 by akio-http's timer once
//! `timeout` passes, whichever comes first.

use std::sync::Arc;
use std::time::Duration;

use akio_http::{BodyEvent, BodyMode, Context, Method, Request, Response};
use akit_config::sync::SyncIngest as Params;
use akit_runtime::{Handler, HandlerParams, Provision, ProvisionError, Provisioned};

use crate::source::{Answer, Outcome, Refused, Slot, slot};

/// What the handler's requests share.
struct Cfg {
    slot: Arc<Slot>,
    timeout: Duration,
    limit: u64,
    retry_after: String,
}

impl Cfg {
    /// The response to `o`: `{"records": n}`, with `"error"` when it failed, as fit's
    /// `json.Marshal` writes it.
    fn response(&self, o: &Outcome) -> Response {
        let mut b = format!(r#"{{"records":{}"#, o.records);
        if !o.error.is_empty() {
            b.push_str(r#","error":"#);
            akit_sync::json::append_string(&mut b, &o.error);
        }
        b.push_str("}\n");
        let mut r = Response::with_body(o.status, "application/json", b.into_bytes())
            .header("Cache-Control", "no-store");
        match o.status {
            503 => r = r.header("Retry-After", &self.retry_after),
            405 => r = r.header("Allow", "POST"),
            _ => {}
        }
        r
    }

    fn answer(&self, ctx: &mut Context, status: u16, error: &str) {
        ctx.respond(self.response(&Outcome::of(status, error)));
    }

    /// Hands `body` to the source, and holds the request until it is answered: by the source,
    /// or by the deadline.
    fn offer(self: &Arc<Cfg>, ctx: &mut Context, body: Vec<u8>) {
        let Some(src) = self.slot.current() else {
            self.answer(ctx, 503, NOT_RUNNING);
            return;
        };
        let ct = ctx
            .req()
            .headers
            .get("content-type")
            .unwrap_or_default()
            .to_owned();
        let Some(d) = ctx.detach() else {
            return;
        };
        let late = Arc::clone(self);
        let dl = d.deadline(self.timeout, move |d| {
            d.respond(late.response(&Outcome::of(
                503,
                "the pipeline's sinks did not acknowledge the records in time",
            )));
        });
        let me = Arc::clone(self);
        let answer: Answer = Box::new(move |o: Outcome| {
            if let Some(d) = dl.take() {
                d.respond(me.response(&o));
            }
        });
        if let Err((why, answer)) = src.offer(body, &ct, answer) {
            let status = match why {
                Refused::MediaType => 415,
                Refused::Busy => 503,
            };
            answer(Outcome::of(status, why.to_string()));
        }
    }
}

const NOT_RUNNING: &str = "the pipeline is not running";
const TOO_LARGE: &str = "the body is too large";

/// The handler `sync_ingest`.
pub struct Ingest {
    cfg: Arc<Cfg>,
}

impl std::fmt::Debug for Ingest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ingest")
            .field("timeout", &self.cfg.timeout)
            .field("limit", &self.cfg.limit)
            .finish_non_exhaustive()
    }
}

impl Ingest {
    /// The handler of `p`, its pipeline's slot taken now.
    #[must_use]
    pub fn new(p: &Params) -> Ingest {
        Ingest {
            cfg: Arc::new(Cfg {
                slot: slot(&p.pipeline),
                timeout: p.timeout(),
                limit: p.max_body_bytes(),
                retry_after: p.retry_after_secs().to_string(),
            }),
        }
    }
}

impl akio_http::Service for Ingest {
    /// Reads the body on the I/O thread, as it comes, and hands it to the source without
    /// waiting; the answer is written later, from the pipeline's thread or the deadline's.
    fn call(&self, ctx: &mut Context) {
        let cfg = &self.cfg;
        if ctx.req().method != Method::Post {
            cfg.answer(ctx, 405, "POST records");
            return;
        }
        if cfg.slot.current().is_none() {
            cfg.answer(ctx, 503, NOT_RUNNING);
            return;
        }
        let declared = ctx
            .req()
            .headers
            .get("content-length")
            .and_then(|v| v.trim().parse::<u64>().ok());
        if declared.is_some_and(|n| n > cfg.limit) {
            cfg.answer(ctx, 413, TOO_LARGE);
            return;
        }
        let limit = usize::try_from(cfg.limit).unwrap_or(usize::MAX);
        let mut buf: Vec<u8> = Vec::new();
        let mut finished = false;
        let me = Arc::clone(cfg);
        ctx.on_body(move |ctx, ev| {
            if finished {
                return;
            }
            match ev {
                BodyEvent::Chunk(data) => {
                    if buf.len().saturating_add(data.len()) > limit {
                        finished = true;
                        buf = Vec::new();
                        me.answer(ctx, 413, TOO_LARGE);
                        return;
                    }
                    buf.extend_from_slice(data);
                }
                BodyEvent::End(_) => {
                    finished = true;
                    me.offer(ctx, std::mem::take(&mut buf));
                }
                BodyEvent::TooLarge => {
                    finished = true;
                    buf = Vec::new();
                    me.answer(ctx, 413, TOO_LARGE);
                }
            }
        });
        // akio refuses past the limit too, and stops the client's sending (akit A49).
        ctx.limit_body(cfg.limit);
    }

    fn body_mode(&self, _req: &Request) -> BodyMode {
        BodyMode::Stream
    }
}

impl Handler for Ingest {}

/// The handler module, for the registry.
pub(crate) fn new(
    p: &Provision<'_, HandlerParams>,
) -> Result<Provisioned<dyn Handler>, ProvisionError> {
    let HandlerParams::SyncIngest(h) = p.params() else {
        return Err(ProvisionError::new(
            "the sync_ingest handler's params are not sync_ingest's",
        ));
    };
    if h.pipeline.is_empty() {
        return Err(ProvisionError::field("pipeline", "no pipeline"));
    }
    Ok(Provisioned::new(
        Arc::new(Ingest::new(h)) as Arc<dyn Handler>
    ))
}
