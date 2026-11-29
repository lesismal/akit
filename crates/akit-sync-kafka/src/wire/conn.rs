//! A connection to a broker (fit's `conn.go`): `akit-sync-net`'s stream on the role's engine, TCP
//! or TLS, its versions read with `ApiVersions` and its SASL session made when it opens.
//!
//! fit writes many requests on a connection at once and reads their responses on a goroutine of
//! the connection's; here a connection belongs to one call at a time (the client holds its lock
//! from the request's write to its response's read), and a call to several brokers writes every
//! broker's request before it reads the first response, so the brokers work in parallel without
//! a thread of their own (rule 1). A broker works one request of a connection at a time anyway,
//! which is why fetches, which wait on the broker, have connections of their own.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use akit_sync::Ctx;
use akit_sync_net::{Dial, Limits, Net, NetError, Stream};

use super::encoding::{Decoder, Encoder};
use super::errors::{Code, Error};
use super::sasl::{self, Sasl};

pub(crate) const API_PRODUCE: i16 = 0;
pub(crate) const API_FETCH: i16 = 1;
pub(crate) const API_LIST_OFFSETS: i16 = 2;
pub(crate) const API_METADATA: i16 = 3;
pub(crate) const API_SASL_HANDSHAKE: i16 = 17;
pub(crate) const API_API_VERSIONS: i16 = 18;
pub(crate) const API_CREATE_TOPICS: i16 = 19;
pub(crate) const API_DELETE_TOPICS: i16 = 20;
pub(crate) const API_SASL_AUTHENTICATE: i16 = 36;

/// The versions this client can encode, all below their APIs' first flexible versions, which
/// Kafka 3.x, 4.x and Redpanda all accept.
pub(crate) fn api_range(api: i16) -> (i16, i16) {
    match api {
        API_PRODUCE => (3, 8),
        API_FETCH => (4, 11),
        API_LIST_OFFSETS => (1, 5),
        API_METADATA => (1, 8),
        API_SASL_HANDSHAKE | API_SASL_AUTHENTICATE => (1, 1),
        API_CREATE_TOPICS => (2, 4),
        API_DELETE_TOPICS => (1, 3),
        _ => (0, 0),
    }
}

pub(crate) fn api_name(api: i16) -> &'static str {
    match api {
        API_PRODUCE => "Produce",
        API_FETCH => "Fetch",
        API_LIST_OFFSETS => "ListOffsets",
        API_METADATA => "Metadata",
        API_SASL_HANDSHAKE => "SaslHandshake",
        API_API_VERSIONS => "ApiVersions",
        API_CREATE_TOPICS => "CreateTopics",
        API_DELETE_TOPICS => "DeleteTopics",
        API_SASL_AUTHENTICATE => "SaslAuthenticate",
        _ => "?",
    }
}

/// How the client's connections are made and bounded.
#[derive(Clone)]
pub(crate) struct ConnConfig {
    pub(crate) net: Net,
    pub(crate) tls: Option<akio::tls::ClientConfig>,
    pub(crate) server_name: String,
    pub(crate) client_id: String,
    pub(crate) sasl: Option<Sasl>,
    pub(crate) dial_timeout: Duration,
    pub(crate) request_timeout: Duration,
    pub(crate) max_response_bytes: usize,
}

/// One connection to a broker.
pub(crate) struct BrokerConn {
    pub(crate) addr: String,
    stream: Stream,
    client_id: String,
    max_resp: usize,
    /// The broker's versions, from `ApiVersions`.
    versions: HashMap<i16, (i16, i16)>,
    /// The SASL session's end.
    expires: Option<Instant>,
    corr: i32,
    /// The correlation IDs of the requests written and not yet answered, in order.
    pending: Vec<i32>,
}

impl std::fmt::Debug for BrokerConn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BrokerConn")
            .field("addr", &self.addr)
            .finish_non_exhaustive()
    }
}

pub(crate) fn net_err(addr: &str, e: NetError) -> Error {
    match e {
        NetError::Stopped => Error::Stopped,
        NetError::Timeout => Error::conn(addr, "i/o timeout"),
        NetError::Broken(why) => Error::conn(addr, why),
        // The client never interrupts a wait: a response it lost breaks the connection.
        NetError::Interrupted => Error::conn(addr, "the wait was interrupted"),
    }
}

/// A response's frame at the start of `buf`: its correlation ID and body, and the bytes taken.
type Frame = (i32, Vec<u8>);

fn frame(buf: &[u8], max: usize) -> Result<Option<(Frame, usize)>, String> {
    let Some(h) = buf.get(..4) else {
        return Ok(None);
    };
    let size = i32::from_be_bytes(h.try_into().unwrap_or([0; 4]));
    let Ok(size) = usize::try_from(size) else {
        return Err(format!("response of {size} bytes (limit {max})"));
    };
    if size < 4 || size > max {
        return Err(format!("response of {size} bytes (limit {max})"));
    }
    let Some(body) = buf.get(4..4usize.saturating_add(size)) else {
        return Ok(None);
    };
    let corr = i32::from_be_bytes(
        body.get(..4)
            .and_then(|c| c.try_into().ok())
            .unwrap_or([0; 4]),
    );
    Ok(Some((
        (corr, body.get(4..).unwrap_or_default().to_vec()),
        size.saturating_add(4),
    )))
}

impl BrokerConn {
    /// Connects to `addr`, reads its versions and authenticates, within the dial timeout.
    pub(crate) fn dial(cfg: &ConnConfig, addr: &str, ctx: &Ctx) -> Result<BrokerConn, Error> {
        let deadline = after(cfg.dial_timeout);
        let d = Dial {
            address: addr.to_owned(),
            tls: cfg.tls.clone(),
            server_name: cfg.server_name.clone(),
            connect_timeout: cfg.dial_timeout,
            limits: Limits {
                max_inbox: cfg.max_response_bytes.saturating_add(16 << 20),
                ..Limits::default()
            },
        };
        let stream = Stream::dial(&cfg.net, &d, ctx, deadline).map_err(|e| net_err(addr, e))?;
        let mut bc = BrokerConn {
            addr: addr.to_owned(),
            stream,
            client_id: cfg.client_id.clone(),
            max_resp: cfg.max_response_bytes,
            versions: HashMap::new(),
            expires: None,
            corr: 0,
            pending: Vec::new(),
        };
        bc.handshake(cfg, ctx, deadline.max(after(cfg.request_timeout)))?;
        Ok(bc)
    }

    fn handshake(&mut self, cfg: &ConnConfig, ctx: &Ctx, deadline: Instant) -> Result<(), Error> {
        let resp = self.round_trip(ctx, deadline, API_API_VERSIONS, 0, &[])?;
        let mut d = Decoder::new(&resp);
        let code = d.int16();
        let n = d.array_len();
        for _ in 0..n {
            let k = d.int16();
            let lo = d.int16();
            let hi = d.int16();
            self.versions.insert(k, (lo, hi));
        }
        d.check("ApiVersions")
            .map_err(|e| Error::conn(&self.addr, e))?;
        if code != 0 {
            return Err(Error::Msg(
                format!("kafka: broker {}: ApiVersions", self.addr),
                Code(code),
            ));
        }
        if let Some(s) = &cfg.sasl {
            self.authenticate(s, ctx, deadline)?;
        }
        Ok(())
    }

    fn authenticate(&mut self, s: &Sasl, ctx: &Ctx, deadline: Instant) -> Result<(), Error> {
        let mut e = Encoder::default();
        e.string(&s.mechanism);
        let resp = self.round_trip(ctx, deadline, API_SASL_HANDSHAKE, 1, &e.b)?;
        let mut d = Decoder::new(&resp);
        let code = d.int16();
        let n = d.array_len();
        let mechs: Vec<String> = (0..n).map(|_| d.string()).collect();
        d.check("SaslHandshake")
            .map_err(|e| Error::conn(&self.addr, e))?;
        if code != 0 {
            return Err(Error::Msg(
                format!(
                    "kafka: broker {}: SASL {} (it offers {})",
                    self.addr,
                    s.mechanism,
                    mechs.join(", ")
                ),
                Code(code),
            ));
        }
        let mech = s.mechanism.clone();
        let mut exchange = |msg: &[u8]| -> Result<Vec<u8>, Error> {
            let v = self.version(API_SASL_AUTHENTICATE)?;
            let mut e = Encoder::default();
            e.bytes(Some(msg));
            let resp = self.round_trip(ctx, deadline, API_SASL_AUTHENTICATE, v, &e.b)?;
            let mut d = Decoder::new(&resp);
            let code = d.int16();
            let emsg = d.nullable_string();
            let out = d.bytes().map(<[u8]>::to_vec).unwrap_or_default();
            let lifetime = d.int64();
            d.check("SaslAuthenticate")
                .map_err(|e| Error::conn(&self.addr, e))?;
            if code != 0 {
                return Err(Error::Msg(
                    match emsg.filter(|m| !m.is_empty()) {
                        Some(m) => format!("kafka: broker {}: SASL {mech}: {m}", self.addr),
                        None => format!("kafka: broker {}: SASL {mech}", self.addr),
                    },
                    Code(code),
                ));
            }
            if lifetime > 0 {
                // Connect again a little before the broker ends the session.
                let ms = u64::try_from(lifetime).unwrap_or(0).saturating_mul(9) / 10;
                self.expires = Instant::now().checked_add(Duration::from_millis(ms));
            }
            Ok(out)
        };
        sasl::authenticate(s, &mut exchange)
    }

    /// The highest version of `api` both sides speak.
    pub(crate) fn version(&self, api: i16) -> Result<i16, Error> {
        let (lo, hi) = api_range(api);
        let theirs = self.versions.get(&api).copied();
        let v = theirs.map_or(-1, |(_, th)| hi.min(th));
        match theirs {
            Some((tl, _)) if v >= lo && v >= tl => Ok(v),
            _ => {
                let (tl, th) = theirs.unwrap_or((-1, -1));
                Err(Error::Msg(
                    format!(
                        "kafka: broker {} does not speak {} {lo} to {hi} (it speaks {tl} to {th})",
                        self.addr,
                        api_name(api)
                    ),
                    Code::UNSUPPORTED_VERSION,
                ))
            }
        }
    }

    /// Whether the connection is open and its SASL session, if any, has time left.
    pub(crate) fn usable(&self) -> bool {
        self.stream.broken().is_none() && self.expires.is_none_or(|e| Instant::now() < e)
    }

    /// Writes a request; with `expect`, its response is to be read with [`recv`](Self::recv). A
    /// Produce with no acknowledgements has no response.
    pub(crate) fn send(
        &mut self,
        api: i16,
        version: i16,
        body: &[u8],
        expect: bool,
    ) -> Result<(), Error> {
        self.corr = self.corr.wrapping_add(1);
        let mut e = Encoder {
            b: Vec::with_capacity(
                14usize
                    .saturating_add(self.client_id.len())
                    .saturating_add(body.len()),
            ),
        };
        e.int32(0);
        e.int16(api);
        e.int16(version);
        e.int32(self.corr);
        e.string(&self.client_id);
        e.b.extend_from_slice(body);
        let size = i32::try_from(e.b.len().saturating_sub(4)).unwrap_or(i32::MAX);
        if let Some(h) = e.b.get_mut(..4) {
            h.copy_from_slice(&size.to_be_bytes());
        }
        self.stream
            .send_owned(e.b)
            .map_err(|e| net_err(&self.addr, e))?;
        if expect {
            self.pending.push(self.corr);
        }
        Ok(())
    }

    /// Reads the next response, which must answer the oldest request written, until `deadline`:
    /// a broker silent past it breaks the connection.
    pub(crate) fn recv(
        &mut self,
        ctx: &Ctx,
        deadline: Instant,
        api: i16,
    ) -> Result<Vec<u8>, Error> {
        let max = self.max_resp;
        self.stream
            .flush(ctx, deadline)
            .map_err(|e| net_err(&self.addr, e))?;
        let (corr, body) = match self.stream.read(ctx, deadline, |b| frame(b, max)) {
            Ok(f) => f,
            Err(NetError::Timeout) => {
                return Err(Error::conn(
                    &self.addr,
                    format!("no answer to {} in time", api_name(api)),
                ));
            }
            Err(e) => return Err(net_err(&self.addr, e)),
        };
        if self.pending.first() != Some(&corr) {
            self.stream.close();
            return Err(Error::conn(
                &self.addr,
                format!("response to request {corr} out of order"),
            ));
        }
        self.pending.remove(0);
        Ok(body)
    }

    /// One request and its response.
    pub(crate) fn round_trip(
        &mut self,
        ctx: &Ctx,
        deadline: Instant,
        api: i16,
        version: i16,
        body: &[u8],
    ) -> Result<Vec<u8>, Error> {
        self.send(api, version, body, true)?;
        self.recv(ctx, deadline, api)
    }

    pub(crate) fn close(&self) {
        self.stream.close();
    }
}

pub(crate) fn after(d: Duration) -> Instant {
    let now = Instant::now();
    now.checked_add(d).unwrap_or(now)
}
