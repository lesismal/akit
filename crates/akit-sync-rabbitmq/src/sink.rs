//! The sink `rabbitmq` (fit's `sink.go`): records published to an exchange, persistent, a batch
//! held until the broker confirms every message of it.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use akit_config::sync::JsonForm;
use akit_config::sync::RabbitSink as Conf;
use akit_sync::{Codec, Ctx, JsonCodec, Record, Sink, Value, WriteError, record_ids};

use crate::wire::{self, Conn, FieldValue, Properties, Table};
use crate::{Engine, KEY_HEADER, NAMESPACE_HEADER, OP_HEADER};

/// The sink `rabbitmq`.
pub struct RabbitSink {
    conf: Conf,
    cfg: wire::Config,
    engine: Engine,
    codec: Arc<dyn Codec>,
    conn: Mutex<Option<Conn>>,
}

impl std::fmt::Debug for RabbitSink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RabbitSink")
            .field("exchange", &self.conf.exchange)
            .finish_non_exhaustive()
    }
}

/// A record's key as the key header and `{key}` have it: strings and bytes as they are,
/// anything else as plain JSON.
fn key_text(r: &Record) -> Option<String> {
    match &r.key {
        Value::Null => None,
        Value::String(s) => Some(s.clone()),
        Value::Bytes(b) => Some(String::from_utf8_lossy(b).into_owned()),
        k => {
            let mut row = Record::default();
            row.after = k.clone();
            let mut b = Vec::new();
            // A key's values all encode.
            let _ = JsonCodec::new(JsonForm::Plain).encode(&mut b, &[Arc::new(row)]);
            if b.last() == Some(&b'\n') {
                b.pop();
            }
            Some(String::from_utf8_lossy(&b).into_owned())
        }
    }
}

impl RabbitSink {
    /// The sink of `conf`, its connections by `cfg` on `engine`, its messages made by `codec`.
    #[must_use]
    pub fn new(conf: Conf, cfg: wire::Config, engine: Engine, codec: Arc<dyn Codec>) -> RabbitSink {
        RabbitSink {
            conf,
            cfg,
            engine,
            codec,
            conn: Mutex::new(None),
        }
    }

    /// Connects and opens a channel in confirm mode (fit's `Test`).
    ///
    /// # Errors
    ///
    /// The connection, or confirm mode refused.
    pub fn test(&self, ctx: &Ctx) -> Result<(), String> {
        let mut c =
            Conn::dial(self.engine.net()?, &self.cfg, ctx).map_err(|e| format!("rabbitmq: {e}"))?;
        let res = c.confirm_select(ctx).map_err(|e| format!("rabbitmq: {e}"));
        c.close();
        res
    }

    /// The connection, made, or made again once lost, in confirm mode.
    fn client<'a>(&self, ctx: &Ctx, slot: &'a mut Option<Conn>) -> Result<&'a mut Conn, String> {
        if slot.as_ref().is_some_and(|c| c.err().is_some()) {
            if let Some(mut c) = slot.take() {
                c.close();
            }
        }
        if slot.is_none() {
            let mut c = Conn::dial(self.engine.net()?, &self.cfg, ctx)
                .map_err(|e| format!("rabbitmq: {e}"))?;
            if let Err(e) = c.confirm_select(ctx) {
                c.close();
                return Err(format!("rabbitmq: confirm.select: {e}"));
            }
            *slot = Some(c);
        }
        slot.as_mut()
            .ok_or_else(|| "rabbitmq: no connection".to_owned())
    }

    /// `r` as a message: its routing key, properties and body.
    fn message(&self, r: &Arc<Record>, id: &str) -> Result<(String, Properties, Vec<u8>), String> {
        let key = key_text(r);
        let rk = self
            .conf
            .routing_key()
            .replace("{namespace}", &r.namespace)
            .replace("{key}", key.as_deref().unwrap_or_default());
        if rk.len() > 255 {
            let head: String = rk.chars().take(40).collect();
            return Err(format!(
                "rabbitmq: the routing key {head:?}... is longer than 255 bytes"
            ));
        }
        let mut body = Vec::new();
        self.codec
            .encode(&mut body, std::slice::from_ref(r))
            .map_err(|e| format!("rabbitmq: the codec: {e}"))?;
        if body.last() == Some(&b'\n') {
            body.pop();
        }
        let mut headers = Table::new();
        headers.insert(
            OP_HEADER.to_owned(),
            FieldValue::Str(r.op.map_or_else(|| "op(0)".to_owned(), |o| o.name().to_owned())),
        );
        headers.insert(
            NAMESPACE_HEADER.to_owned(),
            FieldValue::Str(r.namespace.clone()),
        );
        if let Some(k) = key {
            headers.insert(KEY_HEADER.to_owned(), FieldValue::Str(k));
        }
        let p = Properties {
            content_type: self.conf.content_type.clone(),
            message_id: id.to_owned(),
            delivery_mode: if self.conf.transient { 1 } else { 2 },
            timestamp: r.commit_time.map(|t| t.secs),
            headers: Some(headers),
            ..Properties::default()
        };
        Ok((rk, p, body))
    }
}

impl Sink for RabbitSink {
    fn connection_test(&self, ctx: &Ctx) -> Option<Result<Vec<String>, String>> {
        Some(self.test(ctx).map(|()| Vec::new()))
    }

    /// Publishes the batch, in order, and returns once the broker has confirmed all of it.
    fn write(&self, ctx: &Ctx, batch: &[Arc<Record>]) -> Result<(), WriteError> {
        if batch.is_empty() {
            return Ok(());
        }
        let mut slot = self.conn.lock().unwrap_or_else(PoisonError::into_inner);
        let c = self.client(ctx, &mut slot).map_err(WriteError::whole)?;
        let ids = record_ids(batch);
        let mandatory = !self.conf.drop_unroutable;
        let mut seqs: Vec<u64> = Vec::with_capacity(batch.len());
        let mut index: HashMap<&str, usize> = HashMap::new();
        let mut failed = batch.len();
        let mut failure: Option<(String, bool)> = None;
        for (i, (r, id)) in batch.iter().zip(&ids).enumerate() {
            let (rk, p, body) = match self.message(r, id) {
                Ok(m) => m,
                Err(e) => {
                    failed = i;
                    failure = Some((e, true));
                    break;
                }
            };
            match c.publish(ctx, &self.conf.exchange, &rk, mandatory, &p, &body) {
                Ok(seq) => {
                    seqs.push(seq);
                    index.insert(id.as_str(), i);
                }
                Err(e) => {
                    failed = i;
                    let permanent = matches!(e, wire::Error::TooLarge(_));
                    failure = Some((format!("rabbitmq: {e}"), permanent));
                    break;
                }
            }
        }
        if let (Some(&first), Some(&last)) = (seqs.first(), seqs.last()) {
            let nacked = match c.wait_confirms(ctx, first, last) {
                Ok(n) => n,
                Err(e) => {
                    if let Some(mut c) = slot.take() {
                        c.close();
                    }
                    return Err(WriteError::whole(format!("rabbitmq: {e}")));
                }
            };
            for n in nacked {
                let i = usize::try_from(n.saturating_sub(first)).unwrap_or(usize::MAX);
                if i < failed {
                    failed = i;
                    failure = Some((
                        "rabbitmq: the broker nacked the message: it could not take it".to_owned(),
                        false,
                    ));
                }
            }
            for ret in c.take_returns() {
                if let Some(&i) = index.get(ret.properties.message_id.as_str())
                    && i < failed
                {
                    failed = i;
                    failure = Some((
                        format!(
                            "rabbitmq: exchange {:?} routes {:?} to no queue: {} {}",
                            ret.exchange, ret.routing_key, ret.code, ret.text
                        ),
                        true,
                    ));
                }
            }
        }
        let Some((e, permanent)) = failure else {
            return Ok(());
        };
        if c.err().is_some()
            && let Some(mut c) = slot.take()
        {
            c.close();
        }
        let err = WriteError::at(failed, e);
        Err(if permanent { err.permanent() } else { err })
    }
}

impl Drop for RabbitSink {
    fn drop(&mut self) {
        if let Some(mut c) = self
            .conn
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            c.close();
        }
    }
}
