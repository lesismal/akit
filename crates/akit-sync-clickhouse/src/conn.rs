//! The connection to the server (fit's `syncclickhouse.Conn`): its URLs, credentials and TLS,
//! the client, the URL in use; the server's errors; SQL quoting.

use std::collections::BTreeMap;
use std::fmt::{self, Write as _};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use akio::Engine;
use akio::tls::{Certificate, ClientConfig, PrivateKey, RootCerts};
use akio_crypto::base64::STANDARD;
use akio_http::Method;
use akio_http::client::{CancelToken, Client, ClientOptions, ClientRequest, RedirectPolicy};
use akit_config::sync::ClickHouseConn;
use akit_sync::{Ctx, Stopped};

/// The most bytes of an answer read: past it the request fails (fit's
/// `DefaultMaxResponseBytes`, 64 MiB).
pub const DEFAULT_MAX_RESPONSE_BYTES: usize = 64 << 20;

/// How long past the request's own timeout the waiting thread gives up on an answer the client
/// never hands over.
const GRACE: Duration = Duration::from_secs(5);

/// A query's URL parameters, by name: the SQL in `query` (or the body), the settings and the
/// query parameters (`param_*`). Encoded as Go's `url.Values.Encode` encodes them, sorted by
/// name.
pub type Query = BTreeMap<String, String>;

/// The server's answer to a query that failed: its HTTP status, and ClickHouse's error code
/// (`X-ClickHouse-Exception-Code`) and message (fit's `ServerError`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerError {
    /// The HTTP status.
    pub status: u16,
    /// ClickHouse's error code; 0 when the answer has none.
    pub code: i64,
    /// The answer's body, trimmed.
    pub message: String,
}

impl fmt::Display for ServerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "ClickHouse answered {}: {}",
            self.status,
            clip(self.message.as_bytes())
        )
    }
}

/// ClickHouse's errors about the data sent rather than the server or the table, which sending
/// the same data again cannot cure (fit's `dataCodes`).
const DATA_CODES: [i64; 12] = [
    6,   // CANNOT_PARSE_TEXT
    26,  // CANNOT_PARSE_QUOTED_STRING
    27,  // CANNOT_PARSE_INPUT_ASSERTION_FAILED
    38,  // CANNOT_PARSE_DATE
    41,  // CANNOT_PARSE_DATETIME
    53,  // TYPE_MISMATCH
    69,  // ARGUMENT_OUT_OF_BOUND
    70,  // CANNOT_CONVERT_TYPE
    72,  // CANNOT_PARSE_NUMBER
    117, // INCORRECT_DATA
    131, // TOO_LARGE_STRING_SIZE
    349, // CANNOT_INSERT_NULL_IN_ORDINARY_COLUMN
];

impl ServerError {
    /// The row of the data the error names (`(at row N)`), counting from 1, or 0.
    #[must_use]
    pub fn row(&self) -> usize {
        let mut rest = self.message.as_str();
        while let Some(i) = rest.find("(at row ") {
            let after = rest.get(i.saturating_add(8)..).unwrap_or_default();
            let digits: &str = after
                .find(|c: char| !c.is_ascii_digit())
                .map_or(after, |j| after.get(..j).unwrap_or_default());
            if !digits.is_empty()
                && after
                    .get(digits.len()..)
                    .is_some_and(|r| r.starts_with(')'))
            {
                return digits.parse().unwrap_or(0);
            }
            rest = after;
        }
        0
    }

    /// Whether the error is about the data sent: a value the server cannot parse or convert,
    /// or a row it names.
    #[must_use]
    pub fn data_error(&self) -> bool {
        DATA_CODES.contains(&self.code) || self.row() > 0
    }
}

/// A request's failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The server answered with a status other than 200.
    Server(ServerError),
    /// No answer: a connection's error, a timeout, the pipeline stopping.
    Failed(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Server(e) => e.fmt(f),
            Error::Failed(e) => f.write_str(e),
        }
    }
}

impl Error {
    /// The server's error, when it answered one.
    #[must_use]
    pub fn server(&self) -> Option<&ServerError> {
        match self {
            Error::Server(e) => Some(e),
            Error::Failed(_) => None,
        }
    }
}

/// One of the server's URLs.
#[derive(Debug)]
struct Url {
    base: String,
    host: String,
}

#[derive(Default)]
struct State {
    client: Option<Client>,
    tls: Option<ClientConfig>,
    own: Option<Arc<Engine>>,
}

/// A connection to the server: the client and the URL in use. Shared by the threads that write
/// or read at once.
pub struct Conn {
    urls: Vec<Url>,
    auth: Option<String>,
    database: String,
    server_name: String,
    timeout: Duration,
    engine: Option<Arc<Engine>>,
    state: Mutex<State>,
    cur: AtomicUsize,
}

impl fmt::Debug for Conn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Conn")
            .field("urls", &self.urls)
            .field("auth", &self.auth.as_ref().map(|_| "..."))
            .field("database", &self.database)
            .finish_non_exhaustive()
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The start of an answer's body, for an error (fit's `clip`: 500 bytes).
pub(crate) fn clip(b: &[u8]) -> String {
    const N: usize = 500;
    match b.get(..N) {
        Some(head) if b.len() > N => format!("{}...", String::from_utf8_lossy(head)),
        _ => String::from_utf8_lossy(b).into_owned(),
    }
}

/// Whether a node's answer sends the request on to the next URL.
fn unavailable(status: u16) -> bool {
    matches!(status, 502..=504)
}

/// Appends `s` escaped as a URL's query value (Go's `url.QueryEscape`).
pub(crate) fn query_escape(b: &mut String, s: &str) {
    for c in s.bytes() {
        match c {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                b.push(char::from(c));
            }
            b' ' => b.push('+'),
            _ => {
                let _ = write!(b, "%{c:02X}");
            }
        }
    }
}

/// `q` as a URL's query, as Go's `url.Values.Encode` writes it: sorted by name, each escaped.
#[must_use]
pub fn encode_query(q: &Query) -> String {
    let mut b = String::new();
    for (k, v) in q {
        if !b.is_empty() {
            b.push('&');
        }
        query_escape(&mut b, k);
        b.push('=');
        query_escape(&mut b, v);
    }
    b
}

impl Conn {
    /// Reads the password and the TLS files (on the thread that loads the pipeline); nothing is
    /// sent until the first request. Its client runs on `engine`, or on an engine of its own
    /// when none is given.
    ///
    /// # Errors
    ///
    /// The password's variable unset or empty, a TLS file that does not read or holds no
    /// certificate or key: each named by its field.
    pub fn new(p: &ClickHouseConn, engine: Option<&Arc<Engine>>) -> Result<Conn, String> {
        Conn::with_env(p, engine, &|name| std::env::var(name).ok())
    }

    /// [`new`](Conn::new), the password read by `env`: the tests', which cannot set the
    /// process's environment (Rust's `set_var` is `unsafe`, which akit forbids).
    pub(crate) fn with_env(
        p: &ClickHouseConn,
        engine: Option<&Arc<Engine>>,
        env: &dyn Fn(&str) -> Option<String>,
    ) -> Result<Conn, String> {
        let mut errs = Vec::new();
        let mut password = String::new();
        if !p.password_env.is_empty() {
            match env(&p.password_env) {
                Some(v) if !v.is_empty() => password = v,
                _ => errs.push(format!(
                    "password_env: the environment variable {} is not set, or empty",
                    p.password_env
                )),
            }
        }
        let auth = (!p.username.is_empty()).then(|| {
            let mut b = String::from("Basic ");
            STANDARD.encode_to(format!("{}:{password}", p.username).as_bytes(), &mut b);
            b
        });
        let tls = match tls(p) {
            Ok(t) => t,
            Err(e) => {
                errs.push(e);
                None
            }
        };
        if p.urls.is_empty() {
            errs.push("urls: no URLs".into());
        }
        if !errs.is_empty() {
            return Err(errs.join("; "));
        }
        let urls = p
            .urls
            .iter()
            .map(|u| {
                let rest = u.split_once("://").map_or(u.as_str(), |(_, r)| r);
                Url {
                    base: u.trim_end_matches('/').to_owned(),
                    host: rest.split('/').next().unwrap_or_default().to_owned(),
                }
            })
            .collect();
        Ok(Conn {
            urls,
            auth,
            database: p.database.clone(),
            server_name: p.server_name.clone(),
            timeout: p.timeout(),
            engine: engine.cloned(),
            state: Mutex::new(State {
                tls,
                ..State::default()
            }),
            cur: AtomicUsize::new(0),
        })
    }

    /// The index of the URL in use (the one that answered last).
    #[must_use]
    pub fn current(&self) -> usize {
        self.cur.load(Ordering::Relaxed)
    }

    /// The client, made at the first request, on an engine of its own when the pipeline has
    /// none.
    fn client(&self) -> Result<Client, String> {
        let mut g = lock(&self.state);
        if let Some(c) = &g.client {
            return Ok(c.clone());
        }
        let engine = match &self.engine {
            Some(e) => Arc::clone(e),
            None => {
                let mut cfg = akio::Config::default();
                cfg.shutdown_timeout = Duration::from_secs(1);
                let e = Engine::builder()
                    .client_threads(1)
                    .config(cfg)
                    .build()
                    .map_err(|e| format!("the clickhouse client's engine: {e}"))?;
                e.start()
                    .map_err(|e| format!("the clickhouse client's engine: {e}"))?;
                let e = Arc::new(e);
                g.own = Some(Arc::clone(&e));
                e
            }
        };
        let mut opts = ClientOptions::default();
        opts.max_body_bytes = DEFAULT_MAX_RESPONSE_BYTES;
        opts.max_idle_per_host = 16;
        opts.max_idle = 16;
        opts.idle_timeout = Some(Duration::from_secs(90));
        opts.response_header_timeout = Some(self.timeout);
        // fit's DialTimeout: the request's timeout, 10s at most.
        opts.happy_eyeballs.connect_timeout = self.timeout.min(Duration::from_secs(10));
        let mut c = Client::new(engine)
            .with_options(opts)
            .with_redirects(RedirectPolicy::none())
            .with_timeout(self.timeout);
        if let Some(t) = g.tls.take() {
            c = c.with_tls(t);
        }
        if !self.server_name.is_empty() {
            c = c.with_tls_server_name(self.server_name.clone());
        }
        g.client = Some(c.clone());
        Ok(c)
    }

    /// Posts `body` to the server with the URL's query `q` (the SQL in `q`'s `query`, or the
    /// body itself, and settings; `database` added when the connection has one and `q` not):
    /// to the URL that answered last, then to each other in turn while one fails to answer (a
    /// connection's error, a timeout, 502, 503 or 504). It returns the answer's body, a
    /// [`ServerError`] for a status other than 200, or the last error (fit's `Conn.Do`). It
    /// waits for the answer, on the caller's thread (never an I/O thread), and gives up once
    /// `ctx` is done, with [`Stopped`]'s error.
    ///
    /// # Errors
    ///
    /// The server's error, or every URL failing to answer, or `ctx` done.
    pub fn send(&self, ctx: &Ctx, q: &Query, body: &[u8]) -> Result<Vec<u8>, Error> {
        if ctx.is_done() {
            return Err(Error::Failed(Stopped.to_string()));
        }
        let client = self.client().map_err(Error::Failed)?;
        let query = if !self.database.is_empty() && !q.contains_key("database") {
            let mut q = q.clone();
            q.insert("database".into(), self.database.clone());
            encode_query(&q)
        } else {
            encode_query(q)
        };
        let n = self.urls.len();
        let start = self.cur.load(Ordering::Relaxed).checked_rem(n).unwrap_or(0);
        let mut last = Error::Failed("no URLs".into());
        for i in 0..n {
            let k = start.saturating_add(i).checked_rem(n).unwrap_or(0);
            let Some(u) = self.urls.get(k) else { break };
            let res = self.one(ctx, &client, u, &query, body);
            if ctx.is_done() {
                return Err(Error::Failed(Stopped.to_string()));
            }
            match res {
                Err(e) => last = Error::Failed(format!("{}: {e}", u.host)),
                Ok((200, _, b)) => {
                    self.cur.store(k, Ordering::Relaxed);
                    return Ok(b);
                }
                Ok((status, code, b)) => {
                    last = Error::Server(ServerError {
                        status,
                        code,
                        message: String::from_utf8_lossy(&b).trim().to_owned(),
                    });
                    if !unavailable(status) {
                        self.cur.store(k, Ordering::Relaxed);
                        return Err(last);
                    }
                }
            }
        }
        self.cur.store(
            start.saturating_add(1).checked_rem(n).unwrap_or(0),
            Ordering::Relaxed,
        );
        Err(last)
    }

    /// One request to one URL: its status, ClickHouse's error code, and its body.
    fn one(
        &self,
        ctx: &Ctx,
        client: &Client,
        u: &Url,
        query: &str,
        body: &[u8],
    ) -> Result<(u16, i64, Vec<u8>), String> {
        let mut url = format!("{}/", u.base);
        if !query.is_empty() {
            url.push('?');
            url.push_str(query);
        }
        let token = CancelToken::new();
        let mut r = ClientRequest::new(Method::Post, &url)
            .timeout(self.timeout)
            .cancel_with(&token);
        if let Some(a) = &self.auth {
            r = r.header("Authorization", a);
        }
        r = r.body(body.to_vec());
        // Room for the outcome and the stop: neither sender ever waits.
        let (tx, rx) = mpsc::sync_channel(2);
        let (stop_tx, stop_token) = (tx.clone(), token.clone());
        // On the thread that stops the pipeline: cancels the request and wakes the wait.
        let hook = ctx.on_cancel(move || {
            stop_token.cancel();
            let _ = stop_tx.try_send(None);
        });
        // On the client's thread (or the canceller's): hands the outcome over.
        client.request(r, move |res| {
            let _ = tx.try_send(Some(res));
        });
        let got = rx.recv_timeout(self.timeout.saturating_add(GRACE));
        if let Some(k) = hook {
            ctx.forget(k);
        }
        if ctx.is_done() {
            token.cancel();
            return Err(Stopped.to_string());
        }
        match got {
            Ok(Some(Ok(resp))) => {
                let code = resp
                    .headers
                    .get("X-ClickHouse-Exception-Code")
                    .and_then(|c| c.trim().parse().ok())
                    .unwrap_or(0);
                Ok((resp.status, code, resp.body))
            }
            Ok(Some(Err(e))) => Err(e.to_string()),
            Ok(None) => Err(Stopped.to_string()),
            Err(RecvTimeoutError::Disconnected) => {
                Err("the HTTP client dropped the request".into())
            }
            Err(RecvTimeoutError::Timeout) => {
                token.cancel();
                Err("timeout".into())
            }
        }
    }

    /// Runs `SELECT 1` in the database, if any (fit's `Conn.Test`, I188b's): the server
    /// answers, the credentials are taken, and the database is there.
    ///
    /// # Errors
    ///
    /// The server does not answer, answers an error, or answers what is not ClickHouse's.
    pub fn test(&self, ctx: &Ctx) -> Result<(), String> {
        let mut q = Query::new();
        q.insert("query".into(), "SELECT 1".into());
        let b = self.send(ctx, &q, &[]).map_err(|e| e.to_string())?;
        if String::from_utf8_lossy(&b).trim() != "1" {
            return Err(format!("SELECT 1 answered {:?}: not ClickHouse", clip(&b)));
        }
        Ok(())
    }
}

impl Drop for Conn {
    fn drop(&mut self) {
        let own = {
            let mut g = lock(&self.state);
            g.client = None;
            g.own.take()
        };
        if let Some(e) = own {
            akit_observe::stop_client_engine(&e);
        }
    }
}

/// The client's TLS: `ca_file`'s CAs in place of the system's, `cert_file` and `key_file` sent
/// when the server asks for a certificate; `None` when `p` names no file. The check of the
/// server's certificate cannot be turned off.
fn tls(p: &ClickHouseConn) -> Result<Option<ClientConfig>, String> {
    if p.ca_file.is_empty() && p.cert_file.is_empty() {
        return Ok(None);
    }
    let read =
        |field: &str, path: &str| std::fs::read(path).map_err(|e| format!("{field}: {path}: {e}"));
    let roots = if p.ca_file.is_empty() {
        RootCerts::system().map_err(|e| format!("the system's CAs: {e}"))?
    } else {
        let pem = read("ca_file", &p.ca_file)?;
        let mut r = RootCerts::empty();
        if !matches!(r.add_pem(&pem), Ok(n) if n > 0) {
            return Err(format!("ca_file: {} holds no PEM certificate", p.ca_file));
        }
        r
    };
    let mut b = ClientConfig::builder().roots(roots);
    if !p.cert_file.is_empty() {
        let (cert, key) = (&p.cert_file, &p.key_file);
        let chain = Certificate::from_pem(&read("cert_file", cert)?)
            .map_err(|e| format!("cert_file: {cert}: {e}"))?;
        if chain.is_empty() {
            return Err(format!("cert_file: {cert}: no PEM certificate found"));
        }
        let k = PrivateKey::from_pem(&read("key_file", key)?)
            .map_err(|e| format!("cert_file: {key}: {e}"))?;
        b = b.client_cert(chain, k);
    }
    b.build().map(Some).map_err(|e| format!("cert_file: {e}"))
}

// ---- SQL.

/// Quotes a table's name for SQL (fit's `QuoteName`): `db.table` as `` `db`.`table` ``, each
/// part in backquotes with a backquote or backslash escaped by a backslash.
#[must_use]
pub fn quote_name(name: &str) -> String {
    match name.split_once('.') {
        Some((db, table)) => format!("{}.{}", quote_ident(db), quote_ident(table)),
        None => quote_ident(name),
    }
}

/// `s` in backquotes, a backquote or backslash escaped by a backslash.
pub(crate) fn quote_ident(s: &str) -> String {
    let mut b = String::with_capacity(s.len().saturating_add(2));
    b.push('`');
    for c in s.chars() {
        if c == '\\' || c == '`' {
            b.push('\\');
        }
        b.push(c);
    }
    b.push('`');
    b
}

/// Appends `s` quoted as a SQL string literal (fit's `quoteString`).
pub(crate) fn quote_string(b: &mut Vec<u8>, s: &[u8]) {
    b.push(b'\'');
    for &c in s {
        match c {
            b'\\' | b'\'' => {
                b.push(b'\\');
                b.push(c);
            }
            0 => b.extend_from_slice(b"\\0"),
            b'\n' => b.extend_from_slice(b"\\n"),
            b'\r' => b.extend_from_slice(b"\\r"),
            b'\t' => b.extend_from_slice(b"\\t"),
            _ => b.push(c),
        }
    }
    b.push(b'\'');
}
