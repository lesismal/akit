//! A pipeline's checkpoint file (fit's `sync/checkpoint.go`), `<state_dir>/<pipeline>.json`,
//! byte for byte as fit writes it, so that a pipeline moves between fit and akit with its file:
//!
//! ```text
//! {
//!   "version": 1,
//!   "pipeline": "orders",
//!   "position": {
//!     "n": 100
//!   },
//!   "saved": "2026-11-29T08:00:00.123456789Z"
//! }
//! ```
//!
//! A job's (a pipeline of mode `once`, I174) adds its progress after `saved`, as fit's `job`
//! ([`Progress`]): when it started and finished, the records read, written and failed, the rows
//! reckoned, the ETA, the chunks done and the plan.
//!
//! It is written to a temporary file in the same directory, synced, renamed over the last, and
//! the directory synced, so that a crash leaves the old one or the new one whole; temporary files
//! a crash left are removed when it is read. A file of a later version, or one that does not
//! parse, is refused rather than read as none. Reading and writing it block: the pipeline's own
//! threads do it, never an I/O thread.

use std::fmt::Write as _;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::job::Progress;
use crate::json::{self, Kind};
use crate::value::Time;

/// The version of the checkpoint file's format; a file of a later version is refused.
pub const CHECKPOINT_VERSION: i64 = 1;

/// What a checkpoint file holds that akit reads.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Loaded {
    /// The position, compacted JSON; `None` when the file has none, or there is no file.
    pub position: Option<String>,
    /// The line of positions the checkpoint is of (fit's `lineage`, its I191), for the sinks
    /// that keep the checkpoint too ([`Sink::keeps_checkpoint`](crate::Sink::keeps_checkpoint)):
    /// a new job from the source's start begins another.
    pub lineage: Option<String>,
    /// When `position` is a position-only record's
    /// ([`Run::emit_position`](crate::Run::emit_position)), the position of the last record the
    /// sinks were handed before it, compacted JSON, which a sink keeping the checkpoint holds:
    /// the sinks agreeing on it start the run from `position`, not from it (fit's `wrote`).
    pub wrote: Option<String>,
    /// There is a file.
    pub found: bool,
    /// The progress of a job (a pipeline of mode `once`, I174); `None` for others.
    pub job: Option<Progress>,
}

/// One pipeline's checkpoint.
#[derive(Debug, Clone)]
pub(crate) struct Store {
    pub(crate) dir: PathBuf,
    pub(crate) name: String,
    /// What [`save`](Store::save) writes as the checkpoint's lineage and `wrote`: what
    /// [`load`](Store::load) read, until the pipeline changes them.
    pub(crate) lineage: Option<String>,
    pub(crate) wrote: Option<String>,
}

/// Why a save did not happen.
#[derive(Debug)]
pub(crate) enum SaveError {
    /// The crash hook killed the pipeline after the temporary file was written.
    Crashed,
    /// The file could not be written.
    Io(io::Error),
}

impl std::fmt::Display for SaveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SaveError::Crashed => f.write_str("sync: crashed"),
            SaveError::Io(e) => e.fmt(f),
        }
    }
}

impl From<io::Error> for SaveError {
    fn from(e: io::Error) -> SaveError {
        SaveError::Io(e)
    }
}

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

impl Store {
    pub(crate) fn new(dir: &str, name: &str) -> Store {
        Store {
            dir: PathBuf::from(dir),
            name: name.to_owned(),
            lineage: None,
            wrote: None,
        }
    }

    pub(crate) fn path(&self) -> PathBuf {
        self.dir.join(format!("{}.json", self.name))
    }

    /// The prefix of the temporary files' names, as Go's `os.CreateTemp` pattern
    /// `.<name>.json.tmp-*` makes them.
    fn temp_prefix(&self) -> String {
        format!(".{}.json.tmp-", self.name)
    }

    /// Reads the checkpoint, none when there is no file yet, and removes the temporary files a
    /// crash left.
    pub(crate) fn load(&mut self) -> Result<Loaded, String> {
        let prefix = self.temp_prefix();
        if let Ok(entries) = fs::read_dir(&self.dir) {
            for e in entries.flatten() {
                if e.file_name().to_string_lossy().starts_with(&prefix) {
                    let _ = fs::remove_file(e.path());
                }
            }
        }
        let path = self.path();
        let data = match fs::read(&path) {
            Ok(d) => d,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Loaded::default()),
            Err(e) => return Err(format!("the checkpoint {}: {e}", path.display())),
        };
        let mut l = read(&String::from_utf8_lossy(&data))
            .map_err(|e| format!("the checkpoint {}: {e}", path.display()))?;
        l.found = true;
        self.lineage.clone_from(&l.lineage);
        self.wrote.clone_from(&l.wrote);
        Ok(l)
    }

    /// Writes `pos` as the checkpoint: to a temporary file, synced, then renamed over the last.
    /// `crash`, asked once the temporary file is written, kills the save there as `kill -9`
    /// would, the temporary file left behind.
    pub(crate) fn save(
        &self,
        pos: Option<&str>,
        job: Option<&Progress>,
        crash: &dyn Fn() -> bool,
    ) -> Result<(), SaveError> {
        let data = format(
            &self.name,
            pos,
            job,
            (self.lineage.as_deref(), self.wrote.as_deref()),
            &Time::now(),
        );
        make_dir(&self.dir)?;
        let tmp = self.dir.join(format!(
            "{}{}{}",
            self.temp_prefix(),
            std::process::id(),
            TEMP_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let written = (|| -> io::Result<()> {
            let mut f = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&tmp)?;
            f.write_all(data.as_bytes())?;
            f.sync_all()
        })();
        if written.is_ok() && crash() {
            return Err(SaveError::Crashed);
        }
        if let Err(e) = written.and_then(|()| fs::rename(&tmp, self.path())) {
            let _ = fs::remove_file(&tmp);
            return Err(e.into());
        }
        // The rename is made durable by syncing the directory.
        if let Ok(d) = fs::File::open(&self.dir) {
            let _ = d.sync_all();
        }
        Ok(())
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

/// The checkpoint file's bytes, as fit's `json.MarshalIndent(Checkpoint{...}, "", "  ")` and a
/// newline write them.
pub(crate) fn format(
    name: &str,
    pos: Option<&str>,
    job: Option<&Progress>,
    (lineage, wrote): (Option<&str>, Option<&str>),
    saved: &Time,
) -> String {
    let mut c = String::from("{\"version\":");
    c.push_str(&CHECKPOINT_VERSION.to_string());
    c.push_str(",\"pipeline\":");
    json::append_string(&mut c, name);
    if let Some(p) = pos.filter(|p| !p.is_empty()) {
        c.push_str(",\"position\":");
        // As Go writes a json.RawMessage: compacted, HTML escaped.
        c.push_str(&json::escape_html(
            &json::compact(p).unwrap_or_else(|_| "null".into()),
        ));
    }
    c.push_str(",\"saved\":\"");
    json::append_time(&mut c, saved);
    c.push('"');
    if let Some(j) = job {
        c.push_str(",\"job\":");
        j.append_json(&mut c);
    }
    if let Some(l) = lineage.filter(|l| !l.is_empty()) {
        c.push_str(",\"lineage\":");
        json::append_string(&mut c, l);
    }
    if let Some(w) = wrote.filter(|w| !w.is_empty()) {
        c.push_str(",\"wrote\":");
        c.push_str(&json::escape_html(
            &json::compact(w).unwrap_or_else(|_| "null".into()),
        ));
    }
    c.push('}');
    let mut out = json::indent(&c, "  ");
    out.push('\n');
    out
}

/// Reads a checkpoint file, as Go's `json.Unmarshal` reads it into fit's `Checkpoint`: names in
/// any case, members akit does not keep ignored.
pub(crate) fn read(data: &str) -> Result<Loaded, String> {
    let n = json::parse(data)?;
    let Kind::Obj(members) = &n.kind else {
        return Err("not an object".into());
    };
    let mut version: i64 = 0;
    let mut l = Loaded::default();
    for (k, v) in members {
        match (k.to_ascii_lowercase().as_str(), &v.kind) {
            (_, Kind::Null) => {}
            ("version", Kind::Num) => {
                version = v
                    .raw(data)
                    .parse()
                    .map_err(|_| format!("version {} is not an integer", v.raw(data)))?;
            }
            ("position", _) => l.position = Some(json::compact(v.raw(data))?),
            ("lineage", Kind::Str(s)) => l.lineage = Some(s.clone()),
            ("wrote", _) => l.wrote = Some(json::compact(v.raw(data))?),
            ("job", _) => l.job = Some(Progress::read(data, v)?),
            ("pipeline" | "saved", Kind::Str(_)) => {}
            ("version" | "pipeline" | "saved" | "lineage", _) => {
                return Err(format!("{k}: of the wrong type"));
            }
            _ => {}
        }
    }
    if !(1..=CHECKPOINT_VERSION).contains(&version) {
        return Err(format!(
            "it is of version {version}, which this akit does not read"
        ));
    }
    Ok(l)
}

/// A lineage nobody had: 16 random bytes in hex (fit's `newLineage`).
pub(crate) fn new_lineage() -> String {
    let mut b = [0u8; 16];
    // The system's random source does not fail where akio runs; a lineage of zeros would only
    // match another of zeros.
    let _ = akio_crypto::rand::fill_random(&mut b);
    let mut s = String::with_capacity(32);
    for x in b {
        let _ = write!(s, "{x:02x}");
    }
    s
}

#[cfg(test)]
mod tests;
