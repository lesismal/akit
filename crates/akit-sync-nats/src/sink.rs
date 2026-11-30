//! The sink `nats` (fit's `sink.go`): records published to JetStream, each with a `Nats-Msg-Id`
//! from [`record_ids`] so that the stream's duplicate window drops a batch written again, up to
//! `max_in_flight` waiting for the stream's acknowledgement at once, the batch acknowledged
//! once every message is; or, with mode `core`, to core NATS, the batch done once the server has
//! read it (at most once).

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};

use akit_config::sync::{NatsSink as Conf, nats_subject};
use akit_sync::{Codec, Ctx, Record, Sink, WriteError, record_ids};

use crate::wire::{self, Client, Error, Header};
use crate::{Engine, KEY_HEADER, MSG_ID_HEADER, NAMESPACE_HEADER, OP_HEADER, key_text};

/// The sink `nats`.
pub struct NatsSink {
    conf: Conf,
    cfg: wire::Config,
    engine: Engine,
    codec: Arc<dyn Codec>,
    client: Mutex<Option<Client>>,
}

impl std::fmt::Debug for NatsSink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NatsSink")
            .field("servers", &self.conf.conn.servers)
            .field("core", &self.conf.core)
            .finish_non_exhaustive()
    }
}

/// Whether `v` is read back the same from a header line: no line breaks, and nothing the reader
/// trims (fit's `headerSafe`).
fn header_safe(v: &str) -> bool {
    !v.contains(['\r', '\n']) && v.trim() == v
}

impl NatsSink {
    /// The sink of `conf`, its connection by `cfg` on `engine`, its messages made by `codec`.
    #[must_use]
    pub fn new(conf: Conf, cfg: wire::Config, engine: Engine, codec: Arc<dyn Codec>) -> NatsSink {
        NatsSink {
            conf,
            cfg,
            engine,
            codec,
            client: Mutex::new(None),
        }
    }

    /// Connects, and has the server answer a PING (fit's `Test`).
    ///
    /// # Errors
    ///
    /// The connection's.
    pub fn test(&self, ctx: &Ctx) -> Result<(), String> {
        let mut c =
            Client::dial(self.engine.net()?, self.cfg.clone(), ctx).map_err(|e| e.to_string())?;
        let r = c.flush(ctx).map_err(|e| e.to_string());
        c.close();
        r
    }

    /// `r`'s subject, headers and data (fit's `message`): the headers `Fit-Op`,
    /// `Fit-Namespace` and, with a key, `Fit-Key`, a value a header line cannot hold as it is
    /// left out.
    fn message(&self, r: &Arc<Record>) -> Result<(String, Header, Vec<u8>), String> {
        let subj = self.conf.subject().replace("{namespace}", &r.namespace);
        if !nats_subject(&subj) {
            return Err(format!("nats: {subj:?} is not a subject to publish to"));
        }
        let mut data = Vec::new();
        self.codec
            .encode(&mut data, std::slice::from_ref(r))
            .map_err(|e| format!("nats: the codec: {e}"))?;
        if data.last() == Some(&b'\n') {
            data.pop();
        }
        let mut h: Header = vec![(
            OP_HEADER.to_owned(),
            r.op.map_or_else(|| "op(0)".to_owned(), |o| o.name().to_owned()),
        )];
        if header_safe(&r.namespace) {
            h.push((NAMESPACE_HEADER.to_owned(), r.namespace.clone()));
        }
        if let Some(k) = key_text(r)
            && header_safe(&k)
        {
            h.push((KEY_HEADER.to_owned(), k));
        }
        Ok((subj, h, data))
    }

    /// Publishes the batch to JetStream, `max_in_flight` waiting at once.
    fn write_js(&self, ctx: &Ctx, c: &mut Client, batch: &[Arc<Record>]) -> Result<(), WriteError> {
        let ids = record_ids(batch);
        let most = self.conf.max_in_flight().max(1);
        let timeout = self.conf.conn.timeout();
        let mut flight: VecDeque<(usize, String, String)> = VecDeque::new();
        // Waits for the oldest publish's acknowledgement.
        let wait = |c: &mut Client, flight: &mut VecDeque<(usize, String, String)>| {
            let Some((i, tok, subj)) = flight.pop_front() else {
                return Ok(());
            };
            c.wait_js(ctx, &tok, &subj, timeout)
                .map(|_| ())
                .map_err(|e| WriteError::at(i, e.to_string()))
        };
        let res = (|| {
            for (i, r) in batch.iter().enumerate() {
                let sent = match self.message(r) {
                    Ok((subj, mut h, data)) => {
                        h.push((
                            MSG_ID_HEADER.to_owned(),
                            ids.get(i).cloned().unwrap_or_default(),
                        ));
                        match c.publish_js(ctx, &subj, &h, &data) {
                            Ok(tok) => {
                                flight.push_back((i, tok, subj));
                                Ok(())
                            }
                            Err(e @ (Error::MaxPayload(_) | Error::BadSubject)) => {
                                Err(WriteError::at(i, e.to_string()).permanent())
                            }
                            Err(e) => Err(WriteError::at(i, e.to_string())),
                        }
                    }
                    Err(e) => Err(WriteError::at(i, e).permanent()),
                };
                if let Err(e) = sent {
                    // Those before it are written once acknowledged.
                    while !flight.is_empty() {
                        wait(c, &mut flight)?;
                    }
                    return Err(e);
                }
                if flight.len() >= most {
                    wait(c, &mut flight)?;
                }
            }
            while !flight.is_empty() {
                wait(c, &mut flight)?;
            }
            Ok(())
        })();
        for (_, tok, _) in flight {
            c.forget(&tok);
        }
        res
    }

    /// Publishes the batch to core NATS and waits for the server's PONG after it.
    fn write_core(
        &self,
        ctx: &Ctx,
        c: &mut Client,
        batch: &[Arc<Record>],
    ) -> Result<(), WriteError> {
        for (i, r) in batch.iter().enumerate() {
            let sent = match self.message(r) {
                Ok((subj, h, data)) => match c.publish(ctx, &subj, "", Some(&h), &data) {
                    Ok(()) => Ok(()),
                    Err(e @ (Error::MaxPayload(_) | Error::BadSubject)) => {
                        Err(WriteError::at(i, e.to_string()).permanent())
                    }
                    Err(e) => Err(WriteError::at(i, e.to_string())),
                },
                Err(e) => Err(WriteError::at(i, e).permanent()),
            };
            if let Err(e) = sent {
                c.flush(ctx).map_err(|e| WriteError::whole(e.to_string()))?;
                return Err(e);
            }
        }
        c.flush(ctx).map_err(|e| WriteError::whole(e.to_string()))
    }
}

impl Sink for NatsSink {
    fn connection_test(&self, ctx: &Ctx) -> Option<Result<Vec<String>, String>> {
        Some(self.test(ctx).map(|()| Vec::new()))
    }

    /// Publishes the batch, and returns once the stream has acknowledged each message, or, in
    /// core, the server has read them.
    fn write(&self, ctx: &Ctx, batch: &[Arc<Record>]) -> Result<(), WriteError> {
        let mut slot = self.client.lock().unwrap_or_else(PoisonError::into_inner);
        if slot.is_none() {
            let net = self.engine.net().map_err(WriteError::whole)?;
            let c = Client::dial(net, self.cfg.clone(), ctx)
                .map_err(|e| WriteError::whole(e.to_string()))?;
            *slot = Some(c);
        }
        let Some(c) = slot.as_mut() else {
            return Err(WriteError::whole("nats: no connection"));
        };
        if self.conf.core {
            self.write_core(ctx, c, batch)
        } else {
            self.write_js(ctx, c, batch)
        }
    }
}

impl Drop for NatsSink {
    fn drop(&mut self) {
        if let Some(mut c) = self
            .client
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            c.close();
        }
    }
}
