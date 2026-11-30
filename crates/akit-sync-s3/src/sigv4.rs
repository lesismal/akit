//! AWS Signature Version 4 (fit's `syncs3.Signer`, which fit wrote itself: decision 1 of its
//! I187), in the `Authorization` header, as S3 and its compatibles check it; SHA-256 and HMAC
//! are akio-crypto's.

use std::fmt::Write as _;
use std::sync::{Mutex, PoisonError};

use akio_crypto::hash::Sha256;
use akio_crypto::mac::Hmac;

/// The SHA-256 of no bytes, in hex: the payload hash of a request without a body.
pub const EMPTY_SHA256: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

fn hex(b: &[u8]) -> String {
    let mut s = String::with_capacity(b.len().saturating_mul(2));
    for c in b {
        let _ = write!(s, "{c:02x}");
    }
    s
}

/// The hex SHA-256 of `body`, as `x-amz-content-sha256` carries it.
#[must_use]
pub fn payload_hash(body: &[u8]) -> String {
    hex(&Sha256::digest(body))
}

/// `s` encoded as SigV4 has it (fit's `Escape`): every byte but the unreserved letters, digits,
/// `-`, `.`, `_` and `~` as `%XX` in upper case, and `/` too when `slash` is true (a query's
/// parameter), kept otherwise (a path).
#[must_use]
pub fn escape(s: &str, slash: bool) -> String {
    let mut b = String::with_capacity(s.len());
    for c in s.bytes() {
        match c {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                b.push(char::from(c));
            }
            b'/' if !slash => b.push('/'),
            _ => {
                let _ = write!(b, "%{c:02X}");
            }
        }
    }
    b
}

/// `q` as SigV4's canonical query is, sorted by name then value, so that what is sent is what is
/// signed (fit's `EncodeQuery`).
#[must_use]
pub fn encode_query(q: &[(&str, &str)]) -> String {
    let mut ps: Vec<(&str, &str)> = q.to_vec();
    ps.sort_unstable();
    let mut b = String::new();
    for (k, v) in ps {
        if !b.is_empty() {
            b.push('&');
        }
        b.push_str(&escape(k, true));
        b.push('=');
        b.push_str(&escape(v, true));
    }
    b
}

/// Go's `url.QueryUnescape`: `%XX` and `+` as a space; `None` for a bad escape.
fn query_unescape(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0usize;
    while let Some(&c) = b.get(i) {
        match c {
            b'%' => {
                let h = b.get(i.saturating_add(1)..i.saturating_add(3))?;
                let s = std::str::from_utf8(h).ok()?;
                out.push(u8::from_str_radix(s, 16).ok()?);
                i = i.saturating_add(3);
            }
            b'+' => {
                out.push(b' ');
                i = i.saturating_add(1);
            }
            _ => {
                out.push(c);
                i = i.saturating_add(1);
            }
        }
    }
    Some(String::from_utf8_lossy(&out).into_owned())
}

/// A query's parameters sorted by name, then value, each encoded as [`escape`] does (fit's
/// `canonicalQuery`).
#[must_use]
pub fn canonical_query(raw: &str) -> String {
    if raw.is_empty() {
        return String::new();
    }
    let mut ps: Vec<(String, String)> = Vec::new();
    for part in raw.split('&') {
        if part.is_empty() {
            continue;
        }
        let (k, v) = part.split_once('=').unwrap_or((part, ""));
        let (uk, uv) = match (query_unescape(k), query_unescape(v)) {
            (Some(a), Some(b)) => (a, b),
            _ => (k.to_owned(), v.to_owned()),
        };
        ps.push((escape(&uk, true), escape(&uv, true)));
    }
    ps.sort();
    let mut b = String::new();
    for (i, (k, v)) in ps.iter().enumerate() {
        if i > 0 {
            b.push('&');
        }
        b.push_str(k);
        b.push('=');
        b.push_str(v);
    }
    b
}

/// A request's headers, by name as written; a name may repeat.
pub type Headers = Vec<(String, String)>;

/// Sets `name` to `value` in `h`, replacing every field of that name (in any case).
pub fn set_header(h: &mut Headers, name: &str, value: &str) {
    h.retain(|(k, _)| !k.eq_ignore_ascii_case(name));
    h.push((name.to_owned(), value.to_owned()));
}

/// The value of `name` in `h` (in any case); empty when it has none.
#[must_use]
pub fn header<'a>(h: &'a Headers, name: &str) -> &'a str {
    h.iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map_or("", |(_, v)| v.as_str())
}

/// What a request is signed for.
#[derive(Debug, Clone, Copy)]
pub struct Target<'a> {
    /// The method, as `PUT`.
    pub method: &'a str,
    /// The path, as it is sent (escaped).
    pub path: &'a str,
    /// The query, as it is sent.
    pub query: &'a str,
    /// The `Host` sent.
    pub host: &'a str,
}

/// Signs requests with AWS Signature Version 4 (fit's `Signer`). It is shared by the threads
/// that send at once; the signing key is kept for the day it is of.
pub struct Signer {
    access_key_id: String,
    secret_access_key: String,
    session_token: String,
    region: String,
    service: String,
    day: Mutex<(String, [u8; 32])>,
}

impl std::fmt::Debug for Signer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Signer")
            .field("access_key_id", &self.access_key_id)
            .field("region", &self.region)
            .field("service", &self.service)
            .finish_non_exhaustive()
    }
}

/// `secs` since 1970 in UTC as `20060102T150405Z`.
#[must_use]
pub fn amz_date(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (y, m, d) = akit_observe::time::civil(days);
    format!(
        "{y:04}{m:02}{d:02}T{:02}{:02}{:02}Z",
        rem / 3600,
        rem / 60 % 60,
        rem % 60
    )
}

impl Signer {
    /// A signer of `access_key_id` and its secret, with a session token when not empty, for
    /// `region` and `service` (`s3`).
    #[must_use]
    pub fn new(
        access_key_id: &str,
        secret_access_key: &str,
        session_token: &str,
        region: &str,
        service: &str,
    ) -> Signer {
        Signer {
            access_key_id: access_key_id.to_owned(),
            secret_access_key: secret_access_key.to_owned(),
            session_token: session_token.to_owned(),
            region: region.to_owned(),
            service: service.to_owned(),
            day: Mutex::new((String::new(), [0; 32])),
        }
    }

    /// Sets `h`'s `X-Amz-Date`, `X-Amz-Content-Sha256`, `X-Amz-Security-Token` (with a session
    /// token) and `Authorization`, signing the method, the path and query as they are sent, the
    /// host and every `x-amz-`, `content-md5` and `content-type` header, with `payload_hash` the
    /// body's hex SHA-256; `now` is the signature's time, in seconds since 1970 (fit's `Sign`).
    pub fn sign(&self, t: &Target<'_>, h: &mut Headers, payload_hash: &str, now: i64) {
        self.sign_with(t, h, payload_hash, now, &[]);
    }

    /// [`sign`](Signer::sign), signing the headers `extra` names too, in lower case.
    pub fn sign_with(
        &self,
        t: &Target<'_>,
        h: &mut Headers,
        payload_hash: &str,
        now: i64,
        extra: &[&str],
    ) {
        let date = amz_date(now);
        let day = date.get(..8).unwrap_or_default().to_owned();
        set_header(h, "X-Amz-Date", &date);
        set_header(h, "X-Amz-Content-Sha256", payload_hash);
        if !self.session_token.is_empty() {
            set_header(h, "X-Amz-Security-Token", &self.session_token);
        }
        let (signed, canon_headers) = canonical_headers(h, t.host, extra);
        let canon = [
            t.method,
            t.path,
            &canonical_query(t.query),
            &canon_headers,
            &signed,
            payload_hash,
        ]
        .join("\n");
        let scope = format!("{day}/{}/{}/aws4_request", self.region, self.service);
        let to_sign = format!(
            "AWS4-HMAC-SHA256\n{date}\n{scope}\n{}",
            self::payload_hash(canon.as_bytes())
        );
        let sig = hex(&Hmac::<Sha256>::mac(&self.key(&day), to_sign.as_bytes()));
        set_header(
            h,
            "Authorization",
            &format!(
                "AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={signed}, Signature={sig}",
                self.access_key_id
            ),
        );
    }

    /// The signing key of `day`, kept until the day changes.
    fn key(&self, day: &str) -> [u8; 32] {
        let mut g = self.day.lock().unwrap_or_else(PoisonError::into_inner);
        if g.0 != day {
            let mut k = mac(format!("AWS4{}", self.secret_access_key).as_bytes(), day);
            k = mac(&k, &self.region);
            k = mac(&k, &self.service);
            *g = (day.to_owned(), mac(&k, "aws4_request"));
        }
        g.1
    }
}

fn mac(key: &[u8], data: &str) -> [u8; 32] {
    let out = Hmac::<Sha256>::mac(key, data.as_bytes());
    let mut k = [0u8; 32];
    for (d, s) in k.iter_mut().zip(out.iter()) {
        *d = *s;
    }
    k
}

/// The signed headers' names and their canonical lines (fit's `canonicalHeaders`): `host`,
/// `content-md5`, `content-type` and every `x-amz-` header, by name, their values' runs of
/// spaces made one and a name's values joined by `,`.
fn canonical_headers(h: &Headers, host: &str, extra: &[&str]) -> (String, String) {
    let mut vals: std::collections::BTreeMap<String, Vec<String>> =
        std::collections::BTreeMap::new();
    vals.insert("host".into(), vec![host.to_owned()]);
    for (k, v) in h {
        let lk = k.to_ascii_lowercase();
        if lk == "host" {
            continue;
        }
        if lk == "content-md5"
            || lk == "content-type"
            || lk.starts_with("x-amz-")
            || extra.contains(&lk.as_str())
        {
            vals.entry(lk)
                .or_default()
                .push(v.split_whitespace().collect::<Vec<_>>().join(" "));
        }
    }
    let names: Vec<&str> = vals.keys().map(String::as_str).collect();
    let mut b = String::new();
    for (k, v) in &vals {
        b.push_str(k);
        b.push(':');
        b.push_str(&v.join(","));
        b.push('\n');
    }
    (names.join(";"), b)
}
