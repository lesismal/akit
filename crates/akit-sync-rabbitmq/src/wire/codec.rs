//! AMQP 0-9-1's frames, methods, field tables and content headers (fit's `codec.go`).

use std::collections::BTreeMap;

use akit_sync::Time;

/// A method frame.
pub(crate) const FRAME_METHOD: u8 = 1;
/// A content header frame.
pub(crate) const FRAME_HEADER: u8 = 2;
/// A content body frame.
pub(crate) const FRAME_BODY: u8 = 3;
/// A heartbeat frame.
pub(crate) const FRAME_HEARTBEAT: u8 = 8;
/// The octet that ends every frame.
pub(crate) const FRAME_END: u8 = 0xCE;
/// A frame's header and end octet, which `frame_max` counts.
pub(crate) const FRAME_OVERHEAD: usize = 8;

const fn id(class: u32, method: u32) -> u32 {
    (class << 16) | method
}

pub(crate) const CONNECTION_START: u32 = id(10, 10);
pub(crate) const CONNECTION_START_OK: u32 = id(10, 11);
pub(crate) const CONNECTION_SECURE: u32 = id(10, 20);
pub(crate) const CONNECTION_TUNE: u32 = id(10, 30);
pub(crate) const CONNECTION_TUNE_OK: u32 = id(10, 31);
pub(crate) const CONNECTION_OPEN: u32 = id(10, 40);
pub(crate) const CONNECTION_OPEN_OK: u32 = id(10, 41);
pub(crate) const CONNECTION_CLOSE: u32 = id(10, 50);
pub(crate) const CONNECTION_CLOSE_OK: u32 = id(10, 51);
pub(crate) const CONNECTION_BLOCKED: u32 = id(10, 60);
pub(crate) const CONNECTION_UNBLOCKED: u32 = id(10, 61);
pub(crate) const CHANNEL_OPEN: u32 = id(20, 10);
pub(crate) const CHANNEL_OPEN_OK: u32 = id(20, 11);
pub(crate) const CHANNEL_FLOW: u32 = id(20, 20);
pub(crate) const CHANNEL_FLOW_OK: u32 = id(20, 21);
pub(crate) const CHANNEL_CLOSE: u32 = id(20, 40);
pub(crate) const CHANNEL_CLOSE_OK: u32 = id(20, 41);
pub(crate) const QUEUE_DECLARE: u32 = id(50, 10);
pub(crate) const QUEUE_DECLARE_OK: u32 = id(50, 11);
pub(crate) const BASIC_QOS: u32 = id(60, 10);
pub(crate) const BASIC_QOS_OK: u32 = id(60, 11);
pub(crate) const BASIC_CONSUME: u32 = id(60, 20);
pub(crate) const BASIC_CONSUME_OK: u32 = id(60, 21);
pub(crate) const BASIC_CANCEL: u32 = id(60, 30);
pub(crate) const BASIC_PUBLISH: u32 = id(60, 40);
pub(crate) const BASIC_RETURN: u32 = id(60, 50);
pub(crate) const BASIC_DELIVER: u32 = id(60, 60);
pub(crate) const BASIC_ACK: u32 = id(60, 80);
pub(crate) const BASIC_NACK: u32 = id(60, 120);
pub(crate) const CONFIRM_SELECT: u32 = id(85, 10);
pub(crate) const CONFIRM_SELECT_OK: u32 = id(85, 11);

const CLASS_BASIC: u16 = 60;

/// A frame the protocol does not allow.
pub(crate) const BAD_FRAME: &str = "amqp: a malformed frame";

/// One frame read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Frame {
    pub(crate) typ: u8,
    pub(crate) channel: u16,
    pub(crate) payload: Vec<u8>,
}

/// A frame at the start of `buf` of at most `max` bytes, its header and end octet counted as
/// `frame_max` counts them, and the bytes it took; `None` while it is not all there.
///
/// # Errors
///
/// A frame larger than `max`, or one that does not end with the frame end.
pub(crate) fn parse_frame(buf: &[u8], max: usize) -> Result<Option<(Frame, usize)>, String> {
    let Some(&[typ, c0, c1, s0, s1, s2, s3]) = buf.first_chunk::<7>() else {
        return Ok(None);
    };
    let size = usize::try_from(u32::from_be_bytes([s0, s1, s2, s3])).unwrap_or(usize::MAX);
    if size.saturating_add(FRAME_OVERHEAD) > max {
        return Err(format!(
            "amqp: a frame of {} bytes, more than the {max} agreed",
            size.saturating_add(FRAME_OVERHEAD)
        ));
    }
    let total = size.saturating_add(FRAME_OVERHEAD);
    let Some(all) = buf.get(..total) else {
        return Ok(None);
    };
    if all.last() != Some(&FRAME_END) {
        return Err(BAD_FRAME.to_owned());
    }
    let payload = all
        .get(7..total.saturating_sub(1))
        .unwrap_or_default()
        .to_vec();
    Ok(Some((
        Frame {
            typ,
            channel: u16::from_be_bytes([c0, c1]),
            payload,
        },
        total,
    )))
}

/// Appends a frame of `payload`.
pub(crate) fn append_frame(dst: &mut Vec<u8>, typ: u8, channel: u16, payload: &[u8]) {
    dst.push(typ);
    dst.extend_from_slice(&channel.to_be_bytes());
    dst.extend_from_slice(
        &u32::try_from(payload.len())
            .unwrap_or(u32::MAX)
            .to_be_bytes(),
    );
    dst.extend_from_slice(payload);
    dst.push(FRAME_END);
}

/// A field table: headers, a server's properties, arguments; its fields in name order.
pub type Table = BTreeMap<String, FieldValue>;

/// A field table's value, as RabbitMQ reads and writes them.
#[derive(Debug, Clone, PartialEq)]
pub enum FieldValue {
    /// `V`.
    Void,
    /// `t`.
    Bool(bool),
    /// `b`.
    I8(i8),
    /// `B`.
    U8(u8),
    /// `s`.
    I16(i16),
    /// `u`.
    U16(u16),
    /// `I`.
    I32(i32),
    /// `i`.
    U32(u32),
    /// `l`.
    I64(i64),
    /// `f`.
    F32(f32),
    /// `d`.
    F64(f64),
    /// `D`: `value / 10^scale`.
    Decimal {
        /// The digits after the point.
        scale: u8,
        /// The value.
        value: i32,
    },
    /// `S`.
    Str(String),
    /// `x`.
    Bytes(Vec<u8>),
    /// `T`: seconds since 1970.
    Timestamp(i64),
    /// `F`.
    Table(Table),
    /// `A`.
    Array(Vec<FieldValue>),
}

/// How deep tables and arrays nest in what is read.
const MAX_DEPTH: usize = 16;

/// Builds a method's or a header's payload.
#[derive(Debug, Default, Clone)]
pub(crate) struct Enc(pub(crate) Vec<u8>);

impl Enc {
    pub(crate) fn method(id: u32) -> Enc {
        Enc(id.to_be_bytes().to_vec())
    }

    pub(crate) fn u8(mut self, v: u8) -> Enc {
        self.0.push(v);
        self
    }

    pub(crate) fn u16(mut self, v: u16) -> Enc {
        self.0.extend_from_slice(&v.to_be_bytes());
        self
    }

    pub(crate) fn u32(mut self, v: u32) -> Enc {
        self.0.extend_from_slice(&v.to_be_bytes());
        self
    }

    pub(crate) fn u64(mut self, v: u64) -> Enc {
        self.0.extend_from_slice(&v.to_be_bytes());
        self
    }

    /// A short string, cut at 255 bytes: callers check the lengths that matter.
    pub(crate) fn short(mut self, s: &str) -> Enc {
        let b = s.as_bytes();
        let b = b.get(..b.len().min(255)).unwrap_or_default();
        self.0.push(u8::try_from(b.len()).unwrap_or(255));
        self.0.extend_from_slice(b);
        self
    }

    pub(crate) fn long(self, b: &[u8]) -> Enc {
        let mut e = self.u32(u32::try_from(b.len()).unwrap_or(u32::MAX));
        e.0.extend_from_slice(b);
        e
    }

    /// Flags packed into an octet, the first the lowest bit.
    pub(crate) fn bits(self, flags: &[bool]) -> Enc {
        let mut b = 0u8;
        for (i, f) in flags.iter().enumerate() {
            if *f {
                b |= 1 << i;
            }
        }
        self.u8(b)
    }

    pub(crate) fn table(mut self, t: &Table) -> Enc {
        let at = self.0.len();
        self = self.u32(0);
        for (k, v) in t {
            self = self.short(k).value(v);
        }
        let n = u32::try_from(self.0.len().saturating_sub(at).saturating_sub(4)).unwrap_or(0);
        if let Some(s) = self.0.get_mut(at..at.saturating_add(4)) {
            s.copy_from_slice(&n.to_be_bytes());
        }
        self
    }

    fn value(self, v: &FieldValue) -> Enc {
        match v {
            FieldValue::Void => self.u8(b'V'),
            FieldValue::Bool(b) => self.u8(b't').bits(&[*b]),
            FieldValue::I8(n) => self.u8(b'b').u8(n.to_be_bytes()[0]),
            FieldValue::U8(n) => self.u8(b'B').u8(*n),
            FieldValue::I16(n) => self.u8(b's').u16(u16::from_be_bytes(n.to_be_bytes())),
            FieldValue::U16(n) => self.u8(b'u').u16(*n),
            FieldValue::I32(n) => self.u8(b'I').u32(u32::from_be_bytes(n.to_be_bytes())),
            FieldValue::U32(n) => self.u8(b'i').u32(*n),
            FieldValue::I64(n) => self.u8(b'l').u64(u64::from_be_bytes(n.to_be_bytes())),
            FieldValue::F32(f) => self.u8(b'f').u32(f.to_bits()),
            FieldValue::F64(f) => self.u8(b'd').u64(f.to_bits()),
            FieldValue::Decimal { scale, value } => self
                .u8(b'D')
                .u8(*scale)
                .u32(u32::from_be_bytes(value.to_be_bytes())),
            FieldValue::Str(s) => self.u8(b'S').long(s.as_bytes()),
            FieldValue::Bytes(b) => self.u8(b'x').long(b),
            FieldValue::Timestamp(t) => self.u8(b'T').u64(u64::from_be_bytes(t.to_be_bytes())),
            FieldValue::Table(t) => self.u8(b'F').table(t),
            FieldValue::Array(a) => {
                let mut e = self.u8(b'A');
                let at = e.0.len();
                e = e.u32(0);
                for x in a {
                    e = e.value(x);
                }
                let n = u32::try_from(e.0.len().saturating_sub(at).saturating_sub(4)).unwrap_or(0);
                if let Some(s) = e.0.get_mut(at..at.saturating_add(4)) {
                    s.copy_from_slice(&n.to_be_bytes());
                }
                e
            }
        }
    }
}

/// Reads a payload; the first error sticks, and reads after it are zero.
#[derive(Debug)]
pub(crate) struct Dec<'a> {
    b: &'a [u8],
    pub(crate) err: Option<String>,
}

impl<'a> Dec<'a> {
    pub(crate) fn new(b: &'a [u8]) -> Dec<'a> {
        Dec { b, err: None }
    }

    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        if self.err.is_some() {
            return None;
        }
        match (self.b.get(..n), self.b.get(n..)) {
            (Some(v), Some(rest)) => {
                self.b = rest;
                Some(v)
            }
            _ => {
                self.err = Some(BAD_FRAME.to_owned());
                self.b = &[];
                None
            }
        }
    }

    pub(crate) fn u8(&mut self) -> u8 {
        self.take(1).and_then(|b| b.first().copied()).unwrap_or(0)
    }

    pub(crate) fn u16(&mut self) -> u16 {
        self.take(2)
            .and_then(|b| b.try_into().ok())
            .map_or(0, u16::from_be_bytes)
    }

    pub(crate) fn u32(&mut self) -> u32 {
        self.take(4)
            .and_then(|b| b.try_into().ok())
            .map_or(0, u32::from_be_bytes)
    }

    pub(crate) fn u64(&mut self) -> u64 {
        self.take(8)
            .and_then(|b| b.try_into().ok())
            .map_or(0, u64::from_be_bytes)
    }

    pub(crate) fn short(&mut self) -> String {
        let n = usize::from(self.u8());
        String::from_utf8_lossy(self.take(n).unwrap_or_default()).into_owned()
    }

    pub(crate) fn long_bytes(&mut self) -> Vec<u8> {
        let n = usize::try_from(self.u32()).unwrap_or(usize::MAX);
        self.take(n).unwrap_or_default().to_vec()
    }

    pub(crate) fn long(&mut self) -> String {
        String::from_utf8_lossy(&self.long_bytes()).into_owned()
    }

    pub(crate) fn table(&mut self, depth: usize) -> Table {
        let n = usize::try_from(self.u32()).unwrap_or(usize::MAX);
        let Some(body) = self.take(n) else {
            return Table::new();
        };
        if depth > MAX_DEPTH {
            self.err = Some(BAD_FRAME.to_owned());
            return Table::new();
        }
        let mut d = Dec::new(body);
        let mut t = Table::new();
        while !d.b.is_empty() && d.err.is_none() {
            let k = d.short();
            let v = d.value(depth);
            t.insert(k, v);
        }
        if d.err.is_some() {
            self.err = d.err;
        }
        t
    }

    fn value(&mut self, depth: usize) -> FieldValue {
        let typ = self.u8();
        match typ {
            b't' => FieldValue::Bool(self.u8() != 0),
            b'b' => FieldValue::I8(i8::from_be_bytes([self.u8()])),
            b'B' => FieldValue::U8(self.u8()),
            b's' => FieldValue::I16(i16::from_be_bytes(self.u16().to_be_bytes())),
            b'u' => FieldValue::U16(self.u16()),
            b'I' => FieldValue::I32(i32::from_be_bytes(self.u32().to_be_bytes())),
            b'i' => FieldValue::U32(self.u32()),
            b'l' => FieldValue::I64(i64::from_be_bytes(self.u64().to_be_bytes())),
            b'f' => FieldValue::F32(f32::from_bits(self.u32())),
            b'd' => FieldValue::F64(f64::from_bits(self.u64())),
            b'D' => {
                let scale = self.u8();
                let value = i32::from_be_bytes(self.u32().to_be_bytes());
                FieldValue::Decimal { scale, value }
            }
            b'S' => FieldValue::Str(self.long()),
            b'x' => FieldValue::Bytes(self.long_bytes()),
            b'T' => FieldValue::Timestamp(i64::from_be_bytes(self.u64().to_be_bytes())),
            b'F' => FieldValue::Table(self.table(depth.saturating_add(1))),
            b'A' => {
                let n = usize::try_from(self.u32()).unwrap_or(usize::MAX);
                let Some(body) = self.take(n) else {
                    return FieldValue::Void;
                };
                if depth.saturating_add(1) > MAX_DEPTH {
                    self.err = Some(BAD_FRAME.to_owned());
                    return FieldValue::Void;
                }
                let mut d = Dec::new(body);
                let mut a = Vec::new();
                while !d.b.is_empty() && d.err.is_none() {
                    a.push(d.value(depth.saturating_add(1)));
                }
                if d.err.is_some() {
                    self.err = d.err;
                }
                FieldValue::Array(a)
            }
            b'V' => FieldValue::Void,
            other => {
                if self.err.is_none() {
                    self.err = Some(format!(
                        "amqp: a field of unknown type {:?}",
                        char::from(other)
                    ));
                }
                FieldValue::Void
            }
        }
    }
}

/// A message's basic properties.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Properties {
    /// `content_type`.
    pub content_type: String,
    /// `content_encoding`.
    pub content_encoding: String,
    /// The headers; `None` when the message has none.
    pub headers: Option<Table>,
    /// 2 for a persistent message, 1 or 0 otherwise.
    pub delivery_mode: u8,
    /// `priority`.
    pub priority: u8,
    /// `correlation_id`.
    pub correlation_id: String,
    /// `reply_to`.
    pub reply_to: String,
    /// `expiration`.
    pub expiration: String,
    /// `message_id`.
    pub message_id: String,
    /// `timestamp`, seconds since 1970; `None` when unset.
    pub timestamp: Option<i64>,
    /// `type`.
    pub typ: String,
    /// `user_id`.
    pub user_id: String,
    /// `app_id`.
    pub app_id: String,
}

const FLAG_CONTENT_TYPE: u16 = 1 << 15;
const FLAG_CONTENT_ENCODING: u16 = 1 << 14;
const FLAG_HEADERS: u16 = 1 << 13;
const FLAG_DELIVERY_MODE: u16 = 1 << 12;
const FLAG_PRIORITY: u16 = 1 << 11;
const FLAG_CORRELATION_ID: u16 = 1 << 10;
const FLAG_REPLY_TO: u16 = 1 << 9;
const FLAG_EXPIRATION: u16 = 1 << 8;
const FLAG_MESSAGE_ID: u16 = 1 << 7;
const FLAG_TIMESTAMP: u16 = 1 << 6;
const FLAG_TYPE: u16 = 1 << 5;
const FLAG_USER_ID: u16 = 1 << 4;
const FLAG_APP_ID: u16 = 1 << 3;
const FLAG_CLUSTER_ID: u16 = 1 << 2;

impl Properties {
    /// The content header of a message of `size` bytes.
    pub(crate) fn header(&self, size: u64) -> Vec<u8> {
        let mut flags = 0u16;
        let mut e = Enc::default().u16(CLASS_BASIC).u16(0).u64(size).u16(0);
        let mut s = |e: Enc, flag: u16, v: &str| -> Enc {
            if v.is_empty() {
                e
            } else {
                flags |= flag;
                e.short(v)
            }
        };
        e = s(e, FLAG_CONTENT_TYPE, &self.content_type);
        e = s(e, FLAG_CONTENT_ENCODING, &self.content_encoding);
        if let Some(h) = &self.headers {
            flags |= FLAG_HEADERS;
            e = e.table(h);
        }
        if self.delivery_mode != 0 {
            flags |= FLAG_DELIVERY_MODE;
            e = e.u8(self.delivery_mode);
        }
        if self.priority != 0 {
            flags |= FLAG_PRIORITY;
            e = e.u8(self.priority);
        }
        let mut s = |e: Enc, flag: u16, v: &str| -> Enc {
            if v.is_empty() {
                e
            } else {
                flags |= flag;
                e.short(v)
            }
        };
        e = s(e, FLAG_CORRELATION_ID, &self.correlation_id);
        e = s(e, FLAG_REPLY_TO, &self.reply_to);
        e = s(e, FLAG_EXPIRATION, &self.expiration);
        e = s(e, FLAG_MESSAGE_ID, &self.message_id);
        if let Some(t) = self.timestamp {
            flags |= FLAG_TIMESTAMP;
            e = e.u64(u64::from_be_bytes(t.to_be_bytes()));
        }
        let mut s = |e: Enc, flag: u16, v: &str| -> Enc {
            if v.is_empty() {
                e
            } else {
                flags |= flag;
                e.short(v)
            }
        };
        e = s(e, FLAG_TYPE, &self.typ);
        e = s(e, FLAG_USER_ID, &self.user_id);
        e = s(e, FLAG_APP_ID, &self.app_id);
        let mut b = e.0;
        if let Some(f) = b.get_mut(12..14) {
            f.copy_from_slice(&flags.to_be_bytes());
        }
        b
    }

    /// The timestamp as a [`Time`].
    #[must_use]
    pub fn time(&self) -> Option<Time> {
        self.timestamp.map(|s| Time::utc(s, 0))
    }
}

/// A content header: the body's size and the properties.
///
/// # Errors
///
/// A malformed header, or one of another class than basic.
pub(crate) fn read_header(b: &[u8]) -> Result<(u64, Properties), String> {
    let mut d = Dec::new(b);
    let class = d.u16();
    d.u16(); // weight
    let size = d.u64();
    let flags = d.u16();
    let mut p = Properties::default();
    if flags & 1 != 0 {
        // A continuation of the flags: not in 0-9-1's basic class.
        return Err(BAD_FRAME.to_owned());
    }
    let str = |d: &mut Dec<'_>, flag: u16| -> String {
        if flags & flag != 0 {
            d.short()
        } else {
            String::new()
        }
    };
    p.content_type = str(&mut d, FLAG_CONTENT_TYPE);
    p.content_encoding = str(&mut d, FLAG_CONTENT_ENCODING);
    if flags & FLAG_HEADERS != 0 {
        p.headers = Some(d.table(0));
    }
    if flags & FLAG_DELIVERY_MODE != 0 {
        p.delivery_mode = d.u8();
    }
    if flags & FLAG_PRIORITY != 0 {
        p.priority = d.u8();
    }
    p.correlation_id = str(&mut d, FLAG_CORRELATION_ID);
    p.reply_to = str(&mut d, FLAG_REPLY_TO);
    p.expiration = str(&mut d, FLAG_EXPIRATION);
    p.message_id = str(&mut d, FLAG_MESSAGE_ID);
    if flags & FLAG_TIMESTAMP != 0 {
        p.timestamp = Some(i64::from_be_bytes(d.u64().to_be_bytes()));
    }
    p.typ = str(&mut d, FLAG_TYPE);
    p.user_id = str(&mut d, FLAG_USER_ID);
    p.app_id = str(&mut d, FLAG_APP_ID);
    let _cluster = str(&mut d, FLAG_CLUSTER_ID);
    if let Some(e) = d.err {
        return Err(e);
    }
    if class != CLASS_BASIC {
        return Err(BAD_FRAME.to_owned());
    }
    Ok((size, p))
}
