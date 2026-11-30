//! TDS packets (fit's `packet.go`): an 8-byte header, then a part of a message.

use super::{Error, malformed};

/// A SQL batch.
pub const PKT_SQL_BATCH: u8 = 0x01;
/// An RPC request.
pub const PKT_RPC: u8 = 0x03;
/// The server's answer.
pub const PKT_REPLY: u8 = 0x04;
/// An attention: cancel the request under way.
pub const PKT_ATTENTION: u8 = 0x06;
/// BULK LOAD's rows.
pub const PKT_BULK: u8 = 0x07;
/// LOGIN7.
pub const PKT_LOGIN7: u8 = 0x10;
/// SSPI's next token.
pub const PKT_SSPI: u8 = 0x11;
/// PRELOGIN, and TLS's handshake inside TDS 7.x.
pub const PKT_PRELOGIN: u8 = 0x12;

/// A packet header's length.
pub const HEADER_LEN: usize = 8;
/// The status bit of a message's last packet.
pub const STATUS_EOM: u8 = 0x01;
/// The packet size the client asks for; the server may set another, from 512 to 32767 bytes.
pub const DEFAULT_PACKET_SIZE: usize = 4096;
/// The largest packet size.
pub const MAX_PACKET_SIZE: usize = 32767;
/// The smallest packet size.
pub const MIN_PACKET_SIZE: usize = 512;

/// A packet's header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    /// The packet's type, one of the `PKT_` constants.
    pub ty: u8,
    /// The status bits; [`STATUS_EOM`] for a message's last.
    pub status: u8,
    /// The packet's length, its header included.
    pub length: u16,
    /// The server's process id.
    pub spid: u16,
    /// The packet's number within its message, from 1, wrapping.
    pub packet_id: u8,
    /// Unused.
    pub window: u8,
}

impl Header {
    /// Whether it is its message's last packet.
    #[must_use]
    pub fn eom(&self) -> bool {
        self.status & STATUS_EOM != 0
    }

    /// The header's bytes.
    #[must_use]
    pub fn bytes(&self) -> [u8; HEADER_LEN] {
        let [l0, l1] = self.length.to_be_bytes();
        let [s0, s1] = self.spid.to_be_bytes();
        [
            self.ty,
            self.status,
            l0,
            l1,
            s0,
            s1,
            self.packet_id,
            self.window,
        ]
    }
}

/// A packet read: its header and its part of the message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Packet<'a> {
    /// The header.
    pub header: Header,
    /// The part of the message it carries.
    pub body: &'a [u8],
}

impl Packet<'_> {
    /// The bytes it took, its header's included.
    #[must_use]
    pub fn size(&self) -> usize {
        usize::from(self.header.length)
    }
}

/// The packet `buf` begins with.
///
/// # Errors
///
/// [`Error::NeedMore`] when `buf` ends inside it, [`Error::Malformed`] for a length shorter
/// than a header.
pub fn next_packet(buf: &[u8]) -> Result<Packet<'_>, Error> {
    let h: [u8; HEADER_LEN] = buf
        .get(..HEADER_LEN)
        .and_then(|b| b.try_into().ok())
        .ok_or(Error::NeedMore { need: HEADER_LEN })?;
    let [ty, status, l0, l1, s0, s1, packet_id, window] = h;
    let length = u16::from_be_bytes([l0, l1]);
    let n = usize::from(length);
    if n < HEADER_LEN {
        return Err(malformed(format!(
            "a packet of {n} bytes, less than its header"
        )));
    }
    let body = buf.get(HEADER_LEN..n).ok_or(Error::NeedMore { need: n })?;
    Ok(Packet {
        header: Header {
            ty,
            status,
            length,
            spid: u16::from_be_bytes([s0, s1]),
            packet_id,
            window,
        },
        body,
    })
}

/// An attention packet: a header alone, the message's last.
#[must_use]
pub fn attention() -> [u8; HEADER_LEN] {
    Header {
        ty: PKT_ATTENTION,
        status: STATUS_EOM,
        length: 8,
        spid: 0,
        packet_id: 1,
        window: 0,
    }
    .bytes()
}

/// Writes a message as packets of the connection's size, each before the last as it fills
/// (fit's `msgWriter`, without its connection: the packets go to the caller's buffer).
#[derive(Debug, Clone)]
pub struct MessageWriter {
    ty: u8,
    size: usize,
    buf: Vec<u8>,
    id: u8,
}

impl MessageWriter {
    /// A message of type `ty` in packets of `packet_size` bytes, held to 512 to 32767.
    #[must_use]
    pub fn new(ty: u8, packet_size: usize) -> MessageWriter {
        let size = packet_size.clamp(MIN_PACKET_SIZE, MAX_PACKET_SIZE);
        let mut buf = Vec::with_capacity(size);
        buf.extend_from_slice(&[0; HEADER_LEN]);
        MessageWriter {
            ty,
            size,
            buf,
            id: 1,
        }
    }

    /// `p` added to the message; the packets that fill are appended to `out`.
    pub fn write(&mut self, mut p: &[u8], out: &mut Vec<u8>) {
        while !p.is_empty() {
            let room = self.size.saturating_sub(self.buf.len());
            if room == 0 {
                self.flush(false, out);
                continue;
            }
            let (now, rest) = p.split_at(room.min(p.len()));
            self.buf.extend_from_slice(now);
            p = rest;
        }
    }

    /// The message's last packet, appended to `out`; the writer starts the next message.
    pub fn finish(&mut self, out: &mut Vec<u8>) {
        self.flush(true, out);
        self.id = 1;
    }

    fn flush(&mut self, eom: bool, out: &mut Vec<u8>) {
        let h = Header {
            ty: self.ty,
            status: if eom { STATUS_EOM } else { 0 },
            length: u16::try_from(self.buf.len()).unwrap_or(u16::MAX),
            spid: 0,
            packet_id: self.id,
            window: 0,
        };
        if let Some(head) = self.buf.get_mut(..HEADER_LEN) {
            head.copy_from_slice(&h.bytes());
        }
        out.extend_from_slice(&self.buf);
        self.buf.truncate(HEADER_LEN);
        self.id = self.id.wrapping_add(1);
    }
}

/// A whole message as packets of `packet_size`.
#[must_use]
pub fn message(ty: u8, payload: &[u8], packet_size: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len().saturating_add(HEADER_LEN));
    let mut w = MessageWriter::new(ty, packet_size);
    w.write(payload, &mut out);
    w.finish(&mut out);
    out
}
