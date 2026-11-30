//! Keytab files (MIT's format, version 0x502) and what a krb5.conf says of realms (fit's
//! `keytab.go`).

use std::collections::HashMap;
use std::io::Read;

use super::Error;
use super::crypto::Key;

/// The largest keytab or krb5.conf read: 1 MiB.
pub const MAX_FILE: u64 = 1 << 20;

/// The most entries a keytab is read with.
const MAX_ENTRIES: usize = 4096;

const ERR_KEYTAB: &str = "krb5: a malformed keytab";

/// A keytab file's keys.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Keytab {
    /// Its entries, in the file's order.
    pub entries: Vec<KeytabEntry>,
}

/// One key of a principal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeytabEntry {
    /// The principal's realm.
    pub realm: String,
    /// The principal's name's parts.
    pub parts: Vec<String>,
    /// The key's version.
    pub kvno: u32,
    /// The key.
    pub key: Key,
}

/// A file's bytes, at most [`MAX_FILE`] of them.
pub(super) fn read_file(path: &str) -> Result<Vec<u8>, Error> {
    let f = std::fs::File::open(path).map_err(|e| Error::msg(format!("{path}: {e}")))?;
    let mut b = Vec::new();
    f.take(MAX_FILE.saturating_add(1))
        .read_to_end(&mut b)
        .map_err(|e| Error::msg(format!("{path}: {e}")))?;
    if u64::try_from(b.len()).unwrap_or(u64::MAX) > MAX_FILE {
        return Err(Error::msg(format!("{path}: larger than {MAX_FILE} bytes")));
    }
    Ok(b)
}

/// A keytab file read.
///
/// # Errors
///
/// The file that cannot be read, is too large, or is not a keytab.
pub fn load_keytab(path: &str) -> Result<Keytab, Error> {
    parse_keytab(&read_file(path)?).map_err(|e| Error::msg(format!("{path}: {e}")))
}

/// A cursor over an entry's big-endian fields.
struct Cur<'a>(&'a [u8]);

impl<'a> Cur<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        if n > self.0.len() {
            return None;
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Some(a)
    }

    fn u16(&mut self) -> Option<u16> {
        let b = self.take(2)?;
        Some(u16::from_be_bytes([*b.first()?, *b.get(1)?]))
    }

    fn str(&mut self) -> Option<String> {
        let n = usize::from(self.u16()?);
        Some(String::from_utf8_lossy(self.take(n)?).into_owned())
    }
}

/// A keytab's bytes read.
///
/// # Errors
///
/// Bytes that are not a keytab of version 0x502.
pub fn parse_keytab(b: &[u8]) -> Result<Keytab, Error> {
    let (Some(&5), Some(&v)) = (b.first(), b.get(1)) else {
        return Err(Error::msg(ERR_KEYTAB));
    };
    if v != 2 {
        return Err(Error::msg(format!(
            "krb5: keytab version 0x5{v:02x}; only 0x502 is read"
        )));
    }
    let mut kt = Keytab::default();
    let mut c = Cur(b.get(2..).unwrap_or_default());
    while c.0.len() >= 4 {
        let Some(&[a, b2, c2, d]) = c.take(4) else {
            break;
        };
        let size = i32::from_be_bytes([a, b2, c2, d]);
        // A negative size is a hole, a deleted entry.
        let n = usize::try_from(size.unsigned_abs()).unwrap_or(usize::MAX);
        let body = c.take(n).ok_or_else(|| Error::msg(ERR_KEYTAB))?;
        if size < 0 {
            continue;
        }
        if kt.entries.len() >= MAX_ENTRIES {
            return Err(Error::msg(format!(
                "krb5: a keytab of more than {MAX_ENTRIES} keys"
            )));
        }
        kt.entries.push(parse_entry(body)?);
    }
    Ok(kt)
}

/// One entry's bytes read.
pub(super) fn parse_entry(b: &[u8]) -> Result<KeytabEntry, Error> {
    parse_entry_opt(b).ok_or_else(|| Error::msg(ERR_KEYTAB))
}

fn parse_entry_opt(b: &[u8]) -> Option<KeytabEntry> {
    let mut c = Cur(b);
    let n = c.u16()?;
    let realm = c.str()?;
    let mut parts = Vec::new();
    for _ in 0..n {
        parts.push(c.str()?);
    }
    // The name type and the timestamp, then the 8-bit version.
    let head = c.take(9)?;
    let mut kvno = u32::from(*head.get(8)?);
    let etype = c.u16()?;
    let kl = usize::from(c.u16()?);
    let value = c.take(kl)?.to_vec();
    // The 32-bit version, when there is one, replaces the 8-bit one.
    if let Some(&[a, b2, c2, d]) = c.take(4) {
        let v = u32::from_be_bytes([a, b2, c2, d]);
        if v != 0 {
            kvno = v;
        }
    }
    Some(KeytabEntry {
        realm,
        parts,
        kvno,
        key: Key {
            etype: i32::from(etype),
            value,
        },
    })
}

impl Keytab {
    /// The key of a principal and encryption type of the highest version.
    #[must_use]
    pub fn key(&self, realm: &str, parts: &[String], etype: i32) -> Option<Key> {
        self.entries
            .iter()
            .filter(|e| e.realm == realm && e.key.etype == etype && e.parts == parts)
            .max_by_key(|e| e.kvno)
            .map(|e| e.key.clone())
    }
}

/// What a krb5.conf says of realms: the default one and each one's KDCs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Krb5Conf {
    /// `[libdefaults]`' `default_realm`.
    pub default_realm: String,
    /// `[realms]`' `kdc` lines, by realm.
    pub kdcs: HashMap<String, Vec<String>>,
}

/// A krb5.conf read: `[libdefaults]`' `default_realm` and `[realms]`' `kdc` lines; the rest
/// is not read.
///
/// # Errors
///
/// The file that cannot be read or is too large.
pub fn load_krb5_conf(path: &str) -> Result<Krb5Conf, Error> {
    Ok(parse_krb5_conf(&String::from_utf8_lossy(&read_file(path)?)))
}

/// A krb5.conf's text read.
#[must_use]
pub fn parse_krb5_conf(text: &str) -> Krb5Conf {
    let mut c = Krb5Conf::default();
    let (mut section, mut realm) = (String::new(), String::new());
    for line in text.lines() {
        let mut line = line.trim();
        if let Some(i) = line.find(['#', ';']) {
            line = line.get(..i).unwrap_or_default().trim();
        }
        if line.is_empty() {
            continue;
        }
        if let Some(s) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            (section, realm) = (s.trim().to_owned(), String::new());
            continue;
        }
        if line == "}" {
            realm.clear();
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let (k, v) = (k.trim(), v.trim());
        match section.as_str() {
            "libdefaults" if k == "default_realm" => v.clone_into(&mut c.default_realm),
            "realms" if v == "{" => k.clone_into(&mut realm),
            "realms" if !realm.is_empty() && k == "kdc" => {
                c.kdcs.entry(realm.clone()).or_default().push(v.to_owned());
            }
            _ => {}
        }
    }
    c
}
