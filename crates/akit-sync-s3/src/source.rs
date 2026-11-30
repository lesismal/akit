//! The source `s3` (fit's `syncs3.Source`): the objects under a prefix read in key order, each
//! as lines, in ranges, gunzipped when their keys say so; its position the object's key and the
//! offset past the line.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use akio_deflate::{Format, Inflater};
use akit_config::sync::{S3Decompress, S3Source as Conf};
use akit_sync::json::append_string;
use akit_sync::{
    Clock, Codec, Ctx, Field, Op, Record, Registry, Run, Source, Stopped, SystemClock, Time, Value,
    parse_plain,
};

use crate::conn::{Conn, Error, Object};

/// The keys one listing asks for (fit's `DefaultListPage`).
pub const LIST_PAGE: usize = 1000;

/// The most bytes of an object's gunzipped data made at once.
const GUNZIP_PIECE: usize = 64 << 10;

/// The source `s3`.
pub struct S3Source {
    conn: Conn,
    codec: Arc<dyn Codec>,
    prefix: String,
    start_after: String,
    decompress: S3Decompress,
    namespace: String,
    poll_interval: std::time::Duration,
    range_bytes: u64,
    max_line: usize,
    cut: AtomicU64,
    clock: Arc<dyn Clock>,
}

impl std::fmt::Debug for S3Source {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("S3Source")
            .field("conn", &self.conn)
            .field("prefix", &self.prefix)
            .finish_non_exhaustive()
    }
}

/// The source's position (fit's `position`): the object's key and the offset (of its bytes,
/// gunzipped) past the last line read, and `end` once it is read to its end.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Position {
    /// The object's key.
    pub key: String,
    /// The offset past the last line read.
    pub offset: i64,
    /// The object is read to its end.
    pub end: bool,
}

impl Position {
    /// The position as fit's checkpoint has it, byte for byte: `{"key":...,"offset":...}`, and
    /// `"end":true` when it is (Go's `encoding/json` of fit's struct).
    #[must_use]
    pub fn to_json(&self) -> String {
        let mut b = String::from("{\"key\":");
        append_string(&mut b, &self.key);
        b.push_str(",\"offset\":");
        b.push_str(&self.offset.to_string());
        if self.end {
            b.push_str(",\"end\":true");
        }
        b.push('}');
        b
    }

    /// Reads a position as Go's `json.Unmarshal` reads fit's struct: members by name in any case,
    /// others ignored, `null` leaving a member as it is.
    ///
    /// # Errors
    ///
    /// Not a JSON object, or a member of another type.
    pub fn parse(s: &str) -> Result<Position, String> {
        let Value::Map(fields) = parse_plain(s)? else {
            return Err("not an object".into());
        };
        let mut p = Position::default();
        for f in fields {
            let name = f.name.to_ascii_lowercase();
            match (name.as_str(), f.value) {
                (_, Value::Null) => {}
                ("key", Value::String(k)) => p.key = k,
                ("offset", Value::Int(n)) => p.offset = n,
                ("end", Value::Bool(b)) => p.end = b,
                ("key" | "offset" | "end", v) => {
                    return Err(format!("{name} is not a {:?}", v.kind()));
                }
                _ => {}
            }
        }
        Ok(p)
    }
}

/// Reads an object's bytes from an offset in ranges, while its `ETag` stays the one first seen
/// (fit's `ranges`).
struct Ranges<'a> {
    ctx: &'a Ctx,
    conn: &'a Conn,
    key: &'a str,
    etag: String,
    off: u64,
    size: Option<u64>,
    n: u64,
    modified: Option<Time>,
    first: bool,
    gone: bool,
    eof: bool,
}

impl Ranges<'_> {
    /// The next range's bytes; `None` at the object's end (or when it is gone).
    fn next(&mut self) -> Result<Option<Vec<u8>>, Error> {
        if self.eof || self.size.is_some_and(|s| self.off >= s) {
            self.eof = true;
            return Ok(None);
        }
        let part = match self
            .conn
            .get(self.ctx, self.key, &self.etag, self.off, self.n)
        {
            Err(e) if self.first && e.is_status(404) => {
                self.gone = true;
                self.eof = true;
                return Ok(None);
            }
            r => r?,
        };
        if self.first {
            self.first = false;
            if self.modified.is_none() {
                self.modified = part.last_modified;
            }
            if self.etag.is_empty() {
                self.etag = part.etag;
            }
        }
        self.size = part.size;
        if part.data.is_empty() {
            self.eof = true;
            if let Some(size) = self.size.filter(|s| self.off < *s) {
                return Err(Error::Failed(format!(
                    "the range at {} of {size} is empty",
                    self.off
                )));
            }
            return Ok(None);
        }
        self.off = self
            .off
            .saturating_add(u64::try_from(part.data.len()).unwrap_or(u64::MAX));
        Ok(Some(part.data))
    }
}

/// An object's bytes, as they are or gunzipped (members one after the other, as Go's
/// `gzip.Reader` reads them).
struct Bytes<'a> {
    ranges: Ranges<'a>,
    gz: Option<Gunzip>,
}

struct Gunzip {
    inf: Inflater,
    input: Vec<u8>,
    pos: usize,
    /// A member is under way (its first byte read, its end not yet).
    member: bool,
}

impl Bytes<'_> {
    /// The next piece of the object's bytes; `None` at its end.
    fn next(&mut self) -> Result<Option<Vec<u8>>, String> {
        let Some(g) = self.gz.as_mut() else {
            return self.ranges.next().map_err(|e| e.to_string());
        };
        let mut out = vec![0u8; GUNZIP_PIECE];
        loop {
            if g.pos >= g.input.len() {
                match self.ranges.next().map_err(|e| e.to_string())? {
                    Some(b) => {
                        g.input = b;
                        g.pos = 0;
                    }
                    None if g.member => return Err("gzip: unexpected EOF".into()),
                    None => return Ok(None),
                }
            }
            if !g.member {
                g.inf.reset();
                g.member = true;
            }
            let rest = g.input.get(g.pos..).unwrap_or_default();
            let p = g
                .inf
                .decompress(rest, &mut out)
                .map_err(|e| format!("gzip: {e:?}"))?;
            g.pos = g.pos.saturating_add(p.consumed);
            if p.done {
                g.member = false;
            }
            if p.produced > 0 {
                out.truncate(p.produced);
                return Ok(Some(out));
            }
        }
    }
}

/// Reads lines, cutting those past `max` (fit's `lineReader`).
struct Lines<'a> {
    bytes: Bytes<'a>,
    buf: Vec<u8>,
    pos: usize,
    max: usize,
    /// Past the last line returned.
    off: u64,
    line: Vec<u8>,
    end: bool,
}

/// A line read: where it starts, and whether it was cut; the line is [`Lines::line`].
struct Line {
    start: u64,
    cut: bool,
    last: bool,
}

impl Lines<'_> {
    /// The next line without its newline and a carriage return before it (a last one without a
    /// newline too); `None` at the end.
    fn next(&mut self) -> Result<Option<Line>, String> {
        if self.end {
            return Ok(None);
        }
        let start = self.off;
        self.line.clear();
        let mut total = 0usize;
        let mut seen = false;
        loop {
            if self.pos >= self.buf.len() {
                match self.bytes.next()? {
                    Some(b) => {
                        self.buf = b;
                        self.pos = 0;
                        continue;
                    }
                    None => {
                        self.end = true;
                        if !seen {
                            return Ok(None);
                        }
                        trim_cr(&mut self.line);
                        return Ok(Some(Line {
                            start,
                            cut: total > self.max,
                            last: true,
                        }));
                    }
                }
            }
            seen = true;
            let rest = self.buf.get(self.pos..).unwrap_or_default();
            let (content, took, nl) = match rest.iter().position(|&c| c == b'\n') {
                Some(i) => (rest.get(..i).unwrap_or_default(), i.saturating_add(1), true),
                None => (rest, rest.len(), false),
            };
            total = total.saturating_add(content.len());
            let room = self.max.saturating_sub(self.line.len());
            self.line
                .extend_from_slice(content.get(..room.min(content.len())).unwrap_or_default());
            self.pos = self.pos.saturating_add(took);
            self.off = self
                .off
                .saturating_add(u64::try_from(took).unwrap_or(u64::MAX));
            if nl {
                trim_cr(&mut self.line);
                return Ok(Some(Line {
                    start,
                    cut: total > self.max,
                    last: false,
                }));
            }
        }
    }
}

fn trim_cr(b: &mut Vec<u8>) {
    if b.last() == Some(&b'\r') {
        b.pop();
    }
}

impl S3Source {
    /// The source of `c`: its secrets read from the environment and its CA file read now, as
    /// the pipeline loads, and its codec made; its client on the registry's engine, or on one of
    /// its own made when it runs when the registry has none.
    ///
    /// # Errors
    ///
    /// A secret's variable unset, a CA file that does not read, a codec that does not load.
    pub fn new(c: &Conf, reg: &Registry) -> Result<S3Source, String> {
        S3Source::with_env(c, reg, &|name| std::env::var(name).ok())
    }

    /// [`new`](S3Source::new), the secrets read by `env` (the tests').
    pub(crate) fn with_env(
        c: &Conf,
        reg: &Registry,
        env: &dyn Fn(&str) -> Option<String>,
    ) -> Result<S3Source, String> {
        let conn = Conn::with_env(&c.conn, reg.engine_ref(), env)?;
        let codec = reg
            .codec_of(c.codec.as_ref())
            .map_err(|e| format!("codec: {e}"))?;
        Ok(S3Source {
            conn,
            codec,
            prefix: c.prefix.clone(),
            start_after: c.start_after.clone(),
            decompress: c.decompress,
            namespace: c.namespace.clone(),
            poll_interval: c.poll_interval(),
            range_bytes: c.range_bytes(),
            max_line: c.max_line_bytes(),
            cut: AtomicU64::new(0),
            clock: Arc::new(SystemClock),
        })
    }

    /// The source, waiting `poll_interval` between listings on `clock`: the tests'.
    #[must_use]
    pub fn with_clock(mut self, clock: Arc<dyn Clock>) -> S3Source {
        self.clock = clock;
        self
    }

    /// The connection, which the tests share.
    #[must_use]
    pub fn conn(&self) -> &Conn {
        &self.conn
    }

    /// How many lines were cut at `max_line_bytes`.
    #[must_use]
    pub fn lines_cut(&self) -> u64 {
        self.cut.load(Ordering::Relaxed)
    }

    /// Lists one key under `prefix`, as the source lists them (fit's `Source.Test`): the
    /// endpoint answers, the bucket is there, and the credentials may list it.
    ///
    /// # Errors
    ///
    /// The listing's error.
    pub fn test(&self, ctx: &Ctx) -> Result<(), String> {
        self.conn
            .list(ctx, &self.prefix, "", "", 1)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    fn gzipped(&self, key: &str) -> bool {
        match self.decompress {
            S3Decompress::Gzip => true,
            S3Decompress::None => false,
            S3Decompress::Auto => key.ends_with(".gz"),
        }
    }

    /// Reads object `o` from `off`, its offset in the object's bytes (gunzipped), emitting its
    /// lines' records (fit's `read`).
    fn read(&self, ctx: &Ctx, run: &Run<'_>, o: &Object, off: u64) -> Result<(), String> {
        let gz = self.gzipped(&o.key);
        let ranges = Ranges {
            ctx,
            conn: &self.conn,
            key: &o.key,
            etag: o.etag.clone(),
            off: if gz { 0 } else { off },
            size: None,
            n: self.range_bytes,
            modified: o.last_modified,
            first: true,
            gone: false,
            eof: false,
        };
        let stopped = |e: String| {
            if ctx.is_done() {
                Stopped.to_string()
            } else {
                e
            }
        };
        let mut lines = Lines {
            bytes: Bytes {
                ranges,
                gz: gz.then(|| Gunzip {
                    inf: Inflater::new(Format::Gzip),
                    input: Vec::new(),
                    pos: 0,
                    member: false,
                }),
            },
            buf: Vec::new(),
            pos: 0,
            max: self.max_line,
            off: if gz { 0 } else { off },
            line: Vec::new(),
            end: false,
        };
        if gz {
            // A gzipped object resumed is read again from its start, its bytes up to the
            // offset skipped.
            let mut left = off;
            while left > 0 {
                let Some(b) = lines
                    .bytes
                    .next()
                    .map_err(|e| stopped(format!("s3: {}: skipping to {off}: {e}", o.key)))?
                else {
                    return Err(stopped(format!("s3: {}: skipping to {off}: EOF", o.key)));
                };
                let len = u64::try_from(b.len()).unwrap_or(u64::MAX);
                if len > left {
                    let from = usize::try_from(left).unwrap_or(usize::MAX);
                    lines.buf = b.get(from..).map(<[u8]>::to_vec).unwrap_or_default();
                    left = 0;
                } else {
                    left = left.saturating_sub(len);
                }
            }
            lines.off = off;
        }
        let ns = if self.namespace.is_empty() {
            o.key.as_str()
        } else {
            self.namespace.as_str()
        };
        let mut held: Option<Record> = None;
        let mut at = off;
        loop {
            let line = lines
                .next()
                .map_err(|e| stopped(format!("s3: reading {}: {e}", o.key)))?;
            let Some(line) = line else { break };
            at = lines.off;
            if line.cut {
                self.cut.fetch_add(1, Ordering::Relaxed);
                akit_observe::warn!(
                    Sync,
                    "sync s3: a line of {} at {} is longer than {} bytes: cut",
                    o.key,
                    line.start,
                    self.max_line
                );
            }
            let mut recs = Vec::new();
            if let Err(e) = self.codec.decode(&lines.line, &mut |r| recs.push(r)) {
                let mut r = Record::default();
                r.op = Some(Op::Message);
                r.after = Value::Map(vec![
                    Field::new(
                        "line",
                        Value::String(String::from_utf8_lossy(&lines.line).into_owned()),
                    ),
                    Field::new("error", Value::String(e)),
                ]);
                recs = vec![r];
            }
            let modified = lines.bytes.ranges.modified;
            let n = recs.len();
            for (i, mut rec) in recs.into_iter().enumerate() {
                rec.source = "s3".into();
                rec.namespace = ns.to_owned();
                rec.position = None;
                rec.tx = akit_sync::Tx::default();
                rec.commit_time = modified;
                if rec.key.is_null() {
                    let mut fs = vec![
                        Field::new("object", Value::String(o.key.clone())),
                        Field::new(
                            "offset",
                            Value::Int(i64::try_from(line.start).unwrap_or(i64::MAX)),
                        ),
                    ];
                    if i > 0 {
                        fs.push(Field::new("n", Value::Int(i64::try_from(i).unwrap_or(0))));
                    }
                    rec.key = Value::Map(fs);
                }
                if let Some(h) = held.take() {
                    run.emit(h).map_err(|e| e.to_string())?;
                }
                held = Some(rec);
            }
            if n > 0 {
                if let Some(h) = held.as_mut() {
                    h.position = Some(
                        Position {
                            key: o.key.clone(),
                            offset: i64::try_from(at).unwrap_or(i64::MAX),
                            end: false,
                        }
                        .to_json(),
                    );
                }
            }
            if line.last {
                break;
            }
        }
        if lines.bytes.ranges.gone {
            akit_observe::warn!(Sync, "sync s3: {} is gone, skipped", o.key);
        }
        if let Some(mut h) = held {
            h.position = Some(
                Position {
                    key: o.key.clone(),
                    offset: i64::try_from(at).unwrap_or(i64::MAX),
                    end: true,
                }
                .to_json(),
            );
            run.emit(h).map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}

impl Source for S3Source {
    fn connection_test(&self, ctx: &Ctx) -> Option<Result<Vec<String>, String>> {
        Some(self.test(ctx).map(|()| Vec::new()))
    }

    /// Reads the objects past the checkpoint, the one it is inside first, and, in a stream,
    /// lists again every `poll_interval` for more (fit's `Source.Run`).
    fn run(&self, ctx: &Ctx, run: &Run<'_>) -> Result<(), String> {
        let mut last = self.start_after.clone();
        if let Some(from) = &run.from {
            let p = Position::parse(from)
                .ok()
                .filter(|p| !p.key.is_empty())
                .ok_or_else(|| format!("s3: the checkpoint {from} is not the source's position"))?;
            last.clone_from(&p.key);
            if !p.end {
                let o = Object {
                    key: p.key,
                    ..Object::default()
                };
                self.read(ctx, run, &o, u64::try_from(p.offset).unwrap_or(0))?;
            }
        }
        loop {
            let mut token = String::new();
            loop {
                let (objs, next) = self
                    .conn
                    .list(ctx, &self.prefix, &last, &token, LIST_PAGE)
                    .map_err(|e| {
                        if ctx.is_done() {
                            Stopped.to_string()
                        } else {
                            format!("s3: listing {}: {e}", self.prefix)
                        }
                    })?;
                for o in objs {
                    if o.key <= last {
                        continue; // a server that ignores start-after
                    }
                    if !o.key.ends_with('/') {
                        self.read(ctx, run, &o, 0)?;
                    }
                    last = o.key;
                }
                if next.is_empty() {
                    break;
                }
                token = next;
            }
            if run.once {
                return Ok(());
            }
            if !self.clock.wait(self.poll_interval, ctx) {
                return Err(Stopped.to_string());
            }
        }
    }
}
