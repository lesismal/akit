//! The sink `s3` (fit's `syncs3.Sink`): each batch written as objects of lines, each named by
//! its first record's commit time and position so that a batch written again is the same object
//! with the same bytes.

use std::fmt::Write as _;
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use akio_crypto::hash::Sha256;
use akit_config::sync::{S3KeyPart, S3KeyPh, S3Sink as Conf};
use akit_sync::{
    Clock, Codec, Ctx, Record, Registry, Sink, Stopped, SystemClock, Time, WriteError,
};

use crate::conn::{Conn, Error};
use crate::times::utc_parts;

/// The longest key S3 takes, in bytes.
pub const MAX_KEY_BYTES: usize = 1024;

/// The sink `s3`.
pub struct S3Sink {
    conn: Conn,
    codec: Arc<dyn Codec>,
    key: Vec<S3KeyPart>,
    by_ns: bool,
    ext: String,
    ctype: &'static str,
    gzip: bool,
    max_object: usize,
    clock: Arc<dyn Clock>,
}

impl std::fmt::Debug for S3Sink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("S3Sink")
            .field("conn", &self.conn)
            .field("ext", &self.ext)
            .finish_non_exhaustive()
    }
}

/// The records `batch[lo..hi]` as lines (fit's `object`).
#[derive(Debug, Default)]
pub(crate) struct Object {
    pub(crate) lo: usize,
    pub(crate) hi: usize,
    pub(crate) data: Vec<u8>,
}

impl S3Sink {
    /// The sink of `c`: its secrets read from the environment and its CA file read now, as the
    /// pipeline loads, and its codec made; its client on the registry's engine, or on one of its
    /// own made at the first write when the registry has none.
    ///
    /// # Errors
    ///
    /// A secret's variable unset, a CA file that does not read, a codec that does not load.
    pub fn new(c: &Conf, reg: &Registry) -> Result<S3Sink, String> {
        S3Sink::with_env(c, reg, &|name| std::env::var(name).ok())
    }

    /// [`new`](S3Sink::new), the secrets read by `env` (the tests').
    pub(crate) fn with_env(
        c: &Conf,
        reg: &Registry,
        env: &dyn Fn(&str) -> Option<String>,
    ) -> Result<S3Sink, String> {
        let conn = Conn::with_env(&c.conn, reg.engine_ref(), env)?;
        let codec = reg
            .codec_of(c.codec.as_ref())
            .map_err(|e| format!("codec: {e}"))?;
        let key = if c.key.is_empty() {
            akit_config::sync::parse_s3_key("")?
        } else {
            c.key.clone()
        };
        let (mut ext, mut ctype) = match c.codec.as_ref().map(akit_config::sync::Codec::name) {
            Some("json") => (".jsonl".to_owned(), "application/x-ndjson"),
            Some("csv") => (".csv".to_owned(), "text/csv; charset=utf-8"),
            _ => (".txt".to_owned(), "text/plain; charset=utf-8"),
        };
        if c.gzip {
            ext.push_str(".gz");
            ctype = "application/gzip";
        }
        Ok(S3Sink {
            conn,
            codec,
            by_ns: key.contains(&S3KeyPart::Ph(S3KeyPh::Namespace)),
            key,
            ext,
            ctype,
            gzip: c.gzip,
            max_object: usize::try_from(c.max_object_bytes()).unwrap_or(usize::MAX),
            clock: Arc::new(SystemClock),
        })
    }

    /// The sink, the time of the write (an object's of records without a commit time) read from
    /// `clock`: the tests'.
    #[must_use]
    pub fn with_clock(mut self, clock: Arc<dyn Clock>) -> S3Sink {
        self.clock = clock;
        self
    }

    /// The connection, which the tests share.
    #[must_use]
    pub fn conn(&self) -> &Conn {
        &self.conn
    }

    /// Lists one key of the bucket, which writes nothing (fit's `Sink.Test`): the endpoint
    /// answers, the bucket is there and the request's signature is taken. A sink's credentials
    /// may put objects without the right to list them, so `AccessDenied` passes: S3 says so only
    /// to a request it authenticated (`InvalidAccessKeyId` or `SignatureDoesNotMatch` to one it
    /// did not). Whether they may put is not known before the first batch.
    ///
    /// # Errors
    ///
    /// The listing's error, but `AccessDenied`.
    pub fn test(&self, ctx: &Ctx) -> Result<(), String> {
        match self.conn.list(ctx, "", "", "", 1) {
            Ok(_) => Ok(()),
            Err(Error::Server(e)) if e.code == "AccessDenied" => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }

    /// Encodes the batch into objects (fit's `objects`): a new one at each change of namespace
    /// when the key names it, and past `max_object_bytes`. A record the codec fails on ends them,
    /// with its error, for good.
    pub(crate) fn objects(&self, batch: &[Arc<Record>]) -> (Vec<Object>, Option<WriteError>) {
        let mut objs = Vec::new();
        let mut cur = Object::default();
        let mut failed = None;
        for (i, r) in batch.iter().enumerate() {
            let n = cur.data.len();
            if let Err(e) = self.codec.encode(&mut cur.data, std::slice::from_ref(r)) {
                failed = Some(WriteError::at(i, format!("s3: encoding: {e}")).permanent());
                break;
            }
            let first_ns = batch.get(cur.lo).map(|f| f.namespace.as_str());
            if cur.hi > cur.lo
                && (cur.data.len() > self.max_object
                    || self.by_ns && first_ns != Some(r.namespace.as_str()))
            {
                let next = Object {
                    lo: i,
                    hi: i,
                    data: cur.data.split_off(n),
                };
                objs.push(std::mem::replace(&mut cur, next));
            }
            cur.hi = i.saturating_add(1);
        }
        if cur.hi > cur.lo {
            objs.push(cur);
        }
        (objs, failed)
    }

    /// `o`'s key and body (fit's `render`).
    pub(crate) fn render(
        &self,
        batch: &[Arc<Record>],
        o: Object,
    ) -> Result<(String, Vec<u8>), WriteError> {
        let Some(first) = batch.get(o.lo) else {
            return Err(WriteError::whole("s3: an object of no records"));
        };
        let t = first.commit_time.unwrap_or_else(|| {
            let d = self
                .clock
                .now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default();
            Time::utc(
                i64::try_from(d.as_secs()).unwrap_or(i64::MAX),
                d.subsec_nanos(),
            )
        });
        let (y, mo, d, h, mi, s) = utc_parts(&t);
        let mut b = String::new();
        for p in &self.key {
            let _ = match p {
                S3KeyPart::Text(t) => b.write_str(t),
                S3KeyPart::Ph(S3KeyPh::Namespace) => {
                    b.write_str(first.namespace.trim_start_matches('/'))
                }
                S3KeyPart::Ph(S3KeyPh::Date) => write!(b, "{y:04}-{mo:02}-{d:02}"),
                S3KeyPart::Ph(S3KeyPh::Year) => write!(b, "{y:04}"),
                S3KeyPart::Ph(S3KeyPh::Month) => write!(b, "{mo:02}"),
                S3KeyPart::Ph(S3KeyPh::Day) => write!(b, "{d:02}"),
                S3KeyPart::Ph(S3KeyPh::Hour) => write!(b, "{h:02}"),
                S3KeyPart::Ph(S3KeyPh::Timestamp) => {
                    write!(b, "{y:04}{mo:02}{d:02}T{h:02}{mi:02}{s:02}.{:09}Z", t.nanos)
                }
                S3KeyPart::Ph(S3KeyPh::Position) => {
                    b.write_str(&position_token(batch, o.lo, &o.data))
                }
                S3KeyPart::Ph(S3KeyPh::Ext) => b.write_str(&self.ext),
            };
        }
        let key = b.trim_start_matches('/').to_owned();
        if key.is_empty() || key.len() > MAX_KEY_BYTES {
            let e = format!("s3: the key {key:?} is empty or longer than {MAX_KEY_BYTES} bytes");
            return Err(if o.lo == 0 {
                WriteError::whole(e).permanent()
            } else {
                WriteError::at(o.lo, e).permanent()
            });
        }
        let body = if self.gzip {
            // The header has no time or name, so the same lines make the same bytes.
            akio_deflate::compress(
                akio_deflate::Format::Gzip,
                akio_deflate::Level::DEFAULT,
                &o.data,
            )
        } else {
            o.data
        };
        Ok((key, body))
    }
}

/// Names an object of the records `batch[lo..]` whose lines are `data` by its first record
/// (fit's `positionToken`): 20 hex digits of a SHA-256 of
/// its namespace and origin ([`Record::append_origin`]), which stays the same when a Kafka or
/// Pulsar source's positions differ after a restart, or, without one, its position, or, when it
/// has none, of the nearest position before it in the batch and how far it is past it (`+n`),
/// or the nearest after it (`-n`), or, in a batch with no position at all, of the object's
/// lines.
#[must_use]
pub fn position_token(batch: &[Arc<Record>], lo: usize, data: &[u8]) -> String {
    let mut h = Sha256::new();
    let Some(first) = batch.get(lo) else {
        return String::new();
    };
    h.update(first.namespace.as_bytes());
    h.update(&[0]);
    let mut found = false;
    let mut org = Vec::new();
    first.append_origin(&mut org);
    if !org.is_empty() {
        h.update(b"origin");
        h.update(&org);
        found = true;
    }
    if !found {
        for j in (0..=lo).rev() {
            if let Some(p) = batch.get(j).and_then(|r| r.position.as_deref()) {
                h.update(p.as_bytes());
                h.update(format!("+{}", lo.saturating_sub(j)).as_bytes());
                found = true;
                break;
            }
        }
    }
    if !found {
        for (j, r) in batch.iter().enumerate().skip(lo.saturating_add(1)) {
            if let Some(p) = r.position.as_deref() {
                h.update(p.as_bytes());
                h.update(format!("-{}", j.saturating_sub(lo)).as_bytes());
                found = true;
                break;
            }
        }
    }
    if !found {
        h.update(b"lines");
        h.update(data);
    }
    let mut out = String::with_capacity(20);
    for c in h.finalize().iter().take(10) {
        let _ = write!(out, "{c:02x}");
    }
    out
}

impl Sink for S3Sink {
    fn connection_test(&self, ctx: &Ctx) -> Option<Result<Vec<String>, String>> {
        Some(self.test(ctx).map(|()| Vec::new()))
    }

    /// Puts the batch's records as objects, in order, and returns once every one is stored
    /// (fit's `Write`). A failure past the first object is the batch's from that object's first
    /// record.
    fn write(&self, ctx: &Ctx, batch: &[Arc<Record>]) -> Result<(), WriteError> {
        let (objs, failed) = self.objects(batch);
        for o in objs {
            let lo = o.lo;
            let (key, body) = self.render(batch, o)?;
            if let Err(e) = self.conn.put(ctx, &key, self.ctype, body) {
                let msg = if ctx.is_done() {
                    Stopped.to_string()
                } else {
                    format!("s3: {e}")
                };
                return Err(if lo == 0 {
                    WriteError::whole(msg)
                } else {
                    WriteError::at(lo, msg)
                });
            }
        }
        match failed {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    /// A job's writers each put objects of their own names (fit's `ParallelWrites`).
    fn parallel_writes(&self) -> bool {
        true
    }
}
