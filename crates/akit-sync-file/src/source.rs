//! The source `file` (fit's `sync/file/source.go`): tails files as Filebeat does. See the
//! crate's documentation, and fit's decisions of I166 (`docs/decisions-pending.md`).
//!
//! Each run reads in rounds: a scan of the globs every `scan_interval`, then a round reading each
//! file that has something to read, up to a budget, then the record held back emitted with a
//! position, then a wait of `poll_interval` when nothing was read. All of it runs on the
//! pipeline's source thread.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::{File, OpenOptions};
use std::io;
use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use akio_regex::{Regex, RegexBuilder};
use akit_config::sync::FileSource as Conf;
use akit_config::value::{Value as J, parse};
use akit_sync::json::append_string;
use akit_sync::{Codec, Ctx, Field, LineCodec, Op, Record, Registry, Run, Source, Tx, Value};

use crate::glob::glob;

/// The most a file is read in one round before the others get their turn.
const READ_BUDGET: usize = 4 << 20;
/// The most records between two positions.
const COMMIT_EVERY: usize = 1000;
/// The most truncated files' heads kept for their copies.
const MAX_GHOSTS: usize = 1024;

/// What tells the source the time: the system's clock, or a test's.
pub type Clock = Arc<dyn Fn() -> SystemTime + Send + Sync>;

/// The source `file`.
pub struct FileSource {
    c: Conf,
    codec: Arc<dyn Codec>,
    /// The codec `line`, whose records are made here at once.
    line: Option<LineCodec>,
    start: Option<Regex>,
    clock: Clock,
    cut: AtomicU64,
    peak: AtomicUsize,
    open: AtomicUsize,
}

impl std::fmt::Debug for FileSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileSource")
            .field("paths", &self.c.paths)
            .finish_non_exhaustive()
    }
}

impl FileSource {
    /// The paths and globs it reads.
    pub(crate) fn paths(&self) -> &[String] {
        &self.c.paths
    }

    /// The source its params `c` set, its codec made by `reg`.
    ///
    /// # Errors
    ///
    /// A codec that does not load, or a `multiline.start` that does not compile.
    pub fn new(c: &Conf, reg: &Registry) -> Result<FileSource, String> {
        FileSource::with_clock(c, reg, Arc::new(SystemTime::now))
    }

    /// The source on `clock`, for tests that move time on themselves.
    ///
    /// # Errors
    ///
    /// As [`new`](FileSource::new).
    pub fn with_clock(c: &Conf, reg: &Registry, clock: Clock) -> Result<FileSource, String> {
        let start = match &c.multiline {
            Some(m) => Some(
                RegexBuilder::new(&m.start)
                    .ascii_classes(true)
                    .build()
                    .map_err(|e| format!("multiline.start: {e}"))?,
            ),
            None => None,
        };
        let line = match &c.codec {
            None => Some(LineCodec::default()),
            Some(akit_config::sync::Codec::Line(l)) => Some(LineCodec::new(l)),
            Some(_) => None,
        };
        Ok(FileSource {
            codec: reg.codec_of(c.codec.as_ref())?,
            line,
            start,
            clock,
            c: c.clone(),
            cut: AtomicU64::new(0),
            peak: AtomicUsize::new(0),
            open: AtomicUsize::new(0),
        })
    }

    /// How many lines or events were cut at `max_line_bytes`.
    #[must_use]
    pub fn lines_cut(&self) -> u64 {
        self.cut.load(Ordering::Relaxed)
    }

    /// The most files that were open at once, for tests.
    #[must_use]
    pub fn peak_open(&self) -> usize {
        self.peak.load(Ordering::Relaxed)
    }

    /// The files open now, for tests.
    #[must_use]
    pub fn open_files(&self) -> usize {
        self.open.load(Ordering::Relaxed)
    }

    /// The time, in nanoseconds since the epoch.
    fn now(&self) -> i128 {
        nanos((self.clock)())
    }

    fn close_after(&self) -> i128 {
        dur(self.c.close_after())
    }
}

fn nanos(t: SystemTime) -> i128 {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => i128::try_from(d.as_nanos()).unwrap_or(i128::MAX),
        Err(e) => i128::try_from(e.duration().as_nanos())
            .map(|n| n.saturating_neg())
            .unwrap_or(i128::MIN),
    }
}

fn dur(d: Duration) -> i128 {
    i128::try_from(d.as_nanos()).unwrap_or(i128::MAX)
}

/// FNV-1a, 64 bits (Go's `hash/fnv` `New64a`).
fn hash(b: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &c in b {
        h ^= u64::from(c);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

fn to_i64(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

fn to_usize(n: i64) -> usize {
    usize::try_from(n.max(0)).unwrap_or(usize::MAX)
}

/// A file's identity: its device and inode.
type FileId = (u64, u64);

/// The identity, size and modification time of the regular file at `path` (following links,
/// as Go's `os.Stat`).
fn stat_id(path: &str) -> io::Result<(FileId, i64, Option<SystemTime>)> {
    let m = std::fs::metadata(path)?;
    if !m.is_file() {
        return Err(io::Error::other("not a regular file"));
    }
    Ok(((m.dev(), m.ino()), to_i64(m.len()), m.modified().ok()))
}

/// The identity and size of an open file.
fn file_id_of(f: &File) -> io::Result<(FileId, i64)> {
    let m = f.metadata()?;
    Ok(((m.dev(), m.ino()), to_i64(m.len())))
}

/// Opens `path` to be read, without waiting on a FIFO planted at its name.
fn open_read(path: &str) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(akio_sys::ffi::O_NONBLOCK)
        .open(path)
}

/// Reads `buf.len()` bytes at `off`, or up to the file's end (Go's `ReadAt`): how many, and the
/// error that stopped it short, if any.
fn read_at(f: &File, buf: &mut [u8], off: i64) -> (usize, Option<io::Error>) {
    let mut n = 0;
    let start = u64::try_from(off.max(0)).unwrap_or(0);
    while let Some(rest) = buf.get_mut(n..).filter(|r| !r.is_empty()) {
        match f.read_at(rest, start.saturating_add(n as u64)) {
            Ok(0) => return (n, None),
            Ok(m) => n = n.saturating_add(m),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return (n, Some(e)),
        }
    }
    (n, None)
}

/// A file the source knows.
struct Tracked {
    id: FileId,
    fp: u64,
    fp_len: usize,
    path: String,
    /// Names the file in its records' keys: its identity and a hash of its first line, or those
    /// of the file it is a copy of.
    key: String,
    /// What records were made of, or skipped: the checkpoint's offset.
    off: i64,
    /// Where reading goes on: `off` and the multiline event held.
    read: i64,
    /// The rest of a line cut at `max_line_bytes` is skipped.
    skip: bool,
    event: Vec<u8>,
    lines: usize,
    cut: bool,
    f: Option<File>,
    size: i64,
    /// The modification time a scan last saw.
    modified: Option<SystemTime>,
    active: i128,
    idle: bool,
    gone: bool,
    /// When scans began to miss the file, closed; 0 while they find it.
    missing: i128,
    forget: bool,
    /// The file this one is a copy of, held until that file is truncated, or `close_after`
    /// passes.
    copy_of: Option<FileId>,
    copy_since: i128,
    head: Vec<u8>,
}

impl Tracked {
    fn new(
        id: FileId,
        path: String,
        size: i64,
        modified: Option<SystemTime>,
        now: i128,
    ) -> Tracked {
        Tracked {
            id,
            fp: 0,
            fp_len: 0,
            path,
            key: String::new(),
            off: 0,
            read: 0,
            skip: false,
            event: Vec::new(),
            lines: 0,
            cut: false,
            f: None,
            size,
            modified,
            active: now,
            idle: false,
            gone: false,
            missing: 0,
            forget: false,
            copy_of: None,
            copy_since: 0,
            head: Vec::new(),
        }
    }
}

/// The head, offset and key of a file found truncated, for its copy, which goes on from there
/// under the same key.
struct Ghost {
    fp: u64,
    fp_len: usize,
    off: i64,
    key: String,
    at: i128,
}

/// Reports whether `head` starts with the `fp_len` bytes whose hash is `fp`.
fn head_is(head: &[u8], fp: u64, fp_len: usize) -> bool {
    fp_len > 0 && head.get(..fp_len).is_some_and(|h| hash(h) == fp)
}

/// Reads the first `n` bytes of `f` into `buf`: `None` unless all of them are there.
fn read_head<'b>(buf: &'b mut [u8], f: &File, n: usize) -> Option<&'b [u8]> {
    let b = buf.get_mut(..n)?;
    let (m, err) = read_at(f, b, 0);
    (m == n && err.is_none()).then_some(&*b)
}

/// One run of the source.
struct Tail<'a, 'r> {
    s: &'a FileSource,
    run: &'a Run<'r>,
    list: Vec<Tracked>,
    index: HashMap<FileId, usize>,
    ghosts: VecDeque<Ghost>,
    opened: Vec<FileId>,
    buf: Vec<u8>,
    hbuf: Vec<u8>,
    held: Option<Record>,
    since: usize,
    full: bool,
    names_full: bool,
}

impl Source for FileSource {
    fn connection_test(&self, ctx: &Ctx) -> Option<Result<Vec<String>, String>> {
        Some(self.test(ctx).map(|()| Vec::new()))
    }

    fn run(&self, ctx: &Ctx, run: &Run<'_>) -> Result<(), String> {
        let mut t = Tail {
            s: self,
            run,
            list: Vec::new(),
            index: HashMap::new(),
            ghosts: VecDeque::new(),
            opened: Vec::new(),
            buf: vec![0; self.c.max_line_bytes().saturating_add(1).max(64 << 10)],
            hbuf: vec![0; self.c.fingerprint_bytes()],
            held: None,
            since: 0,
            full: false,
            names_full: false,
        };
        if let Some(from) = &run.from {
            t.restore(from)?;
        }
        let scan_every = dur(self.c.scan_interval());
        let poll = self.c.poll_interval();
        let mut next_scan = i128::MIN;
        loop {
            let now = self.now();
            if now >= next_scan {
                t.scan(now);
                next_scan = now.saturating_add(scan_every);
            }
            let busy = t.round(ctx, now)?;
            t.commit()?;
            if run.once && !busy && t.caught_up() {
                return Ok(());
            }
            if !busy {
                let left = next_scan.saturating_sub(self.now()).max(0);
                let wait = poll.min(Duration::from_nanos(
                    u64::try_from(left).unwrap_or(u64::MAX),
                ));
                if !ctx.sleep(wait) {
                    return Err("context canceled".into());
                }
            }
            if ctx.is_done() {
                return Err("context canceled".into());
            }
        }
    }
}

impl Tail<'_, '_> {
    fn at(&self, id: FileId) -> Option<usize> {
        self.index.get(&id).copied()
    }

    fn max_line(&self) -> usize {
        self.s.c.max_line_bytes()
    }

    fn fp_bytes(&self) -> usize {
        self.s.c.fingerprint_bytes()
    }

    /// Whether file `i` now reads, from its open file or opened at `path`, still starts with its
    /// fingerprint.
    fn head_matches(&mut self, i: usize, path: Option<&str>) -> bool {
        let Some(f) = self.list.get(i) else {
            return true;
        };
        if f.fp_len == 0 {
            return true;
        }
        let (fp, fp_len, id) = (f.fp, f.fp_len, f.id);
        let opened;
        let fh = match (path, &f.f) {
            (Some(p), _) => {
                let Ok(fh) = open_read(p) else {
                    return true; // looked at again at the next scan
                };
                if !matches!(file_id_of(&fh), Ok((got, _)) if got == id) {
                    return true;
                }
                opened = fh;
                &opened
            }
            (None, Some(fh)) => fh,
            (None, None) => return true,
        };
        read_head(&mut self.hbuf, fh, fp_len).is_some_and(|b| hash(b) == fp)
    }

    /// Starts file `i` again from its beginning: it was truncated, or its identity is a new
    /// file's. Its head is kept a while, for a copy of it.
    fn reset(&mut self, i: usize, now: i128) {
        let Some(f) = self.list.get_mut(i) else {
            return;
        };
        if f.fp_len > 0 && f.off > 0 {
            if self.ghosts.len() >= MAX_GHOSTS {
                self.ghosts.pop_front();
            }
            self.ghosts.push_back(Ghost {
                fp: f.fp,
                fp_len: f.fp_len,
                off: f.off,
                key: f.key.clone(),
                at: now,
            });
        }
        akit_observe::info!(
            Sync,
            "sync file: {} was truncated or replaced at offset {}; reading it from its start",
            f.path,
            f.off
        );
        f.key.clear();
        f.fp = 0;
        f.fp_len = 0;
        f.off = 0;
        f.read = 0;
        f.skip = false;
        f.event.clear();
        f.lines = 0;
        f.cut = false;
        f.active = now;
    }

    /// Matches the globs: files found are known by their identity, those truncated or replaced
    /// start again, and those gone are forgotten once closed and missed for `close_after`.
    fn scan(&mut self, now: i128) {
        let mut news: Vec<(String, FileId, i64, Option<SystemTime>)> = Vec::new();
        let mut seen: HashSet<FileId> = HashSet::new();
        let limit = self.s.c.max_files().saturating_mul(2).saturating_add(1024);
        let paths = self.s.c.paths.clone();
        for pat in &paths {
            let found = glob(pat, limit);
            if found.len() >= limit && !self.names_full {
                self.names_full = true;
                akit_observe::warn!(
                    Sync,
                    "sync file: {pat} matches more than {limit} names a scan; the rest are not looked at"
                );
            }
            for p in found {
                let Ok((id, size, modified)) = stat_id(&p) else {
                    continue;
                };
                if !seen.insert(id) {
                    continue;
                }
                let Some(i) = self.at(id) else {
                    news.push((p, id, size, modified));
                    continue;
                };
                let Some(f) = self.list.get_mut(i) else {
                    continue;
                };
                // A file moved, grown or written since is looked at again: its inode may have
                // been freed and taken by a new file of any size.
                let changed = p != f.path || size != f.size || modified != f.modified;
                f.path.clone_from(&p);
                f.gone = false;
                f.modified = modified;
                if f.f.is_none() {
                    // An open file is checked as it is read.
                    f.size = size;
                    let shrunk = size < f.read;
                    if shrunk || changed && !self.head_matches(i, Some(&p)) {
                        self.renew(i, now);
                    }
                }
            }
        }
        let close_after = self.s.close_after();
        for i in 0..self.list.len() {
            let Some(f) = self.list.get_mut(i) else {
                continue;
            };
            // A file a scan misses may only have been renamed between the directory's listing
            // and its stat, so it is forgotten only once missing for close_after; one held open
            // is gone, and read to its end.
            if seen.contains(&f.id) {
                f.missing = 0;
            } else if f.f.is_some() {
                f.gone = true;
            } else if f.missing == 0 {
                f.missing = now;
            } else if now.saturating_sub(f.missing) >= close_after {
                f.forget = true;
            }
            let Some(x) = f.copy_of else { continue };
            let head = std::mem::take(&mut f.head);
            let since = f.copy_since;
            if let Some(g) = self.ghost_of(&head) {
                if let Some(f) = self.list.get_mut(i) {
                    f.off = g.off.min(f.size);
                    f.read = f.off;
                    f.copy_of = None;
                    f.key = g.key;
                }
                continue;
            }
            let orig_gone = self
                .at(x)
                .and_then(|j| self.list.get(j))
                .is_none_or(|o| o.forget);
            if let Some(f) = self.list.get_mut(i) {
                if orig_gone || now.saturating_sub(since) >= close_after {
                    f.copy_of = None; // not a copy after all: read whole
                } else {
                    f.head = head;
                }
            }
        }
        for (path, id, size, modified) in news {
            if self.list.len() >= self.s.c.max_files() {
                if !self.full {
                    self.full = true;
                    akit_observe::warn!(
                        Sync,
                        "sync file: max_files {} reached; {path} and later files are not read",
                        self.list.len()
                    );
                }
                break;
            }
            self.list.push(Tracked::new(id, path, size, modified, now));
            let i = self.list.len().saturating_sub(1);
            self.index.insert(id, i);
            self.matched(i, now);
        }
        self.ghosts
            .retain(|g| now.saturating_sub(g.at) < close_after);
        self.prune();
    }

    /// Takes file `i`, a closed file whose inode now holds other contents, as a file found anew:
    /// its old contents' head is kept for their copy, and the new contents are matched as any
    /// new file's.
    fn renew(&mut self, i: usize, now: i128) {
        self.reset(i, now);
        if let Some(f) = self.list.get_mut(i) {
            f.copy_of = None;
            f.head.clear();
        }
        self.matched(i, now);
    }

    /// Fingerprints file `i`, found anew, and goes on from where its original was when its head
    /// is a truncated file's, or holds it while it is a copy of a file not yet truncated.
    fn matched(&mut self, i: usize, now: i128) {
        let fp_bytes = self.fp_bytes();
        let Some(f) = self.list.get_mut(i) else {
            return;
        };
        let mut head = Vec::new();
        if f.size > 0 {
            if let Ok(fh) = open_read(&f.path) {
                if matches!(file_id_of(&fh), Ok((id, _)) if id == f.id) {
                    let n = fp_bytes.min(to_usize(f.size));
                    if let Some(b) = read_head(&mut self.hbuf, &fh, n) {
                        head = b.to_vec();
                        f.fp = hash(b);
                        f.fp_len = b.len();
                    }
                }
            }
        }
        let (id, size) = (f.id, f.size);
        if let Some(g) = self.ghost_of(&head) {
            if let Some(f) = self.list.get_mut(i) {
                f.off = g.off.min(size);
                f.read = f.off;
                f.key = g.key;
            }
            return;
        }
        let orig = self
            .list
            .iter()
            .find(|x| {
                x.id != id && !x.forget && x.copy_of.is_none() && head_is(&head, x.fp, x.fp_len)
            })
            .map(|x| x.id);
        if let (Some(x), Some(f)) = (orig, self.list.get_mut(i)) {
            f.copy_of = Some(x);
            f.copy_since = now;
            f.head = head;
        }
    }

    /// Takes the ghost `head` starts as.
    fn ghost_of(&mut self, head: &[u8]) -> Option<Ghost> {
        let i = self
            .ghosts
            .iter()
            .position(|g| head_is(head, g.fp, g.fp_len))?;
        self.ghosts.remove(i)
    }

    /// Forgets the files marked so.
    fn prune(&mut self) {
        if !self.list.iter().any(|f| f.forget) {
            return;
        }
        let gone: HashSet<FileId> = self
            .list
            .iter()
            .filter(|f| f.forget)
            .map(|f| f.id)
            .collect();
        self.list.retain(|f| !f.forget);
        for f in &mut self.list {
            if f.copy_of.is_some_and(|x| gone.contains(&x)) {
                f.copy_of = None;
            }
        }
        self.index = self
            .list
            .iter()
            .enumerate()
            .map(|(i, f)| (f.id, i))
            .collect();
    }

    /// Reads each file that has something to read, and reports whether any had.
    fn round(&mut self, ctx: &Ctx, now: i128) -> Result<bool, String> {
        let mut busy = false;
        for i in 0..self.list.len() {
            if ctx.is_done() {
                return Err("context canceled".into());
            }
            let Some(f) = self.list.get(i) else { break };
            if f.forget || f.copy_of.is_some() {
                continue;
            }
            if f.f.is_none() && (f.size <= f.read || !self.open_file(i, now)?) {
                continue;
            }
            let n = self.read_file(i, now)?;
            busy = busy || n > 0;
        }
        self.prune();
        Ok(busy)
    }

    /// Opens file `i`, closing an idle file first when `max_open_files` are open, and reports
    /// whether it did.
    fn open_file(&mut self, i: usize, now: i128) -> Result<bool, String> {
        if self.opened.len() >= self.s.c.max_open_files() {
            let mut victim: Option<usize> = None;
            for id in &self.opened {
                let Some(j) = self.at(*id) else { continue };
                let Some(o) = self.list.get(j) else { continue };
                if !o.idle {
                    continue;
                }
                let better = match victim.and_then(|v| self.list.get(v)) {
                    None => true,
                    Some(v) => o.gone && !v.gone || o.gone == v.gone && o.active < v.active,
                };
                if better {
                    victim = Some(j);
                }
            }
            let Some(v) = victim else {
                return Ok(false);
            };
            if self.list.get(v).is_some_and(|f| f.gone) {
                // It cannot be opened again: its partial last line is taken first.
                self.finish(v, now)?;
            }
            self.close_file(v);
        }
        let Some(f) = self.list.get(i) else {
            return Ok(false);
        };
        let Ok(fh) = open_read(&f.path) else {
            return Ok(false);
        };
        if !matches!(file_id_of(&fh), Ok((id, _)) if id == f.id) {
            return Ok(false);
        }
        if let Some(f) = self.list.get_mut(i) {
            f.f = Some(fh);
        }
        if !self.head_matches(i, None) {
            // Not the contents it had: its inode was taken by a new file.
            if let Some(f) = self.list.get_mut(i) {
                f.f = None;
            }
            self.renew(i, now);
            return Ok(false);
        }
        let Some(f) = self.list.get_mut(i) else {
            return Ok(false);
        };
        f.active = now;
        f.idle = false;
        self.opened.push(f.id);
        self.s.peak.fetch_max(self.opened.len(), Ordering::Relaxed);
        self.s.open.store(self.opened.len(), Ordering::Relaxed);
        Ok(true)
    }

    /// Closes file `i`; what it held of an event is read again when it is opened again.
    fn close_file(&mut self, i: usize) {
        let Some(f) = self.list.get_mut(i) else {
            return;
        };
        if f.f.take().is_none() {
            return;
        }
        if let Some(k) = self.opened.iter().position(|o| *o == f.id) {
            self.opened.swap_remove(k);
        }
        self.s.open.store(self.opened.len(), Ordering::Relaxed);
        if f.lines > 0 {
            f.read = f.off;
            f.event.clear();
            f.lines = 0;
            f.cut = false;
            f.skip = false;
        }
    }

    /// Reads what file `i` has, up to a budget, and returns how much it read.
    fn read_file(&mut self, i: usize, now: i128) -> Result<usize, String> {
        let Some(size) = self
            .list
            .get(i)
            .and_then(|f| f.f.as_ref())
            .and_then(|fh| file_id_of(fh).ok())
            .map(|(_, size)| size)
        else {
            self.close_file(i);
            return Ok(0);
        };
        let (read, old) = self.list.get(i).map_or((0, 0), |f| (f.read, f.size));
        if size < read || size != old && !self.head_matches(i, None) {
            self.reset(i, now);
        } else if size > old {
            if let Some(f) = self.list.get_mut(i) {
                f.active = now; // growing, if only a partial line
            }
        }
        let want = self.fp_bytes();
        if let Some(f) = self.list.get_mut(i) {
            f.size = size;
            if f.fp_len < want && size > to_i64(f.fp_len as u64) {
                if let Some(fh) = &f.f {
                    let n = want.min(to_usize(size));
                    if let Some(b) = read_head(&mut self.hbuf, fh, n) {
                        f.fp = hash(b);
                        f.fp_len = b.len();
                    }
                }
            }
        }
        let mut total = 0usize;
        let mut stalled = false;
        let mut buf = std::mem::take(&mut self.buf);
        let r = self.read_loop(i, now, &mut buf, &mut total, &mut stalled);
        self.buf = buf;
        if r? {
            return Ok(total.saturating_add(1));
        }
        let close_after = self.s.close_after();
        let once = self.run.once;
        let Some(f) = self.list.get_mut(i) else {
            return Ok(total);
        };
        if total > 0 {
            f.active = now;
        }
        let inactive = now.saturating_sub(f.active) >= close_after;
        let held = f.read < f.size || f.lines > 0;
        if held && (inactive || once && (stalled || f.read >= f.size)) {
            self.finish(i, now)?;
            total = total.saturating_add(1);
        }
        let Some(f) = self.list.get_mut(i) else {
            return Ok(total);
        };
        f.idle = f.read >= f.size;
        if f.idle && f.lines == 0 && inactive && !once {
            self.close_file(i);
        }
        Ok(total)
    }

    /// The reads of [`read_file`](Tail::read_file): true when the file was found truncated and
    /// started again.
    fn read_loop(
        &mut self,
        i: usize,
        now: i128,
        buf: &mut [u8],
        total: &mut usize,
        stalled: &mut bool,
    ) -> Result<bool, String> {
        loop {
            let Some(f) = self.list.get(i) else {
                return Ok(false);
            };
            if f.read >= f.size || *total >= READ_BUDGET {
                return Ok(false);
            }
            let want = to_usize(f.size.saturating_sub(f.read)).min(buf.len());
            let Some(fh) = &f.f else { return Ok(false) };
            let Some(b) = buf.get_mut(..want) else {
                return Ok(false);
            };
            let (n, err) = read_at(fh, b, f.read);
            if n > 0 && !self.head_matches(i, None) {
                // Truncated, and maybe written again, since its size was taken: what was read
                // may be the new contents at the old offset, so it is not used, and the file
                // starts again.
                self.reset(i, now);
                return Ok(true);
            }
            if n == 0 {
                if let (Some(e), Some(f)) = (err, self.list.get(i)) {
                    akit_observe::warn!(Sync, "sync file: read {}: {e}", f.path);
                }
                *stalled = true;
                return Ok(false);
            }
            let used = self.lines(i, buf.get(..n).unwrap_or_default(), false)?;
            if used == 0 {
                *stalled = true;
                return Ok(false);
            }
            *total = total.saturating_add(used);
        }
    }

    /// Takes what file `i` holds past its last line as its last line, and the event held as
    /// complete: the file has ended, or stopped growing.
    fn finish(&mut self, i: usize, now: i128) -> Result<(), String> {
        let mut buf = std::mem::take(&mut self.buf);
        let r = self.finish_with(i, now, &mut buf);
        self.buf = buf;
        r
    }

    fn finish_with(&mut self, i: usize, now: i128, buf: &mut [u8]) -> Result<(), String> {
        let Some(f) = self.list.get(i) else {
            return Ok(());
        };
        let mut n = 0;
        if let Some(fh) = &f.f {
            let want = to_usize(f.size.saturating_sub(f.read)).min(buf.len());
            if let Some(b) = buf.get_mut(..want) {
                n = read_at(fh, b, f.read).0;
            }
        }
        if n > 0 && !self.head_matches(i, None) {
            self.reset(i, now); // truncated since: as in read_file
            return Ok(());
        }
        self.lines(i, buf.get(..n).unwrap_or_default(), true)
            .map(|_| ())
    }

    /// The file's part of its records' keys: its device, inode and a hash of its first line (up
    /// to `fingerprint_bytes`), which tells the file's contents before and after a truncation
    /// apart, and is the same when the file is read again after a crash. The first line is
    /// taken from `data`, the unit at `start`, when it is the file's first, so that the key and
    /// the records come from the same read; from the file otherwise.
    fn key_of(&mut self, i: usize, data: &[u8], start: i64) -> String {
        let fp_bytes = self.fp_bytes();
        let Some(f) = self.list.get_mut(i) else {
            return String::new();
        };
        if f.key.is_empty() {
            let mut from_file = Vec::new();
            let first: &[u8] = if start == 0 {
                data
            } else {
                if let Some(fh) = &f.f {
                    let n = self.hbuf.len().min(to_usize(f.size));
                    if let Some(b) = self.hbuf.get_mut(..n) {
                        let m = read_at(fh, b, 0).0;
                        from_file = b.get(..m).unwrap_or_default().to_vec();
                    }
                }
                &from_file
            };
            let first = match first.iter().position(|&c| c == b'\n') {
                Some(j) => first.get(..j).unwrap_or_default(),
                None => first,
            };
            let first = first.get(..first.len().min(fp_bytes)).unwrap_or_default();
            let first = first.strip_suffix(b"\r").unwrap_or(first);
            f.key = format!("{}:{}:{:x}", f.id.0, f.id.1, hash(first));
        }
        f.key.clone()
    }

    /// Moves past `n` bytes read; `off` follows when no event is held.
    fn advance(&mut self, i: usize, n: usize) {
        if let Some(f) = self.list.get_mut(i) {
            f.read = f.read.saturating_add(to_i64(n as u64));
            if f.lines == 0 {
                f.off = f.read;
            }
        }
    }

    /// Makes records of the whole lines `data` holds, `data` being file `i`'s bytes from its
    /// `read` on, and returns how many bytes it used. `last` takes a last line without its
    /// newline, and the event held, as complete.
    fn lines(&mut self, i: usize, data: &[u8], last: bool) -> Result<usize, String> {
        let max_line = self.max_line();
        let mut at = 0;
        while let Some(rest) = data.get(at..).filter(|r| !r.is_empty()) {
            let nl = rest.iter().position(|&c| c == b'\n');
            if self.list.get(i).is_some_and(|f| f.skip) {
                let n = match nl {
                    Some(j) => {
                        if let Some(f) = self.list.get_mut(i) {
                            f.skip = false;
                        }
                        j.saturating_add(1)
                    }
                    None => rest.len(),
                };
                self.advance(i, n);
                at = at.saturating_add(n);
                continue;
            }
            let (line, n, cut) = match nl {
                Some(j) => {
                    let line = rest.get(..j).unwrap_or_default();
                    if line.len() > max_line {
                        (
                            line.get(..max_line).unwrap_or_default(),
                            j.saturating_add(1),
                            true,
                        )
                    } else {
                        (line, j.saturating_add(1), false)
                    }
                }
                None if rest.len() > max_line => {
                    if let Some(f) = self.list.get_mut(i) {
                        f.skip = true;
                    }
                    (rest.get(..max_line).unwrap_or_default(), max_line, true)
                }
                None if last => (rest, rest.len(), false),
                None => return Ok(at),
            };
            if cut {
                self.cut_one(i, "a line");
            }
            let line = line.strip_suffix(b"\r").unwrap_or(line);
            self.line(i, line, n)?;
            at = at.saturating_add(n);
        }
        if last && self.list.get(i).is_some_and(|f| f.lines > 0) {
            self.flush_event(i)?;
        }
        Ok(at)
    }

    /// Counts a line or event cut, and says so for the first and every thousandth.
    fn cut_one(&self, i: usize, what: &str) {
        let n = self.s.cut.fetch_add(1, Ordering::Relaxed).saturating_add(1);
        if n == 1 || n % 1000 == 0 {
            if let Some(f) = self.list.get(i) {
                akit_observe::warn!(
                    Sync,
                    "sync file: {what} of {} at offset {} is longer than max_line_bytes {}, and was cut ({n} so far)",
                    f.path,
                    f.read,
                    self.max_line()
                );
            }
        }
    }

    /// Takes a line of `n` bytes at file `i`'s `read`: a unit of its own, or part of a
    /// multiline event.
    fn line(&mut self, i: usize, line: &[u8], n: usize) -> Result<(), String> {
        let Some(start) = &self.s.start else {
            let at = self.list.get(i).map_or(0, |f| f.read);
            self.advance(i, n);
            return self.unit(i, line, at);
        };
        let is_start = start.is_match(&String::from_utf8_lossy(line));
        let max_lines = self
            .s
            .c
            .multiline
            .as_ref()
            .map_or(akit_config::sync::DEFAULT_FILE_MULTILINE_LINES, |m| {
                m.max_lines()
            });
        let held = self.list.get(i).map_or(0, |f| f.lines);
        if held > 0 && (is_start || held >= max_lines) {
            self.flush_event(i)?;
        }
        let max_line = self.max_line();
        let mut newly_cut = false;
        if let Some(f) = self.list.get_mut(i) {
            if f.lines > 0 {
                f.event.push(b'\n');
            }
            let room = max_line.saturating_sub(f.event.len());
            let mut line = line;
            if line.len() > room {
                line = line.get(..room).unwrap_or_default();
                if !f.cut {
                    f.cut = true;
                    newly_cut = true;
                }
            }
            f.event.extend_from_slice(line);
            f.lines = f.lines.saturating_add(1);
            f.read = f.read.saturating_add(to_i64(n as u64));
        }
        if newly_cut {
            self.cut_one(i, "an event");
        }
        Ok(())
    }

    /// Makes records of the event held.
    fn flush_event(&mut self, i: usize) -> Result<(), String> {
        let Some(f) = self.list.get_mut(i) else {
            return Ok(());
        };
        let start = f.off;
        let data = std::mem::take(&mut f.event);
        f.off = f.read;
        f.lines = 0;
        f.cut = false;
        let body = data.strip_suffix(b"\n").unwrap_or(&data);
        let r = self.unit(i, body, start);
        if let Some(f) = self.list.get_mut(i) {
            let mut data = data;
            data.clear();
            f.event = data;
        }
        r
    }

    /// Makes records of a line or event that began at `start`, file `i`'s state already past
    /// it.
    fn unit(&mut self, i: usize, data: &[u8], start: i64) -> Result<(), String> {
        let key = self.key_of(i, data, start);
        let path = self.list.get(i).map(|f| f.path.clone()).unwrap_or_default();
        let mut recs = Vec::new();
        if let Some(lc) = &self.s.line {
            recs.push(lc.record(data));
        } else if let Err(e) = self.s.codec.decode(data, &mut |r| recs.push(r)) {
            recs.clear();
            let mut r = Record::default();
            r.op = Some(Op::Message);
            r.after = Value::Map(vec![
                Field::new(
                    "line",
                    Value::String(String::from_utf8_lossy(data).into_owned()),
                ),
                Field::new("error", Value::String(e)),
            ]);
            recs.push(r);
        }
        for (k, mut r) in recs.into_iter().enumerate() {
            r.source = "file".into();
            r.namespace.clone_from(&path);
            r.position = None;
            r.tx = Tx::default();
            if r.key.is_null() {
                let mut fs = vec![
                    Field::new("file", Value::String(key.clone())),
                    Field::new("offset", Value::Int(start)),
                ];
                if k > 0 {
                    fs.push(Field::new("n", Value::Int(to_i64(k as u64))));
                }
                r.key = Value::Map(fs);
            }
            if let Some(h) = self.held.take() {
                self.run.emit(h).map_err(|e| e.to_string())?;
            }
            self.held = Some(r);
            self.since = self.since.saturating_add(1);
        }
        if self.since >= COMMIT_EVERY {
            return self.commit();
        }
        Ok(())
    }

    /// Hands on the record held with the position of every file, as the source is once the
    /// record is read.
    fn commit(&mut self) -> Result<(), String> {
        let Some(mut r) = self.held.take() else {
            return Ok(());
        };
        r.position = Some(self.position());
        self.since = 0;
        self.run.emit(r).map_err(|e| e.to_string())
    }

    /// Whether every file is read to its end.
    fn caught_up(&self) -> bool {
        self.list
            .iter()
            .all(|f| f.copy_of.is_some() || f.read >= f.size && f.lines == 0)
    }

    /// Every file's identity and offset, as fit's checkpoint holds them, byte for byte; files
    /// not read yet, and copies held, are left out, as they are found again the same way.
    fn position(&self) -> String {
        use std::fmt::Write as _;
        let mut b = String::from("{\"files\":[");
        let mut first = true;
        for f in &self.list {
            if f.copy_of.is_some() || f.off == 0 && !f.skip {
                continue;
            }
            if !first {
                b.push(',');
            }
            first = false;
            let _ = write!(
                b,
                "{{\"dev\":{},\"ino\":{},\"fp\":\"{:x}\"",
                f.id.0, f.id.1, f.fp
            );
            if f.fp_len != 0 {
                let _ = write!(b, ",\"fp_len\":{}", f.fp_len);
            }
            b.push_str(",\"path\":");
            append_string(&mut b, &f.path);
            let _ = write!(b, ",\"off\":{}", f.off);
            if f.skip && f.lines == 0 {
                b.push_str(",\"skip\":true");
            }
            if !f.key.is_empty() {
                b.push_str(",\"key\":");
                append_string(&mut b, &f.key);
            }
            if f.missing != 0 {
                let _ = write!(b, ",\"missing\":{}", f.missing);
            }
            b.push('}');
        }
        b.push(']');
        if !self.ghosts.is_empty() {
            b.push_str(",\"ghosts\":[");
            for (i, g) in self.ghosts.iter().enumerate() {
                if i > 0 {
                    b.push(',');
                }
                let _ = write!(
                    b,
                    "{{\"fp\":\"{:x}\",\"fp_len\":{},\"off\":{},\"key\":",
                    g.fp, g.fp_len, g.off
                );
                append_string(&mut b, &g.key);
                b.push('}');
            }
            b.push(']');
        }
        b.push('}');
        b
    }

    /// Takes the files a checkpoint holds.
    fn restore(&mut self, from: &str) -> Result<(), String> {
        let bad = |e: &str| format!("file: the checkpoint: {e}");
        let v = parse(from).map_err(|e| bad(&e.to_string()))?;
        let J::Object(top) = v else {
            return Err(bad("not an object"));
        };
        let now = self.s.now();
        let mut files = Vec::new();
        for (k, v) in top {
            match (k.to_ascii_lowercase().as_str(), v) {
                ("files", J::Array(a)) => files = a,
                ("ghosts", J::Array(a)) => {
                    for g in a {
                        let g = Pos::read(g).map_err(|e| bad(&e))?;
                        if let Ok(fp) = u64::from_str_radix(&g.fp, 16) {
                            if self.ghosts.len() < MAX_GHOSTS
                                && g.fp_len <= akit_config::sync::MAX_FILE_FINGERPRINT_BYTES
                            {
                                self.ghosts.push_back(Ghost {
                                    fp,
                                    fp_len: g.fp_len,
                                    off: g.off,
                                    key: g.key,
                                    at: now,
                                });
                            }
                        }
                    }
                }
                ("files" | "ghosts", J::Null) => {}
                ("files" | "ghosts", _) => return Err(bad(&format!("{k} is not an array"))),
                _ => {}
            }
        }
        for pf in files {
            let pf = Pos::read(pf).map_err(|e| bad(&e))?;
            let Ok(fp) = u64::from_str_radix(&pf.fp, 16) else {
                return Err(format!(
                    "file: the checkpoint's {}: a bad fingerprint or offset",
                    pf.path
                ));
            };
            if pf.off < 0 || pf.fp_len > akit_config::sync::MAX_FILE_FINGERPRINT_BYTES {
                return Err(format!(
                    "file: the checkpoint's {}: a bad fingerprint or offset",
                    pf.path
                ));
            }
            let id = (pf.dev, pf.ino);
            if self.index.contains_key(&id) {
                continue;
            }
            if pf.fp_len > self.hbuf.len() {
                self.hbuf.resize(pf.fp_len, 0);
            }
            let mut f = Tracked::new(id, pf.path, -1, None, now);
            f.fp = fp;
            f.fp_len = pf.fp_len;
            f.off = pf.off;
            f.read = pf.off;
            f.skip = pf.skip;
            f.key = pf.key;
            f.missing = i128::from(pf.missing);
            self.list.push(f);
            self.index.insert(id, self.list.len().saturating_sub(1));
        }
        Ok(())
    }
}

impl Drop for Tail<'_, '_> {
    /// The run's files close with it.
    fn drop(&mut self) {
        self.s.open.store(0, Ordering::Relaxed);
    }
}

/// A file or a ghost of the checkpoint, read as Go's `json.Unmarshal` reads fit's structs: names
/// in any case, those unknown ignored, null as nothing.
#[derive(Default)]
struct Pos {
    dev: u64,
    ino: u64,
    fp: String,
    fp_len: usize,
    path: String,
    off: i64,
    skip: bool,
    key: String,
    missing: i64,
}

impl Pos {
    fn read(v: J) -> Result<Pos, String> {
        let J::Object(ms) = v else {
            return Err("a file is not an object".into());
        };
        let mut p = Pos::default();
        for (k, v) in ms {
            let k = k.to_ascii_lowercase();
            let num = |v: &J| -> Result<Option<String>, String> {
                match v {
                    J::Null => Ok(None),
                    J::Number(n) => Ok(Some(n.clone())),
                    _ => Err(format!("{k} is not a number")),
                }
            };
            let text = |v: J| -> Result<Option<String>, String> {
                match v {
                    J::Null => Ok(None),
                    J::String(s) => Ok(Some(s)),
                    _ => Err(format!("{k} is not a string")),
                }
            };
            let bad = |n: &str| format!("{k}: {n} is not in range");
            match k.as_str() {
                "dev" | "ino" | "fp_len" | "off" | "missing" => {
                    let Some(n) = num(&v)? else { continue };
                    match k.as_str() {
                        "dev" => p.dev = n.parse().map_err(|_| bad(&n))?,
                        "ino" => p.ino = n.parse().map_err(|_| bad(&n))?,
                        "fp_len" => {
                            let l: i64 = n.parse().map_err(|_| bad(&n))?;
                            p.fp_len = usize::try_from(l).map_err(|_| bad(&n))?;
                        }
                        "off" => p.off = n.parse().map_err(|_| bad(&n))?,
                        _ => p.missing = n.parse().map_err(|_| bad(&n))?,
                    }
                }
                "fp" | "path" | "key" => {
                    let Some(s) = text(v)? else { continue };
                    match k.as_str() {
                        "fp" => p.fp = s,
                        "path" => p.path = s,
                        _ => p.key = s,
                    }
                }
                "skip" => match v {
                    J::Null => {}
                    J::Bool(b) => p.skip = b,
                    _ => return Err("skip is not a boolean".into()),
                },
                _ => {}
            }
        }
        Ok(p)
    }
}
