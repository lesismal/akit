//! What the vector database sinks (`qdrant`, `milvus`) share, as fit's `sync/internal/vecutil`
//! and the parts of `sync/internal/fibrest` and `sync/internal/tmpl` they use: a batch cut to the
//! last operation on each ID, the key's text, a collection's name, the connection to the server
//! and its secrets, and a batch written again record by record to find the one refused.

use std::collections::HashMap;
use std::sync::Arc;

use akio_crypto::base64::STANDARD;
use akit_config::sync::{CollectionPart, LogConn, VectorConn};
use akit_sync::{Record, Value, WriteError, append_plain, text_of};
use akit_sync_loki::rest::{Conn, clip};

/// The indices of the last of each ID among `ids`, in order (fit's `vecutil.Last`): the state a
/// batch leaves each ID in is its last record's, and the IDs left are each written once, so that
/// a request holds no ID twice and the order of different IDs' writes does not matter.
#[must_use]
pub fn last(ids: &[String]) -> Vec<usize> {
    let mut at: HashMap<&str, usize> = HashMap::with_capacity(ids.len());
    for (i, id) in ids.iter().enumerate() {
        at.insert(id, i);
    }
    ids.iter()
        .enumerate()
        .filter(|(i, id)| at.get(id.as_str()) == Some(i))
        .map(|(i, _)| i)
        .collect()
}

/// A value's text in a key (fit's `vecutil.text`): bytes in base64, arrays and maps as plain
/// JSON (or their canonical JSON when they hold what plain JSON cannot: a NaN), any other its
/// text.
fn text(v: &Value) -> String {
    match v {
        Value::Bytes(b) => {
            let mut s = String::new();
            STANDARD.encode_to(b, &mut s);
            s
        }
        Value::Array(_) | Value::Map(_) => {
            let mut s = String::new();
            if append_plain(&mut s, v).is_ok() {
                return s;
            }
            String::from_utf8_lossy(&text_of(v)).into_owned()
        }
        _ => String::from_utf8_lossy(&text_of(v)).into_owned(),
    }
}

/// A key's text (fit's `vecutil.KeyText`): a single value's text, or a map's values in order,
/// each with `\` and `:` escaped by a `\`, joined by `:`, as the elasticsearch sink makes an
/// `_id`. `None` for a null key.
#[must_use]
pub fn key_text(key: &Value) -> Option<String> {
    match key {
        Value::Null => None,
        Value::Map(fs) => {
            if let [f] = fs.as_slice() {
                return Some(text(&f.value));
            }
            let mut b = String::new();
            for (i, f) in fs.iter().enumerate() {
                if i > 0 {
                    b.push(':');
                }
                b.push_str(&text(&f.value).replace('\\', "\\\\").replace(':', "\\:"));
            }
            Some(b)
        }
        other => Some(text(other)),
    }
}

/// A key's one value (fit's `vecutil.Single`): the value itself, or a map's only field's; `None`
/// for a null key or a map of several fields.
#[must_use]
pub fn single(key: &Value) -> Option<&Value> {
    match key {
        Value::Null => None,
        Value::Map(fs) => match fs.as_slice() {
            [f] => Some(&f.value),
            _ => None,
        },
        other => Some(other),
    }
}

/// A collection's name for `r`, whose row is `row` (fit's `tmpl.Expand`).
///
/// # Errors
///
/// A field the template names that the row lacks, or holds null.
pub fn expand(parts: &[CollectionPart], r: &Record, row: &Value) -> Result<String, String> {
    let mut b = String::new();
    for p in parts {
        match p {
            CollectionPart::Text(t) => b.push_str(t),
            CollectionPart::Namespace => b.push_str(&r.namespace),
            CollectionPart::Field(name) => match row.get(name) {
                Some(v) if !v.is_null() => b.push_str(&String::from_utf8_lossy(&text_of(v))),
                _ => return Err(format!("the record has no {name}")),
            },
        }
    }
    Ok(b)
}

/// A request's failure: whether the server refused what was sent (fit's `fibrest.Refused`), so
/// that the batch is written again record by record to find the one it refuses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fail {
    /// What went wrong.
    pub msg: String,
    /// The server refused what was sent.
    pub refused: bool,
}

impl Fail {
    /// A failure trying again may cure.
    #[must_use]
    pub fn error(msg: impl Into<String>) -> Fail {
        Fail {
            msg: msg.into(),
            refused: false,
        }
    }

    /// The server refused what was sent.
    #[must_use]
    pub fn refused(msg: impl Into<String>) -> Fail {
        Fail {
            msg: msg.into(),
            refused: true,
        }
    }
}

/// An answer a request did not want (fit's `fibrest.ResponseError`).
#[must_use]
pub fn status_error(what: &str, status: u16, body: &[u8]) -> String {
    format!("{what} answered {status}: {}", clip(body))
}

/// Writes records 0 to `n` of a batch with `write`, which writes those from `lo` to before `hi`
/// in one or more requests, idempotently (fit's `fibrest.WriteFinding`). When it fails with a
/// refusal of several records, the server not saying which, they are written again one at a
/// time: the one refused fails for good at its index, those before it written.
///
/// # Errors
///
/// The batch's failure, or the record refused, or the first record that fails otherwise.
pub fn write_finding(
    n: usize,
    write: &mut dyn FnMut(usize, usize) -> Result<(), Fail>,
) -> Result<(), WriteError> {
    if n == 0 {
        return Ok(());
    }
    match write(0, n) {
        Ok(()) => return Ok(()),
        Err(f) if !f.refused => return Err(WriteError::whole(f.msg)),
        Err(f) if n == 1 => return Err(WriteError::at(0, f.msg).permanent()),
        Err(_) => {}
    }
    for i in 0..n {
        if let Err(f) = write(i, i.saturating_add(1)) {
            let e = WriteError::at(i, f.msg);
            return Err(if f.refused { e.permanent() } else { e });
        }
    }
    Ok(())
}

/// Whether `s` is an environment variable's name: `^[A-Za-z_][A-Za-z0-9_]*$`.
fn env_name(s: &str) -> bool {
    let mut b = s.bytes();
    b.next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == b'_')
        && b.all(|c| c.is_ascii_alphanumeric() || c == b'_')
}

/// The secret in the environment variable `name`, for `field` (fit's `fibrest.Secret`); `None`,
/// with the error added to `errs`, when the name is not one, or it is unset or empty, or holds a
/// line break or NUL.
pub fn secret(
    field: &str,
    name: &str,
    env: &dyn Fn(&str) -> Option<String>,
    errs: &mut Vec<String>,
) -> Option<String> {
    if !env_name(name) {
        errs.push(format!(
            "{field}: {name:?} is not an environment variable's name"
        ));
        return None;
    }
    match env(name) {
        Some(v) if v.contains(['\r', '\n', '\0']) => {
            errs.push(format!(
                "{field}: the environment variable {name} holds a line break or NUL"
            ));
            None
        }
        Some(v) if !v.is_empty() => Some(v),
        _ => {
            errs.push(format!(
                "{field}: the environment variable {name} is not set, or empty"
            ));
            None
        }
    }
}

/// The connection to `c`'s server, with `headers` on every request (the credentials), on
/// `engine` or an engine of its own: akit-sync-loki's [`Conn`] of the one URL, which reads the
/// TLS files.
///
/// # Errors
///
/// `errs` joined, with a TLS file that does not read.
pub fn connect(
    c: &VectorConn,
    headers: Vec<(String, String)>,
    engine: Option<&Arc<akio::Engine>>,
    mut errs: Vec<String>,
) -> Result<Conn, String> {
    let lc = LogConn {
        urls: vec![c.url.clone()],
        ca_file: c.ca_file.clone(),
        cert_file: c.cert_file.clone(),
        key_file: c.key_file.clone(),
        server_name: c.server_name.clone(),
        timeout: c.timeout(),
        ..LogConn::default()
    };
    match Conn::new(&lc, headers, engine) {
        Ok(conn) if errs.is_empty() => Ok(conn),
        Ok(_) => Err(errs.join("; ")),
        Err(e) => {
            errs.push(e);
            Err(errs.join("; "))
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use akit_sync::Field;

    use super::*;

    fn f(name: &str, v: Value) -> Field {
        Field {
            name: name.into(),
            value: v,
        }
    }

    /// fit's TestLast.
    #[test]
    fn last_of_each() {
        let ids: Vec<String> = ["a", "b", "a", "c", "b"].map(String::from).to_vec();
        assert_eq!(last(&ids), [2, 3, 4]);
        assert!(last(&[]).is_empty());
    }

    /// fit's TestKeys.
    #[test]
    fn keys() {
        for (key, want) in [
            (Value::Int(7), "7"),
            (
                Value::Map(vec![f("id", Value::String("a:b".into()))]),
                "a:b",
            ),
            (
                Value::Map(vec![
                    f("a", Value::String(r"x:y\".into())),
                    f("b", Value::Int(2)),
                ]),
                r"x\:y\\:2",
            ),
            (Value::Bytes(vec![1, 2]), "AQI="),
            (
                Value::Array(vec![Value::Int(1), Value::String("x".into())]),
                r#"[1,"x"]"#,
            ),
            (
                Value::Array(vec![Value::Float(f64::NAN)]),
                r#"[{"float":"NaN"}]"#,
            ),
        ] {
            assert_eq!(key_text(&key).as_deref(), Some(want), "{key:?}");
        }
        assert_eq!(key_text(&Value::Null), None);
        assert_eq!(
            single(&Value::Map(vec![f("id", Value::Int(3))])),
            Some(&Value::Int(3))
        );
        assert_eq!(
            single(&Value::String("s".into())),
            Some(&Value::String("s".into()))
        );
        assert_eq!(single(&Value::Null), None);
        assert_eq!(
            single(&Value::Map(vec![
                f("a", Value::Int(1)),
                f("b", Value::Int(2))
            ])),
            None
        );
    }

    #[test]
    fn finding() {
        // Refused as a batch: the one refused is found.
        let mut sent = Vec::new();
        let e = write_finding(3, &mut |lo, hi| {
            sent.push((lo, hi));
            if lo <= 1 && 1 < hi {
                Err(Fail::refused("no"))
            } else {
                Ok(())
            }
        })
        .unwrap_err();
        assert_eq!((e.index, e.permanent), (Some(1), true));
        assert_eq!(sent, [(0, 3), (0, 1), (1, 2)]);
        // Not refused: the batch's error.
        let e = write_finding(3, &mut |_, _| Err(Fail::error("down"))).unwrap_err();
        assert_eq!((e.index, e.permanent), (None, false));
        // One record refused.
        let e = write_finding(1, &mut |_, _| Err(Fail::refused("no"))).unwrap_err();
        assert_eq!((e.index, e.permanent), (Some(0), true));
        // Refused, then a failure of another kind record by record.
        let e = write_finding(2, &mut |lo, hi| {
            if hi - lo == 2 {
                Err(Fail::refused("no"))
            } else {
                Err(Fail::error("down"))
            }
        })
        .unwrap_err();
        assert_eq!((e.index, e.permanent), (Some(0), false));
        assert!(write_finding(0, &mut |_, _| Err(Fail::error("x"))).is_ok());
    }

    #[test]
    fn secrets() {
        let env = |n: &str| match n {
            "SET" => Some("v".to_owned()),
            "BROKEN" => Some("a\nb".to_owned()),
            _ => None,
        };
        let mut errs = Vec::new();
        assert_eq!(secret("k", "SET", &env, &mut errs).as_deref(), Some("v"));
        assert!(secret("k", "UNSET", &env, &mut errs).is_none());
        assert!(secret("k", "BROKEN", &env, &mut errs).is_none());
        assert!(secret("k", "1x", &env, &mut errs).is_none());
        assert_eq!(errs.len(), 3);
        assert!(errs[0].contains("not set"));
        assert!(errs[1].contains("line break"));
        assert!(errs[2].contains("environment variable's name"));
    }
}
