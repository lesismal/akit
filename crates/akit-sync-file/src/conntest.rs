//! The connection tests of the file source and sink (I195b, fit's `sync/file/conntest.go`, its
//! I188b): they look at the file system as the connectors will use it. They block on the file
//! system: the Admin API calls them on akio's logical pool.

use std::fs::{self, OpenOptions};
use std::io;
use std::sync::atomic::{AtomicU64, Ordering};

use akit_sync::Ctx;

use crate::glob::glob;
use crate::sink::{FileSink, path_owner};
use crate::source::FileSource;

/// The most files the source's test opens (fit's `maxTestFiles`).
const MAX_TEST_FILES: usize = 1000;

/// Go's `filepath.Dir` of a slash-separated path: all but its last element, `.` for none.
fn dir_of(p: &str) -> String {
    let p = p.trim_end_matches('/');
    match p.rfind('/') {
        None => ".".to_owned(),
        Some(i) => {
            let d = p.get(..i).unwrap_or_default().trim_end_matches('/');
            if d.is_empty() {
                "/".to_owned()
            } else {
                d.to_owned()
            }
        }
    }
}

/// The directory a glob starts from: its longest leading directory without `*`, `?` or `[`
/// (fit's `globRoot`).
pub(crate) fn glob_root(p: &str) -> String {
    let mut d = dir_of(p);
    while d.contains(['*', '?', '[']) {
        d = dir_of(&d);
    }
    d
}

/// Whether `dir` is a directory that can be listed (fit's `listable`).
fn listable(dir: &str) -> io::Result<()> {
    match fs::read_dir(dir)?.next() {
        Some(Err(e)) => Err(e),
        _ => Ok(()),
    }
}

impl FileSource {
    /// Checks that the source can read what its paths name: the directory each path or glob
    /// starts from is there and can be listed, and each regular file the globs match now opens
    /// for reading, up to the first [`MAX_TEST_FILES`]. A glob matching no file passes, since the
    /// source waits for its files (fit's `Source.Test`).
    ///
    /// # Errors
    ///
    /// What cannot be listed or opened.
    pub fn test(&self, ctx: &Ctx) -> Result<(), String> {
        let mut opened = 0usize;
        for p in self.paths() {
            listable(&glob_root(p)).map_err(|e| format!("file: {p}: {e}"))?;
            for m in glob(p, MAX_TEST_FILES.saturating_mul(2)) {
                if ctx.is_done() {
                    return Err("the test was stopped".into());
                }
                if opened >= MAX_TEST_FILES {
                    return Ok(());
                }
                // Only regular files: opening a FIFO would wait for a writer.
                if !fs::metadata(&m).is_ok_and(|md| md.is_file()) {
                    continue;
                }
                fs::File::open(&m).map_err(|e| format!("file: {m}: {e}"))?;
                opened = opened.saturating_add(1);
            }
        }
        Ok(())
    }
}

impl FileSink {
    /// Checks that the sink can write its path, writing no record: no other file sink and none
    /// of akit's logs writes it; a file already there is a regular file that opens for appending;
    /// and, when there is none or `rotate` makes new files beside it, its directory takes a new
    /// file, made and removed at once (`.<name>.akit-test-*`) (fit's `Sink.Test`).
    ///
    /// # Errors
    ///
    /// Why the sink could not write its path.
    pub fn test(&self, _ctx: &Ctx) -> Result<(), String> {
        static N: AtomicU64 = AtomicU64::new(0);
        let path = self.path();
        if path_owner(path).is_some_and(|o| o != self.id()) {
            return Err(format!("file: another sync file sink writes {path}"));
        }
        if !self.is_open() && self.writes_log() {
            return Err(format!(
                "file: akit's log writes {path}: a sync file sink needs a file of its own"
            ));
        }
        match fs::symlink_metadata(path) {
            Ok(md) if !md.file_type().is_file() => {
                return Err(format!("file: {path} is not a regular file"));
            }
            Ok(_) => {
                OpenOptions::new()
                    .append(true)
                    .open(path)
                    .map_err(|e| format!("file: {path}: {e}"))?;
                if !self.rotates() {
                    return Ok(());
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("file: {path}: {e}")),
        }
        let dir = dir_of(path);
        let base = path.rsplit('/').next().unwrap_or(path);
        let tmp = format!(
            "{dir}/.{base}.akit-test-{}{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        );
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
            .map_err(|e| format!("file: the directory of {path} takes no new file: {e}"))?;
        fs::remove_file(&tmp).map_err(|e| format!("file: {tmp}: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roots() {
        assert_eq!(glob_root("/var/log/*.log"), "/var/log");
        assert_eq!(glob_root("/var/*/x/*.log"), "/var");
        assert_eq!(glob_root("*.log"), ".");
        assert_eq!(glob_root("/a.log"), "/");
        assert_eq!(glob_root("a/b.log"), "a");
    }
}
