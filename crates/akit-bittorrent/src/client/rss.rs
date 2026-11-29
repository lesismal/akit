//! RSS auto-download (I159, fit's I207 and I208, `bittorrent/rss.go`): the feeds of
//! `bittorrent.client.rss`, polled on their intervals by a thread of the role's own, at most
//! [`MAX_RSS_POLLS`] at once, each poll on a thread of its own (a bounded pool of the role's,
//! rule 4). A poll downloads the feed with akio's asynchronous HTTP client on the listeners'
//! engine, whose callback only hands the answer over, conditionally with the ETag and
//! Last-Modified it answered last, at most `max_feed_bytes`, within `timeout`, following at most
//! 5 redirects (http and https only); reads it on the poll's thread ([`parse`], over the bounded
//! reader [`xml`]); gives its new items to the rules ([`rules`]); and adds the torrents of those
//! picked through the role's own add paths, a magnet link as [`ClientApi::add`], a .torrent
//! file's URL as [`ClientApi::add_url`] (I153's rules). Every item is remembered as seen, in
//! `data_dir/rss.json` ([`state`]), but those a rule's `max_per_poll` left for the next poll and
//! those whose add may pass later (the client down, `max_torrents`, too many URL downloads at
//! once): their feed's ETag and Last-Modified are not kept then, so that the next poll reads them
//! again.
//!
//! Nothing here runs on an I/O thread: the polls, their parses and the state's writes run on the
//! role's RSS threads or on the API's caller (the Admin API's calls are made on akio's logical
//! pool). The runner's lock is never held while adding, downloading or writing; a scrape of the
//! metrics takes it for a copy of the counters. Stopping the role cancels the downloads under way
//! and waits for the polls.

mod parse;
mod rules;
mod state;
pub(crate) mod xml;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use akio_http::client::{CancelToken, Client, ClientOptions, ClientRequest, RedirectPolicy};
use akit_config::bittorrent::{BitTorrentRss, BitTorrentRssFeed, parse_http_url};
use akit_config::value::write_string;
use akit_observe::metrics::TextWriter;

use super::{AddRequest, ApiError, ClientApi, Shared, Source, events, lock};
use parse::{FeedItem, ItemSource, clip, fmt_ms, parse_feed};
use rules::{Rule, compile_rules, episode_key};
use state::{FeedDoc, MAX_EPISODES, RuleDoc};

/// fit's `MaxRSSPolls`: the feeds the loop polls at once.
pub const MAX_RSS_POLLS: usize = 4;
/// fit's `rssMaxAttempts`: the polls that try an item whose .torrent file could not be
/// downloaded before it is given up.
pub const RSS_MAX_ATTEMPTS: u32 = 3;
/// fit's `maxRSSItemsPage`: the most items a page of [`ClientApi::rss_items`] holds.
pub const MAX_RSS_ITEMS_PAGE: usize = 1000;
/// The items a page holds when the call names no limit.
pub const DEFAULT_RSS_ITEMS_PAGE: usize = 100;
/// The most redirects a feed's download follows.
const MAX_REDIRECTS: usize = 5;
/// How often the loop looks for the feeds due, fit's role tick.
const TICK: Duration = Duration::from_secs(1);

/// A rule picked the item and its torrent was added.
pub const ADDED: &str = "added";
/// A rule picked it and its torrent is held already.
pub const EXISTS: &str = "exists";
/// A rule picked it, an episode the rule added already.
pub const DUPLICATE: &str = "duplicate";
/// No rule picked it.
pub const UNMATCHED: &str = "unmatched";
/// A rule picked it, but it has no magnet link or URL.
pub const NO_SOURCE: &str = "no_source";
/// Its torrent could not be added (`error` says why).
pub const FAILED: &str = "failed";
/// The outcomes, as the API filters by them.
pub const OUTCOMES: [&str; 6] = [ADDED, EXISTS, DUPLICATE, UNMATCHED, NO_SOURCE, FAILED];

/// A poll read the feed.
pub const RESULT_OK: &str = "ok";
/// A poll was answered 304.
pub const RESULT_NOT_MODIFIED: &str = "not_modified";
/// A poll failed.
pub const RESULT_ERROR: &str = "error";

/// Why an RSS call was refused, fit's errors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RssError {
    /// A feed the config does not have (fit's `ErrRSSNoFeed`).
    NoFeed,
    /// A rule the config does not have (`ErrRSSNoRule`).
    NoRule,
    /// A poll of a feed being polled (`ErrRSSBusy`).
    Busy,
    /// The role stopped (`ErrNotRunning`).
    NotRunning,
}

impl std::fmt::Display for RssError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            RssError::NoFeed => "bittorrent: no such feed",
            RssError::NoRule => "bittorrent: no such rule",
            RssError::Busy => "bittorrent: the feed is being polled",
            RssError::NotRunning => "bittorrent: the client does not run",
        })
    }
}

impl std::error::Error for RssError {}

/// An item of a feed as the role remembers it, fit's `RSSItem`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RssItem {
    /// Its feed's name, in the API's answers.
    pub feed: String,
    /// Tells it from the others of its feed.
    pub key: String,
    /// Its title.
    pub title: String,
    /// When it was seen, in milliseconds since 1970.
    pub seen: i64,
    /// One of [`OUTCOMES`].
    pub outcome: String,
    /// The rule that picked it.
    pub rule: String,
    /// The torrent's ID.
    pub torrent: String,
    /// Its content's size, 0 when the feed did not say.
    pub size: i64,
    /// How it was added: `magnet` or `url`.
    pub source: String,
    /// Why it failed.
    pub error: String,
    /// The polls that tried to add it; one failed with fewer than [`RSS_MAX_ATTEMPTS`] is
    /// tried again.
    pub attempts: u32,
}

/// What a poll of a feed did, fit's `RSSPollResult`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RssPollResult {
    /// The feed's name.
    pub feed: String,
    /// When it began, in milliseconds since 1970.
    pub time: i64,
    /// [`RESULT_OK`], [`RESULT_NOT_MODIFIED`] or [`RESULT_ERROR`].
    pub result: String,
    /// The HTTP status answered last, 0 when none was.
    pub status: u16,
    /// Why it failed, or why an add was left for later.
    pub error: String,
    /// The items read.
    pub items: usize,
    /// Those not seen before.
    pub new: usize,
    /// The torrents added.
    pub added: usize,
    /// The items that failed.
    pub failed: usize,
    /// Those left for the next poll, by `max_per_poll` or an add that may pass later.
    pub deferred: usize,
    /// Items past `max_items` were left out.
    pub truncated: bool,
}

/// A feed as the API reports it, fit's `RSSFeedStatus`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RssFeedStatus {
    /// Its name.
    pub name: String,
    /// Its URL without its user and query, where a passkey may be.
    pub url: String,
    /// Its title, as the feed says.
    pub title: String,
    /// Whether it is polled.
    pub enabled: bool,
    /// The API turned it on or off, whatever the config says.
    pub toggled: bool,
    /// Its interval.
    pub interval: Duration,
    /// A poll is under way.
    pub polling: bool,
    /// The last poll, in milliseconds since 1970.
    pub last_poll: Option<i64>,
    /// The next, while it is polled.
    pub next_poll: Option<i64>,
    /// The last poll's result since the role started.
    pub last: Option<RssPollResult>,
    /// The last poll's result, kept from before.
    pub last_result: String,
    /// Its error.
    pub last_error: String,
    /// The items remembered.
    pub seen: usize,
    /// The polls, since the role started.
    pub polls: u64,
    /// Those that failed.
    pub errors: u64,
    /// The torrents added.
    pub added: u64,
    /// The items that failed.
    pub failed: u64,
}

/// A rule as the API reports it, fit's `RSSRuleStatus`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RssRuleStatus {
    /// Its name.
    pub name: String,
    /// Whether it is used.
    pub enabled: bool,
    /// The API turned it on or off, whatever the config says.
    pub toggled: bool,
    /// The feeds it looks at; every feed when empty.
    pub feeds: Vec<String>,
    /// Its category.
    pub category: String,
    /// It adds each episode once.
    pub episodes: bool,
    /// The episodes remembered.
    pub episodes_seen: usize,
    /// The torrents it added, kept across restarts.
    pub added: i64,
    /// When it last added one, in milliseconds since 1970.
    pub last_added: Option<i64>,
}

/// The RSS auto-download as the API reports it, fit's `RSSStatus`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RssStatus {
    /// The config has `rss`.
    pub configured: bool,
    /// Its feeds, in the config's order.
    pub feeds: Vec<RssFeedStatus>,
    /// Its rules, in order.
    pub rules: Vec<RssRuleStatus>,
    /// The last error saving `rss.json`, if any.
    pub error: String,
}

/// A feed's state.
#[derive(Debug, Default)]
struct Feed {
    doc: FeedDoc,
    /// By key, into `doc.items`.
    index: HashMap<String, usize>,
    polling: bool,
    last: Option<RssPollResult>,
    // The counters since the role started.
    polls: u64,
    errors: u64,
    added: u64,
    failed: u64,
    not_modified: u64,
}

impl Feed {
    fn new(doc: FeedDoc) -> Feed {
        let mut f = Feed {
            doc,
            ..Feed::default()
        };
        f.reindex();
        f
    }

    fn reindex(&mut self) {
        self.index = self
            .doc
            .items
            .iter()
            .enumerate()
            .map(|(i, it)| (it.key.clone(), i))
            .collect();
    }

    /// Forgets the oldest items past `n`; whether it did.
    fn trim(&mut self, n: usize) -> bool {
        if self.doc.items.len() <= n {
            return false;
        }
        let cut = self.doc.items.len().saturating_sub(n);
        self.doc.items.drain(..cut);
        self.reindex();
        true
    }
}

/// A rule's state.
#[derive(Debug, Default)]
struct RuleSt {
    doc: RuleDoc,
    eps: HashSet<String>,
}

impl RuleSt {
    fn new(mut doc: RuleDoc) -> RuleSt {
        if doc.episodes.len() > MAX_EPISODES {
            let cut = doc.episodes.len().saturating_sub(MAX_EPISODES);
            doc.episodes.drain(..cut);
        }
        let eps = doc.episodes.iter().cloned().collect();
        RuleSt { doc, eps }
    }
}

/// The runner's state, under its lock.
#[derive(Default)]
struct St {
    cfg: Option<BitTorrentRss>,
    rules: Vec<Rule>,
    dir: PathBuf,
    loaded: bool,
    feeds: BTreeMap<String, Feed>,
    rule_sts: BTreeMap<String, RuleSt>,
    dirty: bool,
    save_err: String,
    /// The feeds' HTTP client, and what it was made by: the timeout and `max_feed_bytes`.
    http: Option<(Client, (Duration, u64))>,
    stopped: bool,
    /// Polls under way, the loop's and the API's; the loop's alone.
    running: usize,
    loop_polls: usize,
    /// The downloads under way, cancelled when the role stops.
    cancels: Vec<(u64, CancelToken)>,
    next_cancel: u64,
    /// The loop's thread and its wake.
    wake: Option<SyncSender<()>>,
    thread: Option<JoinHandle<()>>,
    /// The loop's poll threads.
    workers: Vec<JoinHandle<()>>,
}

type Clock = Arc<dyn Fn() -> i64 + Send + Sync>;

/// The role's RSS auto-download.
pub(crate) struct Rss {
    shared: Weak<Shared>,
    engine: Arc<akio::Engine>,
    hub: Arc<events::Hub>,
    st: Mutex<St>,
    /// Signalled when a poll ends, for a stop waiting for them.
    idle: Condvar,
    /// Orders the saves.
    save_mu: Mutex<()>,
    /// The loop's tick, in milliseconds.
    tick: AtomicU64,
    /// A clock of the tests' own, in place of the system's.
    clock: Mutex<Option<Clock>>,
}

impl std::fmt::Debug for Rss {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Rss").finish_non_exhaustive()
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

fn ms(d: Duration) -> i64 {
    i64::try_from(d.as_millis()).unwrap_or(i64::MAX)
}

/// A plan of a poll: an item a rule picked, its episode.
struct Plan {
    item: FeedItem,
    rule: Rule,
    ep: Option<String>,
}

/// The answer to a feed's GET.
struct Answer {
    status: u16,
    etag: String,
    last_modified: String,
    location: String,
    body: Vec<u8>,
}

impl Rss {
    pub(super) fn new(
        shared: Weak<Shared>,
        engine: Arc<akio::Engine>,
        hub: Arc<events::Hub>,
    ) -> Arc<Rss> {
        Arc::new(Rss {
            shared,
            engine,
            hub,
            st: Mutex::new(St::default()),
            idle: Condvar::new(),
            save_mu: Mutex::new(()),
            tick: AtomicU64::new(u64::try_from(TICK.as_millis()).unwrap_or(1000)),
            clock: Mutex::new(None),
        })
    }

    fn now(&self) -> i64 {
        match lock(&self.clock).as_ref() {
            Some(c) => c(),
            None => now_ms(),
        }
    }

    /// Takes `cfg`'s `rss`, its state in `data_dir`, and starts the loop when there are feeds.
    /// On the control thread: the state is read here.
    pub(crate) fn apply(
        self: &Arc<Self>,
        cfg: Option<&BitTorrentRss>,
        data_dir: &Path,
    ) -> Result<(), String> {
        let rules = match cfg {
            Some(c) => compile_rules(&c.rules)?,
            None => Vec::new(),
        };
        let mut g = lock(&self.st);
        if g.stopped {
            return Ok(());
        }
        let st = &mut *g;
        if !st.loaded || st.dir != data_dir {
            let (doc, err) = state::load(data_dir);
            if let Some(e) = err {
                akit_observe::error!(Bittorrent, "bittorrent.client: rss: {e}");
            }
            st.dir = data_dir.to_path_buf();
            st.loaded = true;
            st.feeds = doc
                .feeds
                .into_iter()
                .map(|(n, f)| (n, Feed::new(f)))
                .collect();
            st.rule_sts = doc
                .rules
                .into_iter()
                .map(|(n, r)| (n, RuleSt::new(r)))
                .collect();
        }
        st.cfg = cfg.cloned();
        st.rules = rules;
        let mut keep_f = HashSet::new();
        let mut keep_r = HashSet::new();
        if let Some(c) = &st.cfg {
            let history = c.history();
            for fc in &c.feeds {
                keep_f.insert(fc.name.clone());
                match st.feeds.get_mut(&fc.name) {
                    None => {
                        st.feeds
                            .insert(fc.name.clone(), Feed::new(FeedDoc::default()));
                    }
                    Some(f) => {
                        if f.trim(history) {
                            st.dirty = true;
                        }
                    }
                }
            }
            for r in &st.rules {
                keep_r.insert(r.name.clone());
                st.rule_sts.entry(r.name.clone()).or_default();
            }
        }
        let before = (st.feeds.len(), st.rule_sts.len());
        st.feeds.retain(|n, _| keep_f.contains(n));
        st.rule_sts.retain(|n, _| keep_r.contains(n));
        if before != (st.feeds.len(), st.rule_sts.len()) {
            st.dirty = true;
        }
        let key = st.cfg.as_ref().map(|c| (c.fetch_timeout(), c.feed_bytes()));
        if st.http.as_ref().is_some_and(|(_, k)| Some(*k) != key) {
            st.http = None;
        }
        let has_feeds = st.cfg.as_ref().is_some_and(|c| !c.feeds.is_empty());
        if st.thread.is_none() && has_feeds {
            let (tx, rx) = sync_channel(1);
            let me = Arc::clone(self);
            let h = std::thread::Builder::new()
                .name("akit-bt-rss".into())
                .spawn(move || me.run(&rx))
                .map_err(|e| format!("the RSS thread: {e}"))?;
            st.wake = Some(tx);
            st.thread = Some(h);
        }
        drop(g);
        self.save();
        Ok(())
    }

    /// The loop: the feeds due started every tick, until the role stops.
    fn run(self: &Arc<Self>, rx: &Receiver<()>) {
        loop {
            let tick = Duration::from_millis(self.tick.load(Ordering::Relaxed).max(1));
            match rx.recv_timeout(tick) {
                Ok(()) | Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) => self.start_due(),
            }
        }
    }

    /// Starts a poll of each enabled feed due, while fewer than [`MAX_RSS_POLLS`] of the loop's
    /// run.
    fn start_due(self: &Arc<Self>) {
        let mut g = lock(&self.st);
        let st = &mut *g;
        // The threads of the polls that ended.
        let (done, left): (Vec<_>, Vec<_>) = std::mem::take(&mut st.workers)
            .into_iter()
            .partition(JoinHandle::is_finished);
        st.workers = left;
        for h in done {
            let _ = h.join();
        }
        if st.stopped {
            return;
        }
        let Some(cfg) = st.cfg.clone() else { return };
        let now = self.now();
        for fc in &cfg.feeds {
            let Some(f) = st.feeds.get_mut(&fc.name) else {
                continue;
            };
            if f.polling || !f.doc.enabled.unwrap_or_else(|| fc.on()) {
                continue;
            }
            if f.doc
                .last_poll
                .is_some_and(|t| now < t.saturating_add(ms(fc.every())))
            {
                continue;
            }
            if st.loop_polls >= MAX_RSS_POLLS {
                return; // The next tick.
            }
            f.polling = true;
            let me = Arc::clone(self);
            let name = fc.name.clone();
            let spawned = std::thread::Builder::new()
                .name("akit-bt-rss-poll".into())
                .spawn(move || {
                    me.poll(&name);
                    let mut g = lock(&me.st);
                    g.loop_polls = g.loop_polls.saturating_sub(1);
                    g.running = g.running.saturating_sub(1);
                    drop(g);
                    me.idle.notify_all();
                });
            match spawned {
                Ok(h) => {
                    st.loop_polls = st.loop_polls.saturating_add(1);
                    st.running = st.running.saturating_add(1);
                    st.workers.push(h);
                }
                Err(e) => {
                    if let Some(f) = st.feeds.get_mut(&fc.name) {
                        f.polling = false;
                    }
                    akit_observe::warn!(Bittorrent, "bittorrent.client: rss: a poll's thread: {e}");
                    return;
                }
            }
        }
    }

    /// The feeds' HTTP client, made on first use. The lock is held.
    fn client(&self, st: &mut St, timeout: Duration, bytes: u64) -> Client {
        if let Some((c, k)) = &st.http {
            if *k == (timeout, bytes) {
                return c.clone();
            }
        }
        let mut o = ClientOptions::default();
        o.max_body_bytes = usize::try_from(bytes).unwrap_or(usize::MAX);
        o.max_head_bytes = 64 << 10;
        o.max_idle_per_host = 1;
        o.idle_timeout = Some(Duration::from_secs(30));
        let c = Client::new(Arc::clone(&self.engine))
            .with_options(o)
            .with_redirects(RedirectPolicy::none());
        st.http = Some((c.clone(), (timeout, bytes)));
        c
    }

    /// Polls the feed named `name` once, which the caller marked polling; what it did.
    #[allow(clippy::too_many_lines)]
    fn poll(&self, name: &str) -> RssPollResult {
        let mut res = RssPollResult {
            feed: name.to_owned(),
            time: self.now(),
            ..RssPollResult::default()
        };
        let mut g = lock(&self.st);
        let st = &mut *g;
        let fc = st.cfg.as_ref().and_then(|c| c.feed(name)).cloned();
        let (Some(fc), false) = (fc, st.stopped) else {
            if let Some(f) = st.feeds.get_mut(name) {
                f.polling = false;
            }
            res.result = RESULT_ERROR.to_owned();
            res.error = RssError::NoFeed.to_string();
            return res;
        };
        let Some(f) = st.feeds.get(name) else {
            res.result = RESULT_ERROR.to_owned();
            res.error = RssError::NoFeed.to_string();
            return res;
        };
        let (etag, last_mod) = (f.doc.etag.clone(), f.doc.last_modified.clone());
        let (timeout, bytes) = st
            .cfg
            .as_ref()
            .map_or((Duration::ZERO, 0), |c| (c.fetch_timeout(), c.feed_bytes()));
        let client = self.client(st, timeout, bytes);
        let token = CancelToken::new();
        let tid = st.next_cancel;
        st.next_cancel = st.next_cancel.wrapping_add(1);
        st.cancels.push((tid, token.clone()));
        drop(g);

        let fetched = fetch_feed(&client, &fc, timeout, &etag, &last_mod, &token);
        lock(&self.st).cancels.retain(|(id, _)| *id != tid);
        let a = match fetched {
            Ok(a) => a,
            Err((status, e)) => {
                res.status = status;
                res.result = RESULT_ERROR.to_owned();
                res.error = e;
                self.finish(name, &mut res, Vec::new(), None);
                return res;
            }
        };
        res.status = a.status;
        if a.status == 304 {
            res.result = RESULT_NOT_MODIFIED.to_owned();
            self.finish(name, &mut res, Vec::new(), Some((etag, last_mod)));
            return res;
        }
        let parsed = match parse_feed(&a.body, fc.items()) {
            Ok(p) => p,
            Err(e) => {
                res.result = RESULT_ERROR.to_owned();
                res.error = e;
                self.finish(name, &mut res, Vec::new(), None);
                return res;
            }
        };
        drop(a.body);
        res.result = RESULT_OK.to_owned();
        res.items = parsed.items.len();
        res.truncated = parsed.truncated;

        // Which items are new, and which rule picks each.
        let now = self.now();
        let mut plans = Vec::new();
        let mut seen = Vec::new();
        {
            let mut g = lock(&self.st);
            let st = &mut *g;
            let Some(f) = st.feeds.get_mut(name) else {
                return res;
            };
            f.doc.title = parsed.title.clone();
            let f = &*f;
            let mut per_rule: HashMap<&str, usize> = HashMap::new();
            let mut pending_eps: HashSet<(String, String)> = HashSet::new();
            let mut in_poll: HashSet<&str> = HashSet::new();
            for it in &parsed.items {
                if !in_poll.insert(&it.key) {
                    continue; // The same item twice in the document.
                }
                if let Some(old) = f.index.get(&it.key).and_then(|i| f.doc.items.get(*i)) {
                    if old.outcome != FAILED || old.attempts >= RSS_MAX_ATTEMPTS {
                        continue;
                    }
                }
                res.new = res.new.saturating_add(1);
                let mut rec = RssItem {
                    key: it.key.clone(),
                    title: it.title.clone(),
                    seen: now,
                    size: it.size,
                    ..RssItem::default()
                };
                let rule = st.rules.iter().find(|r| {
                    st.rule_sts
                        .get(&r.name)
                        .and_then(|s| s.doc.enabled)
                        .unwrap_or(r.on)
                        && r.matches(name, it)
                });
                let Some(rule) = rule else {
                    rec.outcome = UNMATCHED.to_owned();
                    seen.push(rec);
                    continue;
                };
                rec.rule.clone_from(&rule.name);
                if it.source().is_none() {
                    rec.outcome = NO_SOURCE.to_owned();
                    seen.push(rec);
                    continue;
                }
                let mut ep = None;
                if rule.episodes {
                    if let Some(k) = episode_key(&it.title) {
                        let known = st
                            .rule_sts
                            .get(&rule.name)
                            .is_some_and(|s| s.eps.contains(&k));
                        if known || pending_eps.contains(&(rule.name.clone(), k.clone())) {
                            rec.outcome = DUPLICATE.to_owned();
                            seen.push(rec);
                            continue;
                        }
                        ep = Some(k);
                    }
                }
                let n = per_rule.entry(rule.name.as_str()).or_default();
                if *n >= rule.per_poll {
                    res.deferred = res.deferred.saturating_add(1);
                    continue;
                }
                *n = n.saturating_add(1);
                if let Some(k) = &ep {
                    pending_eps.insert((rule.name.clone(), k.clone()));
                }
                plans.push(Plan {
                    item: it.clone(),
                    rule: rule.clone(),
                    ep,
                });
            }
        }

        // The adds, without the lock.
        let api = self.shared.upgrade().map(ClientApi);
        let mut dones: Vec<(Plan, RssItem)> = Vec::new();
        for p in plans {
            if lock(&self.st).stopped {
                res.deferred = res.deferred.saturating_add(1);
                continue;
            }
            let mut rec = RssItem {
                key: p.item.key.clone(),
                title: p.item.title.clone(),
                seen: now,
                size: p.item.size,
                rule: p.rule.name.clone(),
                ..RssItem::default()
            };
            let mut req = AddRequest::default();
            req.category.clone_from(&p.rule.category);
            req.paused = p.rule.paused;
            let added = match (&api, p.item.source()) {
                (None, _) | (_, None) => Err(ApiError::NotRunning),
                (Some(api), Some(ItemSource::Magnet(m))) => {
                    rec.source = "magnet".to_owned();
                    api.add(Source::Magnet(m.to_owned()), req)
                }
                (Some(api), Some(ItemSource::Url(u))) => {
                    rec.source = "url".to_owned();
                    api.add_url(u, req)
                }
            };
            match added {
                Ok(s) => {
                    rec.outcome = ADDED.to_owned();
                    rec.torrent.clone_from(&s.id);
                    res.added = res.added.saturating_add(1);
                    self.hub.emit(events::Event {
                        kind: events::RSS_ADDED,
                        torrent: s.id,
                        name: s.name,
                        category: s.category,
                        state: s.state,
                        feed: name.to_owned(),
                        rule: p.rule.name.clone(),
                        title: p.item.title.clone(),
                        ..events::Event::default()
                    });
                }
                Err(ApiError::Exists(_)) => rec.outcome = EXISTS.to_owned(),
                Err(e @ ApiError::BadRequest(_)) => {
                    rec.outcome = FAILED.to_owned();
                    rec.error = e.to_string();
                    rec.attempts = RSS_MAX_ATTEMPTS;
                    res.failed = res.failed.saturating_add(1);
                }
                Err(e @ ApiError::Fetch(_)) if !lock(&self.st).stopped => {
                    rec.outcome = FAILED.to_owned();
                    rec.error = e.to_string();
                    res.failed = res.failed.saturating_add(1);
                }
                Err(e) => {
                    // It may pass later: max_torrents, too many URL downloads, the client
                    // down, the role stopping.
                    res.deferred = res.deferred.saturating_add(1);
                    if res.error.is_empty() {
                        res.error = e.to_string();
                    }
                    continue;
                }
            }
            dones.push((p, rec));
        }

        // What was seen and added; the ETag and Last-Modified only when nothing was left for
        // later.
        {
            let mut g = lock(&self.st);
            let st = &mut *g;
            if let Some(f) = st.feeds.get(name) {
                for (p, mut rec) in dones {
                    if rec.outcome == FAILED {
                        let before = f
                            .index
                            .get(&rec.key)
                            .and_then(|i| f.doc.items.get(*i))
                            .map_or(0, |o| o.attempts);
                        rec.attempts = rec.attempts.max(before.saturating_add(1));
                    }
                    if rec.outcome == ADDED || rec.outcome == EXISTS {
                        if let Some(rs) = st.rule_sts.get_mut(&p.rule.name) {
                            if let Some(ep) = p.ep {
                                if rs.eps.insert(ep.clone()) {
                                    rs.doc.episodes.push(ep);
                                    if rs.doc.episodes.len() > MAX_EPISODES {
                                        let old = rs.doc.episodes.remove(0);
                                        rs.eps.remove(&old);
                                    }
                                }
                            }
                            if rec.outcome == ADDED {
                                rs.doc.added = rs.doc.added.saturating_add(1);
                                rs.doc.last_added = Some(now);
                            }
                        }
                    }
                    seen.push(rec);
                }
            }
        }
        let validators = if res.deferred > 0 {
            (etag, last_mod)
        } else {
            (a.etag, a.last_modified)
        };
        self.finish(name, &mut res, seen, Some(validators));
        res
    }

    /// Records a poll's result and the items it saw (`validators`, the ETag and Last-Modified
    /// kept, unless it failed), and saves the state.
    fn finish(
        &self,
        name: &str,
        res: &mut RssPollResult,
        seen: Vec<RssItem>,
        validators: Option<(String, String)>,
    ) {
        {
            let mut g = lock(&self.st);
            let st = &mut *g;
            let history = st.cfg.as_ref().map(BitTorrentRss::history);
            let Some(f) = st.feeds.get_mut(name) else {
                return;
            };
            f.polling = false;
            f.polls = f.polls.saturating_add(1);
            match res.result.as_str() {
                RESULT_ERROR => f.errors = f.errors.saturating_add(1),
                RESULT_NOT_MODIFIED => f.not_modified = f.not_modified.saturating_add(1),
                _ => {}
            }
            let n = |v: usize| u64::try_from(v).unwrap_or(u64::MAX);
            f.added = f.added.saturating_add(n(res.added));
            f.failed = f.failed.saturating_add(n(res.failed));
            f.last = Some(res.clone());
            f.doc.last_poll = Some(res.time);
            f.doc.last_result.clone_from(&res.result);
            f.doc.last_error.clone_from(&res.error);
            if let Some((etag, lm)) = validators {
                f.doc.etag = clip(&etag, 1024).to_owned();
                f.doc.last_modified = clip(&lm, 256).to_owned();
            }
            for it in seen {
                if let Some(i) = f.index.get(&it.key).copied() {
                    // Tried again: it moves to the end, as the newest.
                    if i < f.doc.items.len() {
                        f.doc.items.remove(i);
                    }
                    f.reindex();
                }
                f.index.insert(it.key.clone(), f.doc.items.len());
                f.doc.items.push(it);
            }
            if let Some(n) = history {
                f.trim(n);
            }
            st.dirty = true;
        }
        match res.result.as_str() {
            RESULT_ERROR => {
                akit_observe::warn!(
                    Bittorrent,
                    "bittorrent.client: rss feed {name}: {}",
                    res.error
                );
            }
            _ if res.added > 0 || res.failed > 0 => akit_observe::info!(
                Bittorrent,
                "bittorrent.client: rss feed {name}: {} items, {} new, {} added, {} failed, {} left for later",
                res.items,
                res.new,
                res.added,
                res.failed,
                res.deferred
            ),
            _ => akit_observe::debug!(
                Bittorrent,
                "bittorrent.client: rss feed {name}: {} items, {} new",
                res.items,
                res.new
            ),
        }
        self.save();
    }

    /// Writes `rss.json` when something changed.
    fn save(&self) {
        let _order = lock(&self.save_mu);
        let (doc, dir) = {
            let mut g = lock(&self.st);
            if !g.dirty || !g.loaded {
                return;
            }
            let doc = state::Doc {
                feeds: g
                    .feeds
                    .iter()
                    .map(|(n, f)| (n.clone(), f.doc.clone()))
                    .collect(),
                rules: g
                    .rule_sts
                    .iter()
                    .map(|(n, r)| (n.clone(), r.doc.clone()))
                    .collect(),
            };
            g.dirty = false;
            (doc, g.dir.clone())
        };
        let res = state::save(&dir, &doc, now_ms());
        let mut g = lock(&self.st);
        let msg = match res {
            Ok(()) => String::new(),
            Err(e) => {
                // The next save tries again.
                g.dirty = true;
                e
            }
        };
        if msg != g.save_err {
            let p = dir.join(state::STATE_FILE);
            if msg.is_empty() {
                akit_observe::info!(
                    Bittorrent,
                    "bittorrent.client: rss: {} is saved again",
                    p.display()
                );
            } else {
                akit_observe::error!(
                    Bittorrent,
                    "bittorrent.client: rss: saving {}: {msg}",
                    p.display()
                );
            }
        }
        g.save_err = msg;
    }

    /// Ends the loop and the polls, the downloads under way cancelled, and saves the state.
    pub(crate) fn stop(&self) {
        let (wake, thread, cancels) = {
            let mut g = lock(&self.st);
            g.stopped = true;
            (
                g.wake.take(),
                g.thread.take(),
                std::mem::take(&mut g.cancels),
            )
        };
        // Cancelled outside the lock: a request's callback may run on this thread.
        for (_, t) in cancels {
            t.cancel();
        }
        if let Some(tx) = wake {
            let _ = tx.try_send(());
        }
        if let Some(h) = thread {
            let _ = h.join();
        }
        let workers = {
            let mut g = lock(&self.st);
            while g.running > 0 {
                g = self
                    .idle
                    .wait(g)
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
            }
            g.http = None;
            std::mem::take(&mut g.workers)
        };
        for h in workers {
            let _ = h.join();
        }
        self.save();
    }

    /// The feeds and the rules.
    pub(crate) fn status(&self) -> RssStatus {
        let g = lock(&self.st);
        let mut out = RssStatus {
            configured: g.cfg.is_some(),
            error: g.save_err.clone(),
            ..RssStatus::default()
        };
        let Some(cfg) = &g.cfg else { return out };
        let now = self.now();
        for fc in &cfg.feeds {
            let Some(f) = g.feeds.get(&fc.name) else {
                continue;
            };
            let enabled = f.doc.enabled.unwrap_or_else(|| fc.on());
            out.feeds.push(RssFeedStatus {
                name: fc.name.clone(),
                url: parse_http_url(&fc.url)
                    .map(|u| u.plain())
                    .unwrap_or_default(),
                title: f.doc.title.clone(),
                enabled,
                toggled: f.doc.enabled.is_some(),
                interval: fc.every(),
                polling: f.polling,
                last_poll: f.doc.last_poll,
                next_poll: enabled.then(|| {
                    f.doc
                        .last_poll
                        .map_or(now, |t| t.saturating_add(ms(fc.every())))
                }),
                last: f.last.clone(),
                last_result: f.doc.last_result.clone(),
                last_error: f.doc.last_error.clone(),
                seen: f.doc.items.len(),
                polls: f.polls,
                errors: f.errors,
                added: f.added,
                failed: f.failed,
            });
        }
        for (r, c) in g.rules.iter().zip(&cfg.rules) {
            let rs = g.rule_sts.get(&r.name);
            out.rules.push(RssRuleStatus {
                name: r.name.clone(),
                enabled: rs.and_then(|s| s.doc.enabled).unwrap_or(r.on),
                toggled: rs.is_some_and(|s| s.doc.enabled.is_some()),
                feeds: c.feeds.clone(),
                category: r.category.clone(),
                episodes: r.episodes,
                episodes_seen: rs.map_or(0, |s| s.doc.episodes.len()),
                added: rs.map_or(0, |s| s.doc.added),
                last_added: rs.and_then(|s| s.doc.last_added),
            });
        }
        out
    }

    /// The items seen, the newest first, of `feed` (every feed when empty) and `outcome`
    /// (every outcome when empty), at most `limit` ([`DEFAULT_RSS_ITEMS_PAGE`] when 0, at most
    /// [`MAX_RSS_ITEMS_PAGE`]), and how many match.
    pub(crate) fn items(
        &self,
        feed: &str,
        outcome: &str,
        limit: usize,
    ) -> Result<(Vec<RssItem>, usize), RssError> {
        let limit = if limit == 0 {
            DEFAULT_RSS_ITEMS_PAGE
        } else {
            limit.min(MAX_RSS_ITEMS_PAGE)
        };
        let g = lock(&self.st);
        let Some(cfg) = &g.cfg else {
            return Ok((Vec::new(), 0));
        };
        if !feed.is_empty() && cfg.feed(feed).is_none() {
            return Err(RssError::NoFeed);
        }
        // Each feed's items are the oldest first: the newest of each, merged by time.
        let mut all: Vec<(&str, &RssItem)> = g
            .feeds
            .iter()
            .filter(|(n, _)| feed.is_empty() || n.as_str() == feed)
            .flat_map(|(n, f)| f.doc.items.iter().map(move |it| (n.as_str(), it)))
            .filter(|(_, it)| outcome.is_empty() || it.outcome == outcome)
            .collect();
        let total = all.len();
        all.sort_by(|a, b| b.1.seen.cmp(&a.1.seen).then_with(|| a.0.cmp(b.0)));
        let out = all
            .into_iter()
            .take(limit)
            .map(|(n, it)| RssItem {
                feed: n.to_owned(),
                ..it.clone()
            })
            .collect();
        Ok((out, total))
    }

    /// Polls feed `name` now, enabled or not, on the caller's thread, and returns what the poll
    /// did.
    pub(crate) fn poll_now(&self, name: &str) -> Result<RssPollResult, RssError> {
        {
            let mut g = lock(&self.st);
            let st = &mut *g;
            if st.stopped {
                return Err(RssError::NotRunning);
            }
            if st.cfg.as_ref().and_then(|c| c.feed(name)).is_none() {
                return Err(RssError::NoFeed);
            }
            let f = st.feeds.get_mut(name).ok_or(RssError::NoFeed)?;
            if f.polling {
                return Err(RssError::Busy);
            }
            f.polling = true;
            st.running = st.running.saturating_add(1);
        }
        let res = self.poll(name);
        let mut g = lock(&self.st);
        g.running = g.running.saturating_sub(1);
        drop(g);
        self.idle.notify_all();
        Ok(res)
    }

    /// Turns feed `name` on or off, whatever the config says, or back to the config with
    /// `None`; `data_dir` keeps the choice.
    pub(crate) fn set_feed_enabled(&self, name: &str, on: Option<bool>) -> Result<(), RssError> {
        {
            let mut g = lock(&self.st);
            let st = &mut *g;
            if st.cfg.as_ref().and_then(|c| c.feed(name)).is_none() {
                return Err(RssError::NoFeed);
            }
            let f = st.feeds.get_mut(name).ok_or(RssError::NoFeed)?;
            f.doc.enabled = on;
            st.dirty = true;
        }
        self.save();
        Ok(())
    }

    /// Turns rule `name` on or off, whatever the config says, or back to the config with
    /// `None`; `data_dir` keeps the choice.
    pub(crate) fn set_rule_enabled(&self, name: &str, on: Option<bool>) -> Result<(), RssError> {
        {
            let mut g = lock(&self.st);
            let st = &mut *g;
            if st.cfg.is_none() {
                return Err(RssError::NoRule);
            }
            let r = st.rule_sts.get_mut(name).ok_or(RssError::NoRule)?;
            r.doc.enabled = on;
            st.dirty = true;
        }
        self.save();
        Ok(())
    }

    /// The feeds' counters, as `/metrics` carries them.
    pub(crate) fn write_metrics(&self, w: &mut TextWriter) {
        let lines: Vec<(String, [u64; 5])> = {
            let g = lock(&self.st);
            let Some(cfg) = &g.cfg else { return };
            cfg.feeds
                .iter()
                .filter_map(|fc| {
                    let f = g.feeds.get(&fc.name)?;
                    let ok = f
                        .polls
                        .saturating_sub(f.errors)
                        .saturating_sub(f.not_modified);
                    Some((
                        fc.name.clone(),
                        [ok, f.not_modified, f.errors, f.added, f.failed],
                    ))
                })
                .collect()
        };
        if lines.is_empty() {
            return;
        }
        let polls = "akit_bittorrent_rss_polls_total";
        w.family(
            polls,
            "counter",
            "Polls of an RSS feed since akit started, by result: ok, not_modified (304) or error.",
        );
        for (name, v) in &lines {
            for (result, n) in [
                (RESULT_OK, v[0]),
                (RESULT_NOT_MODIFIED, v[1]),
                (RESULT_ERROR, v[2]),
            ] {
                w.sample_u64(polls, n, &[("feed", name.as_str()), ("result", result)]);
            }
        }
        let added = "akit_bittorrent_rss_items_added_total";
        w.family(
            added,
            "counter",
            "Torrents the rules added from an RSS feed's items since akit started.",
        );
        for (name, v) in &lines {
            w.sample_u64(added, v[3], &[("feed", name.as_str())]);
        }
        let failed = "akit_bittorrent_rss_items_failed_total";
        w.family(
            failed,
            "counter",
            "Items of an RSS feed a rule picked whose torrent could not be added, since akit started.",
        );
        for (name, v) in &lines {
            w.sample_u64(failed, v[4], &[("feed", name.as_str())]);
        }
    }

    /// Sets the loop's tick and the clock (tests).
    #[cfg(test)]
    pub(crate) fn set_clock(&self, tick: Duration, clock: Option<Clock>) {
        self.tick.store(
            u64::try_from(tick.as_millis()).unwrap_or(1),
            Ordering::Relaxed,
        );
        *lock(&self.clock) = clock;
    }

    /// Whether the feeds' HTTP client is made (tests).
    #[cfg(test)]
    pub(crate) fn has_client(&self) -> bool {
        lock(&self.st).http.is_some()
    }
}

/// `loc`, a redirect's Location, resolved against `base`.
fn resolve(base: &str, loc: &str) -> String {
    let has_scheme = loc.split_once(':').is_some_and(|(s, _)| {
        let mut b = s.bytes();
        b.next().is_some_and(|c| c.is_ascii_alphabetic())
            && b.all(|c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'-' | b'.'))
    });
    if has_scheme {
        return loc.to_owned();
    }
    let (scheme, rest) = base.split_once("://").unwrap_or(("http", base));
    if let Some(r) = loc.strip_prefix("//") {
        return format!("{scheme}://{r}");
    }
    let host_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let host = rest.get(..host_end).unwrap_or("");
    let path = rest.get(host_end..).unwrap_or("");
    let path = path.split(['?', '#']).next().unwrap_or("");
    if loc.starts_with('/') {
        format!("{scheme}://{host}{loc}")
    } else if loc.starts_with('?') {
        format!("{scheme}://{host}{path}{loc}")
    } else {
        let dir = path
            .rfind('/')
            .map_or("/", |i| path.get(..=i).unwrap_or("/"));
        format!("{scheme}://{host}{dir}{loc}")
    }
}

/// The URL as errors show it: without its user and query, where a passkey may be.
fn shown(url: &str) -> String {
    parse_http_url(url).map_or_else(|| "the feed".to_owned(), |u| u.plain())
}

fn fetch_error(url: &str, why: impl std::fmt::Display) -> String {
    format!(
        "bittorrent: the feed could not be downloaded: {}: {why}",
        shown(url)
    )
}

/// Downloads feed `fc`, following at most [`MAX_REDIRECTS`] redirects, http or https only,
/// within `timeout`: its answer, 200 with a body or 304; the status answered last and why
/// not.
fn fetch_feed(
    client: &Client,
    fc: &BitTorrentRssFeed,
    timeout: Duration,
    etag: &str,
    last_mod: &str,
    token: &CancelToken,
) -> Result<Answer, (u16, String)> {
    let mut headers: Vec<(String, String)> = vec![(
        "Accept".to_owned(),
        "application/rss+xml, application/atom+xml, application/xml;q=0.9, text/xml;q=0.9, \
         */*;q=0.5"
            .to_owned(),
    )];
    let mut set = |k: &str, v: String| {
        headers.retain(|(h, _)| !h.eq_ignore_ascii_case(k));
        headers.push((k.to_owned(), v));
    };
    for (k, v) in &fc.headers {
        set(k, v.clone());
    }
    for (k, env) in &fc.headers_env {
        if let Ok(v) = std::env::var(env) {
            set(k, v);
        }
    }
    if !etag.is_empty() {
        set("If-None-Match", etag.to_owned());
    }
    if !last_mod.is_empty() {
        set("If-Modified-Since", last_mod.to_owned());
    }
    if parse_http_url(&fc.url).is_none() {
        return Err((0, fetch_error(&fc.url, "not an http or https URL")));
    }
    let start = Instant::now();
    let deadline = start.checked_add(timeout).unwrap_or(start);
    let mut at = fc.url.clone();
    let mut status = 0;
    for _ in 0..=MAX_REDIRECTS {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err((status, fetch_error(&at, "the timeout passed")));
        }
        let mut req = ClientRequest::get(&at).timeout(left).cancel_with(token);
        for (k, v) in &headers {
            req = req.header(k, v);
        }
        let (tx, rx) = sync_channel(1);
        // On an I/O thread (or the thread that cancels): hands the answer over, never waits.
        client.request(req, move |r| {
            let _ = tx.try_send(r.map(|resp| {
                let h = |k: &str| resp.headers.get(k).unwrap_or("").to_owned();
                Answer {
                    status: resp.status,
                    etag: h("etag"),
                    last_modified: h("last-modified"),
                    location: h("location"),
                    body: if resp.status == 200 {
                        resp.body
                    } else {
                        Vec::new()
                    },
                }
            }));
        });
        // The request's timeout ends it; this only guards against an answer that never comes.
        let a = match rx.recv_timeout(left.saturating_add(Duration::from_secs(5))) {
            Ok(Ok(a)) => a,
            Ok(Err(e)) => {
                let why = if token.is_cancelled() {
                    "the role stopped".to_owned()
                } else {
                    e.to_string()
                };
                return Err((status, fetch_error(&at, why)));
            }
            Err(_) => {
                token.cancel();
                return Err((status, fetch_error(&at, "the timeout passed")));
            }
        };
        status = a.status;
        if a.status == 200 || a.status == 304 {
            return Ok(a);
        }
        let loc = a.location.trim();
        if !(300..400).contains(&a.status) || loc.is_empty() {
            return Err((status, fetch_error(&at, format!("answered {}", a.status))));
        }
        let next = resolve(&at, loc);
        if parse_http_url(&next).is_none() {
            let scheme = next.split(':').next().unwrap_or("");
            return Err((
                status,
                fetch_error(&at, format!("redirects to {:?}", format!("{scheme}:"))),
            ));
        }
        at = next;
    }
    Err((
        status,
        fetch_error(&fc.url, format!("more than {MAX_REDIRECTS} redirects")),
    ))
}

impl ClientApi {
    /// The RSS auto-download's feeds and rules, fit's `RSS`.
    #[must_use]
    pub fn rss(&self) -> RssStatus {
        self.0.rss.status()
    }

    /// The items seen, fit's `RSSItems`: the newest first, of `feed` (every feed when empty)
    /// and `outcome` (every outcome when empty), at most `limit` (100 when 0, at most 1000), and
    /// how many match.
    ///
    /// # Errors
    ///
    /// A feed the config does not have.
    pub fn rss_items(
        &self,
        feed: &str,
        outcome: &str,
        limit: usize,
    ) -> Result<(Vec<RssItem>, usize), RssError> {
        self.0.rss.items(feed, outcome, limit)
    }

    /// Polls feed `name` now, enabled or not, fit's `PollFeed`: it waits for the download and
    /// the adds, on the caller's thread, never an I/O thread's.
    ///
    /// # Errors
    ///
    /// A feed the config does not have, one being polled, the role stopped.
    pub fn poll_feed(&self, name: &str) -> Result<RssPollResult, RssError> {
        self.0.rss.poll_now(name)
    }

    /// Turns feed `name` on or off whatever the config says, or back to it with `None`; the
    /// state is saved at once.
    ///
    /// # Errors
    ///
    /// A feed the config does not have.
    pub fn set_feed_enabled(&self, name: &str, on: Option<bool>) -> Result<(), RssError> {
        self.0.rss.set_feed_enabled(name, on)
    }

    /// Turns rule `name` on or off whatever the config says, or back to it with `None`.
    ///
    /// # Errors
    ///
    /// A rule the config does not have.
    pub fn set_rule_enabled(&self, name: &str, on: Option<bool>) -> Result<(), RssError> {
        self.0.rss.set_rule_enabled(name, on)
    }
}

// The answers' JSON, as fit's encoding/json writes its types.

fn time_member(b: &mut String, key: &str, ms: Option<i64>) {
    if let Some(t) = ms {
        let _ = write!(b, ",\"{key}\":");
        write_string(b, &fmt_ms(t));
    }
}

fn str_member(b: &mut String, key: &str, v: &str, omit_empty: bool) {
    if omit_empty && v.is_empty() {
        return;
    }
    let _ = write!(b, ",\"{key}\":");
    write_string(b, v);
}

/// An item as fit's JSON writes an `RSSItem`.
pub(crate) fn item_json(b: &mut String, it: &RssItem) {
    b.push('{');
    if !it.feed.is_empty() {
        b.push_str("\"feed\":");
        write_string(b, &it.feed);
        b.push(',');
    }
    b.push_str("\"key\":");
    write_string(b, &it.key);
    str_member(b, "title", &it.title, false);
    str_member(b, "seen", &fmt_ms(it.seen), false);
    str_member(b, "outcome", &it.outcome, false);
    str_member(b, "rule", &it.rule, true);
    str_member(b, "torrent", &it.torrent, true);
    if it.size != 0 {
        let _ = write!(b, ",\"size\":{}", it.size);
    }
    str_member(b, "source", &it.source, true);
    str_member(b, "error", &it.error, true);
    if it.attempts != 0 {
        let _ = write!(b, ",\"attempts\":{}", it.attempts);
    }
    b.push('}');
}

/// A poll's result as fit's JSON writes an `RSSPollResult`.
pub(crate) fn poll_json(b: &mut String, r: &RssPollResult) {
    b.push_str("{\"feed\":");
    write_string(b, &r.feed);
    b.push_str(",\"time\":");
    write_string(b, &fmt_ms(r.time));
    str_member(b, "result", &r.result, false);
    if r.status != 0 {
        let _ = write!(b, ",\"status\":{}", r.status);
    }
    str_member(b, "error", &r.error, true);
    let _ = write!(
        b,
        ",\"items\":{},\"new\":{},\"added\":{},\"failed\":{},\"deferred\":{}",
        r.items, r.new, r.added, r.failed, r.deferred
    );
    if r.truncated {
        b.push_str(",\"truncated\":true");
    }
    b.push('}');
}

/// A feed as fit's JSON writes an `RSSFeedStatus`; its interval in nanoseconds, as Go's
/// `time.Duration`.
pub(crate) fn feed_json(b: &mut String, f: &RssFeedStatus) {
    b.push_str("{\"name\":");
    write_string(b, &f.name);
    str_member(b, "url", &f.url, false);
    str_member(b, "title", &f.title, true);
    let _ = write!(b, ",\"enabled\":{}", f.enabled);
    if f.toggled {
        b.push_str(",\"toggled\":true");
    }
    let _ = write!(b, ",\"interval\":{}", f.interval.as_nanos());
    if f.polling {
        b.push_str(",\"polling\":true");
    }
    time_member(b, "last_poll", f.last_poll);
    time_member(b, "next_poll", f.next_poll);
    if let Some(l) = &f.last {
        b.push_str(",\"last\":");
        poll_json(b, l);
    }
    str_member(b, "last_result", &f.last_result, true);
    str_member(b, "last_error", &f.last_error, true);
    let _ = write!(
        b,
        ",\"seen\":{},\"polls\":{},\"errors\":{},\"added\":{},\"failed\":{}}}",
        f.seen, f.polls, f.errors, f.added, f.failed
    );
}

/// A rule as fit's JSON writes an `RSSRuleStatus`.
pub(crate) fn rule_json(b: &mut String, r: &RssRuleStatus) {
    b.push_str("{\"name\":");
    write_string(b, &r.name);
    let _ = write!(b, ",\"enabled\":{}", r.enabled);
    if r.toggled {
        b.push_str(",\"toggled\":true");
    }
    if !r.feeds.is_empty() {
        b.push_str(",\"feeds\":[");
        for (i, f) in r.feeds.iter().enumerate() {
            if i > 0 {
                b.push(',');
            }
            write_string(b, f);
        }
        b.push(']');
    }
    str_member(b, "category", &r.category, true);
    if r.episodes {
        b.push_str(",\"episodes\":true");
    }
    let _ = write!(
        b,
        ",\"episodes_seen\":{},\"added\":{}",
        r.episodes_seen, r.added
    );
    time_member(b, "last_added", r.last_added);
    b.push('}');
}

/// The RSS auto-download as fit's JSON writes an `RSSStatus`.
pub(crate) fn status_json(b: &mut String, s: &RssStatus) {
    let _ = write!(b, "{{\"configured\":{},\"feeds\":[", s.configured);
    for (i, f) in s.feeds.iter().enumerate() {
        if i > 0 {
            b.push(',');
        }
        feed_json(b, f);
    }
    b.push_str("],\"rules\":[");
    for (i, r) in s.rules.iter().enumerate() {
        if i > 0 {
            b.push(',');
        }
        rule_json(b, r);
    }
    b.push(']');
    str_member(b, "error", &s.error, true);
    b.push('}');
}

#[cfg(test)]
mod tests;
