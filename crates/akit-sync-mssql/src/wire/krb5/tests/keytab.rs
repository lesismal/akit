//! Keytabs and krb5.conf (fit's `keytab_test.go`).

use super::super::crypto::{ETYPE_AES128, ETYPE_AES256, Key};
use super::super::keytab::*;
use super::TempDir;

/// A keytab entry's bytes, with a 32-bit version when `vno32` is not 0.
pub(in super::super) fn keytab_entry(
    realm: &str,
    parts: &[&str],
    kvno: u8,
    k: &Key,
    vno32: u32,
) -> Vec<u8> {
    fn s(b: &mut Vec<u8>, s: &str) {
        b.extend_from_slice(&(s.len() as u16).to_be_bytes());
        b.extend_from_slice(s.as_bytes());
    }
    let mut b = (parts.len() as u16).to_be_bytes().to_vec();
    s(&mut b, realm);
    for p in parts {
        s(&mut b, p);
    }
    b.extend_from_slice(&1u32.to_be_bytes());
    b.extend_from_slice(&0u32.to_be_bytes());
    b.push(kvno);
    b.extend_from_slice(&(k.etype as u16).to_be_bytes());
    b.extend_from_slice(&(k.value.len() as u16).to_be_bytes());
    b.extend_from_slice(&k.value);
    if vno32 != 0 {
        b.extend_from_slice(&vno32.to_be_bytes());
    }
    b
}

/// A keytab file of entries.
pub(in super::super) fn keytab_file(entries: &[Vec<u8>]) -> Vec<u8> {
    let mut b = vec![5, 2];
    for e in entries {
        b.extend_from_slice(&(e.len() as u32).to_be_bytes());
        b.extend_from_slice(e);
    }
    b
}

fn strs(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| (*s).to_owned()).collect()
}

#[test]
fn keytab() {
    // Entries, a hole, 8- and 32-bit versions; a principal's newest key of a type; malformed
    // files refused.
    let k1 = Key {
        etype: ETYPE_AES256,
        value: vec![0; 32],
    };
    let mut v2 = vec![0; 31];
    v2.push(2);
    let k2 = Key {
        etype: ETYPE_AES256,
        value: v2,
    };
    let k3 = Key {
        etype: ETYPE_AES128,
        value: vec![0; 16],
    };
    let mut file = keytab_file(&[
        keytab_entry("R", &["svc", "h"], 1, &k1, 0),
        keytab_entry("R", &["svc", "h"], 255, &k2, 300),
        keytab_entry("R", &["u"], 3, &k3, 0),
    ]);
    // A hole after them.
    file.extend_from_slice(&[0xff, 0xff, 0xff, 0xfc, 0, 0, 0, 0]);
    let dir = TempDir::new();
    let path = dir.file("x.keytab", &file);
    let kt = load_keytab(&path).unwrap();
    assert_eq!(kt.entries.len(), 3);
    assert_eq!(kt.key("R", &strs(&["svc", "h"]), ETYPE_AES256), Some(k2));
    assert_eq!(kt.entries[1].kvno, 300);
    assert_eq!(kt.entries[0].kvno, 1);
    assert_eq!(kt.key("R", &strs(&["svc", "h"]), ETYPE_AES128), None);
    assert_eq!(kt.key("R", &strs(&["u"]), ETYPE_AES128), Some(k3));
    assert!(load_keytab(&dir.0.join("none").to_string_lossy()).is_err());
    let cut = dir.file("cut.keytab", &file[..file.len() - 12]);
    let e = load_keytab(&cut).unwrap_err().to_string();
    assert!(e.contains(&cut), "{e}");
    let e = parse_keytab(&[5, 1]).unwrap_err().to_string();
    assert!(e.contains("0x501"), "{e}");
    assert!(parse_keytab(&[4]).is_err());
    assert!(parse_keytab(&[]).is_err());
    // Every prefix of an entry is refused.
    let e = keytab_entry("R", &["svc", "h"], 1, &k1, 0);
    for n in 0..e.len() {
        assert!(parse_entry(&e[..n]).is_err(), "a {n}-byte entry");
    }
    assert!(
        parse_keytab(&[5, 2, 0, 0, 0, 9, 1]).is_err(),
        "an entry past the end"
    );
    assert!(
        parse_keytab(&[5, 2, 0xff, 0xff, 0xff, 0xf0, 1]).is_err(),
        "a hole past the end"
    );
    assert!(parse_keytab(&[5, 2, 0, 0, 0, 0]).is_err(), "an empty entry");
    // A file past the bound.
    let big = dir.file("big.keytab", &vec![0; MAX_FILE as usize + 1]);
    assert!(
        load_keytab(&big)
            .unwrap_err()
            .to_string()
            .contains("larger")
    );
}

#[test]
fn krb5_conf() {
    let text = "# a comment
[libdefaults]
\tdefault_realm = FIT.TEST ; and a note
\tdns_lookup_kdc = false
[realms]
\tFIT.TEST = {
\t\tkdc = kdc1.fit.test:88
\t\tkdc = kdc2.fit.test
\t\tadmin_server = kdc1.fit.test
\t}
\tOTHER = {
\t\tkdc = o
\t}
\tjunk line
[domain_realm]
\tkdc = not.a.realm
";
    let dir = TempDir::new();
    let path = dir.file("krb5.conf", text.as_bytes());
    let c = load_krb5_conf(&path).unwrap();
    assert_eq!(c.default_realm, "FIT.TEST");
    assert_eq!(
        c.kdcs["FIT.TEST"],
        strs(&["kdc1.fit.test:88", "kdc2.fit.test"])
    );
    assert_eq!(c.kdcs["OTHER"], strs(&["o"]));
    assert_eq!(c.kdcs.len(), 2);
    assert!(load_krb5_conf(&format!("{path}.none")).is_err());
}
