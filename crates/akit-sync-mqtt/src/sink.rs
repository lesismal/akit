//! The sink `mqtt` (fit's `syncmqtt.Sink`): each record a message of the topic `topic`'s
//! template makes of its namespace and key, at a QoS, retained or not, its payload what the codec
//! makes of the record (when none is named, after's `payload` field, or the record's canonical
//! JSON). A batch's messages go out in order, at most `max_inflight` unacknowledged at once, and
//! the batch is written once the broker has acknowledged each (PUBACK for QoS 1, PUBCOMP for
//! QoS 2). A delete, retained, is an empty retained message, which clears the topic's. The
//! session is clean, its client ID random unless set. Delivery is at least once: a batch written
//! again, or a publish whose acknowledgement was lost, publishes its messages again.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use akit_config::sync::MqttSink as Conf;
use akit_sync::{Codec, Ctx, Op, Record, Sink, Value, WriteError, text_of};
use akit_sync_net::Net;

use crate::wire::{Client, Error, Message, UserProperty, valid_topic_name};

/// The sink `mqtt`.
pub struct MqttSink {
    conf: Conf,
    cfg: crate::wire::Config,
    net: Net,
    codec: Option<Arc<dyn Codec>>,
    ups: Vec<UserProperty>,
    client: Mutex<Option<Client>>,
}

impl std::fmt::Debug for MqttSink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MqttSink")
            .field("topic", &self.conf.topic())
            .finish_non_exhaustive()
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A record's error as the batch's, at `index`.
fn batch_error(index: usize, e: &Error) -> WriteError {
    let w = WriteError::at(index, e.to_string());
    if crate::permanent(e) {
        w.permanent()
    } else {
        w
    }
}

impl MqttSink {
    pub(crate) fn new(
        conf: Conf,
        mut cfg: crate::wire::Config,
        net: Net,
        codec: Option<Arc<dyn Codec>>,
    ) -> MqttSink {
        if cfg.client_id.is_empty() {
            cfg.client_id = format!("akit-sync-{}", crate::random_hex(6));
        }
        cfg.clean_start = true;
        cfg.max_inflight = conf.max_inflight();
        let ups = crate::user_properties(&conf.user_properties);
        MqttSink {
            conf,
            cfg,
            net,
            codec,
            ups,
            client: Mutex::new(None),
        }
    }

    /// The client's config.
    #[must_use]
    pub fn wire_config(&self) -> &crate::wire::Config {
        &self.cfg
    }

    /// Connects with a client ID of its own, and disconnects (fit's `Test`).
    ///
    /// # Errors
    ///
    /// No broker taking the connection.
    pub fn test(&self, ctx: &Ctx) -> Result<(), String> {
        let mut cfg = self.cfg.clone();
        cfg.client_id = crate::test_id("");
        let mut c = crate::connect(&self.net, &cfg, &self.conf.conn.servers, ctx)
            .map_err(|e| e.to_string())?;
        c.close();
        Ok(())
    }

    /// `r` as a message; an error is one no retry cures.
    fn message(&self, r: &Record) -> Result<Message, String> {
        let key = String::from_utf8_lossy(&text_of(&r.key)).into_owned();
        let topic = self
            .conf
            .topic()
            .replace("{namespace}", &r.namespace)
            .replace("{key}", &key);
        if let Err(e) = valid_topic_name(&topic) {
            return Err(format!(
                "mqtt: the topic {topic:?} of a record of {}: {e}",
                r.namespace
            ));
        }
        let mut m = Message {
            topic,
            qos: self.conf.qos(),
            retain: self.conf.retain,
            message_expiry: self.conf.message_expiry,
            content_type: self.conf.content_type.clone(),
            user_properties: self.ups.clone(),
            ..Message::default()
        };
        if r.op == Some(Op::Delete) && self.conf.retain {
            return Ok(m);
        }
        match &self.codec {
            Some(c) => {
                let mut b = Vec::new();
                c.encode(&mut b, &[Arc::new(r.clone())])
                    .map_err(|e| format!("mqtt: the codec: {e}"))?;
                if b.last() == Some(&b'\n') {
                    b.pop();
                }
                m.payload = b;
            }
            None => plain(r, &mut m)?,
        }
        Ok(m)
    }
}

/// `m`'s payload, and properties, of `r` as the source `mqtt`'s own form holds a message.
fn plain(r: &Record, m: &mut Message) -> Result<(), String> {
    let row = if r.after.is_null() {
        &r.before
    } else {
        &r.after
    };
    match row.get("payload") {
        Some(Value::Bytes(b)) => m.payload.clone_from(b),
        Some(Value::String(s)) => m.payload = s.as_bytes().to_vec(),
        Some(v) => m.payload = text_of(v).into_owned(),
        None => {
            let mut b = String::new();
            r.append_json(&mut b)?;
            m.payload = b.into_bytes();
        }
    }
    if let Some(Value::String(ct)) = row.get("content_type") {
        if m.content_type.is_empty() {
            m.content_type.clone_from(ct);
        }
    }
    if let Some(Value::Map(ups)) = row.get("user_properties") {
        for f in ups {
            let vals = match &f.value {
                Value::Array(a) => a.as_slice(),
                v => std::slice::from_ref(v),
            };
            for v in vals {
                m.user_properties.push(UserProperty::new(
                    f.name.clone(),
                    String::from_utf8_lossy(&text_of(v)).into_owned(),
                ));
            }
        }
    }
    Ok(())
}

impl MqttSink {
    /// Waits for the acknowledgements of the batch's first messages, failing at the first that
    /// failed.
    fn wait(c: &mut Client, ctx: &Ctx, sent: &[Option<u64>]) -> Result<(), WriteError> {
        for (i, t) in sent.iter().enumerate() {
            if let Some(t) = t {
                c.wait(ctx, *t).map_err(|e| batch_error(i, &e))?;
            }
        }
        Ok(())
    }
}

impl Drop for MqttSink {
    fn drop(&mut self) {
        if let Some(mut c) = lock(&self.client).take() {
            c.close();
        }
    }
}

impl Sink for MqttSink {
    /// Publishes the batch, in order, and waits for every message's acknowledgement.
    fn write(&self, ctx: &Ctx, batch: &[Arc<Record>]) -> Result<(), WriteError> {
        let mut g = lock(&self.client);
        if g.as_mut().is_some_and(Client::is_broken) {
            if let Some(mut c) = g.take() {
                c.close();
            }
        }
        if g.is_none() {
            let mut c = crate::connect(&self.net, &self.cfg, &self.conf.conn.servers, ctx)
                .map_err(|e| WriteError::whole(e.to_string()))?;
            c.discard_messages(true);
            *g = Some(c);
        }
        let Some(c) = g.as_mut() else {
            return Err(WriteError::whole("mqtt: no connection"));
        };
        c.forget_results();
        let mut sent = Vec::with_capacity(batch.len());
        for (i, r) in batch.iter().enumerate() {
            let res = match self.message(r) {
                Ok(m) => c.send(ctx, &m).map_err(|e| batch_error(i, &e)),
                Err(e) => Err(WriteError::at(i, e).permanent()),
            };
            match res {
                Ok(t) => sent.push(t),
                Err(e) => {
                    // What was sent before it is waited for: the error is the first record's
                    // not written.
                    MqttSink::wait(c, ctx, &sent)?;
                    return Err(e);
                }
            }
        }
        MqttSink::wait(c, ctx, &sent)
    }

    fn connection_test(&self, ctx: &Ctx) -> Option<Result<Vec<String>, String>> {
        Some(self.test(ctx).map(|()| Vec::new()))
    }
}
