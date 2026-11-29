//! Go's `filepath.Glob` on Unix, bounded: the source's paths matched each scan.

use std::fs;

use akit_config::medialib::path_match;

/// Whether `p` has a glob character (Go's `hasMeta`).
fn has_meta(p: &str) -> bool {
    p.contains(['*', '?', '[', '\\'])
}

/// The paths `pattern` matches, as Go's `filepath.Glob` finds them: a path without a glob
/// character when it is there, otherwise each directory's names matched, sorted, a directory
/// part with glob characters matched first. At most `limit` names are looked at, and matched,
/// in all: past it the rest are left out (rule 11; Go reads every name). I/O errors are ignored,
/// a malformed pattern matches nothing, and a name that is not UTF-8 is never matched.
#[must_use]
pub fn glob(pattern: &str, limit: usize) -> Vec<String> {
    let mut budget = limit;
    let mut out = Vec::new();
    glob_depth(pattern, 0, &mut budget, &mut out);
    out
}

/// How deep the directory parts may recurse (Go's `pathSeparatorsLimit`).
const MAX_DEPTH: usize = 10_000;

fn glob_depth(pattern: &str, depth: usize, budget: &mut usize, out: &mut Vec<String>) {
    if path_match(pattern, "").is_err() || depth >= MAX_DEPTH {
        return;
    }
    if !has_meta(pattern) {
        if fs::symlink_metadata(pattern).is_ok() && *budget > 0 {
            *budget = budget.saturating_sub(1);
            out.push(pattern.to_owned());
        }
        return;
    }
    let (dir, file) = match pattern.rfind('/') {
        Some(i) => (
            pattern.get(..=i).unwrap_or_default(),
            pattern.get(i.saturating_add(1)..).unwrap_or_default(),
        ),
        None => ("", pattern),
    };
    let dir = clean_glob_path(dir);
    if !has_meta(&dir) {
        matches(&dir, file, budget, out);
        return;
    }
    if dir == pattern {
        return;
    }
    let mut dirs = Vec::new();
    glob_depth(&dir, depth.saturating_add(1), budget, &mut dirs);
    for d in dirs {
        matches(&d, file, budget, out);
    }
}

/// Go's `cleanGlobPath`: `.` for none, `/` kept, a trailing separator dropped.
fn clean_glob_path(dir: &str) -> String {
    match dir {
        "" => ".".to_owned(),
        "/" => "/".to_owned(),
        d => d.strip_suffix('/').unwrap_or(d).to_owned(),
    }
}

/// Adds the names in `dir` matching `pattern`, sorted, to `out`.
fn matches(dir: &str, pattern: &str, budget: &mut usize, out: &mut Vec<String>) {
    match fs::metadata(dir) {
        Ok(m) if m.is_dir() => {}
        _ => return,
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut names = Vec::new();
    for e in entries {
        if *budget == 0 {
            break;
        }
        *budget = budget.saturating_sub(1);
        let Ok(e) = e else { continue };
        if let Ok(n) = e.file_name().into_string() {
            names.push(n);
        }
    }
    names.sort_unstable();
    for n in names {
        if path_match(pattern, &n).unwrap_or(false) {
            out.push(akit_config::output_path(&format!("{dir}/{n}")));
        }
    }
}
