//! Dead letters kept in a bounded file, listed, replayed and dropped (I196, fit's
//! `sync/deadletters.go`, its I189). The sink `dead_letters` keeps each dead letter as a line of
//! `<state_dir>/<pipeline>.dead_letters.jsonl`, byte for byte as fit's, so that a pipeline moves
//! between fit and akit with its file:
//!
//! ```text
//! {"id":1,"saved":"2026-12-01T08:00:00.123456789Z","letter":{...the dead letter's record...}}
//! {"removed":[1]}
//! ```
//!
//! A removal is a line of its own; the file is compacted once the lines removed take more room
//! than the kept plus 1 MiB. Each write is synced before it is acknowledged. The file is bounded
//! by `max_records` and `max_bytes`: a letter that does not fit fails its write (`refuse`, the
//! default: after its attempts the pipeline stops, its checkpoint before the record, and nothing
//! is lost) or drops the oldest (`drop_oldest`, counted). Reading and writing the file block: the
//! pipeline's writer thread and the controls' callers do it, never an I/O thread.

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Seek, SeekFrom, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use akit_config::sync::{DeadLetters as Conf, WhenFull};

use akit_observe::logger::Level;

use crate::connector::{Ctx, Sink, WriteError, lock};
use crate::json::{self, Kind};
use crate::record::Record;
use crate::runtime::{Pipe, Runtime};
use crate::value::{Time, Value};

/// The most dead letters a `dead_letters` sink keeps unless its params say otherwise.
pub const DEFAULT_DEAD_LETTER_RECORDS: usize = 10_000;
/// The most bytes of dead letters a `dead_letters` sink keeps unless its params say otherwise.
pub const DEFAULT_DEAD_LETTER_BYTES: u64 = 64 << 20;
/// The dead letters a page holds when the caller names no limit.
pub const DEFAULT_DEAD_LETTER_PAGE: usize = 100;
/// The most dead letters a page holds.
pub const MAX_DEAD_LETTER_PAGE: usize = 1000;

/// How many bytes of removed letters the file may hold beyond those it keeps before it is
/// compacted.
const COMPACT_SLACK: u64 = 1 << 20;

/// A dead letters' file as a status shows it (fit's `DeadLetterStore`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeadLetterStore {
    /// The file.
    pub path: String,
    /// The dead letters it keeps.
    pub kept: usize,
    /// Their lines' bytes.
    pub bytes: u64,
    /// Its bounds.
    pub max_records: usize,
    /// Its bounds in bytes.
    pub max_bytes: u64,
    /// The dead letters dropped for room (`when_full` `drop_oldest`).
    pub dropped: u64,
    /// Why the file cannot be opened, if it cannot.
    pub error: Option<String>,
}

/// A dead letter as the controls show it (fit's `DeadLetter`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeadLetter {
    /// Its id in the file, from 1.
    pub id: u64,
    /// When it was kept.
    pub saved: Time,
    /// Why the record failed, where (`sink <name>`, `transform <n> (<module>)`) and after how
    /// many attempts; empty for a letter not in a dead letter's form.
    pub error: String,
    /// Where it failed.
    pub at: String,
    /// The attempts made.
    pub attempts: i64,
    /// The record that failed, its canonical JSON; the whole letter for one not in a dead
    /// letter's form.
    pub record: String,
}

/// A page of a pipeline's dead letters (fit's `DeadLetterPage`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeadLetterPage {
    /// The letters, oldest first.
    pub letters: Vec<DeadLetter>,
    /// The file's status.
    pub store: DeadLetterStore,
    /// There are letters after the last of this page.
    pub more: bool,
}

impl DeadLetterPage {
    /// Appends the page's compact JSON, as Go's `encoding/json` writes fit's
    /// `DeadLetterPage`.
    pub fn append_json(&self, b: &mut String) {
        b.push_str("{\"letters\":[");
        for (i, l) in self.letters.iter().enumerate() {
            if i > 0 {
                b.push(',');
            }
            l.append_json(b);
        }
        b.push_str("],\"store\":");
        crate::runtime::append_store(&self.store, b);
        if self.more {
            b.push_str(",\"more\":true");
        }
        b.push('}');
    }
}

impl DeadLetter {
    /// Appends the letter's compact JSON, as fit's `DeadLetter`: the record as the JSON it is.
    pub fn append_json(&self, b: &mut String) {
        b.push_str("{\"id\":");
        b.push_str(&self.id.to_string());
        b.push_str(",\"saved\":\"");
        json::append_time(b, &self.saved);
        b.push('"');
        if !self.error.is_empty() {
            b.push_str(",\"error\":");
            json::append_string(b, &self.error);
        }
        if !self.at.is_empty() {
            b.push_str(",\"at\":");
            json::append_string(b, &self.at);
        }
        if self.attempts != 0 {
            b.push_str(",\"attempts\":");
            b.push_str(&self.attempts.to_string());
        }
        b.push_str(",\"record\":");
        b.push_str(&json::escape_html(
            &json::compact(&self.record).unwrap_or_else(|_| "null".into()),
        ));
        b.push('}');
    }
}

/// A dead letter as the file keeps it.
#[derive(Debug, Clone)]
pub(crate) struct Stored {
    pub(crate) id: u64,
    saved: Time,
    /// The letter, compacted JSON.
    pub(crate) doc: String,
    /// Its line's bytes.
    line: u64,
}

impl Stored {
    /// The letter, and the record it holds; `None` when it is not in a dead letter's form.
    pub(crate) fn letter(&self) -> (DeadLetter, Option<Record>) {
        let mut d = DeadLetter {
            id: self.id,
            saved: self.saved,
            error: String::new(),
            at: String::new(),
            attempts: 0,
            record: self.doc.clone(),
        };
        let Ok(r) = Record::from_json(&self.doc) else {
            return (d, None);
        };
        let text = |name: &str| r.after.get(name).map(|v| v.text().to_owned());
        d.error = text("error").unwrap_or_default();
        d.at = text("at").unwrap_or_default();
        d.attempts = r.after.get("attempts").map_or(0, Value::as_int);
        let Some(doc) = r.after.get("record") else {
            return (d, None);
        };
        d.record = doc.text().to_owned();
        let rec = Record::from_json(&d.record).ok();
        (d, rec)
    }
}

/// The file's state, under its lock.
struct Inner {
    f: File,
    letters: Vec<Stored>,
    next: u64,
    /// The kept letters' lines' bytes, and the file's.
    bytes: u64,
    size: u64,
    dropped: u64,
    max_records: usize,
    max_bytes: u64,
    drop_oldest: bool,
    /// How many bytes of removed letters the file may hold beyond those it keeps before it is
    /// compacted: [`COMPACT_SLACK`], less in tests.
    slack: u64,
}

/// A dead letters' file: a line for each letter added, one for each set removed.
pub(crate) struct Store {
    path: PathBuf,
    inner: Mutex<Inner>,
}

/// The files open, by path, with their users: the sinks of a pipeline reloaded share its file
/// with those they replace.
type Stores = Mutex<BTreeMap<PathBuf, (Arc<Store>, usize)>>;

fn stores() -> &'static Stores {
    static S: OnceLock<Stores> = OnceLock::new();
    S.get_or_init(|| Mutex::new(BTreeMap::new()))
}

fn acquire(path: &Path) -> Result<Arc<Store>, String> {
    let abs = std::path::absolute(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut all = lock(stores());
    if let Some((s, n)) = all.get_mut(&abs) {
        *n = n.saturating_add(1);
        return Ok(Arc::clone(s));
    }
    let s = Arc::new(
        Store::open(&abs).map_err(|e| format!("the dead letters {}: {e}", abs.display()))?,
    );
    all.insert(abs, (Arc::clone(&s), 1));
    Ok(s)
}

fn release(s: &Arc<Store>) {
    let mut all = lock(stores());
    if let Some((_, n)) = all.get_mut(&s.path) {
        *n = n.saturating_sub(1);
        if *n == 0 {
            all.remove(&s.path);
        }
    }
}

/// A line of the file: a dead letter added.
fn letter_line(id: u64, saved: &Time, doc: &str) -> String {
    let mut l = String::with_capacity(doc.len().saturating_add(64));
    l.push_str("{\"id\":");
    l.push_str(&id.to_string());
    l.push_str(",\"saved\":\"");
    json::append_time(&mut l, saved);
    l.push_str("\",\"letter\":");
    // As Go writes a json.RawMessage: compacted, HTML escaped.
    l.push_str(&json::escape_html(doc));
    l.push_str("}\n");
    l
}

/// A line of the file: letters removed.
fn removed_line(ids: &[u64]) -> String {
    let list: Vec<String> = ids.iter().map(u64::to_string).collect();
    format!("{{\"removed\":[{}]}}\n", list.join(","))
}

/// What a line holds.
enum Line {
    Letter(Stored),
    Removed(Vec<u64>),
    Other,
}

fn parse_line(src: &str) -> Result<Line, String> {
    let n = json::parse(src)?;
    let Kind::Obj(members) = &n.kind else {
        return Err("not an object".into());
    };
    let (mut id, mut saved, mut doc, mut removed) = (0u64, None, None, Vec::new());
    for (k, v) in members {
        match (k.to_ascii_lowercase().as_str(), &v.kind) {
            ("id", Kind::Num) => id = v.raw(src).parse().map_err(|_| "id: not a number")?,
            ("saved", Kind::Str(s)) => saved = Some(json::parse_time(s)?),
            ("letter", Kind::Obj(_) | Kind::Arr(_) | Kind::Str(_) | Kind::Num | Kind::Bool(_)) => {
                doc = Some(json::compact(v.raw(src))?);
            }
            ("removed", Kind::Arr(ids)) => {
                for i in ids {
                    removed.push(i.raw(src).parse().map_err(|_| "removed: not a number")?);
                }
            }
            _ => {}
        }
    }
    if !removed.is_empty() {
        return Ok(Line::Removed(removed));
    }
    match doc {
        Some(doc) if id > 0 => Ok(Line::Letter(Stored {
            id,
            saved: saved.unwrap_or_else(|| Time::utc(0, 0)),
            doc,
            line: 0,
        })),
        _ => Ok(Line::Other),
    }
}

impl Store {
    /// Reads the file at `path`, made when missing; a last line cut short, as by a crash while
    /// it was written, is cut off.
    fn open(path: &Path) -> io::Result<Store> {
        if let Some(dir) = path.parent() {
            make_dir(dir)?;
        }
        let mut opts = OpenOptions::new();
        opts.read(true).append(true).create(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(path)?;
        let mut letters: Vec<Stored> = Vec::new();
        let (mut next, mut bytes, mut off) = (1u64, 0u64, 0u64);
        {
            let mut rd = BufReader::new(&mut f);
            let mut line = Vec::new();
            loop {
                line.clear();
                let n = rd.read_until(b'\n', &mut line)?;
                if n == 0 || line.last() != Some(&b'\n') {
                    break; // a line without its end is cut off
                }
                let text = String::from_utf8_lossy(&line);
                let parsed = match parse_line(text.trim_end()) {
                    Ok(l) => l,
                    Err(e) => {
                        if rd.fill_buf()?.is_empty() {
                            break; // the last line, cut off
                        }
                        return Err(io::Error::other(format!("the line at {off}: {e}")));
                    }
                };
                let n = u64::try_from(n).unwrap_or(u64::MAX);
                off = off.saturating_add(n);
                match parsed {
                    Line::Removed(ids) => {
                        letters.retain(|l| {
                            let gone = ids.contains(&l.id);
                            if gone {
                                bytes = bytes.saturating_sub(l.line);
                            }
                            !gone
                        });
                    }
                    Line::Letter(mut l) => {
                        l.line = n;
                        bytes = bytes.saturating_add(n);
                        next = next.max(l.id.saturating_add(1));
                        letters.push(l);
                    }
                    Line::Other => {}
                }
            }
        }
        f.set_len(off)?;
        f.seek(SeekFrom::End(0))?;
        letters.sort_by_key(|l| l.id);
        Ok(Store {
            path: path.to_path_buf(),
            inner: Mutex::new(Inner {
                f,
                letters,
                next,
                bytes,
                size: off,
                dropped: 0,
                max_records: DEFAULT_DEAD_LETTER_RECORDS,
                max_bytes: DEFAULT_DEAD_LETTER_BYTES,
                drop_oldest: false,
                slack: COMPACT_SLACK,
            }),
        })
    }

    fn set_bounds(&self, records: usize, bytes: u64, drop_oldest: bool) {
        let mut s = lock(&self.inner);
        s.max_records = if records == 0 {
            DEFAULT_DEAD_LETTER_RECORDS
        } else {
            records
        };
        s.max_bytes = if bytes == 0 {
            DEFAULT_DEAD_LETTER_BYTES
        } else {
            bytes
        };
        s.drop_oldest = drop_oldest;
    }

    /// Keeps `docs`, dead letters' compacted JSON, each on a line, the file synced before it
    /// returns. A letter that does not fit fails, those before it kept, unless the oldest are
    /// dropped for it.
    pub(crate) fn add(&self, docs: &[String]) -> Result<(), WriteError> {
        let mut guard = lock(&self.inner);
        let s = &mut *guard;
        let mut buf = String::new();
        let mut added: Vec<Stored> = Vec::new();
        let mut dropped: Vec<u64> = Vec::new();
        let mut failed: Option<WriteError> = None;
        let (mut count, mut bytes) = (s.letters.len(), s.bytes);
        let mut oldest = 0usize;
        let now = Time::now();
        for (i, doc) in docs.iter().enumerate() {
            let id = s
                .next
                .saturating_add(u64::try_from(added.len()).unwrap_or(u64::MAX));
            let line = letter_line(id, &now, doc);
            let n = u64::try_from(line.len()).unwrap_or(u64::MAX);
            if n > s.max_bytes {
                failed = Some(
                    WriteError::at(
                        i,
                        format!(
                            "a dead letter of {n} bytes is more than max_bytes {}",
                            s.max_bytes
                        ),
                    )
                    .permanent(),
                );
                break;
            }
            while count.saturating_add(1) > s.max_records || bytes.saturating_add(n) > s.max_bytes {
                let l = if !s.drop_oldest {
                    None
                } else if let Some(l) = s.letters.get(oldest) {
                    Some(l)
                } else {
                    added.get(oldest.saturating_sub(s.letters.len()))
                };
                let Some(l) = l else {
                    failed = Some(WriteError::at(
                        i,
                        format!(
                            "the dead letters are full: {count} dead letters, {bytes} bytes in {}",
                            self.path.display()
                        ),
                    ));
                    break;
                };
                oldest = oldest.saturating_add(1);
                dropped.push(l.id);
                count = count.saturating_sub(1);
                bytes = bytes.saturating_sub(l.line);
            }
            if failed.is_some() {
                break;
            }
            added.push(Stored {
                id,
                saved: now,
                doc: doc.clone(),
                line: n,
            });
            buf.push_str(&line);
            count = count.saturating_add(1);
            bytes = bytes.saturating_add(n);
        }
        if added.is_empty() {
            return failed.map_or(Ok(()), Err);
        }
        if !dropped.is_empty() {
            // After the letters added, since it may drop some of them.
            buf.push_str(&removed_line(&dropped));
        }
        write(s, &self.path, buf.as_bytes()).map_err(WriteError::whole)?;
        s.next = s
            .next
            .saturating_add(u64::try_from(added.len()).unwrap_or(u64::MAX));
        for l in &added {
            s.bytes = s.bytes.saturating_add(l.line);
        }
        s.letters.extend(added);
        if !dropped.is_empty() {
            forget(s, &dropped);
            s.dropped = s
                .dropped
                .saturating_add(u64::try_from(dropped.len()).unwrap_or(u64::MAX));
        }
        failed.map_or(Ok(()), Err)
    }

    /// Drops the letters `ids` names, durably, and returns how many it had.
    pub(crate) fn remove(&self, ids: &[u64]) -> Result<usize, String> {
        let mut guard = lock(&self.inner);
        let s = &mut *guard;
        let have: Vec<u64> = s
            .letters
            .iter()
            .filter(|l| ids.contains(&l.id))
            .map(|l| l.id)
            .collect();
        if have.is_empty() {
            return Ok(0);
        }
        write(s, &self.path, removed_line(&have).as_bytes())?;
        forget(s, &have);
        if s.size > s.bytes.saturating_mul(2).saturating_add(s.slack) {
            compact(s, &self.path)?;
        }
        Ok(have.len())
    }

    /// The file's status.
    pub(crate) fn status(&self) -> DeadLetterStore {
        let s = lock(&self.inner);
        DeadLetterStore {
            path: self.path.to_string_lossy().into_owned(),
            kept: s.letters.len(),
            bytes: s.bytes,
            max_records: s.max_records,
            max_bytes: s.max_bytes,
            dropped: s.dropped,
            error: None,
        }
    }

    /// The letters `ids` names, every one when `None`, and the ids it does not have.
    pub(crate) fn pick(&self, ids: Option<&[u64]>) -> (Vec<Stored>, Vec<u64>) {
        let s = lock(&self.inner);
        let Some(ids) = ids else {
            return (s.letters.clone(), Vec::new());
        };
        let (mut out, mut missing) = (Vec::new(), Vec::new());
        for id in ids {
            match s.letters.binary_search_by_key(id, |l| l.id) {
                Ok(i) => out.extend(s.letters.get(i).cloned()),
                Err(_) => missing.push(*id),
            }
        }
        (out, missing)
    }

    /// Up to `limit` letters after the id `after`, and whether there are more.
    pub(crate) fn page(&self, after: u64, limit: usize) -> (Vec<Stored>, bool) {
        let s = lock(&self.inner);
        let i = s.letters.partition_point(|l| l.id <= after);
        let end = i.saturating_add(limit).min(s.letters.len());
        (
            s.letters
                .get(i..end)
                .map(<[Stored]>::to_vec)
                .unwrap_or_default(),
            end < s.letters.len(),
        )
    }
}

/// Forgets the letters `ids` names.
fn forget(s: &mut Inner, ids: &[u64]) {
    let mut bytes = s.bytes;
    s.letters.retain(|l| {
        let gone = ids.contains(&l.id);
        if gone {
            bytes = bytes.saturating_sub(l.line);
        }
        !gone
    });
    s.bytes = bytes;
}

/// Appends `buf` to the file and syncs it; on an error the file is cut back to what it was.
fn write(s: &mut Inner, path: &Path, buf: &[u8]) -> Result<(), String> {
    let res = s.f.write_all(buf).and_then(|()| s.f.sync_data());
    if let Err(e) = res {
        let _ = s.f.set_len(s.size);
        return Err(format!("the dead letters {}: {e}", path.display()));
    }
    s.size = s
        .size
        .saturating_add(u64::try_from(buf.len()).unwrap_or(u64::MAX));
    Ok(())
}

/// Writes the kept letters to a new file, renamed over the old.
fn compact(s: &mut Inner, path: &Path) -> Result<(), String> {
    let mut buf = String::new();
    for l in &s.letters {
        buf.push_str(&letter_line(l.id, &l.saved, &l.doc));
    }
    let tmp = path.with_extension("jsonl.tmp");
    let res = (|| -> io::Result<File> {
        let mut opts = OpenOptions::new();
        opts.read(true).write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(&tmp)?;
        f.write_all(buf.as_bytes())?;
        f.sync_all()?;
        fs::rename(&tmp, path)?;
        f.seek(SeekFrom::End(0))?;
        Ok(f)
    })();
    match res {
        Ok(f) => {
            s.f = f;
            s.size = u64::try_from(buf.len()).unwrap_or(u64::MAX);
            Ok(())
        }
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            Err(format!(
                "compacting the dead letters {}: {e}",
                path.display()
            ))
        }
    }
}

#[cfg(unix)]
fn make_dir(dir: &Path) -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
}

#[cfg(not(unix))]
fn make_dir(dir: &Path) -> io::Result<()> {
    fs::create_dir_all(dir)
}

/// The sink `dead_letters` (fit's `DeadLetters`): only a pipeline's `dead_letter` sink, whose
/// runtime [binds](DeadLetters::bind) it to its file when the pipeline is made.
pub struct DeadLetters {
    conf: Conf,
    path: Mutex<Option<PathBuf>>,
    st: Mutex<Option<Arc<Store>>>,
}

impl DeadLetters {
    /// The sink of `conf`, bound to no file yet.
    #[must_use]
    pub fn new(conf: &Conf) -> DeadLetters {
        DeadLetters {
            conf: conf.clone(),
            path: Mutex::new(None),
            st: Mutex::new(None),
        }
    }

    /// Gives the sink the file of the pipeline `name` under `dir`, and opens it.
    pub(crate) fn bind(&self, dir: &str, name: &str) {
        let path = if self.conf.path.is_empty() {
            Path::new(dir).join(format!("{name}.dead_letters.jsonl"))
        } else if Path::new(&self.conf.path).is_absolute() {
            PathBuf::from(&self.conf.path)
        } else {
            Path::new(dir).join(&self.conf.path)
        };
        *lock(&self.path) = Some(path);
        let _ = self.store();
    }

    /// The sink's file, opened at the first call that can.
    pub(crate) fn store(&self) -> Result<Arc<Store>, String> {
        let mut st = lock(&self.st);
        if let Some(s) = st.as_ref() {
            return Ok(Arc::clone(s));
        }
        let Some(path) = lock(&self.path).clone() else {
            return Err("dead_letters is only a pipeline's dead_letter sink".into());
        };
        let s = acquire(&path)?;
        s.set_bounds(
            self.conf.max_records,
            self.conf.max_bytes,
            self.conf.when_full == WhenFull::DropOldest,
        );
        *st = Some(Arc::clone(&s));
        Ok(s)
    }

    /// The file's status, as a pipeline's status shows it; its path and why when it cannot be
    /// opened.
    #[must_use]
    pub fn status(&self) -> DeadLetterStore {
        match self.store() {
            Ok(s) => s.status(),
            Err(e) => DeadLetterStore {
                path: lock(&self.path)
                    .as_ref()
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                error: Some(e),
                ..DeadLetterStore::default()
            },
        }
    }
}

impl std::fmt::Debug for DeadLetters {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeadLetters")
            .field("conf", &self.conf)
            .field("path", &*lock(&self.path))
            .finish_non_exhaustive()
    }
}

impl Drop for DeadLetters {
    fn drop(&mut self) {
        if let Some(s) = lock(&self.st).take() {
            release(&s);
        }
    }
}

impl Sink for DeadLetters {
    fn write(&self, _: &Ctx, batch: &[Arc<Record>]) -> Result<(), WriteError> {
        let st = self.store().map_err(WriteError::whole)?;
        let mut docs = Vec::with_capacity(batch.len());
        for (i, r) in batch.iter().enumerate() {
            docs.push(r.to_json().map_err(|e| WriteError::at(i, e).permanent())?);
        }
        st.add(&docs)
    }
}

/// Why a control of a pipeline's dead letters failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeadLetterError {
    /// No pipeline of that name runs.
    NoPipeline(String),
    /// The pipeline's `dead_letter` sink is not `dead_letters`, which keeps none akit can read
    /// back (fit's `ErrNoDeadLetters`).
    NoDeadLetters(String),
    /// The file could not be read or written.
    Failed(String),
}

impl std::fmt::Display for DeadLetterError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DeadLetterError::NoPipeline(n) => write!(f, "no pipeline {n:?}"),
            DeadLetterError::NoDeadLetters(n) => write!(
                f,
                "the pipeline keeps no dead letters akit can read: its dead_letter sink is not dead_letters (pipeline {n})"
            ),
            DeadLetterError::Failed(e) => f.write_str(e),
        }
    }
}

impl std::error::Error for DeadLetterError {}

/// The pipeline named `name` and its dead letters' file.
pub(crate) fn store_of(
    rt: &Runtime,
    name: &str,
) -> Result<(Arc<Pipe>, Arc<Store>), DeadLetterError> {
    let p = rt
        .pipe_named(name)
        .ok_or_else(|| DeadLetterError::NoPipeline(name.to_owned()))?;
    let dl = p
        .modules
        .dead_letters
        .clone()
        .ok_or_else(|| DeadLetterError::NoDeadLetters(name.to_owned()))?;
    let st = dl.store().map_err(DeadLetterError::Failed)?;
    Ok((p, st))
}

impl Runtime {
    /// The dead letters of the pipeline named `name`, up to `limit`
    /// ([`DEFAULT_DEAD_LETTER_PAGE`] when 0, at most [`MAX_DEAD_LETTER_PAGE`]) after the id
    /// `after`, oldest first (fit's `Runtime.DeadLetters`). It reads no file: the store keeps
    /// its letters in memory.
    ///
    /// # Errors
    ///
    /// No such pipeline, one whose `dead_letter` sink is not `dead_letters`, or a file that
    /// cannot be opened.
    pub fn dead_letters(
        &self,
        name: &str,
        after: u64,
        limit: usize,
    ) -> Result<DeadLetterPage, DeadLetterError> {
        let (_, st) = store_of(self, name)?;
        let limit = if limit == 0 {
            DEFAULT_DEAD_LETTER_PAGE
        } else {
            limit.min(MAX_DEAD_LETTER_PAGE)
        };
        let (ls, more) = st.page(after, limit);
        Ok(DeadLetterPage {
            letters: ls.iter().map(|l| l.letter().0).collect(),
            store: st.status(),
            more,
        })
    }

    /// Drops the dead letters of the pipeline named `name` that `ids` names, every one when
    /// `None`, and returns how many it dropped (fit's `DropDeadLetters`). It writes and syncs
    /// the file: a caller on an I/O thread hands it to the logical pool.
    ///
    /// # Errors
    ///
    /// As [`dead_letters`](Runtime::dead_letters), or the file not written.
    pub fn drop_dead_letters(
        &self,
        name: &str,
        ids: Option<&[u64]>,
    ) -> Result<usize, DeadLetterError> {
        let (p, st) = store_of(self, name)?;
        let all: Vec<u64>;
        let ids = match ids {
            Some(ids) => ids,
            None => {
                all = st.pick(None).0.iter().map(|l| l.id).collect();
                &all
            }
        };
        let n = st.remove(ids).map_err(DeadLetterError::Failed)?;
        if n > 0 {
            p.log(Level::Warn, &format!("{n} dead letters dropped"));
        }
        Ok(n)
    }
}

#[cfg(test)]
mod tests;
