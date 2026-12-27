//! The `bittorrent.client` role (I152, fit's `bittorrent/role.go`, `state.go`, `api.go`):
//! akio-bittorrent's `Client`, downloading and seeding the torrents kept in `data_dir`.
//!
//! The client runs on the listeners' engine (akio's A283, `ClientConfig::engine`): its TCP listener
//! and UDP socket are added to it, on one port, and removed when the client closes. Its disk reads, writes and hash checks run on its disk pool, never
//! on an I/O thread. The role's own work that touches files runs on the control thread (an
//! apply, which reads the state and makes the client), on the caller's thread (the API: adding,
//! removing, pausing, each change of the list saved at once, as fit's), and on the role's saver
//! thread, which every `save_interval` writes what the client's events left to save: a magnet
//! link's .torrent file once its metadata arrived, a completion, a torrent its seed limit paused.
//! The events themselves only note what happened, under a lock of their own: they may come on an
//! I/O thread, or inside a call of the role's.
//!
//! A reload changes the rates, seed limits, the connection bounds (`max_conns`,
//! `max_conns_per_torrent`, `max_half_open`), `upload_slots` and `disk_queue_bytes` in place
//! (akio's A284, `Client::set_limits`), keeping the peers, and the access (the role's own, then
//! the global one) with `Client::set_filter`, the peers it now refuses closed (`refilter`): a
//! refused peer is closed as it connects over TCP, its uTP ignored, never dialed, and gets no
//! DHT answers. A change of `listen`, `encryption`, `dht`, `pex`, `utp`, `lsd` or `disk_workers`
//! or of `data_dir` makes a new client: the state is saved and the client
//! closed (akio saves each torrent's resume data), and the new one starts from the state of its
//! `data_dir`, resuming without a check. A new client that cannot be made brings the old one back.
//!
//! The RSS auto-download (I159, [`rss`]) polls `rss`'s feeds on threads of the role's own and adds
//! the torrents its rules pick through the same API, its state in `data_dir/rss.json`.

pub mod events;
mod fetch;
pub mod inspect;
mod limits;
mod manage;
mod metrics;
pub(crate) mod pages;
pub mod publish;
pub mod publish_handler;
pub mod rss;
pub(crate) mod state;
pub mod stream;
pub mod temporary;
mod watch;

use std::fmt;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{SyncSender, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use akio_bittorrent::client::{
    AddOptions, Client, ClientConfig, FileStorage, RateLimits, SeedLimits, Torrent, TorrentEvent,
    TorrentStatus,
};
use akio_bittorrent::magnet::Magnet;
use akio_bittorrent::metainfo::{InfoHash, MetaInfo};
use akio_bittorrent::mse::Policy;
use akit_config::Config;
use akit_config::bittorrent::{BitTorrentClient, BitTorrentTorrentLimits, BtEncryption};
use akit_roles::host::{Host, Info, Role};

pub(crate) use fetch::MAX_URL_BYTES;
pub use limits::{ALT_AUTO, ALT_OFF, ALT_ON};
pub(crate) use metrics::STATES;
use state::{Doc, Entry};

/// The role's ID, and its member's path in the config.
pub const ID: &str = "bittorrent.client";

/// The `bittorrent.client` role, for the binary's list of roles.
pub const CLIENT: Info = Info {
    id: ID,
    set: is_set,
    new: new_role,
};

fn is_set(c: &Config) -> bool {
    c.bittorrent.as_ref().is_some_and(|b| b.client.is_some())
}

#[allow(clippy::unnecessary_wraps)]
fn new_role(h: Host) -> Result<Box<dyn Role>, String> {
    Ok(Box::new(ClientRole::new(h, manage::LOOK)))
}

/// The role with a manager that never ticks (an hour): for tests that what follows an event
/// does not wait for the tick.
#[cfg(test)]
pub(crate) const CLIENT_NO_TICK: Info = Info {
    id: ID,
    set: is_set,
    new: |h| Ok(Box::new(ClientRole::new(h, Duration::from_secs(3600)))),
};

fn tracker_key(e: &Arc<akio::Engine>) -> usize {
    crate::tracker::key_of(e)
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The peer ID's prefix: akit's (decision 037; decision row 75), in the Azureus style clients
/// show, then 12 random bytes.
pub const PEER_ID_PREFIX: &[u8; 8] = b"-AK0001-";

/// The public routers the DHT bootstraps from, as fit's client does: resolved off the control
/// thread, only when `dht` is on.
const DHT_ROUTERS: [&str; 3] = [
    "router.bittorrent.com:6881",
    "dht.transmissionbt.com:6881",
    "router.utorrent.com:6881",
];

/// Why an API call was refused, fit's errors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApiError {
    /// The client does not run (fit's `ErrNotRunning`).
    NotRunning,
    /// No such torrent (`ErrNotFound`).
    NotFound,
    /// The torrent is held already, under this ID.
    Exists(String),
    /// `max_torrents` torrents are held already (`ErrTooMany`).
    TooMany,
    /// Bad input (`ErrBadRequest`): why.
    BadRequest(String),
    /// The state could not be written: why.
    Io(String),
    /// As many .torrent files are being downloaded by URL as may be at once (fit's `ErrBusy`).
    Busy,
    /// A .torrent file's URL could not be fetched: why.
    Fetch(String),
    /// What akio cannot do yet, naming the request that asks for it (I157).
    NotSupported(String),
    /// As many event subscribers as allowed listen already (fit's `ErrTooManySubscribers`).
    TooManySubscribers,
    /// As many temporary torrents as `bt_stream` may add are held already (fit's
    /// `ErrTooManyTemporary`, I155).
    TooManyTemporary,
    /// The torrent's data cannot be checked now: a check runs, or it is not in the client
    /// (fit's `ErrCannotCheck`).
    CannotCheck,
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ApiError::NotRunning => f.write_str("bittorrent: the client does not run"),
            ApiError::NotFound => f.write_str("bittorrent: no such torrent"),
            ApiError::Exists(id) => write!(f, "bittorrent: torrent {id} is held already"),
            ApiError::TooMany => f.write_str("bittorrent: max_torrents torrents are held already"),
            ApiError::BadRequest(why) => write!(f, "bittorrent: bad request: {why}"),
            ApiError::Io(why) => write!(f, "bittorrent: {why}"),
            ApiError::Busy => f.write_str(
                "bittorrent: as many .torrent files are being downloaded by URL as may be at once",
            ),
            ApiError::Fetch(why) => write!(f, "bittorrent: {why}"),
            ApiError::NotSupported(why) => write!(f, "bittorrent: {why}"),
            ApiError::TooManySubscribers => f.write_str(
                "bittorrent: as many event subscribers as allowed are listening already",
            ),
            ApiError::TooManyTemporary => f.write_str(
                "bittorrent: max_temporary torrents added by magnet link are held already",
            ),
            ApiError::CannotCheck => {
                f.write_str("bittorrent: the torrent's data cannot be checked now")
            }
        }
    }
}

impl std::error::Error for ApiError {}

/// What to add: a .torrent file's bytes or a magnet link.
#[derive(Debug, Clone)]
pub enum Source {
    /// A .torrent file.
    Torrent(Vec<u8>),
    /// A magnet link.
    Magnet(String),
}

/// How to add it.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct AddRequest {
    /// Added paused.
    pub paused: bool,
    /// Peers to dial, kept with it (at most 128).
    pub peers: Vec<SocketAddr>,
    /// Its category (I153), `""` for none: its directory below.
    pub category: String,
    /// Its own limits (I154), over its category's.
    pub limits: BitTorrentTorrentLimits,
    /// Its files' priorities (akio's A287), fib's 0 (not downloaded) to 7, by their index in
    /// the info dictionary's file list; none downloads every file.
    pub priorities: Vec<i64>,
    /// Downloads its pieces in order (akio's A320, fib's `Sequential`), kept in `torrents.json`.
    pub sequential: bool,
}

/// The most file priorities a magnet link's torrent is added with, before its info tells how
/// many files it has.
const MAX_PRIORITIES: usize = 1 << 16;

/// akio-bittorrent's priority of fib's `p`: 0 skips the file, 1 to 4 (fib's normal) download
/// it rarest first, 5 to 7 before the normal files.
pub(crate) fn file_priority(p: i64) -> akio_bittorrent::client::FilePriority {
    use akio_bittorrent::client::FilePriority;
    match p {
        i64::MIN..=0 => FilePriority::Skip,
        1..=4 => FilePriority::Normal,
        _ => FilePriority::High,
    }
}

/// Checks fib's priorities `p` for a torrent of `files` files, if known.
pub(crate) fn check_priorities(p: &[i64], files: Option<usize>) -> Result<(), ApiError> {
    if let Some(x) = p.iter().find(|x| !(0..=state::MAX_PRIORITY).contains(*x)) {
        return Err(ApiError::BadRequest(format!(
            "a priority is 0 to 7, not {x}"
        )));
    }
    let max = files.unwrap_or(MAX_PRIORITIES);
    if p.len() > max {
        return Err(ApiError::BadRequest(format!(
            "{} priorities for {max} files",
            p.len()
        )));
    }
    Ok(())
}

/// A torrent as the API reports it, fit's `bittorrent.Status` but for what later iterations add
/// (categories, limits, the queue, files).
#[derive(Debug, Clone, PartialEq)]
pub struct Status {
    /// Its ID: its v1 info hash in hex, or its v2 hash cut to 20 bytes.
    pub id: String,
    /// Its name, once known.
    pub name: String,
    /// Its magnet link.
    pub magnet: String,
    /// The directory it downloads into.
    pub dir: String,
    /// `metadata`, `checking`, `downloading`, `seeding`, `paused`, `stopped` or `error`.
    pub state: String,
    /// What went wrong, if anything.
    pub error: String,
    /// Paused by the API or its seed limit.
    pub paused: bool,
    /// It downloads its pieces in order (akio's A320).
    pub sequential: bool,
    /// When it was added, RFC 3339.
    pub added: String,
    /// It has every piece.
    pub complete: bool,
    /// Its size in bytes, once known.
    pub size: u64,
    /// Bytes had.
    pub completed: u64,
    /// `completed` over `size`, 0 to 1.
    pub progress: f64,
    /// Pieces in all and had.
    pub pieces: usize,
    /// Pieces had.
    pub pieces_have: usize,
    /// Payload bytes downloaded and uploaded, earlier sessions in its resume data included.
    pub downloaded: u64,
    /// Payload bytes uploaded.
    pub uploaded: u64,
    /// Connected peers, and those of them that have every piece.
    pub peers: usize,
    /// Connected seeders.
    pub seeders: usize,
    /// Pieces read back and checked when it started: 0 when it resumed without a check.
    pub pieces_checked: u64,
    /// Its category, `""` for none.
    pub category: String,
    /// Why the role holds it paused: `queued` (past `max_active_downloads` or
    /// `max_active_seeds`), `disk` (short of disk space, `error` saying how), or `""`.
    pub held: String,
    /// Its place in the list, which the queue goes by, from 0.
    pub queue_position: usize,
    /// Bytes a second it downloads and uploads, over the manager's last second or more (I157).
    pub download_rate: f64,
    /// Bytes a second it uploads.
    pub upload_rate: f64,
    /// Its v2 info hash in hex, for a v2 or hybrid torrent once known (I157).
    pub info_hash_v2: String,
    /// Its own limits, if it has any (I157).
    pub limits: Option<BitTorrentTorrentLimits>,
    /// What it goes by, its own over its category's, if any.
    pub effective_limits: Option<BitTorrentTorrentLimits>,
    /// `bt_stream` added it on the fly (I155): removed once no stream reads it.
    pub temporary: bool,
}

/// A torrent the role holds.
struct Rec {
    entry: Entry,
    /// Its .torrent, once known.
    mi: Option<MetaInfo>,
    /// Whether `torrents/<id>.torrent` holds it.
    mi_saved: bool,
    torrent: Option<Torrent>,
    err: String,
    /// Why the role holds it paused.
    held: manage::Hold,
    /// What the disk check said.
    hold_msg: String,
    /// Its state when the events last looked (I157): `""` before the first look.
    last_state: String,
    /// What its torrent counted when the metrics last looked: downloaded, uploaded, hash
    /// failures, this session's.
    counted: metrics::Counted,
}

/// What makes a new client when it changes.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ClientKey {
    listen: String,
    encryption: BtEncryption,
    dht: bool,
    pex: bool,
    utp: bool,
    lsd: bool,
    disk_threads: usize,
    data_dir: String,
}

impl ClientKey {
    fn of(c: &BitTorrentClient) -> ClientKey {
        ClientKey {
            listen: c.listen.clone(),
            encryption: c.encryption,
            dht: c.dht_on(),
            pex: c.pex_on(),
            utp: c.utp_on(),
            lsd: c.lsd,
            disk_threads: c.disk_threads(),
            data_dir: c.data_dir.clone(),
        }
    }
}

/// The running client and its torrents.
struct Run {
    key: ClientKey,
    cfg: BitTorrentClient,
    client: Client,
    data_dir: PathBuf,
    downloads: PathBuf,
    recs: Vec<Rec>,
    other: Vec<(String, akit_config::value::Value)>,
    /// `watch_dir`'s looks.
    watch: watch::Watch,
    /// The alternative rates' zone and the API's choice (I154).
    alt: limits::Alt,
    /// The publish entries (I156).
    publish: publish::Publisher,
    /// The role's events (I157).
    hub: Arc<events::Hub>,
    /// Whether the alternative rates held when the events last looked.
    last_alt: Option<bool>,
    /// The access the client's filter asks (I154b), the role's own then the global one.
    policy: Option<Arc<akit_access::Policy>>,
}

impl Rec {
    /// An event of type `kind` about this torrent.
    fn event(&self, kind: &'static str) -> events::Event {
        events::Event {
            kind,
            torrent: self.entry.id.clone(),
            name: self
                .mi
                .as_ref()
                .map_or_else(|| self.entry.name.clone(), |m| m.info.name.clone()),
            category: self.entry.category.clone(),
            ..events::Event::default()
        }
    }
}

/// What a client's event noted for the saver.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Note {
    Metadata,
    Completed,
    SeedLimit,
    Checked,
    /// Its storage failed (I157: an event `error`).
    Error(String),
}

/// The most events noted between two saves; past it, the saver looks at every torrent.
const MAX_NOTES: usize = 4096;

/// What the role, its API and its manager share.
struct Shared {
    run: Mutex<Option<Run>>,
    /// The listeners' engine, which the client runs on (A283) and .torrent URLs are fetched on.
    engine: Arc<akio::Engine>,
    /// The fetches of .torrent URLs under way.
    fetches: std::sync::atomic::AtomicUsize,
    notes: Mutex<Vec<(InfoHash, Note)>>,
    /// Notes were dropped past [`MAX_NOTES`]: every torrent is looked at.
    overflow: AtomicBool,
    /// The manager's channel, which each event noted wakes.
    wake: Mutex<Option<SyncSender<SaverMsg>>>,
    /// How often the manager looks with no event: what has none (the disk's free space,
    /// `watch_dir`, the schedules of `alt_speed`).
    tick: Duration,
    /// The publish entries' states, for `bt_publish` (I156).
    pubs: Mutex<Vec<Arc<Mutex<publish::EntryStatus>>>>,
    /// The role's events (I157).
    events: Arc<events::Hub>,
    /// What the metrics count across clients, and their last look (I157).
    meters: Mutex<metrics::Meters>,
    /// The torrents `bt_stream` reads (I155): how many streams each, and when a temporary one
    /// no stream reads is removed.
    streams: Mutex<Vec<temporary::Streamed>>,
    /// The RSS auto-download (I159).
    rss: Arc<rss::Rss>,
}

impl fmt::Debug for Shared {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Shared").finish_non_exhaustive()
    }
}

/// The role's API: what the console's routes, the tests and (I157) the Admin API call. Cheap to
/// clone. Its calls do file I/O (the state saved): call them off I/O threads.
#[derive(Debug, Clone)]
pub struct ClientApi(Arc<Shared>);

enum SaverMsg {
    /// Look now: a magnet link's metadata came.
    Wake,
    Stop,
}

/// The running `bittorrent.client` role.
pub struct ClientRole {
    host: Host,
    shared: Arc<Shared>,
    saver: Option<(SyncSender<SaverMsg>, std::thread::JoinHandle<()>)>,
    pages: Arc<pages::Pages>,
    stopped: bool,
    /// The access's list files and their SHA-256, which the host watches (I154b).
    files: Vec<(String, [u8; 32])>,
}

impl fmt::Debug for ClientRole {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClientRole")
            .field("id", &self.host.id)
            .finish_non_exhaustive()
    }
}

fn now_rfc3339() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
    akit_roles::linktoken::rfc3339(secs)
}

/// A local address to listen on: `:port` every address, IPv6 and IPv4; `localhost` the loopback
/// one; a host name is not resolved here.
fn listen_addr(a: &str) -> Option<SocketAddr> {
    if let Ok(s) = a.parse() {
        return Some(s);
    }
    let (host, port) = a.rsplit_once(':')?;
    let port: u16 = port.parse().ok()?;
    let ip = match host.trim_start_matches('[').trim_end_matches(']') {
        "" => std::net::IpAddr::V6(std::net::Ipv6Addr::UNSPECIFIED),
        h if h.eq_ignore_ascii_case("localhost") => {
            std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)
        }
        h => h.parse().ok()?,
    };
    Some(SocketAddr::new(ip, port))
}

fn absolute(p: &Path) -> PathBuf {
    std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf())
}

fn rates(c: &BitTorrentClient) -> RateLimits {
    let l = c.limits_or_default();
    let r = |v: u64| (v > 0).then_some(v);
    RateLimits::new(r(l.upload_rate), r(l.download_rate))
}

fn seed_limits(c: &BitTorrentClient) -> SeedLimits {
    let l = c.limits_or_default();
    SeedLimits::new(
        (l.seed_ratio > 0.0).then_some(l.seed_ratio),
        (!l.seed_time.is_zero()).then_some(l.seed_time),
    )
}

fn peer_id() -> [u8; 20] {
    let mut id = [0u8; 20];
    if let Some(d) = id.get_mut(..8) {
        d.copy_from_slice(PEER_ID_PREFIX);
    }
    if let Some(d) = id.get_mut(8..) {
        let _ = akio_crypto::rand::fill_random(d);
    }
    id
}

/// The client's peer filter of `policy` (I154b, akio's A284): a lookup, on I/O threads.
///
/// With `akio-bittorrent` 1.0, `filter: None` refuses non-global addresses (loopback, private and
/// link-local peers and trackers); akit's access policy allows every address when none is
/// configured, so `None` maps to an explicit allow-all filter.
fn filter_of(
    policy: Option<&Arc<akit_access::Policy>>,
) -> Option<akio_bittorrent::client::PeerFilter> {
    match policy {
        Some(p) => {
            let p = Arc::clone(p);
            Some(Arc::new(move |a: &SocketAddr| p.allows(a.ip())))
        }
        None => Some(Arc::new(|_: &SocketAddr| true)),
    }
}

/// The client `cfg` asks for, its events noted into `shared`, its peers filtered by `policy`.
fn make_client(
    cfg: &BitTorrentClient,
    shared: &Arc<Shared>,
    policy: Option<&Arc<akit_access::Policy>>,
) -> Result<Client, String> {
    let listen = listen_addr(&cfg.listen)
        .ok_or_else(|| format!("listen {}: not an address to bind", cfg.listen))?;
    let data_dir = absolute(Path::new(&cfg.data_dir));
    let downloads = absolute(&cfg.downloads());
    for d in [&data_dir, &downloads] {
        std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }
    let l = cfg.limits_or_default();
    let mut c = ClientConfig::default();
    c.listen = listen;
    // The listeners' engine (A283): its I/O threads, its UDP threads for the client's socket.
    c.engine = Some(Arc::clone(&shared.engine));
    c.data_dir = downloads;
    c.peer_id = Some(peer_id());
    c.encryption = match cfg.encryption {
        BtEncryption::Allow => Policy::Disabled,
        BtEncryption::Prefer => Policy::Prefer,
        BtEncryption::Require => Policy::Require,
    };
    c.utp = cfg.utp_on();
    c.dht = cfg.dht_on();
    c.pex = cfg.pex_on();
    c.lsd = cfg.lsd;
    c.upload_slots = l.slots();
    c.max_peers_per_torrent = l.conns_per_torrent();
    c.max_conns = l.conns();
    c.max_half_open = l.half_open();
    c.disk_queue_bytes = cfg.disk_queue();
    c.filter = filter_of(policy);
    c.disk_threads = cfg.disk_threads();
    c.rate_limits = rates(cfg);
    c.seed_limits = seed_limits(cfg);
    c.resume_dir = Some(data_dir.join(state::RESUME_DIR));
    c.resume_interval = cfg.save();
    let weak = Arc::downgrade(shared);
    c.on_event = Some(Arc::new(move |ih: InfoHash, ev: &TorrentEvent| {
        let note = match ev {
            TorrentEvent::MetadataReceived => Note::Metadata,
            TorrentEvent::Completed => Note::Completed,
            TorrentEvent::SeedLimitReached => Note::SeedLimit,
            // A check that ended: the torrent is complete or still downloads.
            TorrentEvent::Checked { .. } => Note::Checked,
            TorrentEvent::Error(e) => Note::Error(e.clone()),
            _ => return,
        };
        if let Some(s) = weak.upgrade() {
            let mut n = lock(&s.notes);
            if n.len() < MAX_NOTES {
                n.push((ih, note));
            } else {
                s.overflow.store(true, Ordering::Relaxed);
            }
            drop(n);
            // The manager looks now, not at its next tick: a completion, a seed limit or a
            // check moves the queue at once, and a magnet link's .torrent is saved. A wake
            // already waiting covers this one.
            if let Some(tx) = lock(&s.wake).as_ref() {
                let _ = tx.try_send(SaverMsg::Wake);
            }
        }
    }));
    let client = Client::new(c).map_err(|e| format!("listen on {}: {e}", cfg.listen))?;
    if cfg.dht_on() {
        // A router's name is resolved on a thread of its own, never the control thread's; the
        // client takes the addresses whenever they come.
        let cl = client.clone();
        let _ = std::thread::Builder::new()
            .name("akit-bt-dht".into())
            .spawn(move || {
                use std::net::ToSocketAddrs;
                let addrs: Vec<SocketAddr> = DHT_ROUTERS
                    .iter()
                    .filter_map(|r| r.to_socket_addrs().ok())
                    .flatten()
                    .collect();
                cl.dht_bootstrap(&addrs);
            });
    }
    Ok(client)
}

/// Starts `rec` in `client`, from its .torrent or its magnet link, into its own directory: a
/// magnet link's storage is made there once its info comes (akio's A286, `AddOptions::dir`).
fn start(client: &Client, rec: &mut Rec, seed: SeedLimits) {
    let mut o = AddOptions::default();
    // Every torrent is added paused: the manager's schedule starts it, so that the queue and
    // the disk check are one place (fit's decision 8 of I198).
    o.paused = true;
    o.peers = rec
        .entry
        .peers
        .iter()
        .filter_map(|p| p.parse().ok())
        .collect();
    o.seed_limits = Some(seed);
    o.dir = Some(PathBuf::from(&rec.entry.dir));
    o.sequential = rec.entry.sequential();
    let added = match &rec.mi {
        Some(mi) => client.add_torrent(mi.clone(), o),
        None if !rec.entry.magnet.is_empty() => client.add_magnet(&rec.entry.magnet, o),
        None => {
            rec.err = "neither its .torrent file nor a magnet link is kept".to_owned();
            return;
        }
    };
    match added {
        Ok(t) => {
            // Its files' priorities: a magnet link's apply once its info comes (A287).
            let p = rec.entry.priorities();
            if !p.is_empty() {
                let p: Vec<_> = p.into_iter().map(file_priority).collect();
                t.set_file_priorities(&p);
            }
            rec.torrent = Some(t);
            rec.err.clear();
        }
        Err(e) => rec.err = e.to_string(),
    }
}

/// The records of `doc`, their .torrent files read from `data_dir`.
fn records(doc: &Doc, data_dir: &Path) -> Vec<Rec> {
    doc.torrents
        .iter()
        .map(|e| {
            let path = state::torrent_path(data_dir, &e.id);
            let (mi, err) = match state::read_bounded(&path, state::MAX_TORRENT_BYTES) {
                Ok(b) => match MetaInfo::parse(&b) {
                    Ok(mi) => (Some(mi), String::new()),
                    Err(err) => (None, format!("{}: {err}", path.display())),
                },
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => (None, String::new()),
                Err(err) => (None, format!("{}: {err}", path.display())),
            };
            Rec {
                mi_saved: mi.is_some(),
                mi,
                entry: e.clone(),
                torrent: None,
                err,
                held: manage::Hold::None,
                hold_msg: String::new(),
                last_state: String::new(),
                counted: metrics::Counted::default(),
            }
        })
        .collect()
}

impl Run {
    fn seed(&self) -> SeedLimits {
        seed_limits(&self.cfg)
    }

    fn doc(&self) -> Doc {
        Doc {
            torrents: self.recs.iter().map(|r| r.entry.clone()).collect(),
            other: self.other.clone(),
        }
    }

    /// Writes `torrents.json`, and the .torrent files not written yet.
    fn save(&mut self) -> Result<(), String> {
        let dir = self.data_dir.clone();
        for r in &mut self.recs {
            if r.mi.is_none() {
                r.mi = r.torrent.as_ref().and_then(Torrent::metainfo);
            }
            if let (Some(mi), false) = (&r.mi, r.mi_saved) {
                let path = state::torrent_path(&dir, &r.entry.id);
                state::write_atomic(&path, &mi.to_bytes())
                    .map_err(|e| format!("{}: {e}", path.display()))?;
                r.mi_saved = true;
            }
            if r.entry.name.is_empty() {
                if let Some(n) = r.mi.as_ref().map(|m| m.info.name.clone()) {
                    r.entry.name = n;
                }
            }
        }
        let path = dir.join(state::STATE_FILE);
        state::write_atomic(&path, state::encode(&self.doc(), &now_rfc3339()).as_bytes())
            .map_err(|e| format!("{}: {e}", path.display()))
    }

    /// Adds `src` as `req` asks; temporary (`bt_stream`'s, I155) unless `max_temp` is 0, when
    /// fewer than `max_temp` temporary torrents are held.
    fn add(&mut self, src: Source, req: AddRequest, max_temp: usize) -> Result<Status, ApiError> {
        let run = self;
        let (mi, magnet) = match src {
            Source::Torrent(b) => {
                if u64::try_from(b.len()).map_or(true, |n| n > state::MAX_TORRENT_BYTES) {
                    return Err(ApiError::BadRequest(format!(
                        "a .torrent file larger than {} bytes",
                        state::MAX_TORRENT_BYTES
                    )));
                }
                let mi = MetaInfo::parse(&b).map_err(|e| ApiError::BadRequest(e.to_string()))?;
                (Some(mi), String::new())
            }
            Source::Magnet(m) => {
                if m.len() > state::MAX_MAGNET_BYTES {
                    return Err(ApiError::BadRequest(format!(
                        "a magnet link longer than {} bytes",
                        state::MAX_MAGNET_BYTES
                    )));
                }
                Magnet::parse(&m).map_err(|e| ApiError::BadRequest(e.to_string()))?;
                (None, m)
            }
        };
        {
            check_priorities(&req.priorities, mi.as_ref().map(|m| m.info.files.len()))?;
            let pre = match &mi {
                Some(m) => hex(&m.info_hash.0),
                None => Magnet::parse(&magnet)
                    .map(|m| hex(&m.info_hash.0))
                    .unwrap_or_default(),
            };
            if let Some(i) = run.find(&pre) {
                // A torrent bt_stream added on the fly, added by hand now: kept as any other.
                let temp = run.recs.get(i).is_some_and(|r| r.entry.temporary());
                if max_temp == 0 && temp {
                    if let Some(r) = run.recs.get_mut(i) {
                        r.entry.set_temporary(false);
                    }
                    run.save().map_err(ApiError::Io)?;
                    return run
                        .recs
                        .get(i)
                        .map(|r| run.status(r))
                        .ok_or(ApiError::NotFound);
                }
                return Err(ApiError::Exists(pre));
            }
            if max_temp > 0 && run.recs.iter().filter(|r| r.entry.temporary()).count() >= max_temp {
                return Err(ApiError::TooManyTemporary);
            }
            if run.recs.len() >= run.cfg.torrents() {
                return Err(ApiError::TooMany);
            }
            let dir = if req.category.is_empty() {
                run.downloads.clone()
            } else {
                let c = run.cfg.category(&req.category).ok_or_else(|| {
                    ApiError::BadRequest(format!("no category is named {:?}", req.category))
                })?;
                absolute(&run.cfg.category_dir(c))
            };
            let dir = dir.to_string_lossy().into_owned();
            let mut rec = Rec {
                entry: Entry {
                    id: String::new(),
                    name: mi.as_ref().map(|m| m.info.name.clone()).unwrap_or_default(),
                    magnet,
                    dir,
                    paused: req.paused,
                    added: now_rfc3339(),
                    completed: false,
                    peers: req
                        .peers
                        .iter()
                        .take(128)
                        .map(ToString::to_string)
                        .collect(),
                    category: req.category.clone(),
                    limits: req.limits.clone(),
                    limits_other: Vec::new(),
                    other: Vec::new(),
                },
                mi,
                mi_saved: false,
                torrent: None,
                err: String::new(),
                held: manage::Hold::None,
                hold_msg: String::new(),
                last_state: String::new(),
                counted: metrics::Counted::default(),
            };
            rec.entry.set_priorities(&req.priorities);
            rec.entry.set_sequential(req.sequential);
            rec.entry.set_temporary(max_temp > 0);
            let seed = run.seed();
            start(&run.client, &mut rec, seed);
            let Some(t) = rec.torrent.clone() else {
                return Err(match &rec.err {
                    e if e.contains("already added") => ApiError::Exists(String::new()),
                    e => ApiError::BadRequest(e.clone()),
                });
            };
            rec.entry.id = hex(&t.info_hash().0);
            let id = rec.entry.id.clone();
            run.recs.push(rec);
            run.apply_limits();
            run.schedule();
            if let Err(e) = run.save() {
                // Not kept: the client lets it go again.
                if let Some(r) = run.recs.pop() {
                    if let Some(t) = &r.torrent {
                        run.client.remove(&t.info_hash());
                    }
                }
                return Err(ApiError::Io(e));
            }
            let i = run.find(&id).ok_or(ApiError::NotFound)?;
            let st = run
                .recs
                .get(i)
                .map(|r| run.status(r))
                .ok_or(ApiError::NotFound)?;
            if let Some(r) = run.recs.get_mut(i) {
                r.last_state.clone_from(&st.state);
                let mut ev = r.event(events::ADDED);
                ev.state.clone_from(&st.state);
                run.hub.emit(ev);
            }
            Ok(st)
        }
        .map_err(|e| match e {
            ApiError::Exists(id) if id.is_empty() => ApiError::Exists("of this info hash".into()),
            e => e,
        })
    }

    fn find(&self, id: &str) -> Option<usize> {
        let id = id.to_ascii_lowercase();
        self.recs.iter().position(|r| r.entry.id == id)
    }

    fn status(&self, r: &Rec) -> Status {
        let e = &r.entry;
        let mut s = Status {
            id: e.id.clone(),
            name: e.name.clone(),
            magnet: e.magnet.clone(),
            dir: e.dir.clone(),
            state: "stopped".into(),
            error: r.err.clone(),
            paused: e.paused,
            sequential: e.sequential(),
            added: e.added.clone(),
            complete: e.completed,
            size: 0,
            completed: 0,
            progress: 0.0,
            pieces: 0,
            pieces_have: 0,
            downloaded: 0,
            uploaded: 0,
            peers: 0,
            seeders: 0,
            pieces_checked: 0,
            category: e.category.clone(),
            held: r.held.name().to_owned(),
            queue_position: self
                .recs
                .iter()
                .position(|o| o.entry.id == e.id)
                .unwrap_or(0),
            download_rate: r.counted.down_rate,
            upload_rate: r.counted.up_rate,
            info_hash_v2: String::new(),
            limits: (!e.limits.is_zero()).then(|| e.limits.clone()),
            effective_limits: Some(self.effective(e)).filter(|l| !l.is_zero()),
            temporary: e.temporary(),
        };
        if let Some(v2) =
            r.mi.as_ref()
                .and_then(|m| m.info_hash_v2)
                .or_else(|| r.torrent.as_ref().and_then(Torrent::info_hash_v2))
        {
            s.info_hash_v2 = v2.to_hex();
        }
        if let Some(mi) = &r.mi {
            if s.magnet.is_empty() {
                s.magnet = mi.magnet().to_string();
            }
            if s.name.is_empty() {
                s.name.clone_from(&mi.info.name);
            }
        }
        if !r.err.is_empty() {
            s.state = "error".into();
            return s;
        }
        let Some(t) = &r.torrent else {
            return s;
        };
        let st = t.stats();
        s.state = match st.status {
            TorrentStatus::FetchingMetadata => "metadata",
            TorrentStatus::Checking => "checking",
            TorrentStatus::Downloading => "downloading",
            TorrentStatus::Seeding => "seeding",
            TorrentStatus::Paused => "paused",
            _ => "error",
        }
        .into();
        if s.name.is_empty() {
            s.name = t.name().unwrap_or_default();
        }
        s.size = st.total_size;
        s.completed = st.total_size.saturating_sub(st.bytes_left);
        #[allow(clippy::cast_precision_loss)]
        if st.total_size > 0 {
            s.progress = s.completed as f64 / st.total_size as f64;
        }
        s.pieces = st.pieces_total;
        s.pieces_have = st.pieces_have;
        // With files skipped (A287), complete once it has every piece it wants.
        s.complete = s.complete
            || (st.pieces_total > 0 && st.pieces_have == st.pieces_total)
            || (st.pieces_total > 0 && t.is_wanted_complete());
        s.downloaded = st.total_downloaded;
        s.uploaded = st.total_uploaded;
        s.peers = st.peers;
        s.seeders = st.seeders;
        s.pieces_checked = st.pieces_checked;
        if r.held == manage::Hold::Queue {
            s.state = "queued".into();
        }
        if r.held == manage::Hold::Disk && s.error.is_empty() {
            s.error.clone_from(&r.hold_msg);
        }
        s
    }

    /// Applies the events noted since: completions and seed limits into the entries. Returns
    /// whether the list changed and the deduplicated `media_library` names to rescan for newly
    /// completed torrents.
    fn take_notes(&mut self, notes: Vec<(InfoHash, Note)>, all: bool) -> (bool, Vec<String>) {
        let hub = Arc::clone(&self.hub);
        let mut changed = false;
        let mut rescan: Vec<String> = Vec::new();
        for r in &mut self.recs {
            let Some(t) = &r.torrent else { continue };
            let ih = t.info_hash();
            let noted: Vec<Note> = notes
                .iter()
                .filter(|(h, _)| *h == ih)
                .map(|(_, n)| n.clone())
                .collect();
            let complete = t.is_complete() || (t.info().is_some() && t.is_wanted_complete());
            // akio tells a completion of every piece; one of the pieces wanted, files skipped,
            // is looked for at each look.
            let skips = !r.entry.completed && r.entry.priorities().contains(&0);
            if (all || skips || noted.contains(&Note::Completed)) && complete && !r.entry.completed
            {
                r.entry.completed = true;
                changed = true;
                hub.emit(r.event(events::COMPLETED));
                if let Some(cat) = self.cfg.category(&r.entry.category) {
                    if !cat.media_library.is_empty() && !rescan.contains(&cat.media_library) {
                        rescan.push(cat.media_library.clone());
                    }
                }
            }
            if (all || noted.contains(&Note::SeedLimit))
                && t.stats().status == TorrentStatus::Paused
                && !r.entry.paused
            {
                // Saved paused, so that a restart, whose counters start from what resume data
                // keeps, does not seed it past its limit (fit's decision 9).
                r.entry.paused = true;
                changed = true;
                hub.emit(r.event(events::SEED_LIMIT));
            }
            for n in &noted {
                if let Note::Error(e) = n {
                    let mut ev = r.event(events::ERROR);
                    ev.error.clone_from(e);
                    hub.emit(ev);
                }
            }
            if (all || noted.contains(&Note::Metadata)) && !r.mi_saved {
                changed = true;
            }
        }
        (changed, rescan)
    }
}

impl Run {
    /// Publishes the state changes of the torrents since the last look, and the alternative
    /// rates switching (fit's `noteStatesLocked`).
    fn note_states(&mut self) {
        let states: Vec<(String, String)> = self
            .recs
            .iter()
            .map(|r| {
                let s = self.status(r);
                (s.state, s.error)
            })
            .collect();
        for (r, (state, error)) in self.recs.iter_mut().zip(states) {
            if r.last_state == state {
                continue;
            }
            if !r.last_state.is_empty() {
                let mut ev = r.event(events::STATE);
                ev.previous = std::mem::take(&mut r.last_state);
                ev.state.clone_from(&state);
                if ev.state == "error" {
                    ev.error = error;
                }
                self.hub.emit(ev);
            }
            r.last_state = state;
        }
        let alt = self.alt.active;
        if self.last_alt.is_some_and(|a| a != alt) {
            self.hub.emit(events::Event {
                kind: events::ALT_SPEED,
                state: if alt { "on" } else { "off" }.to_owned(),
                ..events::Event::default()
            });
        }
        self.last_alt = Some(alt);
    }
}

impl ClientRole {
    fn new(host: Host, tick: Duration) -> ClientRole {
        let events = events::Hub::new();
        let shared = Arc::new_cyclic(|me| Shared {
            rss: rss::Rss::new(me.clone(), Arc::clone(&host.engine), Arc::clone(&events)),
            run: Mutex::new(None),
            engine: Arc::clone(&host.engine),
            fetches: std::sync::atomic::AtomicUsize::new(0),
            notes: Mutex::new(Vec::new()),
            overflow: AtomicBool::new(false),
            wake: Mutex::new(None),
            tick,
            pubs: Mutex::new(Vec::new()),
            events,
            meters: Mutex::new(metrics::Meters::default()),
            streams: Mutex::new(Vec::new()),
        });
        publish_handler::register(tracker_key(&host.engine), &shared);
        ClientRole {
            pages: Arc::new(pages::Pages::new(ClientApi(Arc::clone(&shared)))),
            host,
            shared,
            saver: None,
            stopped: false,
            files: Vec::new(),
        }
    }

    /// A new client of `cfg` started from `data_dir`'s state, its peers filtered by `policy`;
    /// the run that holds it.
    fn open(
        &self,
        cfg: &BitTorrentClient,
        doc: Doc,
        policy: Option<Arc<akit_access::Policy>>,
    ) -> Result<Run, String> {
        let client = make_client(cfg, &self.shared, policy.as_ref())?;
        let data_dir = absolute(Path::new(&cfg.data_dir));
        let mut run = Run {
            key: ClientKey::of(cfg),
            cfg: cfg.clone(),
            client,
            downloads: absolute(&cfg.downloads()),
            recs: records(&doc, &data_dir),
            other: doc.other,
            data_dir,
            watch: watch::Watch::default(),
            alt: limits::Alt::default(),
            publish: publish::Publisher::default(),
            hub: Arc::clone(&self.shared.events),
            last_alt: None,
            policy,
        };
        run.alt.open(cfg, &mut run.other)?;
        // The temporary torrents a stop left, with their data (I155, fit's).
        run.remove_temporaries_left(&self.shared.meters);
        let seed = run.seed();
        for r in &mut run.recs {
            if r.err.is_empty() {
                start(&run.client, r, seed);
            }
        }
        run.apply_limits();
        run.schedule();
        run.publish.apply(&cfg.publish, &run.client, &run.data_dir);
        *lock(&self.shared.pubs) = run.publish.statuses();
        Ok(run)
    }

    fn close(shared: &Shared, run: &mut Run) {
        // What the torrents counted, kept across clients for the metrics.
        run.account(&mut lock(&shared.meters));
        run.publish.stop();
        let _ = run.save();
        run.client.close();
    }
}

impl Role for ClientRole {
    fn apply(&mut self, config: &Config) -> Result<(), String> {
        let Some(cfg) = config.bittorrent.as_ref().and_then(|b| b.client.as_ref()) else {
            return Err("no bittorrent.client member".to_owned());
        };
        if self.stopped {
            return Err("the role was stopped".to_owned());
        }
        // The access, its list files read here, on the control thread (I154b).
        let mut files = std::collections::BTreeMap::new();
        let policy =
            crate::tracker::policy(cfg.access.as_ref(), config.access.as_ref(), &mut files)?;
        let key = ClientKey::of(cfg);
        let mut g = lock(&self.shared.run);
        let same = g.as_ref().is_some_and(|r| r.key == key);
        if same {
            if let Some(run) = g.as_mut() {
                run.client.set_rate_limits(rates(cfg));
                let seed = seed_limits(cfg);
                for t in run.recs.iter().filter_map(|r| r.torrent.as_ref()) {
                    t.set_seed_limits(seed);
                }
                run.alt.open(cfg, &mut run.other)?;
                run.downloads = absolute(&cfg.downloads());
                run.cfg = cfg.clone();
                // The access in place; the peers it now refuses closed.
                run.client.set_filter(filter_of(policy.as_ref()));
                run.client.refilter();
                run.policy = policy;
                run.apply_limits();
                run.schedule();
                run.publish.apply(&cfg.publish, &run.client, &run.data_dir);
                *lock(&self.shared.pubs) = run.publish.statuses();
            }
        } else {
            // The new directory's state first: one that does not read leaves all as it was.
            let data_dir = absolute(Path::new(&cfg.data_dir));
            let mut old = g.take();
            if let Some(o) = old.as_mut() {
                // Saved first, so that the same directory read again holds what runs now.
                let _ = o.save();
            }
            let doc = match state::load(&data_dir) {
                Ok(d) => d,
                Err(e) => {
                    *g = old;
                    return Err(e);
                }
            };
            if let Some(o) = old.as_mut() {
                ClientRole::close(&self.shared, o);
            }
            match self.open(cfg, doc, policy) {
                Ok(run) => *g = Some(run),
                Err(e) => {
                    // The old client back, on its config and torrents.
                    if let Some(o) = old {
                        let back = state::load(&o.data_dir)
                            .map_err(|e2| {
                                format!("{e}; the client before could not be read back: {e2}")
                            })
                            .and_then(|doc| self.open(&o.cfg, doc, o.policy.clone()));
                        match back {
                            Ok(run) => *g = Some(run),
                            Err(e2) => {
                                return Err(format!(
                                    "{e}; the client before did not start again: {e2}"
                                ));
                            }
                        }
                    }
                    return Err(e);
                }
            }
        }
        drop(g);
        // The RSS auto-download (I159), its state in data_dir read here, on the control thread.
        self.shared
            .rss
            .apply(cfg.rss.as_ref(), &absolute(Path::new(&cfg.data_dir)))?;
        self.files = files.into_iter().collect();
        match &self.saver {
            Some(_) => {}
            None => {
                let (tx, rx) = sync_channel(8);
                *lock(&self.shared.wake) = Some(tx.clone());
                let shared = Arc::clone(&self.shared);
                let h = std::thread::Builder::new()
                    .name("akit-bt-manager".into())
                    .spawn(move || manage::manager(&shared, &rx))
                    .map_err(|e| format!("the manager thread: {e}"))?;
                self.saver = Some((tx, h));
            }
        }
        Ok(())
    }

    fn stop(&mut self, _grace: Duration) {
        if self.stopped {
            return;
        }
        self.stopped = true;
        // The polls end first, their adds made while the client still runs.
        self.shared.rss.stop();
        if let Some((tx, h)) = self.saver.take() {
            *lock(&self.shared.wake) = None;
            let _ = tx.send(SaverMsg::Stop);
            let _ = h.join();
        }
        self.shared.look(true);
        if let Some(mut run) = lock(&self.shared.run).take() {
            ClientRole::close(&self.shared, &mut run);
        }
        lock(&self.shared.pubs).clear();
        self.shared.events.close();
        metrics::stopped(&self.shared);
        publish_handler::unregister(tracker_key(&self.host.engine), &self.shared);
    }

    fn api(&self) -> Option<akit_roles::host::Api> {
        Some(Arc::new(ClientApi(Arc::clone(&self.shared))) as akit_roles::host::Api)
    }

    fn files(&self) -> Vec<(String, [u8; 32])> {
        self.files.clone()
    }

    fn module(&self) -> Option<akit_roles::pages::ModuleRef> {
        Some(Arc::clone(&self.pages) as akit_roles::pages::ModuleRef)
    }

    fn metrics(&self) -> Option<akit_roles::host::MetricsFn> {
        let shared = Arc::downgrade(&self.shared);
        Some(Arc::new(move |out: &mut Vec<u8>| {
            if let Some(s) = shared.upgrade() {
                metrics::write(&s, out);
            }
        }))
    }
}

impl Drop for ClientRole {
    fn drop(&mut self) {
        self.stop(Duration::ZERO);
    }
}

pub(crate) fn hex(b: &[u8]) -> String {
    use std::fmt::Write;
    b.iter().fold(String::new(), |mut s, x| {
        let _ = write!(s, "{x:02x}");
        s
    })
}

/// Removes the files of `mi` below `dir` that are there, and the torrent's own directory if it
/// is left empty.
fn delete_data(dir: &Path, mi: &MetaInfo) {
    let st = FileStorage::new(dir, &mi.info);
    for (i, f) in mi.info.files.iter().enumerate() {
        if !f.padding {
            let _ = std::fs::remove_file(st.path(i));
        }
    }
    if !mi.info.single_file {
        let _ = std::fs::remove_dir(dir.join(&mi.info.name));
    }
}

impl ClientApi {
    /// The API of the running role `api` (`akit_roles::host::Manager::api`), if it is this
    /// role's.
    #[must_use]
    pub fn of(api: &akit_roles::host::Api) -> Option<ClientApi> {
        api.downcast_ref::<ClientApi>().cloned()
    }

    fn with<R>(&self, f: impl FnOnce(&mut Run) -> Result<R, ApiError>) -> Result<R, ApiError> {
        let mut g = lock(&self.0.run);
        match g.as_mut() {
            Some(run) => {
                let r = f(run);
                // What the call changed goes out as events at once (fit's API notes the states
                // as it changes them).
                run.note_states();
                r
            }
            None => Err(ApiError::NotRunning),
        }
    }

    /// The client's limits in akio-bittorrent's client now.
    #[must_use]
    pub fn client_limits(&self) -> Option<akio_bittorrent::client::Limits> {
        lock(&self.0.run).as_ref().map(|r| r.client.limits())
    }

    /// Where the client listens.
    #[must_use]
    pub fn listen_addr(&self) -> Option<SocketAddr> {
        lock(&self.0.run).as_ref().map(|r| r.client.listen_addr())
    }

    /// Adds a torrent into `download_dir`, as fit's `Role.Add`; the list saved at once.
    ///
    /// # Errors
    ///
    /// Not running, bad input, held already, `max_torrents` reached, the state not written.
    pub fn add(&self, src: Source, req: AddRequest) -> Result<Status, ApiError> {
        self.with(|run| run.add(src, req, 0))
    }

    /// Adds the .torrent file at `url` (http or https; a redirect to a magnet link adds that),
    /// as fit's `AddURL`: at most 32 MiB, 5 redirects and `url_timeout` in all, 4 at once. It
    /// waits for the download on the caller's thread, never an I/O thread's.
    ///
    /// # Errors
    ///
    /// As [`add`](Self::add), and [`ApiError::Busy`], [`ApiError::Fetch`].
    pub fn add_url(&self, url: &str, req: AddRequest) -> Result<Status, ApiError> {
        let timeout = lock(&self.0.run)
            .as_ref()
            .map(|r| r.cfg.url_fetch_timeout())
            .ok_or(ApiError::NotRunning)?;
        let src = fetch::fetch(&self.0, url, timeout)?;
        self.add(src, req)
    }

    /// Moves torrent `id` to place `pos` of the list, which the queue goes by.
    ///
    /// # Errors
    ///
    /// Not running, no such torrent, the state not written.
    pub fn set_queue_position(&self, id: &str, pos: usize) -> Result<Status, ApiError> {
        self.with(|run| {
            let i = run.find(id).ok_or(ApiError::NotFound)?;
            let r = run.recs.remove(i);
            let pos = pos.min(run.recs.len());
            run.recs.insert(pos, r);
            run.schedule();
            run.save().map_err(ApiError::Io)?;
            run.recs
                .get(pos)
                .map(|r| run.status(r))
                .ok_or(ApiError::NotFound)
        })
    }

    /// Removes torrent `id`, its files too with `delete_data`, and its .torrent and resume data.
    ///
    /// # Errors
    ///
    /// Not running, no such torrent, the state not written.
    pub fn remove(&self, id: &str, delete: bool) -> Result<(), ApiError> {
        let meters = &self.0.meters;
        self.with(|run| {
            let i = run.find(id).ok_or(ApiError::NotFound)?;
            run.remove_at(i, delete, meters)
        })
    }
}

impl Run {
    /// Removes the torrent at `i`, its files too with `delete`, its .torrent and resume data,
    /// and saves the list.
    fn remove_at(
        &mut self,
        i: usize,
        delete: bool,
        meters: &Mutex<metrics::Meters>,
    ) -> Result<(), ApiError> {
        let run = self;
        {
            if let Some(r) = run.recs.get_mut(i) {
                // What it counted, kept for the metrics past it.
                metrics::account_one(r, &mut lock(meters));
            }
            if i >= run.recs.len() {
                return Err(ApiError::NotFound);
            }
            let r = run.recs.remove(i);
            if let Some(t) = &r.torrent {
                run.client.remove(&t.info_hash());
            }
            let mut ev = r.event(events::REMOVED);
            ev.data_deleted = delete;
            run.hub.emit(ev);
            let _ = std::fs::remove_file(state::torrent_path(&run.data_dir, &r.entry.id));
            let _ = std::fs::remove_file(state::resume_path(&run.data_dir, &r.entry.id));
            run.schedule();
            if delete {
                if let Some(mi) =
                    r.mi.as_ref()
                        .or(r.torrent.as_ref().and_then(Torrent::metainfo).as_ref())
                {
                    delete_data(Path::new(&r.entry.dir), mi);
                }
            }
            run.save().map_err(ApiError::Io)
        }
    }
}

impl ClientApi {
    /// Turns torrent `id`'s sequential download on or off (akio's A320, fit's `SetSequential`);
    /// saved at once.
    ///
    /// # Errors
    ///
    /// Not running, no such torrent, the state not written.
    pub fn set_sequential(&self, id: &str, on: bool) -> Result<Status, ApiError> {
        self.with(|run| {
            let i = run.find(id).ok_or(ApiError::NotFound)?;
            let r = run.recs.get_mut(i).ok_or(ApiError::NotFound)?;
            r.entry.set_sequential(on);
            if let Some(t) = &r.torrent {
                t.set_sequential(on);
            }
            run.save().map_err(ApiError::Io)?;
            run.recs
                .get(i)
                .map(|r| run.status(r))
                .ok_or(ApiError::NotFound)
        })
    }

    /// Pauses torrent `id`, or resumes it; saved at once.
    ///
    /// # Errors
    ///
    /// Not running, no such torrent, the state not written.
    pub fn set_paused(&self, id: &str, paused: bool) -> Result<Status, ApiError> {
        self.with(|run| {
            let i = run.find(id).ok_or(ApiError::NotFound)?;
            let r = run.recs.get_mut(i).ok_or(ApiError::NotFound)?;
            r.entry.paused = paused;
            if let Some(t) = &r.torrent {
                if paused {
                    t.pause();
                }
            }
            // Resumed by the schedule, which may hold it.
            run.schedule();
            run.save().map_err(ApiError::Io)?;
            run.recs
                .get(i)
                .map(|r| run.status(r))
                .ok_or(ApiError::NotFound)
        })
    }

    /// Every torrent, in the list's order.
    ///
    /// # Errors
    ///
    /// Not running.
    pub fn list(&self) -> Result<Vec<Status>, ApiError> {
        self.with(|run| Ok(run.recs.iter().map(|r| run.status(r)).collect()))
    }

    /// Torrent `id`.
    ///
    /// # Errors
    ///
    /// Not running, no such torrent.
    pub fn get(&self, id: &str) -> Result<Status, ApiError> {
        self.with(|run| {
            let i = run.find(id).ok_or(ApiError::NotFound)?;
            run.recs
                .get(i)
                .map(|r| run.status(r))
                .ok_or(ApiError::NotFound)
        })
    }

    /// Saves what the client's events noted now, as the saver does every `save_interval`.
    pub fn save_now(&self) {
        self.0.overflow.store(true, Ordering::Relaxed);
        self.0.look(true);
    }
}

#[cfg(test)]
pub(crate) mod tests;
