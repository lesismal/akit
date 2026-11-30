//! The sink `redis` (fit's `syncredis.Sink`): records written pipelined, at most `max_pipeline`
//! commands a round trip. With `mode: "stream"` each record is an entry added with `XADD` to a
//! stream named from its namespace, its fields the row's (`form: "fields"`) or the record in
//! canonical JSON (`form: "record"`), its ID the server's or, with `entry_id: "key"`, the
//! record's key, so that a replay adds nothing twice; with `mode: "keys"` one key per record:
//! `SET` of the row as JSON or of the record, or the row's fields as a hash in a `MULTI`, with an
//! optional TTL, and `DEL` on a delete.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use akit_config::sync::{RedisForm, RedisPart, RedisSink as Conf, RedisValue};
use akit_sync::{Ctx, Op, Record, Sink, Value, WriteError, append_plain, text_of};

use crate::client::Conn;
use crate::resp::{self, Reply};
use crate::source::{RECORD_FIELD, after};
use crate::{lock, parse_id};

/// The sink `redis`.
pub struct RedisSink {
    conf: Conf,
    conn: Mutex<Conn>,
    timeout: Duration,
    ttl_millis: Option<String>,
}

impl std::fmt::Debug for RedisSink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RedisSink")
            .field("keys", &self.conf.keys)
            .finish_non_exhaustive()
    }
}

/// A record as the sink writes it: its commands, or why it cannot be written.
struct Item {
    cmds: Vec<Vec<Vec<u8>>>,
    /// `cmds` are a `MULTI` ... `EXEC`.
    multi: bool,
    err: Option<String>,
}

impl Item {
    fn failed(e: impl Into<String>) -> Item {
        Item {
            cmds: Vec::new(),
            multi: false,
            err: Some(e.into()),
        }
    }

    fn of(cmds: Vec<Vec<Vec<u8>>>) -> Item {
        Item {
            cmds,
            multi: false,
            err: None,
        }
    }
}

/// A record's key as text: a map's values joined by `:`.
fn key_text(k: &Value) -> Result<Vec<u8>, String> {
    match k {
        Value::Null => Err("the record has no key".to_owned()),
        Value::Map(fs) => {
            if fs.is_empty() {
                return Err("the record's key has no fields".to_owned());
            }
            let mut out = Vec::new();
            for (i, f) in fs.iter().enumerate() {
                if f.value.is_null() {
                    return Err(format!("the key's field {} is null", f.name));
                }
                if i > 0 {
                    out.push(b':');
                }
                out.extend_from_slice(&text_of(&f.value));
            }
            Ok(out)
        }
        other => Ok(text_of(other).into_owned()),
    }
}

/// Fills in a template for `r`.
fn name(t: &[RedisPart], r: &Record) -> Result<Vec<u8>, String> {
    let mut b = Vec::new();
    for p in t {
        match p {
            RedisPart::Text(s) => b.extend_from_slice(s.as_bytes()),
            RedisPart::Namespace => b.extend_from_slice(r.namespace.as_bytes()),
            RedisPart::Key => b.extend_from_slice(&key_text(&r.key)?),
        }
    }
    if b.is_empty() {
        return Err("the name is empty".to_owned());
    }
    Ok(b)
}

/// The row a record writes: after, or before when after is null (a delete), or the key when
/// both are.
fn row(r: &Record) -> &Value {
    if !r.after.is_null() {
        &r.after
    } else if !r.before.is_null() {
        &r.before
    } else {
        &r.key
    }
}

/// Appends a map's fields and their values' text, nulls left out.
fn append_fields(args: &mut Vec<Vec<u8>>, m: &Value) -> Result<(), String> {
    let Value::Map(fs) = m else {
        return Err(format!("the row is a {}, not a map", m.kind().name()));
    };
    for f in fs {
        if f.value.is_null() {
            continue;
        }
        let v = field_text(&f.value).map_err(|e| format!("the field {}: {e}", f.name))?;
        args.push(f.name.as_bytes().to_vec());
        args.push(v);
    }
    Ok(())
}

/// A field's value as an entry's or a hash's field holds it: its text, a map or an array as
/// plain JSON.
fn field_text(v: &Value) -> Result<Vec<u8>, String> {
    if matches!(v, Value::Map(_) | Value::Array(_)) {
        let mut b = String::new();
        append_plain(&mut b, v)?;
        return Ok(b.into_bytes());
    }
    Ok(text_of(v).into_owned())
}

/// The entry ID a record's key gives.
fn entry_id(k: &Value) -> Result<Vec<u8>, String> {
    let k = match k {
        Value::Map(_) => k
            .get("id")
            .ok_or_else(|| "the record's key has no id field".to_owned())?,
        other => other,
    };
    let id = text_of(k).into_owned();
    if parse_id(&String::from_utf8_lossy(&id)).is_none() {
        return Err(format!(
            "the key {:?} is not an entry ID, ms-seq",
            String::from_utf8_lossy(&id)
        ));
    }
    Ok(id)
}

fn a(s: &str) -> Vec<u8> {
    s.as_bytes().to_vec()
}

/// Whether an error the server answered with may pass: the server loading, out of memory,
/// read-only in a failover, busy, or refusing the user; any other is the record's, as
/// `WRONGTYPE`.
pub(crate) fn transient(err: &str) -> bool {
    matches!(
        resp::code(err),
        "LOADING"
            | "OOM"
            | "READONLY"
            | "BUSY"
            | "TRYAGAIN"
            | "MASTERDOWN"
            | "NOREPLICAS"
            | "CLUSTERDOWN"
            | "MOVED"
            | "ASK"
            | "NOAUTH"
            | "NOPERM"
            | "WRONGPASS"
            | "MISCONF"
    )
}

/// A record's error, the server's or the connection's.
enum RecErr {
    /// The server answered the record's command with an error.
    Server(String),
}

impl RedisSink {
    pub(crate) fn new(conf: Conf, conn: Conn) -> RedisSink {
        let timeout = conf.conn.timeout();
        let ttl_millis = (!conf.ttl.is_zero()).then(|| conf.ttl.as_millis().to_string());
        RedisSink {
            conf,
            conn: Mutex::new(conn),
            timeout,
            ttl_millis,
        }
    }

    /// Dials a connection of its own and `PING`s it; it writes nothing.
    ///
    /// # Errors
    ///
    /// Why it failed.
    pub fn test(&self, ctx: &Ctx) -> Result<(), String> {
        lock(&self.conn).test(ctx, after(self.timeout))
    }

    fn build(&self, r: &Record) -> Item {
        if r.op == Some(Op::Ddl) {
            return Item::of(Vec::new());
        }
        if self.conf.keys {
            return self.build_key(r);
        }
        let stream = match name(&self.conf.stream, r) {
            Ok(s) => s,
            Err(e) => return Item::failed(e),
        };
        let mut args = vec![a("XADD"), stream];
        if self.conf.max_len > 0 {
            args.extend([a("MAXLEN"), a("~"), a(&self.conf.max_len.to_string())]);
        }
        if self.conf.entry_id_key {
            match entry_id(&r.key) {
                Ok(id) => args.push(id),
                Err(e) => return Item::failed(e),
            }
        } else {
            args.push(a("*"));
        }
        let n = args.len();
        if self.conf.form == RedisForm::Record {
            match r.to_json() {
                Ok(doc) => args.extend([a(RECORD_FIELD), doc.into_bytes()]),
                Err(e) => return Item::failed(e),
            }
        } else {
            if !self.conf.op_field.is_empty() {
                let op = r.op.map_or("", Op::name);
                args.extend([a(&self.conf.op_field), a(op)]);
            }
            if let Err(e) = append_fields(&mut args, row(r)) {
                return Item::failed(e);
            }
            if args.len() == n {
                return Item::failed("the row has no field that is not null");
            }
        }
        Item::of(vec![args])
    }

    fn build_key(&self, r: &Record) -> Item {
        let key = match name(&self.conf.key, r) {
            Ok(k) => k,
            Err(e) => return Item::failed(e),
        };
        if r.op == Some(Op::Delete) {
            return Item::of(vec![vec![a("DEL"), key]]);
        }
        match self.conf.value {
            RedisValue::Hash => {
                let mut hset = vec![a("HSET"), key.clone()];
                if let Err(e) = append_fields(&mut hset, row(r)) {
                    return Item::failed(e);
                }
                let mut cmds = vec![vec![a("MULTI")], vec![a("DEL"), key.clone()]];
                if hset.len() > 2 {
                    cmds.push(hset);
                    if let Some(ttl) = &self.ttl_millis {
                        cmds.push(vec![a("PEXPIRE"), key, a(ttl)]);
                    }
                }
                cmds.push(vec![a("EXEC")]);
                Item {
                    cmds,
                    multi: true,
                    err: None,
                }
            }
            RedisValue::Record => match r.to_json() {
                Ok(doc) => Item::of(vec![self.set(key, doc.into_bytes())]),
                Err(e) => Item::failed(e),
            },
            RedisValue::Json => {
                let mut doc = String::new();
                match append_plain(&mut doc, row(r)) {
                    Ok(()) => Item::of(vec![self.set(key, doc.into_bytes())]),
                    Err(e) => Item::failed(e),
                }
            }
        }
    }

    fn set(&self, key: Vec<u8>, doc: Vec<u8>) -> Vec<Vec<u8>> {
        match &self.ttl_millis {
            Some(ttl) => vec![a("SET"), key, doc, a("PX"), a(ttl)],
            None => vec![a("SET"), key, doc],
        }
    }

    /// The error of a record's reply, `None` when it was written; an entry refused as at or
    /// below its stream's last is written, when entry IDs come from the keys.
    fn reply_error(&self, v: &Reply) -> Option<String> {
        let e = v.error()?;
        if self.conf.entry_id_key && e.contains("equal or smaller than the target stream top item")
        {
            return None;
        }
        Some(e.to_owned())
    }

    /// The error of a record's replies.
    fn item_error(&self, it: &Item, replies: &[Reply]) -> Option<RecErr> {
        if !it.multi {
            return replies
                .iter()
                .find_map(|v| self.reply_error(v))
                .map(RecErr::Server);
        }
        let (exec, queued) = replies.split_last()?;
        if let Some(e) = queued.iter().find_map(|v| v.error()) {
            return Some(RecErr::Server(e.to_owned()));
        }
        if let Some(e) = exec.error() {
            return Some(RecErr::Server(e.to_owned()));
        }
        exec.elems()
            .iter()
            .find_map(|v| v.error())
            .map(|e| RecErr::Server(e.to_owned()))
    }

    /// One round trip's commands, and each record's replies checked: the index (in `items`) of
    /// the first record that failed, with its error.
    fn round(&self, ctx: &Ctx, items: &[Item], cmds: &[Vec<Vec<u8>>]) -> Result<(), WriteError> {
        let deadline = after(self.timeout);
        let mut conn = lock(&self.conn);
        let c = conn
            .get(ctx, deadline)
            .map_err(|e| WriteError::whole(format!("redis: {e}")))?;
        let replies = c
            .pipeline(ctx, deadline, cmds)
            .map_err(|e| WriteError::whole(format!("redis: {e}")))?;
        drop(conn);
        let mut at = 0usize;
        for (i, it) in items.iter().enumerate() {
            let end = at.saturating_add(it.cmds.len()).min(replies.len());
            let err = self.item_error(it, replies.get(at..end).unwrap_or_default());
            at = end;
            let Some(RecErr::Server(e)) = err else {
                continue;
            };
            let msg = format!("redis: {e}");
            let we = if i == 0 {
                WriteError::whole(msg)
            } else {
                WriteError::at(i, msg)
            };
            return Err(if transient(&e) { we } else { we.permanent() });
        }
        Ok(())
    }
}

impl Sink for RedisSink {
    fn connection_test(&self, ctx: &Ctx) -> Option<Result<Vec<String>, String>> {
        Some(self.test(ctx).map(|()| Vec::new()))
    }

    fn write(&self, ctx: &Ctx, batch: &[Arc<Record>]) -> Result<(), WriteError> {
        let items: Vec<Item> = batch.iter().map(|r| self.build(r)).collect();
        let max = self.conf.max_pipeline();
        let mut start = 0usize;
        while start < items.len() {
            let mut end = start;
            let mut n = 0usize;
            let mut cmds = Vec::new();
            while let Some(it) = items.get(end) {
                if it.err.is_some() || (n > 0 && n.saturating_add(it.cmds.len()) > max) {
                    break;
                }
                cmds.extend(it.cmds.iter().cloned());
                n = n.saturating_add(it.cmds.len());
                end = end.saturating_add(1);
            }
            if !cmds.is_empty() {
                if let Err(mut e) =
                    self.round(ctx, items.get(start..end).unwrap_or_default(), &cmds)
                {
                    match &mut e.index {
                        Some(i) => *i = i.saturating_add(start),
                        None if start > 0 => e.index = Some(start),
                        None => {}
                    }
                    return Err(e);
                }
            }
            if let Some(err) = items.get(end).and_then(|it| it.err.clone()) {
                return Err(WriteError::at(end, err).permanent());
            }
            start = end;
        }
        Ok(())
    }
}
