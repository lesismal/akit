//! The sink `file` (fit's `sync/file/sink.go`): records written as lines, by a codec or a
//! template, through the process's log files, so that the file is rotated, kept and compressed
//! as a log's (I81); a batch is acknowledged once its lines are written and the file synced, on
//! the log file's writer thread, the sink's thread waiting for it.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use akit_config::Rotation;
use akit_config::sync::{FilePart, FileSink as Conf};
use akit_observe::{Files, LogFile, Zone};
use akit_sync::{Codec, Ctx, Record, Registry, Sink, WriteError, row_of, text_of};

/// About the most one write to the file holds; a write is whole lines, so that the file rotates
/// between lines.
const CHUNK_BYTES: usize = 64 << 10;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The paths the file sinks write, by the sink holding each: one sink a path.
fn paths() -> &'static Mutex<HashMap<String, u64>> {
    static PATHS: OnceLock<Mutex<HashMap<String, u64>>> = OnceLock::new();
    PATHS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The sink `file`.
pub struct FileSink {
    id: u64,
    /// The path, cleaned: the key the log files and [`paths`] know it by.
    path: String,
    rotation: Option<Rotation>,
    zone: Zone,
    codec: Option<Arc<dyn Codec>>,
    template: Vec<FilePart>,
    files: Files,
    file: Mutex<Option<LogFile>>,
}

impl std::fmt::Debug for FileSink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileSink")
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

/// The sink that writes `path`, by its id, if one does.
pub(crate) fn path_owner(path: &str) -> Option<u64> {
    lock(paths()).get(path).copied()
}

impl FileSink {
    /// The path it writes.
    pub(crate) fn path(&self) -> &str {
        &self.path
    }

    pub(crate) fn id(&self) -> u64 {
        self.id
    }

    /// It has its file open.
    pub(crate) fn is_open(&self) -> bool {
        lock(&self.file).is_some()
    }

    /// One of akit's log files is its path.
    pub(crate) fn writes_log(&self) -> bool {
        self.files.get(&self.path).is_some()
    }

    /// `rotate` makes new files beside it.
    pub(crate) fn rotates(&self) -> bool {
        self.rotation.is_some()
    }

    /// The sink its params `c` set, writing through the process's log files; the file opens at
    /// the first write, so that `akit validate` opens none.
    ///
    /// # Errors
    ///
    /// A `time_zone` that names no zone, or a codec that does not load.
    pub fn new(c: &Conf, reg: &Registry) -> Result<FileSink, String> {
        FileSink::with_files(c, reg, Files::process().clone())
    }

    /// The sink writing through `files`, for tests.
    ///
    /// # Errors
    ///
    /// As [`new`](FileSink::new).
    pub fn with_files(c: &Conf, reg: &Registry, files: Files) -> Result<FileSink, String> {
        static IDS: AtomicU64 = AtomicU64::new(1);
        let zone = Zone::load(&c.time_zone).map_err(|e| format!("time_zone: {e}"))?;
        let codec = if c.template.is_empty() {
            Some(reg.codec_of(c.codec.as_ref())?)
        } else {
            None
        };
        Ok(FileSink {
            id: IDS.fetch_add(1, Ordering::Relaxed),
            path: akit_config::output_path(&c.path),
            rotation: akit_config::rotation(c.rotate.as_ref()),
            zone,
            codec,
            template: c.template.clone(),
            files,
            file: Mutex::new(None),
        })
    }

    /// Opens the file at the first write, through the log files.
    fn open<'g>(&self, g: &'g mut MutexGuard<'_, Option<LogFile>>) -> Result<&'g LogFile, String> {
        if g.is_none() {
            let mut paths = lock(paths());
            if paths.get(&self.path).is_some_and(|o| *o != self.id) {
                return Err(format!("file: another sync file sink writes {}", self.path));
            }
            if self.files.get(&self.path).is_some() {
                return Err(format!(
                    "file: akit's log writes {}: a sync file sink needs a file of its own",
                    self.path
                ));
            }
            let f = self
                .files
                .open(&self.path, self.rotation, self.zone.clone())
                .map_err(|e| format!("file: {e}"))?;
            paths.insert(self.path.clone(), self.id);
            **g = Some(f);
        }
        g.as_ref()
            .ok_or_else(|| format!("file: {} is not open", self.path))
    }

    /// Appends `r` as the template makes it, and a newline.
    fn append_template(&self, b: &mut Vec<u8>, r: &Record) -> Result<(), String> {
        let row = row_of(r);
        for p in &self.template {
            match p {
                FilePart::Text(t) => b.extend_from_slice(t.as_bytes()),
                FilePart::Namespace => b.extend_from_slice(r.namespace.as_bytes()),
                FilePart::Op => b.extend_from_slice(r.op.map_or("", |o| o.name()).as_bytes()),
                FilePart::Key => b.extend_from_slice(&text_of(&r.key)),
                FilePart::CommitTime => {
                    if let Some(t) = &r.commit_time {
                        b.extend_from_slice(&text_of(&akit_sync::Value::Time(*t)));
                    }
                }
                FilePart::Record => {
                    let mut s = String::new();
                    r.append_json(&mut s)?;
                    b.extend_from_slice(s.as_bytes());
                }
                FilePart::Field(name) => {
                    if let Some(v) = row.get(name) {
                        b.extend_from_slice(&text_of(v));
                    }
                }
            }
        }
        b.push(b'\n');
        Ok(())
    }
}

impl Sink for FileSink {
    fn connection_test(&self, ctx: &Ctx) -> Option<Result<Vec<String>, String>> {
        Some(self.test(ctx).map(|()| Vec::new()))
    }

    fn write(&self, _ctx: &Ctx, batch: &[Arc<Record>]) -> Result<(), WriteError> {
        let mut g = lock(&self.file);
        let f = self.open(&mut g).map_err(WriteError::whole)?;
        let mut chunks = Vec::new();
        let mut cur = Vec::new();
        let mut failed = None;
        for (i, r) in batch.iter().enumerate() {
            let before = cur.len();
            let res = match &self.codec {
                Some(c) => c.encode(&mut cur, std::slice::from_ref(r)),
                None => self.append_template(&mut cur, r),
            };
            if let Err(e) = res {
                // What came before it is written, and it is the one that failed.
                cur.truncate(before);
                failed = Some(WriteError::at(i, e));
                break;
            }
            if cur.len() >= CHUNK_BYTES {
                chunks.push(std::mem::take(&mut cur));
            }
        }
        if !cur.is_empty() {
            chunks.push(cur);
        }
        if !chunks.is_empty() {
            f.write_sync(chunks).map_err(WriteError::whole)?;
        }
        match failed {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }
}

impl Drop for FileSink {
    /// Closes the file, once what was written is in it.
    fn drop(&mut self) {
        let f = lock(&self.file).take();
        if f.is_some() {
            let mut paths = lock(paths());
            if paths.get(&self.path) == Some(&self.id) {
                paths.remove(&self.path);
            }
        }
        drop(f);
    }
}
