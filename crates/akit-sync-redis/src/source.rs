//! The source `redis` (fit's `syncredis.Source`): streams read together with `XREAD`, after the
//! entry IDs of the checkpoint, each entry a record. Its position is every stream's last entry
//! ID read, `{"streams": {...}}`, on every record, so that a restart reads each stream on after
//! the last entry every sink has; no consumer group is made or acknowledged. A stream without an
//! ID in the checkpoint starts at its first entry, or after its last for `snapshot: "never"`. In
//! a job (mode `once`) it reads what the streams hold and stops.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use akit_config::sync::{RedisForm, RedisSource as Conf};
use akit_config::value::{Value as J, parse};
use akit_sync::json::append_string;
use akit_sync::{Ctx, Field, Op, Record, Run, Source, Time, Tx, Value};

use crate::client::{Conn, NetError, args};
use crate::resp::Reply;
use crate::{lock, parse_id};

/// The field an entry of form `record` holds the record in.
pub(crate) const RECORD_FIELD: &str = "record";

/// The source `redis`.
pub struct RedisSource {
    conf: Conf,
    conn: Mutex<Conn>,
    timeout: Duration,
}

impl std::fmt::Debug for RedisSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RedisSource")
            .field("streams", &self.conf.streams)
            .finish_non_exhaustive()
    }
}

impl RedisSource {
    pub(crate) fn new(conf: Conf, conn: Conn) -> RedisSource {
        let timeout = conf.conn.timeout();
        RedisSource {
            conf,
            conn: Mutex::new(conn),
            timeout,
        }
    }

    /// Dials a connection of its own and `PING`s it.
    ///
    /// # Errors
    ///
    /// Why it failed.
    pub fn test(&self, ctx: &Ctx) -> Result<(), String> {
        lock(&self.conn).test(ctx, after(self.timeout))
    }

    /// Runs one command within the timeout.
    fn run_one(&self, ctx: &Ctx, cmd: &[Vec<u8>]) -> Result<Reply, String> {
        let deadline = after(self.timeout);
        let mut conn = lock(&self.conn);
        let c = conn.get(ctx, deadline)?;
        let v = c
            .run(ctx, deadline, cmd)
            .map_err(|e| format!("redis: {e}"))?;
        match v.error() {
            Some(e) => Err(format!("redis: {e}")),
            None => Ok(v),
        }
    }

    /// The IDs each stream is read after: the checkpoint's, or for a stream it has none of
    /// `0-0`, or its last entry's for `snapshot: "never"`.
    fn start(&self, ctx: &Ctx, from: Option<&str>) -> Result<Vec<String>, String> {
        let mut known: Vec<(String, String)> = Vec::new();
        if let Some(from) = from {
            let bad = |e: &str| format!("redis: the checkpoint {from}: {e}");
            let J::Object(top) = parse(from).map_err(|e| bad(&e.to_string()))? else {
                return Err(bad("not an object"));
            };
            for (k, v) in top {
                if !k.eq_ignore_ascii_case("streams") {
                    continue;
                }
                match v {
                    J::Object(m) => {
                        for (st, id) in m {
                            match id {
                                J::String(id) => known.push((st, id)),
                                _ => return Err(bad("an ID that is not a string")),
                            }
                        }
                    }
                    J::Null => {}
                    _ => return Err(bad("streams is not an object")),
                }
            }
        }
        let mut ids = Vec::with_capacity(self.conf.streams.len());
        for st in &self.conf.streams {
            if let Some((_, id)) = known.iter().rev().find(|(k, _)| k == st) {
                if parse_id(id).is_none() {
                    return Err(format!("redis: the checkpoint's ID {id:?} of {st}"));
                }
                ids.push(id.clone());
                continue;
            }
            let mut id = "0-0".to_owned();
            if self.conf.snapshot_never {
                let v = self
                    .run_one(ctx, &args(&["XREVRANGE", st, "+", "-", "COUNT", "1"]))
                    .map_err(|e| format!("redis: the last entry of {st}: {e}"))?;
                if let Some(last) = v.elems().first().and_then(|e| e.elems().first()) {
                    if let Some(t) = last.text_str() {
                        id = t;
                    }
                }
            }
            ids.push(id);
        }
        Ok(ids)
    }

    fn namespace(&self, stream: &str) -> String {
        if self.conf.namespace.is_empty() {
            stream.to_owned()
        } else {
            self.conf.namespace.clone()
        }
    }

    /// An entry's record.
    fn record(&self, stream: &str, id: &str, fields: &[Reply]) -> Record {
        let ms = parse_id(id).map_or(0, |(ms, _)| ms);
        let at = Time::utc(
            i64::try_from(ms / 1000).unwrap_or(i64::MAX),
            u32::try_from(ms % 1000)
                .unwrap_or(0)
                .saturating_mul(1_000_000),
        );
        if self.conf.form == RedisForm::Record {
            for pair in fields.chunks_exact(2) {
                let [k, v] = pair else { continue };
                if k.text().as_deref() != Some(RECORD_FIELD.as_bytes()) {
                    continue;
                }
                let doc = v.text_str().unwrap_or_default();
                let Ok(mut rec) = Record::from_json(&doc) else {
                    break;
                };
                rec.source = "redis".to_owned();
                rec.tx = Tx::default();
                rec.position = None;
                if !self.conf.namespace.is_empty() || rec.namespace.is_empty() {
                    rec.namespace = self.namespace(stream);
                }
                if rec.commit_time.is_none() {
                    rec.commit_time = Some(at);
                }
                return rec;
            }
        }
        let mut row = Vec::with_capacity(fields.len() / 2);
        for pair in fields.chunks_exact(2) {
            let [k, v] = pair else { continue };
            let k = k.text_str().unwrap_or_default();
            let v = v.text().map(|t| t.into_owned()).unwrap_or_default();
            row.push(Field::new(k, text(v)));
        }
        let mut r = Record::default();
        r.source = "redis".to_owned();
        r.namespace = self.namespace(stream);
        r.op = Some(Op::Message);
        r.key = Value::Map(vec![Field::new("id", Value::String(id.to_owned()))]);
        r.after = Value::Map(row);
        r.commit_time = Some(at);
        r
    }

    /// The IDs as the source's position.
    fn position(&self, ids: &[String]) -> String {
        let mut b = String::from("{\"streams\":{");
        let mut pairs: Vec<(&String, &String)> = self.conf.streams.iter().zip(ids).collect();
        // Go's encoding/json writes a map's keys sorted.
        pairs.sort_by(|a, b| a.0.cmp(b.0));
        for (i, (st, id)) in pairs.into_iter().enumerate() {
            if i > 0 {
                b.push(',');
            }
            append_string(&mut b, st);
            b.push(':');
            append_string(&mut b, id);
        }
        b.push_str("}}");
        b
    }
}

/// A field's value: a string when it is UTF-8, bytes otherwise.
fn text(v: Vec<u8>) -> Value {
    match String::from_utf8(v) {
        Ok(s) => Value::String(s),
        Err(e) => Value::Bytes(e.into_bytes()),
    }
}

pub(crate) fn after(d: Duration) -> Instant {
    let now = Instant::now();
    now.checked_add(d).unwrap_or(now)
}

/// One stream's part of `XREAD`'s reply.
struct StreamReply<'a> {
    stream: String,
    entries: &'a [Reply],
}

/// One stream's key and entries in `XREAD`'s reply.
fn one<'a>(k: &Reply, e: &'a Reply) -> Option<StreamReply<'a>> {
    let name = k.text_str()?;
    if !matches!(e, Reply::Array(_) | Reply::Null) {
        return None;
    }
    Some(StreamReply {
        stream: name,
        entries: e.elems(),
    })
}

/// `XREAD`'s reply: a map of the streams to their entries in RESP3, an array of pairs in RESP2.
fn stream_replies(v: &Reply) -> Option<Vec<StreamReply<'_>>> {
    let mut out = Vec::new();
    match v {
        Reply::Map(e) => {
            for kv in e.chunks_exact(2) {
                let [k, v] = kv else { return None };
                out.push(one(k, v)?);
            }
        }
        Reply::Array(ps) => {
            for p in ps {
                let Reply::Array(kv) = p else { return None };
                let [k, v] = kv.as_slice() else { return None };
                out.push(one(k, v)?);
            }
        }
        _ => return None,
    }
    Some(out)
}

/// A stream entry: its ID and its fields and values.
fn entry(e: &Reply) -> Result<(String, &[Reply]), String> {
    let Reply::Array(parts) = e else {
        return Err(format!(
            "an entry that is a {} of {}",
            e.kind(),
            e.elems().len()
        ));
    };
    let [idv, fv] = parts.as_slice() else {
        return Err(format!("an entry that is a array of {}", parts.len()));
    };
    let id = idv.text_str().unwrap_or_default();
    if idv.text().is_none() || parse_id(&id).is_none() {
        return Err(format!("an entry ID {id:?}"));
    }
    let fields = match fv.pairs() {
        Some(f) => f,
        None if matches!(fv, Reply::Null) => &[],
        None => {
            return Err(format!("entry {id}: fields that are a {}", fv.kind()));
        }
    };
    Ok((id, fields))
}

impl Source for RedisSource {
    fn connection_test(&self, ctx: &Ctx) -> Option<Result<Vec<String>, String>> {
        Some(self.test(ctx).map(|()| Vec::new()))
    }

    fn run(&self, ctx: &Ctx, r: &Run<'_>) -> Result<(), String> {
        let mut ids = self.start(ctx, r.from.as_deref())?;
        let count = self.conf.count().to_string();
        let block = self.conf.block();
        let block_ms = block.as_millis().max(1).to_string();
        loop {
            let mut cmd = args(&["XREAD", "COUNT", &count]);
            if !r.once {
                cmd.extend(args(&["BLOCK", &block_ms]));
            }
            cmd.push(b"STREAMS".to_vec());
            cmd.extend(self.conf.streams.iter().map(|s| s.as_bytes().to_vec()));
            cmd.extend(ids.iter().map(|s| s.as_bytes().to_vec()));
            let v = {
                let mut conn = lock(&self.conn);
                let deadline = after(self.timeout.saturating_add(block));
                let c = conn
                    .get(ctx, after(self.timeout))
                    .map_err(|e| format!("redis: {e}"))?;
                match c.run(ctx, deadline, &cmd) {
                    Ok(v) => v,
                    Err(NetError::Stopped) => return Err(akit_sync::Stopped.to_string()),
                    Err(e) if ctx.is_done() => {
                        return Err(format!("{}: {e}", akit_sync::Stopped));
                    }
                    Err(e) => return Err(format!("redis: XREAD: {e}")),
                }
            };
            if let Some(e) = v.error() {
                return Err(format!("redis: XREAD: redis: {e}"));
            }
            if matches!(v, Reply::Null) {
                if r.once {
                    return Ok(());
                }
                continue;
            }
            let replies = stream_replies(&v)
                .ok_or_else(|| format!("redis: XREAD answered a {}", v.kind()))?;
            let mut read = 0usize;
            for sr in replies {
                let Some(i) = self.conf.streams.iter().position(|s| *s == sr.stream) else {
                    return Err(format!(
                        "redis: XREAD answered of a stream {:?} not asked for",
                        sr.stream
                    ));
                };
                for e in sr.entries {
                    let (id, fields) =
                        entry(e).map_err(|e| format!("redis: {}: {e}", sr.stream))?;
                    let mut rec = self.record(&sr.stream, &id, fields);
                    if let Some(slot) = ids.get_mut(i) {
                        *slot = id;
                    }
                    read = read.saturating_add(1);
                    rec.position = Some(self.position(&ids));
                    r.emit(rec).map_err(|e| e.to_string())?;
                }
            }
            if read == 0 && r.once {
                return Ok(());
            }
        }
    }
}
