//! The Admin API's HTTP side: akio-http on an engine of its own, one I/O thread (decision 006).
//!
//! Reads (`GET /config`, `/versions`) are answered on the I/O thread from the history, which it
//! holds only to clone an `Arc`. A change's body (`POST /load`, `PUT` and `PATCH /config`) is
//! streamed in under `max_config_bytes`; then the request is detached and handed, as a [`Job`],
//! to the control thread through `submit`, as are `DELETE /config`, `POST /rollback/{n}` and
//! `POST /reload`. That thread makes the change from the running config, under the history's
//! lock, applies or checks it (binding listeners and reading files, which block) and answers it.

use std::fmt;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use akio::{AnyAcceptor, Backend, Config as EngineConfig, Engine, Listener};
use akio_http::{BodyEvent, BodyMode, Context, Detached, HttpConfig, Method, Request, Response};
use akit_config::Errors;
use akit_config::value::{Value, write_string};

use crate::certs::{CertReload, Reloader};
use crate::configs::{Applied, ApplyError, Configs, Mode, Outcome, Refused, SOURCE_ADMIN, Version};
use crate::configs::{Effective, ListenerChange, etag_matches};
use crate::dashboard;
use crate::pointer::{self, Problem};
use crate::redact;

/// The header that carries the version of the config a response is about: fit's
/// `Fit-Config-Version`, renamed (decision 037).
pub const VERSION_HEADER: &str = "Akit-Config-Version";

/// The header set, to `1`, on the answer of a dry run that passed: the config was checked, not
/// applied, and [`VERSION_HEADER`] and `ETag` are still the running config's. fit's `Fit-Dry-Run`,
/// renamed (decision 037).
pub const DRY_RUN_HEADER: &str = "Akit-Dry-Run";

/// What the control thread is given: `submit` hands it a [`Job`], and gives it back when it
/// cannot be taken now (its queue is full), to be answered 503. Called on the API's I/O thread:
/// it must not block.
pub type Submit = Box<dyn Fn(Job) -> Result<(), Job> + Send + Sync>;

/// What writes the metrics scrape `GET /metrics` answers with (I37's `Scrape::write`), called
/// on the API's I/O thread: it must not block.
pub type Metrics = Arc<dyn Fn(&mut Vec<u8>) + Send + Sync>;

/// Endpoints of the roles the binary runs (I141: the media libraries' `/media/library`): each
/// answers the requests whose path is its prefix or below it, and returns false for a path that
/// is not its own. They answer on the API's thread and must not block.
pub type Endpoint = Arc<dyn Fn(&mut Context) -> bool + Send + Sync>;

/// A request of the roles' endpoints made in process (I168): the assistant's media tools read
/// them, and the media steps of its proposals a person applies act on them, as the console's
/// user `user`.
#[derive(Debug, Clone)]
pub struct LocalRequest {
    /// The method.
    pub method: Method,
    /// The path, and the query without its `?`.
    pub path: String,
    /// See [`path`](Self::path).
    pub query: String,
    /// The console's user it is made for; empty for a read.
    pub user: String,
    /// The body.
    pub body: Vec<u8>,
}

/// The roles' endpoints made in process (I168), by prefix as [`Endpoint`]s are: each answers a
/// request under its prefix through the reply, called once, on whichever thread the answer is
/// made. Called on the assistant's tools' pool or an apply's: it must not block.
pub type LocalEndpoint = Arc<dyn Fn(LocalRequest, Box<dyn FnOnce(Response) + Send>) + Send + Sync>;

/// How long the assistant's read of a role's endpoint waits for its answer, made on the role's
/// own pool.
const LOCAL_TIMEOUT: Duration = Duration::from_secs(30);

/// Where the Admin API serves a cluster manager's endpoints (I139c), fit's
/// `cluster.AdminAPIPrefix`: [`Options::cluster_api`]'s, not the API's own surface.
pub const CLUSTER_PREFIX: &str = "/cluster";

/// What writes what akit is doing now, as the members of `GET /status`'s object after the running
/// config's version, applied time and source (I63's `Scrape::write_status`): comma-separated, with
/// no comma before the first or after the last. Called on the API's I/O thread: it must not block.
pub type Live = Arc<dyn Fn(&mut String) + Send + Sync>;

/// The content type of a Prometheus text scrape, as fit's `GET /metrics` sends it.
pub const METRICS_CONTENT_TYPE: &str = "text/plain; version=0.0.4; charset=utf-8";

/// The Admin API's settings beside the config's: its timeouts, backend and metrics.
#[derive(Clone)]
#[non_exhaustive]
pub struct Options {
    /// The akio backend of the API's and the consoles' listeners; `None` (the default) leaves it
    /// to akio: epoll (kqueue on macOS), or io_uring with akio's `AKIO_DEFAULT_BACKEND=uring` on
    /// Linux.
    pub backend: Option<Backend>,
    /// How long a request's head may take to arrive: 10 s, as fit's.
    pub head_timeout: Duration,
    /// How long a request's body may go without a byte: 60 s, as fit's read timeout.
    pub body_timeout: Duration,
    /// How long a connection may wait for its next request: 60 s, as fit's.
    pub idle_timeout: Duration,
    /// The scrape `GET /metrics` answers with, as fit's Admin API serves it; 404 without one.
    pub metrics: Option<Metrics>,
    /// What `GET /status` says akit is doing now (I63); without it, nothing: no listeners, no
    /// upstreams, no certificates.
    pub status: Option<Live>,
    /// The access lists the API's connections are checked against at accept (I87): the running
    /// graph's `admin.access`, then its global access; every address served without it. Changed
    /// by [`Server::set_access`]. Not asked of a Unix socket's peers.
    pub access: Option<Arc<akit_access::Policy>>,
    /// The access lists the console's connections are checked against at accept (I90): the
    /// running graph's `admin.console.access`, then its global access; every address served
    /// without it. Changed by [`Server::set_console_access`].
    pub console_access: Option<Arc<akit_access::Policy>>,
    /// The log files akit writes (I81, I83), which `GET /logs` lists and `POST /logs/rotate` and
    /// `POST /logs/cleanup` act on; without it, the outputs are listed with no files.
    pub logs: Option<akit_observe::Files>,
    /// The running roles' link tokens, with their last uses and links (I100), which `GET
    /// /tokens` lists; without it, the tokens the running config holds.
    pub tokens: Option<crate::tokens::TokenViews>,
    /// The running roles' modules of the pages (I109), which the console serves beside the
    /// config's own; none without it.
    pub modules: Option<akit_roles::pages::Modules>,
    /// The roles' endpoints, by prefix (I141); none without them.
    pub endpoints: Vec<(&'static str, Endpoint)>,
    /// The roles' endpoints the assistant calls in process (I168), by prefix; none without them.
    pub local: Vec<(&'static str, LocalEndpoint)>,
    /// The prefixes of [`endpoints`](Self::endpoints) whose requests with a body (any method but
    /// GET and HEAD) have it streamed in, for the endpoint to read with [`Context::on_body`]
    /// within bounds of its own (I157: the BitTorrent roles' `.torrent` uploads); the others'
    /// bodies are buffered, as the API's own.
    pub streamed: Vec<&'static str>,
    /// How long after it was accepted a console connection without a valid session is closed
    /// (fit's `UnauthIdleTimeout`, [`crate::console::UNAUTH_TIMEOUT`]); tests shorten it.
    pub console_unauth_timeout: Duration,
    /// How long a console connection with a valid session may go between requests (fit's
    /// `IdleTimeout`, [`crate::console::IDLE_TIMEOUT`]); tests shorten it.
    pub console_idle_timeout: Duration,
    /// How long past its time a console connection without a valid session is kept while a
    /// request is served on it (fit's grace); `None`: `console_unauth_timeout`, as fit's. Tests
    /// lengthen it.
    pub console_grace: Option<Duration>,
    /// What `GET /node` reads of the running akit (I131): the roles running and whether the
    /// running config counts requests; none and no without it.
    pub node: Option<crate::node::NodeView>,
    /// The cluster manager's console module, `cluster` (I132), which `admin.console` serves
    /// beside the config's own; none without it.
    pub cluster: Option<akit_roles::pages::ModuleRef>,
    /// The largest body the console takes for the cluster module's node switcher (I134): the
    /// manager's `max_response_bytes`; 0 without a manager.
    pub cluster_max_body: usize,
    /// The cluster manager's endpoints for `akit cluster` (I139c), which the Admin API serves at
    /// `/cluster` and under it, behind its token, and the console does not: none on an akit that
    /// manages no members.
    pub cluster_api: Option<Endpoint>,
    /// The origins the console's pages may load media from (I149): the listeners of the
    /// running `vod` and `hls` routes, for the console's `Host` as the browser sent it; added to
    /// its Content-Security-Policy, as fit's console `Sources`. None without it.
    pub media_origins: Option<MediaOrigins>,
    /// What makes the console's assistant (I160) when `admin.assistant` and `admin.console` are
    /// set: the assistant's crate's (`akit_assistant::attach`, I215); none without it, and an
    /// `admin.assistant` is then not served.
    pub assistant: Option<crate::assistant::Maker>,
    /// The capabilities `GET /node` lists besides the API's own: those of the packages akit is
    /// built with (I215).
    pub capabilities: Vec<&'static str>,
    /// Endpoints answered at once from the request, by prefix (I215: the cache's `/cache`),
    /// their bodies (any method but GET and HEAD) read as a config's: JSON within
    /// `max_config_bytes`. Called in process by the assistant too.
    pub json_endpoints: Vec<(&'static str, JsonEndpoint)>,
    /// The differences `GET /config/check` lists besides the API's own (I215: the cache zones'),
    /// each found in the running config's effective JSON.
    pub drift: Vec<crate::check::DriftCheck>,
    /// What this binary was built with (fit's `builtRoles`): the IDs of its roles and the
    /// capabilities of the Admin API's parts, which `GET /api/workbench` sends as `built` for the
    /// workbench to hide the pages of a feature built without. `None`: `null`, and every page
    /// shows, as a role's own console.
    pub built: Option<Vec<&'static str>>,
}

/// An endpoint of [`Options::json_endpoints`]: the answer to a request. Called with `false`
/// before a body is read, it answers at once (a read, a method it does not take), or answers
/// `None` to have the body read and be called again with it and `true`.
pub type JsonEndpoint = Arc<dyn Fn(&LocalRequest, bool) -> Option<Response> + Send + Sync>;

/// The origins of [`Options::media_origins`], for the console's `Host`.
pub type MediaOrigins = Arc<dyn Fn(&str) -> Vec<String> + Send + Sync>;

impl fmt::Debug for Options {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Options")
            .field("backend", &self.backend)
            .field("head_timeout", &self.head_timeout)
            .field("body_timeout", &self.body_timeout)
            .field("idle_timeout", &self.idle_timeout)
            .field("metrics", &self.metrics.is_some())
            .field("status", &self.status.is_some())
            .field("access", &self.access.is_some())
            .field("console_access", &self.console_access.is_some())
            .field("logs", &self.logs.is_some())
            .field("tokens", &self.tokens.is_some())
            .field("modules", &self.modules)
            .field(
                "endpoints",
                &self.endpoints.iter().map(|(p, _)| *p).collect::<Vec<_>>(),
            )
            .field("streamed", &self.streamed)
            .field(
                "local",
                &self.local.iter().map(|(p, _)| *p).collect::<Vec<_>>(),
            )
            .field("console_unauth_timeout", &self.console_unauth_timeout)
            .field("console_idle_timeout", &self.console_idle_timeout)
            .field("console_grace", &self.console_grace)
            .field("node", &self.node.is_some())
            .field("cluster", &self.cluster.is_some())
            .field("assistant", &self.assistant.is_some())
            .field("capabilities", &self.capabilities)
            .field(
                "json_endpoints",
                &self
                    .json_endpoints
                    .iter()
                    .map(|(p, _)| *p)
                    .collect::<Vec<_>>(),
            )
            .field("drift", &self.drift.len())
            .field("built", &self.built)
            .finish()
    }
}

impl Default for Options {
    fn default() -> Options {
        Options {
            backend: None,
            head_timeout: Duration::from_secs(10),
            body_timeout: Duration::from_secs(60),
            idle_timeout: Duration::from_secs(60),
            metrics: None,
            status: None,
            access: None,
            console_access: None,
            logs: None,
            tokens: None,
            modules: None,
            endpoints: Vec::new(),
            local: Vec::new(),
            streamed: Vec::new(),
            console_unauth_timeout: crate::console::UNAUTH_TIMEOUT,
            console_idle_timeout: crate::console::IDLE_TIMEOUT,
            console_grace: None,
            node: None,
            cluster: None,
            cluster_max_body: 0,
            cluster_api: None,
            media_origins: None,
            assistant: None,
            capabilities: Vec::new(),
            json_endpoints: Vec::new(),
            drift: Vec::new(),
            built: None,
        }
    }
}

/// The largest body of a request other than a change: none is read.
const OTHER_BODY_BYTES: usize = 64 << 10;

/// A change waiting for the control thread: what to change, its `If-Match`, whether it is a dry
/// run, and the request to answer.
pub struct Job(Box<Change>);

struct Change {
    op: Op,
    /// Where the change comes from: [`SOURCE_ADMIN`], or the console's.
    source: &'static str,
    if_match: Option<String>,
    mode: Mode,
    reply: Reply,
}

/// Where a [`Job`]'s answer goes. A job's change is boxed whole, so its size is not moved about.
#[allow(clippy::large_enum_variant)]
enum Reply {
    /// A request detached: answered on its connection.
    Http(Detached),
    /// A change called in process (I163, the assistant's apply of a proposal): the answer handed
    /// to the caller, on the control thread.
    Local(Box<dyn FnOnce(Response) + Send>),
}

impl Reply {
    fn respond(self, resp: Response) {
        match self {
            Reply::Http(d) => d.respond(resp),
            Reply::Local(f) => f(resp),
        }
    }
}

/// What a [`Job`] changes.
pub(crate) enum Op {
    /// `POST /load`: a whole config, the body.
    Load(Vec<u8>),
    /// `PUT /config[/<pointer>]`: the value there set to the body; at the root, a whole config,
    /// kept as written.
    Put(Vec<String>, Vec<u8>),
    /// `PATCH /config[/<pointer>]`: the body merged into the value there.
    Patch(Vec<String>, Vec<u8>),
    /// `DELETE /config/<pointer>`: the value there removed.
    Delete(Vec<String>),
    /// `POST /rollback/{n}`: version `n`'s config applied again.
    Rollback(u64),
    /// `POST /reload`: the running config applied again.
    Reload,
    /// `PUT /config/text` and `POST /config/import` (I91): a text's config, whole or some of its
    /// members; with `import`, the running `admin` kept.
    Text {
        frag: Value,
        members: Vec<String>,
        import: bool,
        /// The text, and its format, which the errors of the config it makes are placed in.
        text: String,
        format: akit_config::Format,
    },
    /// The link tokens of a member (I100).
    Tokens(crate::tokens::TokenOp),
    /// `POST /config/import?format=store` (I93b): a `fitstore` file's config, opened, whole or
    /// some of its members, the running `admin` kept.
    Sealed { frag: Value, members: Vec<String> },
    /// `POST /config/reconcile` (I138): the consistency check's fixes, as patches of the base
    /// config; none applies the config again.
    Reconcile(Vec<crate::check::Patch>),
}

impl Op {
    fn name(&self) -> &'static str {
        match self {
            Op::Load(_) => "load",
            Op::Put(..) => "put",
            Op::Patch(..) => "patch",
            Op::Delete(_) => "delete",
            Op::Rollback(_) => "rollback",
            Op::Reload => "reload",
            Op::Text { .. } => "text",
            Op::Tokens(t) => t.name(),
            Op::Sealed { .. } => "import",
            Op::Reconcile(_) => "reconcile",
        }
    }
}

impl fmt::Debug for Job {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let bytes = match &self.0.op {
            Op::Load(b) | Op::Put(_, b) | Op::Patch(_, b) => b.len(),
            _ => 0,
        };
        f.debug_struct("Job")
            .field("op", &self.0.op.name())
            .field("bytes", &bytes)
            .field("if_match", &self.0.if_match)
            .field("mode", &self.0.mode)
            .finish_non_exhaustive()
    }
}

/// A body as text: 400 when it is not UTF-8.
fn utf8(data: Vec<u8>) -> Result<String, Refused> {
    String::from_utf8(data).map_err(|_| Refused::Request {
        status: 400,
        msg: "the body is not UTF-8".into(),
    })
}

/// A body as one JSON value: 400 when it is not, as fit's `decodeJSON`.
fn body_value(text: &str) -> Result<Value, Refused> {
    akit_config::value::parse(text).map_err(|errs| Refused::Request {
        status: 400,
        msg: format!(
            "the body is not JSON: {}",
            errs.as_slice().first().map_or("", |e| e.msg.as_str())
        ),
    })
}

/// A config sent whole, as standard JSON: 400 with its errors when it is not JSON.
fn whole(text: &str) -> Result<String, Refused> {
    akit_config::value::standardize(text).map_err(|errs| Refused::Apply(ApplyError::Config(errs)))
}

/// `new`, a value sent for the place `tokens` names, with the secrets it sends as
/// [`redact::REDACTED`] put back from `old`, what the running config holds there (I80b); 400 for
/// one with no secret kept at its place.
fn restored(new: &mut Value, old: Option<&Value>, tokens: &[String]) -> Result<(), Problem> {
    redact::restore(new, old, &pointer::string(tokens))
        .map(|_| ())
        .map_err(|msg| Problem::new(400, msg))
}

/// A whole config sent, `text`, with the secrets it sends as [`redact::REDACTED`] put back from
/// the running config `cur`: as it was written when it sends none, or else written out as fit
/// writes an edited config. Left for [`whole`] to refuse when it is not JSON.
fn unredacted(cur: &Version, text: String) -> Result<String, Refused> {
    if !text.contains(redact::REDACTED) {
        return Ok(text);
    }
    let (Ok(mut new), Ok(old)) = (
        akit_config::value::parse(&text),
        akit_config::value::parse(cur.data()),
    ) else {
        return Ok(text);
    };
    match redact::restore(&mut new, Some(&old), "") {
        Ok(true) => Ok(new.to_json()),
        Ok(false) => Ok(text),
        Err(msg) => Err(Refused::Request { status: 400, msg }),
    }
}

/// The running config `cur` with `change` made to it at `tokens`, written out as fit writes an
/// edited config.
fn edited(
    cur: &Version,
    change: impl FnOnce(&mut Value) -> Result<(), Problem>,
) -> Result<String, Refused> {
    let problem = |p: Problem| Refused::Request {
        status: p.status,
        msg: p.msg,
    };
    let mut root = akit_config::value::parse(cur.data()).map_err(|_| Refused::Request {
        status: 500,
        msg: "the running config is not JSON".into(),
    })?;
    change(&mut root).map_err(problem)?;
    Ok(root.to_json())
}

impl Job {
    /// Makes the change from the running config in `configs` and applies it with `apply` (which
    /// loads, compiles and serves a config, or with [`Mode::DryRun`] only checks it: the control
    /// thread's), and answers the request as fit's API answers it. Returns what was applied, for
    /// the caller to report, or `None` when nothing was (a dry run included).
    pub fn run(
        self,
        configs: &Configs,
        apply: impl FnOnce(&str, Mode) -> Result<Applied, ApplyError>,
    ) -> Option<Outcome> {
        let Change {
            op,
            source,
            if_match,
            mode,
            reply,
        } = *self.0;
        let if_match = if_match.as_deref();
        if let Op::Tokens(t) = op {
            let (resp, outcome) =
                crate::tokens::run(t, configs, source, |text, _| apply(text, Mode::Apply));
            reply.respond(resp);
            return outcome;
        }
        let r = match op {
            Op::Load(data) => utf8(data).and_then(|text| {
                configs.change(
                    source,
                    if_match,
                    mode,
                    |cur| whole(&unredacted(cur, text)?),
                    apply,
                )
            }),
            // A whole config, kept as written; the body must be JSON before anything is compared.
            Op::Put(tokens, data) if tokens.is_empty() => utf8(data).and_then(|text| {
                body_value(&text)?;
                configs.change(
                    source,
                    if_match,
                    mode,
                    |cur| whole(&unredacted(cur, text)?),
                    apply,
                )
            }),
            Op::Put(tokens, data) => utf8(data).and_then(|text| {
                let mut v = body_value(&text)?;
                configs.change(
                    source,
                    if_match,
                    mode,
                    |cur| {
                        edited(cur, |root| {
                            restored(&mut v, pointer::lookup(root, &tokens).ok(), &tokens)?;
                            pointer::put(root, &tokens, v)
                        })
                    },
                    apply,
                )
            }),
            Op::Patch(tokens, data) => utf8(data).and_then(|text| {
                let mut v = body_value(&text)?;
                configs.change(
                    source,
                    if_match,
                    mode,
                    |cur| {
                        edited(cur, |root| {
                            let target = pointer::lookup_mut(root, &tokens)?;
                            restored(&mut v, Some(target), &tokens)?;
                            pointer::merge_patch(target, v);
                            Ok(())
                        })
                    },
                    apply,
                )
            }),
            Op::Delete(tokens) => configs.change(
                source,
                if_match,
                mode,
                |cur| edited(cur, |root| pointer::remove(root, &tokens)),
                apply,
            ),
            Op::Rollback(n) => configs.rollback(n, if_match, mode, apply),
            Op::Reload => configs.reapply(source, if_match, mode, apply),
            Op::Text {
                frag,
                members,
                import,
                text,
                format,
            } => configs
                .change(
                    source,
                    if_match,
                    mode,
                    |cur| crate::text::edited(cur, frag, &members, import),
                    apply,
                )
                .map_err(|e| crate::text::placed(e, &text, format)),
            Op::Sealed { frag, members } => configs.change(
                source,
                if_match,
                mode,
                |cur| crate::text::edited(cur, frag, &members, true),
                apply,
            ),
            Op::Reconcile(patches) => configs.change(
                source,
                if_match,
                mode,
                |cur| crate::check::reconciled(cur, &patches),
                apply,
            ),
            // Taken above.
            Op::Tokens(_) => return None,
        };
        match r {
            Ok(o) => {
                let mut resp = json(200, loaded(&o))
                    .header("ETag", &o.etag)
                    .header(VERSION_HEADER, o.version.to_string());
                if o.dry_run {
                    resp = resp.header(DRY_RUN_HEADER, "1");
                }
                reply.respond(resp);
                (!o.dry_run).then_some(o)
            }
            Err(e) => {
                reply.respond(refused(&e));
                None
            }
        }
    }

    /// Answers the request with `status` and `msg`, applying nothing: when akit is shutting
    /// down, or the control thread cannot take it.
    pub fn refuse(self, status: u16, msg: &str) {
        self.0.reply.respond(error(status, msg));
    }
}

/// The answer to a change refused, as fit's `writeUpdateError`.
pub(crate) fn refused_response(e: &Refused) -> Response {
    refused(e)
}

/// The answer to a change refused, as fit's `writeUpdateError`.
fn refused(e: &Refused) -> Response {
    match e {
        Refused::Changed => error(
            412,
            "the config has changed since the ETag given in If-Match",
        ),
        Refused::Request { status, msg } => error(*status, msg),
        Refused::Apply(ApplyError::Config(errs)) => not_applied(errs),
        Refused::Apply(ApplyError::Failed(msg)) => error(
            500,
            &format!("the config was not applied; the running config stays: {msg}"),
        ),
    }
}

/// The Admin API, served.
pub struct Server {
    engine: Engine,
    addr: SocketAddr,
    /// The Unix socket's path, when `address` is `unix/<path>` (A23): removed at shutdown.
    unix: Option<PathBuf>,
    /// The console, when `admin.console` is set (I90).
    console: Option<crate::console::server::Console>,
    /// The TLS certificate's files, read again when they change (I94).
    certs: Option<Reloader>,
    /// The console's assistant, when `admin.assistant` is set (I160).
    assistant: Option<Arc<dyn crate::assistant::ConsoleAssistant>>,
    /// The API for requests made in process (I139b, A306).
    local: Arc<LocalApiCalls>,
    /// The Admin API's encrypted TLS tunnel manager (I224, fit I254).
    tunnel: Arc<crate::tunnel::TunnelManager>,
}

/// The Admin API's service and the pool of [`Server::local_call`].
struct LocalApiCalls {
    api: Arc<Api>,
    pool: Arc<akio::Pool>,
}

/// The threads and the queue of [`Server::local_call`]'s pool.
const LOCAL_POOL_THREADS: usize = 2;
const LOCAL_POOL_QUEUE: usize = 64;

/// A pool of [`LOCAL_POOL_THREADS`] threads and [`LOCAL_POOL_QUEUE`] jobs waiting, for the
/// handlers of requests made in process that detach to one.
fn local_pool() -> Arc<akio::Pool> {
    let mut pc = akio::PoolConfig::default();
    pc.min_threads = 0;
    pc.max_threads = LOCAL_POOL_THREADS;
    pc.queue_capacity = LOCAL_POOL_QUEUE;
    akio::Pool::new(pc)
}

/// What answers a request made in process as the Admin API's listener would: see
/// [`Server::local_call`].
pub type LocalCall = Arc<dyn Fn(Request, Box<dyn FnOnce(Response) + Send>) + Send + Sync>;

impl fmt::Debug for Server {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Server")
            .field("addr", &self.addr)
            .field("unix", &self.unix)
            .finish_non_exhaustive()
    }
}

/// `address`, a loopback host and port as the config checked it: `localhost` is 127.0.0.1.
/// `l` on `backend` when one is chosen; otherwise akio's default, which follows its
/// `AKIO_DEFAULT_BACKEND` (ADR-029) as a backend named never does.
pub(crate) fn with_backend(l: Listener, backend: Option<&Backend>) -> Listener {
    match backend {
        Some(b) => l.backend(b.clone()),
        None => l,
    }
}

fn resolve(address: &str) -> io::Result<SocketAddr> {
    let invalid = || {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{address:?} is not a host and port"),
        )
    };
    if let Some((host, port)) = address.rsplit_once(':') {
        if host.eq_ignore_ascii_case("localhost") {
            let port = port.parse().map_err(|_| invalid())?;
            return Ok(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port));
        }
        // Every address, off loopback with TLS and a token (I92).
        if host.is_empty() {
            let port = port.parse().map_err(|_| invalid())?;
            return Ok(SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), port));
        }
    }
    address.parse().map_err(|_| invalid())
}

impl Server {
    /// Listens where `settings` says and serves the Admin API for `configs`, handing changes to
    /// the control thread with `submit`. With `token_file`, every request must carry the token it
    /// holds. On the control plane: it reads the token file and binds a socket.
    ///
    /// # Errors
    ///
    /// When the token file cannot be read or holds no token, or the address does not parse or
    /// cannot be bound.
    pub fn start(
        settings: &akit_config::Admin,
        configs: Configs,
        submit: Submit,
        opts: &Options,
    ) -> io::Result<Server> {
        let token = match &settings.token_file {
            None => None,
            Some(file) => Some(read_token(file)?),
        };
        // `unix/<path>` (A23): a socket only akit's user reaches, 0600, a stale one replaced and
        // one in use refused, as fit's; no Host check there.
        let unix = settings.address.strip_prefix("unix/").map(PathBuf::from);
        let addr = match &unix {
            Some(_) => akio::UNIX_ADDR,
            None => resolve(&settings.address)?,
        };
        let tls = settings
            .cert_file
            .as_ref()
            .map(|cert| api_tls(settings, cert));
        let shared = Shared {
            tls: tls.is_some(),
            unix: unix.is_some(),
            configs,
            submit: Arc::from(submit),
            source: SOURCE_ADMIN,
            max_body: settings.max_config_bytes,
            metrics: opts.metrics.clone(),
            status: opts.status.clone(),
            logs: opts.logs.clone(),
            tokens: opts.tokens.clone(),
            node: opts.node.clone(),
            endpoints: opts.endpoints.clone(),
            streamed: opts.streamed.clone(),
            local: opts.local.clone(),
            cluster_api: opts.cluster_api.clone(),
            capabilities: opts.capabilities.clone(),
            json_endpoints: opts.json_endpoints.clone(),
            drift: opts.drift.clone(),
            dashboard: !settings.disable_dashboard,
            token,
            deriving: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        };
        // The console (I90), when admin.console is set: the same endpoints, behind its logins,
        // its configs applied as its own source; bound first, so that an address it cannot have
        // stops akit before the API listens.
        // The assistant (I160/I231): served by the console as the module `ai` whenever
        // `admin.console` is set and the build links it (off until `admin.assistant` or the
        // Settings page turns it on, its settings and keys kept in the store's section
        // `assistant`).
        let assistant = match (&settings.console, &opts.assistant) {
            (Some(c), Some(make)) => {
                let configs = shared.configs.clone();
                Some(make(crate::assistant::Host {
                    settings: settings.assistant.clone(),
                    console: c.clone(),
                    running: Arc::new(move || configs.current().effective().to_owned()),
                    // The read tools read the Admin API in process (I162).
                    api: LocalApi(shared.clone(), local_pool()),
                }))
            }
            _ => None,
        };
        let console = match &settings.console {
            Some(c) => Some(crate::console::server::Console::start(
                c,
                Shared {
                    source: crate::console::SOURCE_CONSOLE,
                    cluster_api: None,
                    token: None,
                    dashboard: false,
                    unix: false,
                    tls: false,
                    // Room for the request's own JSON around a config, as fit's.
                    max_body: settings.max_config_bytes.saturating_add(64 << 10),
                    ..shared.clone()
                },
                opts,
                assistant.clone(),
            )?),
            None => None,
        };
        // `GET /node` lists the console when it runs (I131).
        shared.configs.set_console_running(console.is_some());
        let shared = Arc::new(shared);
        let api_for_tunnel = Arc::new(Api(Arc::clone(&shared)));
        let api = Api(Arc::clone(&shared));
        // The same API, for the requests made in process (I139b's link, akio A306), with a pool
        // of its own for the handlers that detach to one: a link's calls have no connection's.
        let local = LocalApiCalls {
            api: Arc::clone(&api_for_tunnel),
            pool: local_pool(),
        };
        let mut http = HttpConfig::default();
        // HTTP/1.1 alone: one request at a time on each of the connections max_conns counts.
        http.h2 = None;
        http.max_body_bytes = OTHER_BODY_BYTES;
        http.head_timeout = Some(opts.head_timeout);
        http.body_timeout = Some(opts.body_timeout);
        http.keep_alive_timeout = Some(opts.idle_timeout);
        let tunnel_http = http.clone();
        let mut cfg = EngineConfig::default();
        // Past it, a connection is closed as it is accepted.
        cfg.max_connections = settings.max_conns;
        cfg.shutdown_timeout = Duration::from_secs(1);
        let listener = match (&unix, &opts.access) {
            (Some(path), _) => Listener::unix(path).unix_mode(0o600),
            // Refused at accept, before anything is read (I87, akio's A3).
            (None, Some(p)) => Listener::tcp(addr).filter(accept_filter(p)),
            (None, None) => Listener::tcp(addr),
        };
        let service = akio_http::serve_with(http, api);
        // Over TLS with cert_file (I92), client certificates asked for with client_ca_file; the
        // files read again when they change (I94).
        let (acceptor, certs) = match tls {
            Some(t) => match Reloader::start("admin", t, service) {
                Ok((r, swap)) => (AnyAcceptor::new(swap), Some(r)),
                Err(e) => {
                    if let Some(c) = &console {
                        c.shutdown();
                    }
                    return Err(io::Error::new(io::ErrorKind::InvalidInput, e));
                }
            },
            None => (AnyAcceptor::new(service), None),
        };
        let engine = Engine::builder()
            .config(cfg)
            .listen(
                with_backend(listener, opts.backend.as_ref())
                    .threads(1)
                    .serve_any(acceptor),
            )
            .build()
            .map_err(|e| {
                if let Some(c) = &console {
                    c.shutdown();
                }
                match &unix {
                    Some(p) => io::Error::new(e.kind(), format!("{}: {e}", p.display())),
                    None => e,
                }
            })?;
        if let Err(e) = engine.start() {
            if let Some(c) = &console {
                c.shutdown();
            }
            return Err(e);
        }
        let addr = engine.local_addrs().first().copied().unwrap_or(addr);
        let bound_str = match &unix {
            Some(p) => format!("unix/{}", p.display()),
            None => addr.to_string(),
        };
        let tunnel = crate::tunnel::TunnelManager::new(
            shared.configs.clone(),
            settings,
            shared.token.clone(),
            bound_str,
            shared.tls,
            shared.unix,
            api_for_tunnel,
            tunnel_http,
        )
        .map_err(|e| {
            engine.shutdown();
            engine.wait();
            if let Some(c) = &console {
                c.shutdown();
            }
            io::Error::new(io::ErrorKind::InvalidData, e)
        })?;
        shared.configs.set_tunnel_manager(Some(Arc::clone(&tunnel)));
        // A tunnel that fails to bind at boot records its error in GET /admin-api without
        // blocking the Admin API itself from starting (matching fit's Start).
        let _ = tunnel.start();
        Ok(Server {
            engine,
            addr,
            unix,
            console,
            certs,
            assistant,
            local: Arc::new(local),
            tunnel,
        })
    }

    /// The Admin API answering a request made in process as its listener would answer it (a
    /// member's link to its manager, I139b; akio A306's `serve_local`): the request goes through
    /// the API's guard as any other, its token and `Host` as the caller sets them; `reply` is
    /// called once, on whichever thread the answer is made. The handlers that detach to a pool run
    /// on a bounded one of the API's own; a full one answers 503.
    #[must_use]
    pub fn local_call(&self) -> LocalCall {
        let l = Arc::clone(&self.local);
        Arc::new(move |req, reply| {
            let pool = Arc::clone(&l.pool);
            let run: akio_http::LocalPool =
                Arc::new(move |job| pool.try_execute(job).map_err(|akio::Rejected(j)| j));
            akio_http::serve_local_with(&*l.api, req, Some(run), reply);
        })
    }

    /// The console's assistant, when `admin.assistant` is set (I160): what a cluster manager's
    /// Users page reads each user's level of (I169).
    #[must_use]
    pub fn assistant(&self) -> Option<&Arc<dyn crate::assistant::ConsoleAssistant>> {
        self.assistant.as_ref()
    }

    /// Looks at the API's and the console's certificate files once (I94): `-watch-certs`, every
    /// interval, on the control thread, never an I/O thread (it reads files). Files that changed
    /// and have stayed as they are for the watcher's debounce time are loaded and served to new
    /// connections; files that do not load leave the running certificate, and are not tried
    /// again until they change. What happened is in the `admin` logger, and returned.
    pub fn watch_certs(&self, now: Instant) -> Vec<CertReload> {
        self.reloaders().filter_map(|r| r.tick(now)).collect()
    }

    /// Reads the API's and the console's certificate files now (SIGHUP, I94), and serves those
    /// that changed and load to new connections; as [`watch_certs`](Self::watch_certs)
    /// otherwise.
    pub fn reload_certs(&self) -> Vec<CertReload> {
        self.reloaders().filter_map(Reloader::reload).collect()
    }

    fn reloaders(&self) -> impl Iterator<Item = &Reloader> {
        self.certs
            .iter()
            .chain(self.console.as_ref().and_then(|c| c.certs()))
    }

    /// Has the API serve the clients `access` serves from now on (I87): the access lists of a
    /// config applied, `admin.access` then the global access; every client without it. A
    /// connection already open is not checked again. A Unix socket's peers are never checked.
    pub fn set_access(&self, access: Option<&Arc<akit_access::Policy>>) {
        if self.unix.is_some() {
            return;
        }
        let Some(id) = self.engine.listeners().first().map(|l| l.id) else {
            return;
        };
        // Only `NotFound` (the API shut down) can come back.
        let _ = match access {
            Some(p) => self.engine.set_listener_filter(id, accept_filter(p)),
            None => self.engine.clear_listener_filter(id),
        };
    }

    /// Has the console serve the clients `access` serves from now on (I90): the access lists of a
    /// config applied, `admin.console.access` then the global access; every client without it.
    /// Nothing without a console.
    pub fn set_console_access(&self, access: Option<&Arc<akit_access::Policy>>) {
        if let Some(c) = &self.console {
            c.set_access(access);
        }
    }

    /// Where the console listens, as a URL (`http://127.0.0.1:2020/`), when there is one.
    #[must_use]
    pub fn console_url(&self) -> Option<String> {
        self.console
            .as_ref()
            .map(crate::console::server::Console::url)
    }

    /// Where the API listens: [`akio::UNIX_ADDR`] on a Unix socket.
    #[must_use]
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// Where the API listens, as `address` names it: a host and port, or `unix/<path>`.
    #[must_use]
    pub fn address(&self) -> String {
        match &self.unix {
            Some(p) => format!("unix/{}", p.display()),
            None => self.addr.to_string(),
        }
    }

    /// Stops the API: no more connections, those open closed once their requests are answered
    /// (a load waiting for the control thread is answered when its [`Job`] is dropped: its
    /// connection closes).
    pub fn shutdown(&self) {
        self.tunnel.stop();
        if let Some(c) = &self.console {
            c.shutdown();
        }
        self.engine.shutdown();
        self.engine.wait();
        // The socket file goes with the API, as Go's listener removes it on close.
        if let Some(p) = &self.unix {
            use std::os::unix::fs::FileTypeExt;
            if std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_socket()) {
                let _ = std::fs::remove_file(p);
            }
        }
    }
}

/// The Admin API's TLS (I92): `cert` and `key_file`, TLS 1.2 and 1.3, every client's certificate
/// verified against `client_ca_file` when it is set. Read when akit starts, and again when the
/// files change (I94).
fn api_tls(settings: &akit_config::Admin, cert: &str) -> akit_config::Tls {
    akit_config::Tls {
        certificates: vec![akit_config::Certificate {
            cert_file: cert.to_owned(),
            key_file: settings.key_file.clone().unwrap_or_default(),
            disabled: false,
        }],
        client_auth: settings
            .client_ca_file
            .as_ref()
            .map(|ca| akit_config::ClientAuth {
                ca_files: vec![ca.clone()],
                mode: akit_config::ClientAuthMode::Require,
            }),
        max_version: akit_config::TlsVersion::Tls13,
        acme: Vec::new(),
        on_demand: false,
        kernel_tls_offload: None,
    }
}

/// The accept filter of `policy`: a connection from an address it refuses is closed as it is
/// accepted.
pub(crate) fn accept_filter(
    policy: &Arc<akit_access::Policy>,
) -> impl Fn(&SocketAddr) -> bool + Send + Sync + 'static {
    let p = Arc::clone(policy);
    move |peer: &SocketAddr| p.allows(peer.ip())
}

/// The token in `file`, as fit reads it: the file's content, trimmed of white space.
fn read_token(file: &str) -> io::Result<Vec<u8>> {
    let data = std::fs::read_to_string(file)
        .map_err(|e| io::Error::new(e.kind(), format!("token_file {file}: {e}")))?;
    let token = data.trim();
    if token.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("token_file {file} is empty"),
        ));
    }
    Ok(token.as_bytes().to_vec())
}

#[derive(Clone)]
pub(crate) struct Shared {
    pub(crate) configs: Configs,
    submit: Arc<dyn Fn(Job) -> Result<(), Job> + Send + Sync>,
    /// The source of the configs applied through it: [`SOURCE_ADMIN`], or the console's.
    pub(crate) source: &'static str,
    max_body: usize,
    metrics: Option<Metrics>,
    status: Option<Live>,
    /// The log files akit writes (I83).
    pub(crate) logs: Option<akit_observe::Files>,
    /// The running roles' link tokens (I100).
    pub(crate) tokens: Option<crate::tokens::TokenViews>,
    /// What `GET /node` reads of the running akit (I131).
    node: Option<crate::node::NodeView>,
    /// The roles' endpoints (I141).
    endpoints: Vec<(&'static str, Endpoint)>,
    /// The prefixes of the endpoints whose bodies stream in (I157).
    streamed: Vec<&'static str>,
    /// The roles' endpoints the assistant calls in process (I168).
    local: Vec<(&'static str, LocalEndpoint)>,
    /// The cluster manager's endpoints, `/cluster/...` (I139c): the Admin API's alone.
    cluster_api: Option<Endpoint>,
    /// The packages' capabilities (I215).
    capabilities: Vec<&'static str>,
    /// The packages' endpoints answered at once (I215).
    json_endpoints: Vec<(&'static str, JsonEndpoint)>,
    /// The packages' drift checks (I215).
    drift: Vec<crate::check::DriftCheck>,
    /// Whether the dashboard is served (I63): unless `disable_dashboard`.
    dashboard: bool,
    /// The token every request must carry, from `token_file`; none asked for without it.
    pub(crate) token: Option<Vec<u8>>,
    /// On a Unix socket (A23): only akit's user reaches it, so `Host` is not checked.
    unix: bool,
    /// Served over TLS (I92): the API's own origin is `https://`.
    tls: bool,
    /// Set while a key is derived for a `fitstore` file exported or imported (I93b), from the
    /// Admin API and the console alike: one at a time, the others refused.
    pub(crate) deriving: Arc<std::sync::atomic::AtomicBool>,
}

pub(crate) struct Api(pub(crate) Arc<Shared>);

impl Shared {
    /// Whether a request of `method` to `path` goes to a role's endpoint that reads its body
    /// itself, streamed in (I157).
    pub(crate) fn endpoint_streams(&self, method: &Method, path: &str) -> bool {
        !matches!(method, Method::Get | Method::Head)
            && (self.streamed.iter().any(|prefix| under(path, prefix))
                || self.json_endpoint(path).is_some())
    }

    /// The endpoint of [`Options::json_endpoints`] `path` is under, when one is.
    fn json_endpoint(&self, path: &str) -> Option<&JsonEndpoint> {
        self.json_endpoints
            .iter()
            .find(|(prefix, _)| under(path, prefix))
            .map(|(_, e)| e)
    }
}

/// Whether `req` sends a config or a value of one, or a purge: its body is streamed in, within
/// `max_config_bytes`.
pub(crate) fn takes_config(method: &Method, path: &str) -> bool {
    match method {
        Method::Post => {
            crate::tokens::takes_body(method, path)
                || path == "/load"
                || path == "/config/render"
                || path == "/config/parse"
                || path == "/config/export"
                || path == "/config/import"
                || path == "/config/reconcile"
                || path == "/logs/rotate"
                || path == "/logs/cleanup"
        }
        Method::Put | Method::Patch => {
            path == "/config"
                || path.starts_with("/config/")
                || crate::tokens::takes_body(method, path)
        }
        _ => false,
    }
}

/// The JSON pointer a `/config[/<pointer>]` path names, percent-decoded: none (the root) for
/// `/config` and `/config/`, as fit's.
fn pointer_of(path: &str) -> Result<Vec<String>, Problem> {
    let rest = path.get("/config".len()..).unwrap_or("");
    if rest.is_empty() || rest == "/" {
        return Ok(Vec::new());
    }
    let Some(decoded) = akio_http::message::percent_decode(rest) else {
        return Err(Problem::new(
            400,
            format!("{rest:?} is not a JSON pointer: a bad escape"),
        ));
    };
    pointer::parse(&decoded)
}

/// Whether the request asks for a dry run: `?dry_run=1` or `true`; anything but those, `0`,
/// `false` or none is refused, as fit's `isDryRun`.
pub(crate) fn mode_of(ctx: &Context) -> Result<Mode, Problem> {
    match ctx.req().query_param("dry_run") {
        None | Some("" | "0" | "false") => Ok(Mode::Apply),
        Some("1" | "true") => Ok(Mode::DryRun),
        Some(other) => Err(Problem::new(
            400,
            format!("dry_run is 1 or true, 0 or false, not {other:?}"),
        )),
    }
}

/// The answer to a request refused before it is handed on.
fn problem(p: &Problem) -> Response {
    error(p.status, &p.msg)
}

const CONFIG_METHODS: &str = "GET, HEAD, PUT, PATCH, DELETE";

impl akio_http::Service for Api {
    fn call(&self, ctx: &mut Context) {
        // While a console user's password is the temporary one `akit run -admin` gave, nothing
        // is served (I93c); the console, which calls the endpoints past this, asks for it.
        if let Some((user, _)) = self.0.configs.temporary_password() {
            ctx.respond(error(
                403,
                &format!(
                    "the console user {user:?} still has its temporary password: change it on \
                     the console first"
                ),
            ));
            return;
        }
        if let Some(resp) = guard(
            ctx,
            self.0.token.as_deref(),
            self.0.configs.api_tokens(),
            self.0.unix,
            self.0.tls,
        ) {
            ctx.respond(resp);
            return;
        }
        // The manager's endpoints (I139c), on the Admin API only: the console's users reach the
        // manager through its module, under their roles, never as the Admin API.
        if under(ctx.path(), CLUSTER_PREFIX) {
            let served = self.0.cluster_api.as_ref().is_some_and(|serve| serve(ctx));
            if !served {
                ctx.respond(error(
                    404,
                    "this akit manages no members: admin.cluster is not set",
                ));
            }
            return;
        }
        dispatch(&self.0, ctx);
    }

    fn body_mode(&self, req: &Request) -> BodyMode {
        if takes_config(&req.method, req.path()) || self.0.endpoint_streams(&req.method, req.path())
        {
            BodyMode::Stream
        } else {
            BodyMode::Buffered
        }
    }
}

/// Answers a request of the API's endpoints, past its guard: the Admin API's own, or the
/// console's, which checks its sessions instead and calls this with the request's target
/// rewritten to the API's path (I90).
pub(crate) fn dispatch(shared: &Arc<Shared>, ctx: &mut Context) {
    let this = Api(Arc::clone(shared));
    this.serve(ctx);
}

impl Api {
    fn serve(&self, ctx: &mut Context) {
        let path = ctx.path().to_owned();
        let method = ctx.method().clone();
        let read = matches!(method, Method::Get | Method::Head);
        let post = method == Method::Post;
        let resp = match path.as_str() {
            "/load" if post => return change(&self.0, ctx, None),
            "/reload" if post => match mode_of(ctx) {
                Ok(mode) => return submit(&self.0, ctx, Op::Reload, mode),
                Err(p) => problem(&p),
            },
            "/load" | "/reload" => not_allowed("POST"),
            // I218: a password's bcrypt hash, for the console's WebDAV page.
            "/hash-password" if post => return crate::hashpw::hash_password(ctx),
            "/hash-password" => not_allowed("POST"),
            "/versions" if read => versions(&self.0.configs),
            "/metrics" if read => match &self.0.metrics {
                Some(write) => {
                    let mut out = Vec::new();
                    write(&mut out);
                    Response::with_body(200, METRICS_CONTENT_TYPE, out)
                }
                None => error(404, "there is no such endpoint"),
            },
            "/metrics" => not_allowed("GET, HEAD"),
            "/versions" => not_allowed("GET, HEAD"),
            "/status" if read => crate::status::status(&self.0.configs, self.0.status.as_ref()),
            "/status" => not_allowed("GET, HEAD"),
            // I131: who this akit is, for a manager of many, and the config's schema.
            "/node" if read => crate::node::answer(
                &self.0.configs,
                self.0.node.as_ref(),
                self.0.metrics.is_some(),
                &self.0.capabilities,
            ),
            "/node" => not_allowed("GET, HEAD"),
            "/node/managed" => return crate::managed::serve(&self.0.configs, ctx),
            "/schema" if read => crate::node::schema_answer(),
            "/schema" => not_allowed("GET, HEAD"),
            // I215: a package's endpoint answered at once, its body read as a config's.
            p if self.0.json_endpoint(p).is_some() => {
                return serve_json_endpoint(&self.0, ctx);
            }
            // I83: the log files, on the pool.
            "/logs" if read => return crate::logs::list(&self.0, ctx),
            // I139c: the latest messages of akit's own log, which a manager tails.
            "/logs/recent" if read => crate::logs::recent(ctx.req().query().unwrap_or("")),
            "/logs/recent" => not_allowed("GET, HEAD"),
            "/logs" => not_allowed("GET, HEAD"),
            "/logs/rotate" if post => return crate::logs::operate(&self.0, ctx, true),
            "/logs/cleanup" if post => return crate::logs::operate(&self.0, ctx, false),
            "/logs/rotate" | "/logs/cleanup" => not_allowed("POST"),
            // I100: the link tokens of the tunnel's hub and the LLM roles.
            p if p == "/tokens" || p.starts_with("/tokens/") => {
                return crate::tokens::serve(&self.0, ctx, p);
            }
            // I224 (fit I251): named API tokens kept in the store beside admin.token_file.
            p if p == "/api-tokens" || p.starts_with("/api-tokens/") => {
                return crate::apitokens::serve(&self.0, ctx, p);
            }
            // I224 (fit I254): the Admin API's listeners and encrypted tunnel.
            p if p == "/admin-api" || p == "/admin-api/tunnel" => {
                return crate::tunnel::serve(&self.0, ctx, p);
            }
            // I141: the roles' own endpoints, as the media libraries'.
            p if self.0.endpoints.iter().any(|(prefix, _)| under(p, prefix)) => {
                for (prefix, serve) in &self.0.endpoints {
                    if under(p, prefix) && serve(ctx) {
                        return;
                    }
                }
                error(404, "there is no such endpoint")
            }
            // Its other methods edit the member `effective`, as fit's `PUT /config/{path...}`.
            p if self.0.dashboard && dashboard::is_dashboard(p) => {
                if read {
                    dashboard::serve(p)
                } else {
                    not_allowed("GET, HEAD")
                }
            }
            p if p.starts_with("/rollback/") => {
                if !post {
                    not_allowed("POST")
                } else if let Ok(n) = p.get("/rollback/".len()..).unwrap_or("").parse::<u64>() {
                    // fit's rollback takes no dry_run.
                    return submit(&self.0, ctx, Op::Rollback(n), Mode::Apply);
                } else {
                    error(404, "versions are numbers")
                }
            }
            p if p.starts_with("/versions/") => {
                if read {
                    version(&self.0.configs, p.get("/versions/".len()..).unwrap_or(""))
                } else {
                    not_allowed("GET, HEAD")
                }
            }
            "/config/effective" if read => effective(&self.0.configs.effective()),
            // I138: the consistency check, and its fixes applied.
            "/config/check" if read => crate::check::check(
                &self.0.configs,
                self.0.status.as_ref(),
                self.0.node.as_ref(),
                &self.0.drift,
            ),
            "/config/check" => not_allowed("GET, HEAD"),
            "/config/reconcile" if post => return reconcile(&self.0, ctx),
            "/config/reconcile" => not_allowed("POST"),
            // I91: the config as text, for the console's raw editors and transfer page.
            "/config/render" if post => return crate::text::render(&self.0, ctx),
            "/config/parse" if post => return crate::text::parse(&self.0, ctx),
            "/config/export" if post => return crate::text::export(&self.0, ctx),
            "/config/import" if post => return crate::text::put(&self.0, ctx, true),
            "/config/text" if method == Method::Put => {
                return crate::text::put(&self.0, ctx, false);
            }
            "/config/render" | "/config/parse" | "/config/export" | "/config/import" => {
                not_allowed("POST")
            }
            "/config/text" => not_allowed("PUT"),
            p if p == "/config" || p.starts_with("/config/") => match method {
                Method::Get | Method::Head => get_config(ctx, &self.0.configs, &path),
                Method::Put | Method::Patch => match pointer_of(&path) {
                    Ok(tokens) => return change(&self.0, ctx, Some(tokens)),
                    Err(p) => problem(&p),
                },
                Method::Delete => match pointer_of(&path).and_then(|t| Ok((t, mode_of(ctx)?))) {
                    Ok((tokens, mode)) => {
                        return submit(&self.0, ctx, Op::Delete(tokens), mode);
                    }
                    Err(p) => problem(&p),
                },
                _ => not_allowed(CONFIG_METHODS),
            },
            _ => error(404, "there is no such endpoint"),
        };
        ctx.respond(resp);
    }
}

/// Whether `path` is `prefix` or below it.
fn under(path: &str, prefix: &str) -> bool {
    path.strip_prefix(prefix)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// Hands `op` to the control thread, the request detached to be answered there; 503 when it
/// cannot take it now.
pub(crate) fn submit(shared: &Shared, ctx: &mut Context, op: Op, mode: Mode) {
    let if_match = ctx.header("If-Match").map(str::to_owned);
    let Some(reply) = ctx.detach() else { return };
    submit_detached(shared, reply, if_match, op, mode);
}

/// Hands `op` to the control thread, to answer `reply` there, as [`submit`] does for a request
/// detached already (a store's file opened on the pool, I93b).
pub(crate) fn submit_detached(
    shared: &Shared,
    reply: Detached,
    if_match: Option<String>,
    op: Op,
    mode: Mode,
) {
    submit_reply(
        shared,
        shared.source,
        Reply::Http(reply),
        if_match,
        op,
        mode,
    );
}

/// Hands `op`, from `source`, to the control thread, to answer `reply` there; 503 when it cannot
/// take it now.
fn submit_reply(
    shared: &Shared,
    source: &'static str,
    reply: Reply,
    if_match: Option<String>,
    op: Op,
    mode: Mode,
) {
    let job = Job(Box::new(Change {
        op,
        source,
        if_match,
        mode,
        reply,
    }));
    if let Err(job) = (shared.submit)(job) {
        job.refuse(503, "akit is busy applying other configs: try again");
    }
}

/// The Admin API's reads, called in process by the console's assistant (I162, fit's
/// `admincall.go`): what its read tools ask of `GET /config[/<pointer>]`, `/config/effective`,
/// `/config/check`, `/versions[/<n>]`, `/status`, `/node`, `/cache`, `/metrics`, `/schema`, and
/// `POST /config/render`. Answered at once, from what the API keeps: no control thread, no
/// pool; nothing else is reachable, a change least of all. Its secrets are redacted as the
/// API's own answers are.
pub(crate) fn local_answer(
    shared: &Shared,
    method: &str,
    path: &str,
    query: &str,
    body: Vec<u8>,
) -> Response {
    let param = |name: &str| {
        query
            .split('&')
            .filter_map(|kv| kv.split_once('='))
            .find(|(k, _)| *k == name)
            .map(|(_, v)| v.to_owned())
    };
    if let Some(e) = shared.json_endpoint(path) {
        let req = LocalRequest {
            method: Method::parse(method),
            path: path.to_owned(),
            query: query.to_owned(),
            user: String::new(),
            body,
        };
        return e(&req, true).unwrap_or_else(|| error(404, "there is no such endpoint"));
    }
    match (method, path) {
        ("POST", "/config/render") => crate::text::render_body(param("format").as_deref(), body),
        ("POST", "/config/validate") => local_validate(&shared.configs, &body),
        ("GET", "/config/effective") => effective(&shared.configs.effective()),
        ("GET", "/config/check") => crate::check::check(
            &shared.configs,
            shared.status.as_ref(),
            shared.node.as_ref(),
            &shared.drift,
        ),
        ("GET", "/versions") => versions(&shared.configs),
        ("GET", p) if p.starts_with("/versions/") => {
            version(&shared.configs, p.get("/versions/".len()..).unwrap_or(""))
        }
        ("GET", "/status") => crate::status::status(&shared.configs, shared.status.as_ref()),
        ("GET", "/node") => crate::node::answer(
            &shared.configs,
            shared.node.as_ref(),
            shared.metrics.is_some(),
            &shared.capabilities,
        ),
        ("GET", "/schema") => crate::node::schema_answer(),
        ("GET", "/metrics") => match &shared.metrics {
            Some(write) => {
                let mut out = Vec::new();
                write(&mut out);
                Response::with_body(200, METRICS_CONTENT_TYPE, out)
            }
            None => error(404, "there is no such endpoint"),
        },
        ("GET", p) if p == "/config" || p.starts_with("/config/") => {
            get_config_of(None, &shared.configs, p)
        }
        _ => error(
            404,
            "the assistant reads the Admin API's config, versions, status, node, check, cache, \
             metrics and schema only",
        ),
    }
}

/// The assistant's check of a whole config, JSON, as `akit validate` reads one: what it holds
/// redacted is the running config's again (as a change's is), then it is read and checked;
/// nothing is applied. `{"valid", "errors": [{"path", "line", "col", "msg"}]}`.
fn local_validate(configs: &Configs, body: &[u8]) -> Response {
    let Some(mut v) = std::str::from_utf8(body)
        .ok()
        .and_then(|t| akit_config::value::parse(t).ok())
    else {
        return error(400, "the config is not JSON");
    };
    let old = akit_config::value::parse(configs.current().data()).ok();
    if let Err(msg) = redact::restore(&mut v, old.as_ref(), "the config") {
        return json(
            200,
            format!("{{\"valid\":false,\"errors\":[{{\"msg\":{}}}]}}\n", {
                let mut q = String::new();
                write_string(&mut q, &msg);
                q
            }),
        );
    }
    let text = v.to_json();
    let mut b = String::from("{\"valid\":");
    match akit_config::from_json(&text, None) {
        Ok(_) => b.push_str("true"),
        Err(errs) => {
            b.push_str("false,\"errors\":[");
            for (i, e) in errs.0.iter().take(50).enumerate() {
                if i > 0 {
                    b.push(',');
                }
                b.push_str("{\"path\":");
                write_string(&mut b, &e.path);
                b.push_str(&format!(",\"line\":{},\"col\":{},\"msg\":", e.line, e.col));
                write_string(&mut b, &e.msg);
                b.push('}');
            }
            b.push(']');
            // The errors past the 50 listed, counted (I163: a proposal says how many more).
            let more = errs.0.len().saturating_sub(50);
            if more > 0 {
                b.push_str(&format!(",\"more\":{more}"));
            }
        }
    }
    b.push_str("}\n");
    json(200, b)
}

/// The Admin API's reads, in process, for the assistant's tools (I162), and the pool of the
/// roles' endpoints it calls through [`Endpoints`]: what [`crate::assistant::Host::api`] is.
pub struct LocalApi(Shared, Arc<akio::Pool>);

impl fmt::Debug for LocalApi {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LocalApi").finish_non_exhaustive()
    }
}

/// An answer of [`LocalApi`]: its status, header fields and body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalAnswer {
    /// Its status.
    pub status: u16,
    /// Its header fields.
    pub headers: Vec<(String, String)>,
    /// Its body.
    pub body: Vec<u8>,
}

/// The roles' endpoints alone ([`Options::endpoints`]), past the API's guard: what the
/// assistant's calls reach in process of a role that serves no [`LocalEndpoint`] (I158: the
/// BitTorrent roles'), as the console's calls reach them.
struct Endpoints(Shared);

impl akio_http::Service for Endpoints {
    fn call(&self, ctx: &mut Context) {
        let path = ctx.path().to_owned();
        for (prefix, serve) in &self.0.endpoints {
            if under(&path, prefix) && serve(ctx) {
                return;
            }
        }
        ctx.respond(error(404, "there is no such endpoint"));
    }

    fn body_mode(&self, req: &Request) -> BodyMode {
        if self.0.endpoint_streams(&req.method, req.path()) {
            BodyMode::Stream
        } else {
            BodyMode::Buffered
        }
    }
}

impl LocalApi {
    /// The role's endpoint `path` is under, when one is.
    fn local_endpoint(&self, path: &str) -> Option<LocalEndpoint> {
        self.0
            .local
            .iter()
            .find(|(prefix, _)| under(path, prefix))
            .map(|(_, e)| Arc::clone(e))
    }

    /// Whether `path` is under a role's endpoints of [`Options::endpoints`].
    fn under_endpoints(&self, path: &str) -> bool {
        self.0
            .endpoints
            .iter()
            .any(|(prefix, _)| under(path, prefix))
    }

    /// `method` on `target` of the roles' endpoints, made in process as the console's user `user`
    /// (none for a read) with a JSON body, as the console makes it: `reply` is called once, on
    /// whichever thread the answer is made. The handlers that detach to a pool run on this API's
    /// own, bounded; a full one answers 503.
    fn serve_endpoint(
        &self,
        method: &str,
        target: &str,
        user: &str,
        body: Vec<u8>,
        reply: Box<dyn FnOnce(Response) + Send>,
    ) {
        let mut req = Request::new(Method::parse(method), target.to_owned());
        req.headers.set("Host", "127.0.0.1");
        if !body.is_empty() || !matches!(method, "GET" | "HEAD") {
            req.headers.set("Content-Type", "application/json");
            req.headers.set("Content-Length", body.len().to_string());
        }
        if !user.is_empty() {
            req.headers
                .set(crate::console::server::MEDIA_CONSOLE_USER, user);
        }
        req.body = body;
        req.peer = SocketAddr::from(([127, 0, 0, 1], 0));
        req.local = req.peer;
        let pool = Arc::clone(&self.1);
        let run: akio_http::LocalPool =
            Arc::new(move |job| pool.try_execute(job).map_err(|akio::Rejected(j)| j));
        akio_http::serve_local_with(&Endpoints(self.0.clone()), req, Some(run), reply);
    }
}

impl LocalApi {
    /// A read of the Admin API, `method` on `target` (its path and query), as its read tools make
    /// it (I162): the API's own reads, and the roles' endpoints, waited for here, within a bound.
    pub fn call(&self, method: &str, target: &str, body: Vec<u8>) -> LocalAnswer {
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        if let Some(e) = self.local_endpoint(path) {
            // The role answers on its own pool, which never waits on the assistant's: this wait
            // goes one way (rule 4), and is bounded.
            let (tx, rx) = std::sync::mpsc::sync_channel(1);
            e(
                LocalRequest {
                    method: Method::parse(method),
                    path: path.to_owned(),
                    query: query.to_owned(),
                    user: String::new(),
                    body,
                },
                Box::new(move |r| {
                    let _ = tx.send(r);
                }),
            );
            return match rx.recv_timeout(LOCAL_TIMEOUT) {
                Ok(r) => answer_of(r),
                Err(_) => answer_of(error(504, "the role's endpoint did not answer in time")),
            };
        }
        if self.under_endpoints(path) {
            // As above: the endpoint answers on this API's pool, or at once.
            let (tx, rx) = std::sync::mpsc::sync_channel(1);
            self.serve_endpoint(
                method,
                target,
                "",
                body,
                Box::new(move |r| {
                    let _ = tx.send(r);
                }),
            );
            return match rx.recv_timeout(LOCAL_TIMEOUT) {
                Ok(r) => answer_of(r),
                Err(_) => answer_of(error(504, "the role's endpoint did not answer in time")),
            };
        }
        answer_of(local_answer(&self.0, method, path, query, body))
    }

    /// An action on a role's endpoint, as the console's user `user` (I168): `done` is called
    /// once, on whichever thread the answer is made.
    pub fn act(
        &self,
        user: &str,
        method: &str,
        target: &str,
        body: Vec<u8>,
        done: Box<dyn FnOnce(LocalAnswer) + Send>,
    ) {
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        match self.local_endpoint(path) {
            Some(e) => e(
                LocalRequest {
                    method: Method::parse(method),
                    path: path.to_owned(),
                    query: query.to_owned(),
                    user: user.to_owned(),
                    body,
                },
                Box::new(move |r| done(answer_of(r))),
            ),
            None if self.under_endpoints(path) => {
                self.serve_endpoint(
                    method,
                    target,
                    user,
                    body,
                    Box::new(move |r| done(answer_of(r))),
                );
            }
            None => done(answer_of(error(
                404,
                "the assistant acts only on the roles' endpoints",
            ))),
        }
    }

    /// A change of the config a proposal applies (I163), with `If-Match` `if_match`: `done` is
    /// called once, on the control thread or here.
    pub fn change(
        &self,
        method: &str,
        target: &str,
        if_match: &str,
        body: Vec<u8>,
        done: Box<dyn FnOnce(LocalAnswer) + Send>,
    ) {
        local_change(&self.0, method, target, if_match, body, done);
    }
}

fn answer_of(r: Response) -> LocalAnswer {
    LocalAnswer {
        status: r.status,
        headers: r
            .headers
            .iter()
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect(),
        body: r.body,
    }
}

/// The Admin API's changes a proposal applies, called in process by the console's assistant
/// (I163, fit's `applyConfig` and its purges): `PUT /config/text?format=&members=`, `POST
/// /config/reconcile`, `POST /rollback/{n}`, each with `If-Match` `if_match`, handed to the
/// control thread as the console's change and answered there, as the API answers it; and `POST
/// /cache/purge`, answered at once. `done` is called once, on the control thread or here.
fn local_change(
    shared: &Shared,
    method: &str,
    target: &str,
    if_match: &str,
    body: Vec<u8>,
    done: Box<dyn FnOnce(LocalAnswer) + Send>,
) {
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let op = match (method, path) {
        ("PUT", "/config/text") => crate::text::local_op(query, body),
        ("POST", "/config/reconcile") if if_match.is_empty() => Err(error(
            428,
            "If-Match is needed: send the ETag GET /config/check answers with",
        )),
        ("POST", "/config/reconcile") => local_reconcile(shared, &body),
        // I215: a package's endpoint answered at once (the cache's purges).
        (m, p) if shared.json_endpoint(p).is_some() => {
            let r = shared.json_endpoint(p).and_then(|e| {
                let req = LocalRequest {
                    method: Method::parse(m),
                    path: p.to_owned(),
                    query: query.to_owned(),
                    user: String::new(),
                    body,
                };
                e(&req, true)
            });
            return done(answer_of(r.unwrap_or_else(|| error(404, "no such change"))));
        }
        ("POST", p) => match p.strip_prefix("/rollback/").map(str::parse::<u64>) {
            Some(Ok(n)) => Ok(Op::Rollback(n)),
            Some(Err(_)) => Err(error(400, "the version is not a number")),
            None => Err(error(404, "no such change")),
        },
        _ => Err(error(404, "no such change")),
    };
    let reply = Reply::Local(Box::new(move |r| done(answer_of(r))));
    match op {
        Ok(op) => submit_reply(
            shared,
            crate::console::SOURCE_CONSOLE,
            reply,
            (!if_match.is_empty()).then(|| if_match.to_owned()),
            op,
            Mode::Apply,
        ),
        Err(r) => reply.respond(r),
    }
}

/// `POST /config/reconcile`'s body, in process: the consistency check's fixes as patches. Its
/// error is the answer, made once.
#[allow(clippy::result_large_err)]
fn local_reconcile(shared: &Shared, body: &[u8]) -> Result<Op, Response> {
    let body = std::str::from_utf8(body)
        .ok()
        .and_then(|t| akit_config::value::parse(t).ok())
        .ok_or_else(|| error(400, "the body: not a JSON object"))?;
    crate::check::fixes(
        &shared.configs,
        shared.status.as_ref(),
        shared.node.as_ref(),
        &shared.drift,
        &body,
    )
    .map(Op::Reconcile)
    .map_err(|msg| error(400, &msg))
}

/// What must not reach the API, refused as fit refuses it: with a token asked for, a request
/// without it (401), but for the dashboard's files, which hold no data and ask for the token
/// themselves (I63); a request from a web page, which a browser marks with `Origin` (but a read
/// from the API's own origin); and, without a token, one whose `Host` is not a loopback name, as
/// a web page's is after DNS rebinding, unless it came over the Unix socket (`unix`), which no web
/// page reaches (fit's `loopback` is false there).
fn guard(
    ctx: &Context,
    token: Option<&[u8]>,
    api_tokens: &crate::apitokens::ApiTokens,
    unix: bool,
    tls: bool,
) -> Option<Response> {
    let enforced = token.is_some() || !api_tokens.is_empty();
    if enforced {
        let valid = ctx
            .header("Authorization")
            .and_then(|a| a.strip_prefix("Bearer "))
            .filter(|t| !t.is_empty())
            .is_some_and(|got| {
                token.is_some_and(|t| same(got.as_bytes(), t))
                    || api_tokens.verify(got, &ctx.peer().to_string())
            });
        let dashboard = matches!(ctx.method(), Method::Get | Method::Head)
            && dashboard::is_dashboard(ctx.path());
        if !valid && !dashboard {
            // Nothing more is taken on the connection, as fit's: a client cannot try again on
            // it, and the body it sends is not read (akio closes an HTTP/1 connection after a
            // response that says `Connection: close`).
            return Some(
                error(401, "a valid bearer token is needed")
                    .header("WWW-Authenticate", "Bearer realm=\"akit admin\"")
                    .header("Connection", "close"),
            );
        }
    }
    let host = ctx.header("Host").unwrap_or("");
    if let Some(origin) = ctx.header("Origin") {
        let same_origin_read = matches!(ctx.method(), Method::Get | Method::Head)
            && origin
                .strip_prefix(if tls { "https://" } else { "http://" })
                .is_some_and(|h| !h.is_empty() && h.eq_ignore_ascii_case(host));
        if !same_origin_read {
            return Some(error(403, "requests from web pages are refused"));
        }
    }
    if !enforced && !unix && !loopback_host(host) {
        return Some(error(403, "the Host field must name a loopback host"));
    }
    None
}

/// Whether `a` and `b` are the same bytes, in a time that does not depend on where they differ
/// (but on their lengths), as Go's `subtle.ConstantTimeCompare`.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Whether `hostport` names `localhost` or a loopback address, as fit's `loopbackHost`.
fn loopback_host(hostport: &str) -> bool {
    let host = match hostport.rsplit_once(':') {
        // A bare IPv6 address has colons and no port.
        Some((h, p))
            if p.bytes().all(|b| b.is_ascii_digit())
                && (!h.contains(':') || h.starts_with('[')) =>
        {
            h
        }
        _ => hostport,
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    host.eq_ignore_ascii_case("localhost")
        || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// `POST /load` (`tokens` none), `PUT` or `PATCH /config[/<pointer>]`: the body, JSON within
/// `max_config_bytes`, streamed in and handed to the control thread.
/// `POST /config/reconcile` (I138): the fixes named, checked against the differences there are
/// now, applied with `If-Match` the check's ETag (428 without it).
fn reconcile(shared: &Arc<Shared>, ctx: &mut Context) {
    if ctx.header("If-Match").is_none_or(str::is_empty) {
        return ctx.respond(error(
            428,
            "If-Match is needed: send the ETag GET /config/check answers with",
        ));
    }
    let shared2 = Arc::clone(shared);
    read_body(shared, ctx, &["application/json"], move |ctx, data| {
        let body = std::str::from_utf8(&data)
            .ok()
            .and_then(|t| akit_config::value::parse(t).ok());
        let Some(body) = body else {
            return ctx.respond(error(400, "the body: not a JSON object"));
        };
        match crate::check::fixes(
            &shared2.configs,
            shared2.status.as_ref(),
            shared2.node.as_ref(),
            &shared2.drift,
            &body,
        ) {
            Ok(patches) => submit(&shared2, ctx, Op::Reconcile(patches), Mode::Apply),
            Err(msg) => ctx.respond(error(400, &msg)),
        }
    });
}

fn change(shared: &Arc<Shared>, ctx: &mut Context, tokens: Option<Vec<String>>) {
    let mode = match mode_of(ctx) {
        Ok(m) => m,
        Err(p) => return ctx.respond(problem(&p)),
    };
    let patch = ctx.method() == &Method::Patch;
    let types: &[&str] = if patch {
        &["application/merge-patch+json", "application/json"]
    } else {
        &["application/json"]
    };
    let shared2 = Arc::clone(shared);
    read_body(shared, ctx, types, move |ctx, data| {
        let op = match tokens {
            None => Op::Load(data),
            Some(t) if patch => Op::Patch(t, data),
            Some(t) => Op::Put(t, data),
        };
        submit(&shared2, ctx, op, mode);
    });
}

/// Streams in the body of a request sent as one of `types`, within `max_config_bytes`, and
/// hands it to `done`; 415 for another type, 413 past the bound, as fit's `readBody`.
/// A request to an endpoint of [`Options::json_endpoints`]: its body, any method's but GET's and
/// HEAD's, read as a config's (JSON within the body limit), then answered at once.
fn serve_json_endpoint(shared: &Arc<Shared>, ctx: &mut Context) {
    let req = LocalRequest {
        method: ctx.method().clone(),
        path: ctx.path().to_owned(),
        query: ctx.req().query().unwrap_or("").to_owned(),
        user: String::new(),
        body: Vec::new(),
    };
    let Some(e) = shared.json_endpoint(&req.path).cloned() else {
        return ctx.respond(error(404, "there is no such endpoint"));
    };
    if let Some(r) = e(&req, false) {
        return ctx.respond(r);
    }
    read_body(shared, ctx, &["application/json"], move |ctx, body| {
        let r = e(&LocalRequest { body, ..req }, true);
        ctx.respond(r.unwrap_or_else(|| error(404, "there is no such endpoint")));
    });
}

pub(crate) fn read_body(
    shared: &Arc<Shared>,
    ctx: &mut Context,
    types: &'static [&'static str],
    done: impl FnOnce(&mut Context, Vec<u8>) + Send + 'static,
) {
    let typed = ctx.header("Content-Type").is_some_and(|t| {
        t.split(';')
            .next()
            .is_some_and(|m| types.iter().any(|w| m.trim().eq_ignore_ascii_case(w)))
    });
    if !typed {
        return ctx.respond(error(
            415,
            &format!("the body must be sent as {}", types.join(" or ")),
        ));
    }
    let max = shared.max_body;
    // The connection closes after it, the rest of the body not read, as Go's server closes one
    // whose body passed `MaxBytesReader`'s limit (akio honours `Connection: close`).
    let too_large = move || {
        error(
            413,
            &format!("the body is larger than max_config_bytes, {max}"),
        )
        .header("Connection", "close")
    };
    let declared = ctx
        .header("Content-Length")
        .and_then(|l| l.trim().parse::<u64>().ok());
    if declared.is_some_and(|n| n > u64::try_from(max).unwrap_or(u64::MAX)) {
        return ctx.respond(too_large());
    }
    // No body: nothing will arrive to end it.
    if declared == Some(0) || (declared.is_none() && ctx.header("Transfer-Encoding").is_none()) {
        return done(ctx, Vec::new());
    }
    // The body as it arrives, within max: bounded by the length sent, when one is.
    let mut data = Vec::with_capacity(
        declared
            .and_then(|n| usize::try_from(n).ok())
            .unwrap_or(0)
            .min(max),
    );
    let mut over = false;
    let mut done = Some(done);
    ctx.on_body(move |ctx, ev| {
        if over {
            return;
        }
        match ev {
            BodyEvent::Chunk(chunk) => {
                if data.len().saturating_add(chunk.len()) > max {
                    over = true;
                    data = Vec::new();
                    ctx.respond(too_large());
                } else {
                    data.extend_from_slice(chunk);
                }
            }
            BodyEvent::End(_) => {
                if let Some(done) = done.take() {
                    done(ctx, std::mem::take(&mut data));
                }
            }
            // Refused by a bound of akio's (`Context::limit_body`), which answered it.
            BodyEvent::TooLarge => over = true,
        }
    });
}

/// `GET /config[/<pointer>]`.
fn get_config(ctx: &Context, configs: &Configs, path: &str) -> Response {
    get_config_of(ctx.header("If-None-Match"), configs, path)
}

/// `GET /config[/<pointer>]`, with the request's `If-None-Match`.
fn get_config_of(if_none_match: Option<&str>, configs: &Configs, path: &str) -> Response {
    let v = configs.current();
    if if_none_match.is_some_and(|m| etag_matches(m, &v.etag)) {
        return Response::new(304)
            .header("ETag", &v.etag)
            .header(VERSION_HEADER, v.number.to_string());
    }
    let tokens = match pointer_of(path) {
        Ok(t) => t,
        Err(p) => return problem(&p),
    };
    if tokens.is_empty() {
        return config(&v);
    }
    let found = akit_config::value::parse(v.data())
        .map_err(|_| Problem::new(500, "the running config is not JSON".into()))
        .and_then(|root| {
            let mut found = pointer::lookup(&root, &tokens)?.clone();
            redact::at_pointer(&mut found, &tokens);
            Ok(found.to_json())
        });
    match found {
        Ok(body) => json(200, body)
            .header("ETag", &v.etag)
            .header(VERSION_HEADER, v.number.to_string()),
        Err(p) => error(p.status, &p.msg),
    }
}

/// A config as it was written, its secrets redacted (I80b), with its ETag and version.
fn config(v: &Version) -> Response {
    let Some(data) = redact::config(v.data()) else {
        return error(500, "the running config is not JSON");
    };
    Response::with_body(200, "application/json", data.into_bytes())
        .header("ETag", &v.etag)
        .header(VERSION_HEADER, v.number.to_string())
}

/// `GET /versions`: the configs kept, oldest first.
fn versions(configs: &Configs) -> Response {
    let vs = configs.versions();
    let current = vs.last().map_or(0, |v| v.number);
    let mut b = format!("{{\"current\":{current},\"versions\":[");
    for (i, v) in vs.iter().enumerate() {
        if i > 0 {
            b.push(',');
        }
        b.push_str(&format!("{{\"version\":{},\"applied\":", v.number));
        let mut t = Vec::new();
        akit_observe::time::rfc3339(&mut t, akit_observe::time::Stamp::of(v.applied), 0);
        write_string(&mut b, &String::from_utf8_lossy(&t));
        b.push_str(",\"source\":");
        write_string(&mut b, &v.source);
        b.push_str(&format!(",\"bytes\":{},\"etag\":", v.data().len()));
        write_string(&mut b, &v.etag);
        b.push('}');
    }
    b.push_str("]}\n");
    json(200, b)
}

/// `GET /versions/{n}`: the config applied as version `n`.
fn version(configs: &Configs, n: &str) -> Response {
    let Ok(n) = n.parse::<u64>() else {
        return error(404, "versions are numbers");
    };
    match configs.version(n) {
        Some(v) => config(&v),
        None => error(404, &format!("version {n} is not kept")),
    }
}

/// `GET /config/effective`: the running config as it runs, the base config with what providers
/// provide merged into it, and where each part came from, as fit's `Effective`: the version and
/// the base config's ETag, the sources in their order of precedence, the config (compact, as Go
/// writes a raw message), the source of each member and array element, and what was shadowed.
fn effective(e: &Effective) -> Response {
    let v = &e.version;
    let mut b = format!("{{\"version\":{},\"etag\":", v.number);
    write_string(&mut b, &v.etag);
    b.push_str(",\"precedence\":[");
    for (i, s) in e.precedence.iter().enumerate() {
        if i > 0 {
            b.push(',');
        }
        write_string(&mut b, s);
    }
    b.push_str("],\"config\":");
    match redact::config(v.effective()) {
        Some(c) => compact(&mut b, &c),
        None => return error(500, "the running config is not JSON"),
    }
    b.push_str(",\"sources\":[");
    for (i, s) in v.sources().iter().enumerate() {
        if i > 0 {
            b.push(',');
        }
        b.push_str("{\"path\":");
        write_string(&mut b, &s.path);
        b.push_str(",\"source\":");
        write_string(&mut b, &s.source);
        if !s.from.is_empty() {
            b.push_str(",\"from\":");
            write_string(&mut b, &s.from);
        }
        b.push('}');
    }
    b.push(']');
    if !v.shadowed().is_empty() {
        b.push_str(",\"shadowed\":[");
        for (i, s) in v.shadowed().iter().enumerate() {
            if i > 0 {
                b.push(',');
            }
            b.push_str("{\"source\":");
            write_string(&mut b, &s.source);
            b.push_str(",\"from\":");
            write_string(&mut b, &s.from);
            b.push_str(",\"name\":");
            write_string(&mut b, &s.name);
            b.push_str(",\"by\":");
            write_string(&mut b, &s.by);
            b.push('}');
        }
        b.push(']');
    }
    b.push_str("}\n");
    json(200, b).header(VERSION_HEADER, v.number.to_string())
}

/// `json`, standard JSON, without the white space between its tokens.
fn compact(b: &mut String, json: &str) {
    let mut in_string = false;
    let mut escaped = false;
    for c in json.chars() {
        if in_string {
            b.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
            }
        } else if c == '"' {
            in_string = true;
            b.push(c);
        } else if !matches!(c, ' ' | '\t' | '\r' | '\n') {
            b.push(c);
        }
    }
}

/// A change's answer, as fit's: its version and ETag, the listeners it opened and closed, its
/// warnings; for a dry run, the running config's version and ETag and the ETag it would have.
fn loaded(o: &Outcome) -> String {
    let mut b = String::from("{");
    if o.dry_run {
        b.push_str("\"dry_run\":true,");
    }
    b.push_str(&format!("\"version\":{},\"etag\":", o.version));
    write_string(&mut b, &o.etag);
    if !o.new_etag.is_empty() {
        b.push_str(",\"new_etag\":");
        write_string(&mut b, &o.new_etag);
    }
    if o.unchanged {
        b.push_str(",\"unchanged\":true");
    }
    let lists = [
        ("listeners_added", &o.applied.added),
        ("listeners_removed", &o.applied.removed),
    ];
    for (name, ls) in lists.iter().filter(|(_, ls)| !ls.is_empty()) {
        b.push_str(&format!(",\"{name}\":["));
        for (i, l) in ls.iter().enumerate() {
            if i > 0 {
                b.push(',');
            }
            listener(&mut b, l);
        }
        b.push(']');
    }
    if !o.applied.warnings.is_empty() {
        b.push_str(",\"warnings\":");
        strings(&mut b, &o.applied.warnings);
    }
    b.push_str("}\n");
    b
}

fn listener(b: &mut String, l: &ListenerChange) {
    b.push_str("{\"name\":");
    write_string(b, &l.name);
    b.push_str(",\"address\":");
    write_string(b, &l.address);
    b.push_str(",\"protocols\":");
    strings(b, &l.protocols);
    b.push('}');
}

fn strings(b: &mut String, ss: &[String]) {
    b.push('[');
    for (i, s) in ss.iter().enumerate() {
        if i > 0 {
            b.push(',');
        }
        write_string(b, s);
    }
    b.push(']');
}

/// 400 with a config's errors, as fit answers a config that does not load or compile.
fn not_applied(errs: &Errors) -> Response {
    let mut b = String::from(
        "{\"error\":\"the config was not applied; the running config stays\",\"errors\":[",
    );
    for (i, e) in errs.as_slice().iter().enumerate() {
        if i > 0 {
            b.push(',');
        }
        b.push('{');
        if !e.path.is_empty() {
            b.push_str("\"path\":");
            write_string(&mut b, &e.path);
            b.push(',');
        }
        if e.line > 0 {
            b.push_str(&format!("\"line\":{},\"column\":{},", e.line, e.col));
        }
        b.push_str("\"message\":");
        write_string(&mut b, &e.msg);
        b.push('}');
    }
    b.push_str("]}\n");
    json(400, b)
}

/// A JSON answer, as the API's own: `body` with `Content-Type: application/json`.
pub fn json(status: u16, body: String) -> Response {
    Response::with_body(status, "application/json", body.into_bytes())
}

/// `{"error": msg}`, as fit's `writeError`.
/// An error, as the API answers one: `{"error": msg}`.
pub fn error(status: u16, msg: &str) -> Response {
    let mut b = String::from("{\"error\":");
    write_string(&mut b, msg);
    b.push_str("}\n");
    json(status, b)
}

/// 405, with the methods `allow` names.
pub fn not_allowed(allow: &str) -> Response {
    error(405, "method not allowed").header("Allow", allow)
}

#[cfg(test)]
mod tests {
    #[test]
    fn compacts() {
        let mut b = String::new();
        super::compact(&mut b, "{ \"a b\" : [1, \"x\\\" y\"],\n  \"c\": {} }");
        assert_eq!(b, r#"{"a b":[1,"x\" y"],"c":{}}"#);
    }

    #[test]
    fn tokens_compared() {
        assert!(super::same(b"s3cret", b"s3cret"));
        assert!(!super::same(b"s3cret", b"s3creT"));
        assert!(!super::same(b"s3cret", b"s3cre"));
        assert!(!super::same(b"", b"x"));
        assert!(super::same(b"", b""));
    }

    #[test]
    fn loopback_hosts() {
        for h in [
            "localhost",
            "LOCALHOST:2019",
            "127.0.0.1",
            "127.0.0.1:2019",
            "127.1.2.3:1",
            "[::1]:2019",
            "::1",
        ] {
            assert!(super::loopback_host(h), "{h}");
        }
        for h in [
            "",
            "evil.example.com:2019",
            "10.0.0.1:2019",
            "[::2]:1",
            ":2019",
        ] {
            assert!(!super::loopback_host(h), "{h}");
        }
    }
}
