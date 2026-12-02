//! The Admin API as the commands that steer a running akit reach it (`akit token`, `akit bt`,
//! `akit sync`, `akit cluster`), fit's `cli/adminclient`: the bootstrap config's `admin` says
//! where it is (its address, a Unix socket too), its token is read from `token_file`, and TLS is
//! used when it has `cert_file`. Requests go out on akio's HTTP client, on an engine of the
//! command's own, and are waited for here, off any I/O thread. And what those commands print
//! with: [`table`], [`parse_rfc3339`].

use std::fmt::Write as _;
use std::sync::Arc;
use std::time::Duration;

use akio_http::Method;
use akio_http::client::{Client, ClientRequest};

/// The flags given, last one wins.
#[derive(Debug, Clone, Default)]
pub struct Given(pub Vec<(&'static str, String)>);

impl Given {
    /// The value of the flag `name` given last; empty when it was not given.
    pub fn get(&self, name: &str) -> &str {
        self.0
            .iter()
            .rev()
            .find(|(n, _)| *n == name)
            .map_or("", |(_, v)| v.as_str())
    }
}

/// `s`, an RFC 3339 time with a `Z` or an offset, in seconds since 1970.
// Every part is bounded first (a year of four digits, an offset of two), so nothing overflows.
#[allow(clippy::arithmetic_side_effects)]
pub fn parse_rfc3339(s: &str) -> Option<i64> {
    let (date, rest) = s.split_once('T')?;
    let mut d = date.splitn(3, '-');
    let y = d.next()?;
    if y.len() != 4 {
        return None;
    }
    let y: i64 = y.parse().ok()?;
    let m: i64 = d.next()?.parse().ok()?;
    let day: i64 = d.next()?.parse().ok()?;
    let (time, offset) = if let Some(t) = rest.strip_suffix('Z') {
        (t, 0)
    } else {
        let i = rest.rfind(['+', '-'])?;
        let (t, o) = rest.split_at(i);
        let sign = if o.starts_with('-') { -1 } else { 1 };
        let (oh, om) = o.get(1..)?.split_once(':')?;
        if oh.len() != 2 || om.len() != 2 {
            return None;
        }
        (
            t,
            sign * (oh.parse::<i64>().ok()? * 3600 + om.parse::<i64>().ok()? * 60),
        )
    };
    let time = time.split('.').next()?;
    let mut t = time.splitn(3, ':');
    let h: i64 = t.next()?.parse().ok()?;
    let mi: i64 = t.next()?.parse().ok()?;
    let se: i64 = t.next()?.parse().ok()?;
    if !(1..=12).contains(&m) || !(1..=31).contains(&day) || h > 23 || mi > 59 || se > 60 {
        return None;
    }
    // Howard Hinnant's days_from_civil.
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + h * 3600 + mi * 60 + se - offset)
}

/// The Admin API, reached as the bootstrap config's `admin` says (`akit token`, and `akit bt`,
/// I157).
pub struct Api {
    engine: Arc<akio::Engine>,
    client: Client,
    base: String,
    token: Option<String>,
    timeout: Duration,
}

impl std::fmt::Debug for Api {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Api")
            .field("base", &self.base)
            .finish_non_exhaustive()
    }
}

impl Api {
    /// The Admin API the config at `paths` names in its `admin`, reached with the flags `-ca`,
    /// `-server-name`, `-cert` and `-key` of `given`, each request waited for `timeout`.
    ///
    /// # Errors
    ///
    /// When the config cannot be read or sets no `admin`, its token file cannot be read, or
    /// the client cannot be made.
    pub fn new(paths: &[String], given: &Given, timeout: Duration) -> Result<Api, String> {
        let files = akit_config::read_config_files(paths).map_err(|e| e.to_string())?;
        let (config, _) = akit_config::load_config_files(&files).map_err(|e| e.to_string())?;
        let Some(admin) = config.admin else {
            return Err(format!(
                "{} sets no admin: the command reaches akit through its Admin API",
                paths.join(", ")
            ));
        };
        let token = match &admin.token_file {
            None => None,
            Some(f) => Some(
                std::fs::read_to_string(f)
                    .map_err(|e| format!("admin.token_file: {e}"))?
                    .trim()
                    .to_owned(),
            ),
        };
        let mut cfg = akio::Config::default();
        cfg.shutdown_timeout = Duration::from_secs(1);
        let engine = akio::Engine::builder()
            .client_threads(1)
            .config(cfg)
            .build()
            .map_err(|e| format!("the client's engine: {e}"))?;
        engine
            .start()
            .map_err(|e| format!("the client's engine: {e}"))?;
        let engine = Arc::new(engine);
        let mut client = Client::new(Arc::clone(&engine)).with_timeout(timeout);
        let base = if let Some(sock) = admin.address.strip_prefix("unix/") {
            client = client.with_unix_socket(Some(sock.into()));
            "http://localhost".to_owned()
        } else {
            let (host, port) = admin.address.rsplit_once(':').ok_or_else(|| {
                format!("admin.address {:?} is not a host and port", admin.address)
            })?;
            let host = match host {
                "" | "0.0.0.0" => "127.0.0.1",
                "[::]" => "[::1]",
                h => h,
            };
            if admin.cert_file.is_some() {
                let mut b = akio::tls::ClientConfig::builder();
                let roots = match given.get("ca") {
                    "" => akio::tls::RootCerts::system()
                        .map_err(|e| format!("the system's roots: {e}"))?,
                    ca => {
                        let pem = std::fs::read(ca).map_err(|e| format!("-ca: {e}"))?;
                        let mut r = akio::tls::RootCerts::empty();
                        r.add_pem(&pem).map_err(|e| format!("-ca: {e}"))?;
                        r
                    }
                };
                b = b.roots(roots);
                if !given.get("cert").is_empty() {
                    let chain = std::fs::read(given.get("cert"))
                        .map_err(|e| format!("-cert: {e}"))
                        .and_then(|p| {
                            akio::tls::Certificate::from_pem(&p).map_err(|e| format!("-cert: {e}"))
                        })?;
                    let key = std::fs::read(given.get("key"))
                        .map_err(|e| format!("-key: {e}"))
                        .and_then(|p| {
                            akio::tls::PrivateKey::from_pem(&p).map_err(|e| format!("-key: {e}"))
                        })?;
                    b = b.client_cert(chain, key);
                }
                client = client.with_tls(b.build().map_err(|e| format!("TLS: {e}"))?);
                if !given.get("server-name").is_empty() {
                    client = client.with_tls_server_name(given.get("server-name"));
                }
                format!("https://{host}:{port}")
            } else {
                format!("http://{host}:{port}")
            }
        };
        Ok(Api {
            engine,
            client,
            base,
            token,
            timeout,
        })
    }

    /// Sends a request and waits for its answer: its status and body.
    pub fn call(
        &self,
        method: Method,
        path: &str,
        body: Option<String>,
    ) -> Result<(u16, String), String> {
        self.send(
            method,
            path,
            body.map(|b| (b.into_bytes(), "application/json")),
        )
    }

    /// Sends a request with a body of a type and waits for its answer: its status and body.
    pub fn send(
        &self,
        method: Method,
        path: &str,
        body: Option<(Vec<u8>, &str)>,
    ) -> Result<(u16, String), String> {
        let mut req = ClientRequest::new(method, &format!("{}{path}", self.base))
            .header("Accept", "application/json");
        if let Some(t) = &self.token {
            req = req.header("Authorization", &format!("Bearer {t}"));
        }
        if let Some((b, ty)) = body {
            req = req.header("Content-Type", ty).body(b);
        }
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        self.client.request(req, move |r| {
            let _ = tx.send(r);
        });
        match rx.recv_timeout(self.timeout.saturating_add(Duration::from_secs(1))) {
            Ok(Ok(r)) => Ok((r.status, String::from_utf8_lossy(&r.body).into_owned())),
            Ok(Err(e)) => Err(format!("the Admin API at {}: {e}", self.base)),
            Err(_) => Err(format!("the Admin API at {} did not answer", self.base)),
        }
    }

    /// Stops the client's engine.
    pub fn close(&self) {
        self.engine.shutdown();
        self.engine.wait();
    }
}

/// Rows in columns, as Go's `tabwriter` with a padding of 2 writes them.
pub fn table(rows: &[Vec<String>]) -> String {
    let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
    let mut widths = vec![0usize; cols];
    for r in rows {
        for (i, c) in r.iter().enumerate() {
            if let Some(w) = widths.get_mut(i) {
                *w = (*w).max(c.chars().count());
            }
        }
    }
    let mut out = String::new();
    for r in rows {
        for (i, c) in r.iter().enumerate() {
            if i.saturating_add(1) == r.len() {
                out.push_str(c);
            } else {
                let w = widths.get(i).copied().unwrap_or(0);
                let _ = write!(out, "{c:<w$}  ");
            }
        }
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn rfc3339_times() {
        assert_eq!(super::parse_rfc3339("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(
            super::parse_rfc3339("2027-01-01T00:00:00Z"),
            Some(1_798_761_600)
        );
        assert_eq!(
            super::parse_rfc3339("2027-01-01T01:00:00+01:00"),
            Some(1_798_761_600)
        );
        assert_eq!(super::parse_rfc3339("2027-13-01T00:00:00Z"), None);
        assert_eq!(super::parse_rfc3339("soon"), None);
        assert_eq!(
            akit_roles::linktoken::rfc3339(1_798_761_600),
            "2027-01-01T00:00:00Z"
        );
    }
}
