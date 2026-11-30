//! Kerberos's messages (RFC 4120, fit's `msg.go`), in DER on akio-crypto's reader and writer:
//! SEQUENCEs of explicitly tagged fields, wrapped in APPLICATION tags.

use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

use akio_crypto::der::{Reader, Writer, tag};

use super::Error;
use super::crypto::{Key, key_size};

// The application tags of the messages.
pub(super) const APP_TICKET: u8 = 1;
pub(super) const APP_AUTHENTICATOR: u8 = 2;
pub(super) const APP_ENC_TICKET_PART: u8 = 3;
pub(super) const APP_AS_REQ: u8 = 10;
pub(super) const APP_AS_REP: u8 = 11;
pub(super) const APP_TGS_REQ: u8 = 12;
pub(super) const APP_TGS_REP: u8 = 13;
pub(super) const APP_AP_REQ: u8 = 14;
pub(super) const APP_AP_REP: u8 = 15;
pub(super) const APP_ENC_AS_REP_PART: u8 = 25;
pub(super) const APP_ENC_TGS_REP_PART: u8 = 26;
pub(super) const APP_ENC_AP_REP_PART: u8 = 27;
pub(super) const APP_KRB_ERROR: u8 = 30;

// The pre-authentication data types the client knows.
pub(super) const PA_TGS_REQ: i64 = 1;
pub(super) const PA_ENC_TS: i64 = 2;
pub(super) const PA_ETYPE_INFO2: i64 = 19;

// The key usages (RFC 4120 7.5.1).
pub(super) const USAGE_PA_ENC_TS: u32 = 1;
pub(super) const USAGE_TICKET: u32 = 2;
pub(super) const USAGE_AS_REP_PART: u32 = 3;
pub(super) const USAGE_TGS_REQ_CHECKSUM: u32 = 6;
pub(super) const USAGE_TGS_REQ_AUTH: u32 = 7;
pub(super) const USAGE_TGS_REP_PART: u32 = 8;
pub(super) const USAGE_AP_REQ_AUTH: u32 = 11;
pub(super) const USAGE_AP_REP_PART: u32 = 12;

// The principal name types.
pub(super) const NAME_TYPE_PRINCIPAL: i32 = 1;
pub(super) const NAME_TYPE_SRV_INST: i32 = 2;

/// The KRB-ERROR code asking for pre-authentication.
pub(super) const ERR_PREAUTH_REQUIRED: i64 = 25;

/// GeneralString's tag.
pub(super) const TAG_GENERAL_STRING: u8 = 0x1b;
/// ENUMERATED's tag.
pub(super) const TAG_ENUMERATED: u8 = 0x0a;

/// The error of a message that is not DER as Kerberos writes it.
pub(super) const ERR_MALFORMED: &str = "krb5: a malformed message";

/// The most bytes of any message the client reads or a field holds.
pub(super) const MAX_MESSAGE: usize = 1 << 20;

/// An explicitly tagged field's tag.
pub(super) const fn ctx_tag(n: u8) -> u8 {
    0xa0 | n
}

/// A message's APPLICATION tag (constructed).
pub(super) const fn app_tag(n: u8) -> u8 {
    0x60 | n
}

/// A time as Kerberos carries it: seconds since 1970 (UTC) and the microseconds into the
/// second (KerberosTime and Microseconds).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct Stamp {
    /// Seconds since 1970-01-01T00:00:00Z.
    pub secs: i64,
    /// Microseconds into the second, below a million.
    pub micros: u32,
}

impl Stamp {
    /// The system's clock.
    #[must_use]
    pub fn now() -> Stamp {
        let d = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        Stamp {
            secs: i64::try_from(d.as_secs()).unwrap_or(i64::MAX),
            micros: d.subsec_micros(),
        }
    }

    /// The same microseconds, `s` seconds later (earlier when negative).
    #[must_use]
    pub fn add_secs(self, s: i64) -> Stamp {
        Stamp {
            secs: self.secs.saturating_add(s),
            micros: self.micros,
        }
    }
}

/// The days since 1970-01-01 of a date of the proleptic Gregorian calendar (Howard Hinnant's
/// `days_from_civil`); the year is 0 to 9999.
#[allow(clippy::arithmetic_side_effects)]
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The date of `days` since 1970-01-01 (Howard Hinnant's `civil_from_days`), the days bounded
/// to the years 0 to 9999.
#[allow(clippy::arithmetic_side_effects)]
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days.clamp(-719_528, 2_932_896) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// The seconds of 9999-12-31T23:59:59Z, the last time GeneralizedTime's four digits hold.
const MAX_SECS: i64 = 253_402_300_799;
/// The seconds of 0000-01-01T00:00:00Z.
const MIN_SECS: i64 = -62_167_219_200;

/// `secs` as GeneralizedTime: `YYYYMMDDHHMMSSZ`, clamped to the years 0 to 9999.
#[allow(clippy::arithmetic_side_effects)]
fn generalized_time(secs: i64) -> String {
    let secs = secs.clamp(MIN_SECS, MAX_SECS);
    let (days, tod) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    let (y, m, d) = civil_from_days(days);
    format!(
        "{y:04}{m:02}{d:02}{:02}{:02}{:02}Z",
        tod / 3600,
        tod / 60 % 60,
        tod % 60
    )
}

/// A GeneralizedTime's seconds, of the form `YYYYMMDDHHMMSSZ` only, as Kerberos writes it.
#[allow(clippy::arithmetic_side_effects)]
fn parse_generalized_time(b: &[u8]) -> Option<i64> {
    if b.len() != 15 || b.get(14) != Some(&b'Z') {
        return None;
    }
    let num = |from: usize, len: usize| -> Option<i64> {
        let s = b.get(from..from + len)?;
        s.iter().try_fold(0i64, |a, &c| {
            c.is_ascii_digit().then(|| a * 10 + i64::from(c - b'0'))
        })
    };
    let (y, m, d) = (num(0, 4)?, num(4, 2)?, num(6, 2)?);
    let (hh, mm, ss) = (num(8, 2)?, num(10, 2)?, num(12, 2)?);
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let month_days = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return None,
    };
    if d < 1 || d > month_days || hh > 23 || mm > 59 || ss > 59 {
        return None;
    }
    Some(days_from_civil(y, m, d) * 86_400 + hh * 3600 + mm * 60 + ss)
}

/// `v` as a DER INTEGER's contents: two's complement, minimal.
fn int_contents(v: i64) -> Vec<u8> {
    let b = v.to_be_bytes();
    let mut skip = 0;
    while let (Some(&x), Some(&y)) = (b.get(skip), b.get(skip.saturating_add(1))) {
        if (x == 0 && y < 0x80) || (x == 0xff && y >= 0x80) {
            skip = skip.saturating_add(1);
        } else {
            break;
        }
    }
    b.get(skip..).unwrap_or(&b).to_vec()
}

/// An INTEGER's value, when it fits an `i64` (the first element of `b`).
pub(super) fn read_int(b: &[u8]) -> Option<i64> {
    let c = Reader::new(b).read_integer().ok()?;
    if c.len() > 8 {
        return None;
    }
    let neg = c.first().is_some_and(|&x| x & 0x80 != 0);
    let mut a = if neg { [0xff; 8] } else { [0; 8] };
    a.get_mut(8usize.saturating_sub(c.len())..)?
        .copy_from_slice(c);
    Some(i64::from_be_bytes(a))
}

// Builders of fields.

/// `[n] INTEGER`.
pub(super) fn add_int(w: &mut Writer, n: u8, v: i64) {
    w.nested(ctx_tag(n), |w| w.tlv(tag::INTEGER, &int_contents(v)));
}

/// An INTEGER, untagged.
pub(super) fn int(w: &mut Writer, v: i64) {
    w.tlv(tag::INTEGER, &int_contents(v));
}

/// `[n] GeneralString`.
pub(super) fn add_string(w: &mut Writer, n: u8, s: &str) {
    w.nested(ctx_tag(n), |w| w.tlv(TAG_GENERAL_STRING, s.as_bytes()));
}

/// `[n] KerberosTime`, to the second.
pub(super) fn add_time(w: &mut Writer, n: u8, t: Stamp) {
    w.nested(ctx_tag(n), |w| {
        w.tlv(tag::GENERALIZED_TIME, generalized_time(t.secs).as_bytes());
    });
}

/// `[n] OCTET STRING`.
pub(super) fn add_octets(w: &mut Writer, n: u8, data: &[u8]) {
    w.nested(ctx_tag(n), |w| w.octet_string(data));
}

/// `[n] KerberosFlags`: 32 bits.
pub(super) fn add_bits(w: &mut Writer, n: u8, flags: u32) {
    w.nested(ctx_tag(n), |w| w.bit_string(&flags.to_be_bytes()));
}

/// A principal's name: its type and parts.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Principal {
    /// Its name type: 1 a principal, 2 a service instance.
    pub name_type: i32,
    /// Its parts: `user`, or `service` and `host`.
    pub parts: Vec<String>,
}

impl fmt::Display for Principal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.parts.join("/"))
    }
}

/// `[n] PrincipalName`.
pub(super) fn add_principal(w: &mut Writer, n: u8, p: &Principal) {
    w.nested(ctx_tag(n), |w| {
        w.sequence(|w| {
            add_int(w, 0, i64::from(p.name_type));
            w.nested(ctx_tag(1), |w| {
                w.sequence(|w| {
                    for s in &p.parts {
                        w.tlv(TAG_GENERAL_STRING, s.as_bytes());
                    }
                });
            });
        });
    });
}

/// An EncryptedData.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(super) struct Encrypted {
    pub(super) etype: i32,
    pub(super) kvno: Option<i64>,
    pub(super) cipher: Vec<u8>,
}

/// `[n] EncryptedData`.
pub(super) fn add_encrypted(w: &mut Writer, n: u8, etype: i32, cipher: &[u8]) {
    w.nested(ctx_tag(n), |w| {
        w.sequence(|w| {
            add_int(w, 0, i64::from(etype));
            add_octets(w, 2, cipher);
        });
    });
}

// Readers of fields.

/// A SEQUENCE's explicitly tagged fields, by tag, each its contents.
#[derive(Debug, Clone, Default)]
pub(super) struct Fields<'a>([Option<&'a [u8]>; 31]);

/// The fields of the SEQUENCE `b` begins with.
pub(super) fn fields(b: &[u8]) -> Option<Fields<'_>> {
    let mut seq = Reader::new(b).sequence().ok()?;
    let mut out = Fields::default();
    while !seq.is_empty() {
        let (t, v, _) = seq.read_tlv().ok()?;
        if t & 0xc0 != 0x80 {
            return None;
        }
        *out.0.get_mut(usize::from(t & 0x1f))? = Some(v);
    }
    Some(out)
}

/// The fields of a message of an application tag, which `b` begins with.
pub(super) fn app(b: &[u8], tag: u8) -> Result<Fields<'_>, Error> {
    let inner = Reader::new(b)
        .read(app_tag(tag))
        .map_err(|_| Error::msg(ERR_MALFORMED))?;
    fields(inner).ok_or_else(|| Error::msg(ERR_MALFORMED))
}

impl<'a> Fields<'a> {
    /// Field `n`'s contents.
    pub(super) fn get(&self, n: u8) -> Option<&'a [u8]> {
        self.0.get(usize::from(n)).copied().flatten()
    }

    pub(super) fn int(&self, n: u8) -> Option<i64> {
        read_int(self.get(n)?)
    }

    pub(super) fn i32(&self, n: u8) -> Option<i32> {
        i32::try_from(self.int(n)?).ok()
    }

    pub(super) fn string(&self, n: u8) -> Option<String> {
        let v = Reader::new(self.get(n)?).read(TAG_GENERAL_STRING).ok()?;
        Some(String::from_utf8_lossy(v).into_owned())
    }

    pub(super) fn octets(&self, n: u8) -> Option<&'a [u8]> {
        Reader::new(self.get(n)?).read_octet_string().ok()
    }

    pub(super) fn time(&self, n: u8) -> Option<Stamp> {
        let v = Reader::new(self.get(n)?).read(tag::GENERALIZED_TIME).ok()?;
        Some(Stamp {
            secs: parse_generalized_time(v)?,
            micros: 0,
        })
    }

    pub(super) fn principal(&self, n: u8) -> Option<Principal> {
        let pf = fields(self.get(n)?)?;
        let mut p = Principal {
            name_type: pf.i32(0)?,
            parts: Vec::new(),
        };
        let mut seq = Reader::new(pf.get(1)?).sequence().ok()?;
        while !seq.is_empty() {
            let v = seq.read(TAG_GENERAL_STRING).ok()?;
            p.parts.push(String::from_utf8_lossy(v).into_owned());
        }
        Some(p)
    }

    pub(super) fn encrypted(&self, n: u8) -> Option<Encrypted> {
        let ef = fields(self.get(n)?)?;
        Some(Encrypted {
            etype: ef.i32(0)?,
            kvno: ef.int(1),
            cipher: ef.octets(2)?.to_vec(),
        })
    }

    /// An EncryptionKey of an encryption type spoken, of its length.
    pub(super) fn key(&self, n: u8) -> Option<Key> {
        let kf = fields(self.get(n)?)?;
        let etype = kf.i32(0)?;
        let v = kf.octets(1)?;
        (v.len() == key_size(etype) && key_size(etype) != 0).then(|| Key {
            etype,
            value: v.to_vec(),
        })
    }
}

/// A PA-DATA.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PaData {
    pub(super) typ: i64,
    pub(super) value: Vec<u8>,
}

/// A SEQUENCE OF PA-DATA.
pub(super) fn read_pa_data(b: &[u8]) -> Option<Vec<PaData>> {
    let mut seq = Reader::new(b).sequence().ok()?;
    let mut out = Vec::new();
    while !seq.is_empty() {
        let el = seq.read_element(tag::SEQUENCE).ok()?;
        let f = fields(el)?;
        out.push(PaData {
            typ: f.int(1)?,
            value: f.octets(2)?.to_vec(),
        });
    }
    Some(out)
}

/// A SEQUENCE OF PA-DATA, written.
#[cfg(test)]
pub(super) fn pa_seq(pa: &[PaData]) -> Vec<u8> {
    let mut w = Writer::new();
    w.sequence(|w| {
        for p in pa {
            w.sequence(|w| {
                add_int(w, 1, p.typ);
                add_octets(w, 2, &p.value);
            });
        }
    });
    w.into_vec()
}

/// An ETYPE-INFO2-ENTRY: an encryption type, its salt and its string-to-key iterations (0 for
/// the default).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(super) struct EtypeInfo {
    pub(super) etype: i32,
    pub(super) salt: Option<String>,
    pub(super) iterations: u32,
}

/// An ETYPE-INFO2.
pub(super) fn read_etype_info2(b: &[u8]) -> Option<Vec<EtypeInfo>> {
    let mut seq = Reader::new(b).sequence().ok()?;
    let mut out = Vec::new();
    while !seq.is_empty() {
        let el = seq.read_element(tag::SEQUENCE).ok()?;
        let f = fields(el)?;
        let mut e = EtypeInfo {
            etype: f.i32(0)?,
            salt: f.string(1),
            iterations: 0,
        };
        if let Some(&[a, b, c, d]) = f.octets(2) {
            e.iterations = u32::from_be_bytes([a, b, c, d]);
        }
        out.push(e);
    }
    Some(out)
}

/// A KRB-ERROR.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct KdcError {
    /// Its error code.
    pub code: i64,
    /// Its e-text.
    pub text: String,
    /// The realm of the server that answered it.
    pub realm: String,
    /// e-data's METHOD-DATA, when there is.
    pub(super) pa_data: Vec<PaData>,
}

/// The names of the commonest KRB-ERROR codes.
fn err_name(code: i64) -> &'static str {
    match code {
        6 => "KDC_ERR_C_PRINCIPAL_UNKNOWN (the client is not in the KDC's database)",
        7 => "KDC_ERR_S_PRINCIPAL_UNKNOWN (no such service principal: check the SPN)",
        14 => "KDC_ERR_ETYPE_NOSUPP (no AES key for the principal)",
        18 => "KDC_ERR_CLIENT_REVOKED",
        23 => "KDC_ERR_KEY_EXPIRED (the password has expired)",
        24 => "KDC_ERR_PREAUTH_FAILED (a wrong password or key)",
        25 => "KDC_ERR_PREAUTH_REQUIRED",
        31 => "KRB_AP_ERR_BAD_INTEGRITY",
        32 => "KRB_AP_ERR_TKT_EXPIRED",
        37 => "KRB_AP_ERR_SKEW (the clocks differ by more than the KDC allows)",
        41 => "KRB_AP_ERR_MODIFIED",
        68 => "KDC_ERR_WRONG_REALM",
        _ => "",
    }
}

impl fmt::Display for KdcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "krb5: the KDC answered error {}", self.code)?;
        let n = err_name(self.code);
        if !n.is_empty() {
            write!(f, ", {n}")?;
        }
        if !self.text.is_empty() {
            write!(f, ": {}", self.text)?;
        }
        Ok(())
    }
}

/// A KRB-ERROR read.
pub(super) fn read_error(b: &[u8]) -> Result<KdcError, Error> {
    let f = app(b, APP_KRB_ERROR)?;
    let code = f.int(6).ok_or_else(|| Error::msg(ERR_MALFORMED))?;
    Ok(KdcError {
        code,
        text: f.string(11).unwrap_or_default(),
        realm: f.string(9).unwrap_or_default(),
        pa_data: f.octets(12).and_then(read_pa_data).unwrap_or_default(),
    })
}

/// A message's application tag, `None` when it has none.
pub(super) fn tag_of(b: &[u8]) -> Option<u8> {
    let &t = b.first()?;
    (t & 0xe0 == 0x60).then_some(t & 0x1f)
}
