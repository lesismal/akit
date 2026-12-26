//! A hub a node or proxy links to (fit's `tunnel/internal/uplink`): `pool_size` links, each
//! dialing the hub's first endpoint not disabled and falling back to the next, registering (with a
//! token: a challenge first; with the shared password: a MAC), checking the hub's proof before it
//! serves anything the hub sends, and dialing again `retry_interval` after a failure or a loss. One
//! link measures the round trip to the hub every `ping_interval`.
//!
//! Every step is a callback: a dial's on akio's DNS and engine, a call's answer on the link's I/O
//! thread, a retry and a ping on akio's timer thread. Nothing waits.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

use akit_config::roles::{TunnelProtocol, TunnelUplink, parse_endpoint};
use akit_roles::linktoken::Secret;

use crate::crypt::Coder;
use crate::link::{CallError, ConnWire, Link, LinkHandler, Router};
use crate::msg::{self, Info, RegisterReq, RegisterRsp, Stats, method};

/// What a role tells its uplinks of: what to register as, and what to do once registered.
pub trait Owner: Send + Sync + 'static {
    /// What the role registers as.
    fn info(&self) -> Info;
    /// A link to the hub is registered and proven.
    fn registered(&self, _u: &Arc<Uplink>, _l: &Arc<Link>, _first: bool) {}
    /// What a ping tells the hub besides the round trip: a node's services' connects.
    fn ping_extra(&self) -> String {
        String::new()
    }
    /// The hub's answer to a ping.
    fn pong(&self, _u: &Arc<Uplink>, _body: &[u8]) {}
}

/// The state of an uplink, as the pages show it.
pub const STATE_CONNECTING: &str = "connecting";
/// Registered on at least one link.
pub const STATE_REGISTERED: &str = "registered";
/// The last dial or registration failed.
pub const STATE_FAILED: &str = "failed";

struct LinkSlot {
    link: Arc<Link>,
    reg: Option<RegisterRsp>,
    addr: String,
    preferred: String,
}

struct UpState {
    /// The links, by ID: each with the hub's answer once registered, the address it dialed, and
    /// its assigned preferred endpoint (empty when using `pool_size`).
    links: HashMap<u64, LinkSlot>,
    state: &'static str,
    last_err: String,
    hub: String,
    rtt: Stats,
    /// Milliseconds since 1970 of when a link registered while none was; 0 before.
    since: i64,
}

/// A hub a role links to.
pub struct Uplink {
    /// The hub's name here.
    pub name: String,
    /// Its config.
    pub cfg: TunnelUplink,
    engine: Arc<akio::Engine>,
    router: Arc<dyn Router>,
    owner: Weak<dyn Owner>,
    coder: Option<Coder>,
    token: Option<Secret>,
    /// The TLS of `tls://` endpoints, made when the uplink is (on the control thread: it reads
    /// `ca_file`).
    tls: Option<akio::tls::ClientConfig>,
    /// The TLS of `quic://` endpoints, which `quic_insecure` may leave unchecked.
    quic: Option<akio::tls::ClientConfig>,
    /// The TLS of `wss://` endpoints: the `tls://` check, ALPN `http/1.1`.
    wss: Option<akio::tls::ClientConfig>,
    /// The TLS of `h2://` endpoints: the `tls://` check, ALPN `h2`.
    h2: Option<akio::tls::ClientConfig>,
    proven: Arc<Mutex<HashSet<u64>>>,
    st: Mutex<UpState>,
    seq: AtomicU32,
    stopped: AtomicBool,
    pinging: AtomicBool,
}

impl std::fmt::Debug for Uplink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Uplink")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

fn lock(m: &Mutex<UpState>) -> MutexGuard<'_, UpState> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The addresses a link dials, in order: the endpoints not disabled.
#[must_use]
pub fn dials(cfg: &TunnelUplink) -> Vec<String> {
    cfg.endpoints
        .iter()
        .filter(|e| !e.disabled && !e.address.is_empty())
        .map(|e| e.address.clone())
        .collect()
}

/// The preferred endpoint address for each link slot in the uplink's pool (fit's `assignments`):
/// when any endpoint sets `links`, each enabled non-empty endpoint's address repeated `e.links`
/// times; otherwise `cfg.pool()` empty strings (meaning try all enabled endpoints in order).
#[must_use]
pub fn assignments(cfg: &TunnelUplink) -> Vec<String> {
    if !cfg.per_endpoint() {
        return vec![String::new(); cfg.pool()];
    }
    let mut out = Vec::with_capacity(cfg.pool_total());
    for e in &cfg.endpoints {
        if e.disabled || e.address.is_empty() || e.links == 0 {
            continue;
        }
        for _ in 0..e.links {
            out.push(e.address.clone());
        }
    }
    out
}

/// The order of endpoints a link slot with `preferred` dials (fit's `dialOrder`): when
/// `cfg.per_endpoint()` is true, `preferred` first followed by other enabled endpoints with
/// `links > 0` (endpoints with `links == 0` are never dialed, even as fallback); otherwise
/// [`dials`].
#[must_use]
pub fn dial_order(cfg: &TunnelUplink, preferred: &str) -> Vec<String> {
    if !cfg.per_endpoint() {
        return dials(cfg);
    }
    let mut out = Vec::new();
    let has_pref = !preferred.is_empty()
        && cfg
            .endpoints
            .iter()
            .any(|e| !e.disabled && e.links > 0 && e.address == preferred);
    if has_pref {
        out.push(preferred.to_owned());
    }
    for e in &cfg.endpoints {
        if e.disabled || e.address.is_empty() || e.links == 0 {
            continue;
        }
        if has_pref && e.address == preferred {
            continue;
        }
        out.push(e.address.clone());
    }
    out
}

impl Uplink {
    /// An uplink of `cfg`, its links served by `router` and marked in `proven` once the hub has
    /// proven itself on them. Nothing dials until [`Uplink::start`].
    ///
    /// # Errors
    ///
    /// A token that does not parse.
    pub fn new(
        engine: Arc<akio::Engine>,
        cfg: &TunnelUplink,
        router: Arc<dyn Router>,
        owner: Weak<dyn Owner>,
        proven: Arc<Mutex<HashSet<u64>>>,
    ) -> Result<Arc<Uplink>, String> {
        let token = if cfg.token.is_empty() {
            None
        } else {
            Some(Secret::parse(&cfg.token).map_err(|e| format!("token: {e}"))?)
        };
        let coder = Coder::new(&cfg.body_password).map(|c| match &token {
            Some(t) => Coder::token(
                t.id(),
                &akit_roles::linktoken::body_key(&t.stored()),
                &cfg.body_password,
            )
            .dialer(),
            None => c.dialer(),
        });
        let check = crate::tls::Check::of(&cfg.pin, &cfg.ca_file, false);
        let needs_tls = dials(cfg)
            .iter()
            .any(|a| parse_endpoint(a).is_some_and(|e| e.protocol == TunnelProtocol::Tls));
        let tls = if needs_tls {
            Some(crate::tls::client_config(&check)?)
        } else {
            None
        };
        let needs_wss = dials(cfg)
            .iter()
            .any(|a| parse_endpoint(a).is_some_and(|e| e.protocol == TunnelProtocol::Wss));
        let wss = if needs_wss {
            Some(crate::tls::client_config_alpn(&check, crate::ws::ALPN)?)
        } else {
            None
        };
        let needs_h2 = dials(cfg)
            .iter()
            .any(|a| parse_endpoint(a).is_some_and(|e| e.protocol == TunnelProtocol::H2));
        let h2 = if needs_h2 {
            Some(crate::tls::client_config_alpn(&check, crate::h2::ALPN)?)
        } else {
            None
        };
        let needs_quic = dials(cfg)
            .iter()
            .any(|a| parse_endpoint(a).is_some_and(|e| e.protocol == TunnelProtocol::Quic));
        let quic = if needs_quic {
            let check = crate::tls::Check::of(&cfg.pin, &cfg.ca_file, cfg.quic_insecure);
            Some(crate::tls::client_config(&check)?)
        } else {
            None
        };
        Ok(Arc::new(Uplink {
            name: cfg.hub_name().to_owned(),
            cfg: cfg.clone(),
            engine,
            router,
            owner,
            coder,
            token,
            tls,
            quic,
            wss,
            h2,
            proven,
            st: Mutex::new(UpState {
                links: HashMap::new(),
                state: STATE_CONNECTING,
                last_err: String::new(),
                hub: String::new(),
                rtt: Stats::default(),
                since: 0,
            }),
            seq: AtomicU32::new(0),
            stopped: AtomicBool::new(false),
            pinging: AtomicBool::new(false),
        }))
    }

    /// Starts the pool's links and the pings.
    pub fn start(self: &Arc<Self>) {
        for preferred in assignments(&self.cfg) {
            self.keep(preferred, 0);
        }
        self.schedule_ping();
    }

    /// Stops: no more dials; every link closed.
    pub fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        let links: Vec<Arc<Link>> = lock(&self.st)
            .links
            .values()
            .map(|s| Arc::clone(&s.link))
            .collect();
        for l in links {
            l.close();
        }
    }

    /// Whether it is stopped.
    #[must_use]
    pub fn stopped(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }

    fn fail(&self, msg: &str) {
        let mut st = lock(&self.st);
        if !self.stopped() && st.links.values().all(|s| s.reg.is_none()) {
            st.state = STATE_FAILED;
            msg.clone_into(&mut st.last_err);
        }
    }

    /// The hub kicked this side (fit's `fail(..., true)`): the state says so, whatever links
    /// are still registered, until a link registers again.
    pub fn kicked(&self, why: &str) {
        let mut st = lock(&self.st);
        if !self.stopped() {
            st.state = STATE_FAILED;
            st.last_err = format!("kicked by the hub: {why}");
        }
    }

    /// Dials the endpoint at `at` among the link's dial order, falling back to the next; once
    /// every one has failed, waits `retry_interval` and starts over from `preferred`.
    fn keep(self: &Arc<Self>, preferred: String, at: usize) {
        if self.stopped() {
            return;
        }
        let ds = dial_order(&self.cfg, &preferred);
        let Some(addr) = ds.get(at).cloned() else {
            if ds.is_empty() {
                self.fail("no address to dial");
            }
            self.retry(preferred);
            return;
        };
        let Some(ep) = parse_endpoint(&addr) else {
            self.fail(&format!("{addr}: not an address to dial"));
            self.keep(preferred, at.saturating_add(1));
            return;
        };
        let me = Arc::clone(self);
        let me2 = Arc::clone(self);
        let mut he = akio::dns::HappyEyeballs::default();
        he.connect_timeout = self.cfg.dial();
        let router = Arc::clone(&self.router);
        let coder = self.coder.clone();
        let url = addr.clone();
        let dialed_addr = addr.clone();
        let pref_ok = preferred.clone();
        let pref_err = preferred;
        let on_error = move |e: std::io::Error| {
            me2.fail(&format!("{addr}: {e}"));
            me2.keep(pref_err, at.saturating_add(1));
        };
        match ep.protocol {
            TunnelProtocol::Tcp => he.connect(
                &self.engine,
                &ep.host,
                ep.port,
                akio::fn_acceptor(move |c: &akio::Conn<LinkHandler>| {
                    let l = Link::new(
                        Arc::new(ConnWire::new(c)),
                        Arc::clone(&router),
                        coder.clone(),
                    );
                    me.dialed(&l, &dialed_addr, pref_ok.clone());
                    LinkHandler(Some(l))
                }),
                on_error,
            ),
            TunnelProtocol::Tls => {
                let Some(cfg) = self.tls.clone() else {
                    return on_error(std::io::Error::other("no TLS configured"));
                };
                // The link starts at once: what it sends waits for the handshake, which checks
                // the hub's certificate (its pin too) first.
                let inner = akio::fn_acceptor(move |c: &akio::Conn<LinkHandler>| {
                    let l = Link::new(
                        Arc::new(ConnWire::new(c)),
                        Arc::clone(&router),
                        coder.clone(),
                    );
                    me.dialed(&l, &dialed_addr, pref_ok.clone());
                    LinkHandler(Some(l))
                });
                match akio::tls::Tls::client(cfg, &ep.host, inner) {
                    Ok(acceptor) => he.connect(&self.engine, &ep.host, ep.port, acceptor, on_error),
                    Err(e) => on_error(e),
                }
            }
            TunnelProtocol::Quic => {
                let Some(cfg) = self.quic.clone() else {
                    return on_error(std::io::Error::other("no TLS configured"));
                };
                crate::quic::dial(
                    &self.engine,
                    &ep.host,
                    ep.port,
                    &cfg,
                    self.cfg.dial(),
                    router,
                    coder,
                    Box::new(move |r| match r {
                        Ok(l) => me.dialed(&l, &dialed_addr, pref_ok),
                        Err(e) => on_error(std::io::Error::other(e)),
                    }),
                );
            }
            TunnelProtocol::Kcp => {
                crate::kcp::dial(
                    &self.engine,
                    &ep.host,
                    ep.port,
                    router,
                    coder,
                    Box::new(move |r| match r {
                        Ok(l) => me.dialed(&l, &dialed_addr, pref_ok),
                        Err(e) => on_error(std::io::Error::other(e)),
                    }),
                );
            }
            TunnelProtocol::Ws | TunnelProtocol::Wss => {
                let tls = if ep.protocol == TunnelProtocol::Wss {
                    let Some(cfg) = self.wss.clone() else {
                        return on_error(std::io::Error::other("no TLS configured"));
                    };
                    Some(cfg)
                } else {
                    None
                };
                let opts = crate::ws::dial_options(tls, self.cfg.dial());
                let open: crate::ws::Open = Box::new(move |ws| {
                    let l = Link::new(
                        Arc::new(crate::ws::WsWire::new(ws)),
                        Arc::clone(&router),
                        coder.clone(),
                    );
                    me.dialed(&l, &dialed_addr, pref_ok);
                    Some(l)
                });
                akio_http::ws::client::dial(
                    &self.engine,
                    &url,
                    &opts,
                    crate::ws::WsLink::new(open),
                    move |e| on_error(std::io::Error::other(e.to_string())),
                );
            }
            TunnelProtocol::H2 | TunnelProtocol::H2c => {
                let tls = if ep.protocol == TunnelProtocol::H2 {
                    let Some(cfg) = self.h2.clone() else {
                        return on_error(std::io::Error::other("no TLS configured"));
                    };
                    Some(cfg)
                } else {
                    None
                };
                crate::h2::dial(
                    &self.engine,
                    &ep.host,
                    ep.port,
                    &ep.path,
                    tls,
                    self.cfg.dial(),
                    router,
                    coder,
                    Box::new(move |r| match r {
                        Ok(l) => me.dialed(&l, &dialed_addr, pref_ok),
                        Err(e) => on_error(std::io::Error::other(e)),
                    }),
                );
            }
        }
    }

    fn retry(self: &Arc<Self>, preferred: String) {
        if self.stopped() {
            return;
        }
        let weak = Arc::downgrade(self);
        let _ = akio::timer::after_send(self.cfg.retry(), move || {
            if let Some(u) = weak.upgrade() {
                u.keep(preferred, 0);
            }
        });
    }

    fn dialed(self: &Arc<Self>, l: &Arc<Link>, addr: &str, preferred: String) {
        if self.stopped() {
            l.close();
            return;
        }
        lock(&self.st).links.insert(
            l.id,
            LinkSlot {
                link: Arc::clone(l),
                reg: None,
                addr: addr.to_owned(),
                preferred,
            },
        );
        let Some(owner) = self.owner.upgrade() else {
            l.close();
            return;
        };
        let mut req = RegisterReq {
            info: owner.info(),
            ..RegisterReq::default()
        };
        match &self.token {
            Some(sec) => {
                let own = akit_roles::linktoken::nonce().unwrap_or([0; 32]);
                let body = msg::Obj::new()
                    .str("token", sec.id())
                    .str("nonce", &akit_roles::linktoken::hex(&own))
                    .end();
                let me = Arc::clone(self);
                let l2 = Arc::clone(l);
                let sec = sec.clone();
                l.call(
                    method::CHALLENGE,
                    body.as_bytes(),
                    self.cfg.call(),
                    None,
                    Box::new(move |r| {
                        let hub = match r {
                            Ok(b) => msg::parse(&b)
                                .and_then(|v| msg::decode_nonce(&msg::get_str(&v, "nonce"))),
                            Err(CallError::Remote(e))
                                if e.contains("register first") || e.contains("no method") =>
                            {
                                me.fail(&format!(
                                    "tunnel: the hub runs a fit without link tokens, older than this side's {}; upgrade it, or register with its password until then",
                                    msg::version()
                                ));
                                l2.close();
                                return;
                            }
                            Err(e) => {
                                me.fail(&format!("challenge: {e}"));
                                l2.close();
                                return;
                            }
                        };
                        let Some(hub) = hub else {
                            me.fail("tunnel: a challenge's nonce is 32 bytes in hex");
                            l2.close();
                            return;
                        };
                        msg::prove_token(&mut req, &sec, &own, &hub);
                        let check_req = req.clone();
                        me.register(
                            &l2,
                            req,
                            Box::new(move |rsp| {
                                if msg::check_token_proof(&check_req, rsp, &sec, &own, &hub) {
                                    Ok(())
                                } else {
                                    Err("tunnel: the hub did not prove it issued the token: it is not the hub, or the token is not its".to_owned())
                                }
                            }),
                        );
                    }),
                );
            }
            None => {
                msg::sign(&mut req, &self.cfg.password);
                let check_req = req.clone();
                let pw = self.cfg.password.clone();
                self.register(
                    l,
                    req,
                    Box::new(move |rsp| msg::check_proof(&check_req, rsp, &pw)),
                );
            }
        }
    }

    #[allow(clippy::type_complexity)]
    fn register(
        self: &Arc<Self>,
        l: &Arc<Link>,
        req: RegisterReq,
        check: Box<dyn FnOnce(&RegisterRsp) -> Result<(), String> + Send>,
    ) {
        let proven = Arc::clone(&self.proven);
        let lid = l.id;
        let me = Arc::clone(self);
        let l2 = Arc::clone(l);
        l.call(
            method::REGISTER,
            req.json().as_bytes(),
            self.cfg.call(),
            Some(Box::new(move |body: &[u8]| {
                let rsp = msg::parse(body)
                    .map(|v| RegisterRsp::from(&v))
                    .ok_or("tunnel: the hub's answer is not JSON")?;
                check(&rsp)?;
                proven
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .insert(lid);
                Ok(())
            })),
            Box::new(move |r| match r {
                Ok(body) => {
                    let rsp = msg::parse(&body)
                        .map(|v| RegisterRsp::from(&v))
                        .unwrap_or_default();
                    me.registered(&l2, rsp);
                }
                Err(e) => {
                    me.fail(&format!("register: {e}"));
                    akit_observe::warn!(Tunnel, "hub {}: registering failed: {e}", me.name);
                    l2.close();
                }
            }),
        );
    }

    fn registered(self: &Arc<Self>, l: &Arc<Link>, rsp: RegisterRsp) {
        let first = {
            let mut st = lock(&self.st);
            if self.stopped() || !st.links.contains_key(&l.id) {
                drop(st);
                l.close();
                return;
            }
            let first = st.links.values().all(|s| s.reg.is_none());
            if let Some(e) = st.links.get_mut(&l.id) {
                e.reg = Some(rsp.clone());
            }
            st.state = STATE_REGISTERED;
            st.last_err.clear();
            rsp.hub.clone_into(&mut st.hub);
            if first {
                st.rtt = Stats::default();
                st.since = crate::end::now_ms();
            }
            first
        };
        akit_observe::debug!(
            Tunnel,
            "hub {}: registered with {:?} as peer {}, link {} in place {}",
            self.name,
            rsp.hub,
            rsp.peer,
            rsp.conn,
            rsp.index
        );
        if let Some(o) = self.owner.upgrade() {
            o.registered(self, l, first);
        }
    }

    /// A link of the uplink closed: forgotten, and dialed again after `retry_interval`.
    /// Returns whether it was the uplink's.
    pub fn lost(self: &Arc<Self>, l: &Arc<Link>) -> bool {
        let removed = {
            let mut st = lock(&self.st);
            let removed = st.links.remove(&l.id);
            if removed.is_some()
                && st.links.values().all(|s| s.reg.is_none())
                && st.state == STATE_REGISTERED
            {
                st.state = STATE_CONNECTING;
            }
            removed
        };
        self.proven
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&l.id);
        if let Some(slot) = removed {
            self.retry(slot.preferred);
            true
        } else {
            false
        }
    }

    /// Whether `l` is one of the uplink's links.
    #[must_use]
    pub fn owns(&self, l: &Link) -> bool {
        lock(&self.st).links.contains_key(&l.id)
    }

    /// The registered links, with the hub's numbers of them.
    #[must_use]
    pub fn registered_links(&self) -> Vec<(Arc<Link>, RegisterRsp)> {
        lock(&self.st)
            .links
            .values()
            .filter_map(|s| s.reg.clone().map(|r| (Arc::clone(&s.link), r)))
            .collect()
    }

    /// The uplink as the pages show it (fit's `uplink.Status`), carrying `tunnels`: its
    /// state, its registered links by their places, its round trip and its settings, the
    /// passwords only as whether they are set.
    #[must_use]
    pub fn status_json(&self, tunnels: usize) -> String {
        let cfg = &self.cfg;
        let st = lock(&self.st);
        let mut links: Vec<(i64, u32, String)> = st
            .links
            .values()
            .filter_map(|s| s.reg.as_ref().map(|r| (r.index, r.peer, s.addr.clone())))
            .collect();
        links.sort_by_key(|(place, _, _)| *place);
        let mut addr = dials(cfg).into_iter().next().unwrap_or_default();
        let mut peer_id = 0;
        if let Some((_, peer, a)) = links.first() {
            peer_id = *peer;
            addr.clone_from(a);
        }
        let scheme = |a: &str| a.split_once("://").map_or("tcp", |(s, _)| s).to_owned();
        let mut protos: Vec<(String, usize)> = Vec::new();
        let mut conns_by_addr: HashMap<&str, usize> = HashMap::new();
        for (_, _, a) in &links {
            let p = scheme(a);
            match protos.iter_mut().find(|(q, _)| *q == p) {
                Some((_, n)) => *n = n.saturating_add(1),
                None => protos.push((p, 1)),
            }
            let c = conns_by_addr.entry(a.as_str()).or_insert(0);
            *c = c.saturating_add(1);
        }
        protos.sort();
        let mut protos_obj = msg::Obj::new();
        for (p, n) in &protos {
            protos_obj = protos_obj.num(p, n);
        }
        let since = if st.since == 0 {
            // fit's zero time, which its JSON does not leave out.
            "0001-01-01T00:00:00Z".to_owned()
        } else {
            crate::end::rfc3339_ms(st.since)
        };
        msg::Obj::new()
            .str("name", &self.name)
            .str("addr", &addr)
            .str("state", st.state)
            .str_omit("error", &st.last_err)
            .str_omit("hub", &st.hub)
            .num_omit("peer_id", i64::from(peer_id))
            .str("since", &since)
            .num("tunnels", tunnels)
            .raw("rtt", &st.rtt.json())
            .bool("body_encrypted", !cfg.body_password.is_empty())
            .num("pool_size", cfg.pool_total())
            .num("pool", links.len())
            .raw(
                "places",
                &msg::array(&links, |(place, _, _)| place.to_string()),
            )
            .raw(
                "links",
                &msg::array(&links, |(place, _, a)| {
                    msg::Obj::new()
                        .num("place", place)
                        .str("proto", &scheme(a))
                        .str("addr", a)
                        .end()
                }),
            )
            .raw("protos", &protos_obj.end())
            .raw(
                "endpoints",
                &msg::array(&cfg.endpoints, |e| {
                    let conns = conns_by_addr.get(e.address.as_str()).copied().unwrap_or(0);
                    msg::Obj::new()
                        .str("protocol", &scheme(&e.address))
                        .str("address", &e.address)
                        .bool("enabled", !e.disabled)
                        .num_omit("links", i64::try_from(e.links).unwrap_or(0))
                        .num_omit("conns", i64::try_from(conns).unwrap_or(0))
                        .end()
                }),
            )
            .str_omit("pin", &cfg.pin)
            .str_omit("ca_file", &cfg.ca_file)
            .bool_omit("quic_insecure", cfg.quic_insecure)
            .bool("has_password", !cfg.password.is_empty())
            .bool("has_body_password", !cfg.body_password.is_empty())
            .str_omit("token_id", self.token.as_ref().map_or("", Secret::id))
            .end()
    }

    /// Whether at least one link is registered.
    #[must_use]
    pub fn is_registered(&self) -> bool {
        lock(&self.st).links.values().any(|s| s.reg.is_some())
    }

    /// The next sequence of a tunnel this side opens.
    pub fn next_seq(&self) -> u32 {
        self.seq.fetch_add(1, Ordering::Relaxed).wrapping_add(1)
    }

    /// The round trips to the hub.
    #[must_use]
    pub fn rtt(&self) -> Stats {
        lock(&self.st).rtt
    }

    /// The state, the last error and the hub's name.
    #[must_use]
    pub fn status(&self) -> (&'static str, String, String) {
        let st = lock(&self.st);
        (st.state, st.last_err.clone(), st.hub.clone())
    }

    fn schedule_ping(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        let _ = akio::timer::after_send(self.cfg.ping(), move || {
            if let Some(u) = weak.upgrade() {
                if u.stopped() {
                    return;
                }
                u.ping();
                u.schedule_ping();
            }
        });
    }

    /// Measures the round trip to the hub on one registered link.
    pub fn ping(self: &Arc<Self>) {
        let Some((l, _)) = self.registered_links().into_iter().next() else {
            return;
        };
        if self.pinging.swap(true, Ordering::SeqCst) {
            return;
        }
        let extra = self
            .owner
            .upgrade()
            .map(|o| o.ping_extra())
            .unwrap_or_default();
        let mut body = msg::Obj::new().raw("rtt", &self.rtt().json());
        if !extra.is_empty() {
            body = body.raw("serviceRtt", &extra);
        }
        let start = Instant::now();
        let me = Arc::clone(self);
        l.call(
            method::PING,
            body.end().as_bytes(),
            self.cfg.ping_wait(),
            None,
            Box::new(move |r| {
                me.pinging.store(false, Ordering::SeqCst);
                match r {
                    Ok(b) => {
                        let ms = start.elapsed().as_secs_f64() * 1000.0;
                        lock(&me.st).rtt.add((ms * 1000.0).round() / 1000.0);
                        if let Some(o) = me.owner.upgrade() {
                            o.pong(&me, &b);
                        }
                    }
                    Err(_) => lock(&me.st).rtt.lost(),
                }
            }),
        );
    }
}

/// How long until `d` from now, for timers that take a duration.
#[must_use]
pub fn clamp(d: Duration) -> Duration {
    d.max(Duration::from_millis(10))
}

#[cfg(test)]
mod tests {
    use super::*;
    use akit_config::roles::TunnelEndpoint;

    fn ep(address: &str, links: usize, disabled: bool) -> TunnelEndpoint {
        TunnelEndpoint {
            address: address.to_owned(),
            links,
            disabled,
        }
    }

    #[test]
    fn assignments_and_dial_order_default_pool() {
        let cfg = TunnelUplink {
            endpoints: vec![
                ep("h2://hub:7443/tunnel", 0, false),
                ep("kcp://hub:7003", 0, true),
                ep("127.0.0.1:7000", 0, false),
            ],
            pool_size: 3,
            ..TunnelUplink::default()
        };
        assert!(!cfg.per_endpoint());
        assert_eq!(cfg.pool_total(), 3);
        assert_eq!(assignments(&cfg), vec!["", "", ""]);
        assert_eq!(
            dial_order(&cfg, ""),
            vec!["h2://hub:7443/tunnel", "127.0.0.1:7000"]
        );
    }

    #[test]
    fn assignments_and_dial_order_per_endpoint() {
        let cfg = TunnelUplink {
            endpoints: vec![
                ep("h2://hub:7443/tunnel", 2, false),
                ep("kcp://hub:7003", 1, false),
                ep("127.0.0.1:7000", 0, false),
                ep("wss://hub:7444/tunnel", 3, true),
            ],
            pool_size: 0,
            ..TunnelUplink::default()
        };
        assert!(cfg.per_endpoint());
        assert_eq!(cfg.pool_total(), 3);
        assert_eq!(
            assignments(&cfg),
            vec![
                "h2://hub:7443/tunnel",
                "h2://hub:7443/tunnel",
                "kcp://hub:7003",
            ]
        );
        // Preferred first, then other enabled endpoints with links > 0; links == 0 never dialed.
        assert_eq!(
            dial_order(&cfg, "kcp://hub:7003"),
            vec!["kcp://hub:7003", "h2://hub:7443/tunnel"]
        );
        assert_eq!(
            dial_order(&cfg, "h2://hub:7443/tunnel"),
            vec!["h2://hub:7443/tunnel", "kcp://hub:7003"]
        );
    }
}
