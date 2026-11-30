//! The transform `embed` (fit's `syncembed.Embed`).

use std::collections::HashMap;
use std::fmt;
use std::net::IpAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use akio::tls::ClientConfig;
use akio_crypto::hash::Sha256;
use akio_http::Method;
use akit_config::sync::{Embed as Params, EmbedProxy, MAX_EMBED_DIMENSIONS, VectorConn};
use akit_sync::json::append_string;
use akit_sync::{
    BatchTransform, Ctx, Field, Op, Record, Registry, Stopped, Transform, Value, parse_plain,
    text_of,
};
use akit_sync_loki::rest::{Conn, Request, clip};
use akit_sync_qdrant::vecutil::{connect, secret, status_error};

use crate::cache::{Cache, Key};

/// The most bytes of an answer read (fit's `MaxResponseBytes` of the transform: 64 MiB).
pub const MAX_RESPONSE_BYTES: usize = 64 << 20;

/// What a failure of the API's is reported as.
const WHAT: &str = "embed: the embeddings API";

/// The base URL of `llm.proxy`'s API (fit's `ProxyURL`), on loopback whatever address it listens
/// on, and with TLS the SHA-256 of its certificate to pin. Reads the certificate's file: on the
/// thread that loads the pipeline.
///
/// # Errors
///
/// An address without a port; a certificate file that does not read, or holds no certificate.
pub fn proxy_url(api: &EmbedProxy) -> Result<(String, Option<[u8; 32]>), String> {
    let (host, port) = api
        .address
        .rsplit_once(':')
        .ok_or_else(|| format!("{:?}: no port", api.address))?;
    if port.parse::<u16>().is_err() {
        return Err(format!("{:?}: no port", api.address));
    }
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let host = match host.parse::<IpAddr>() {
        _ if host.is_empty() => "127.0.0.1".to_owned(),
        Ok(IpAddr::V4(ip)) if ip.is_unspecified() => "127.0.0.1".to_owned(),
        Ok(IpAddr::V6(ip)) if ip.to_ipv4_mapped().is_some_and(|v| v.is_unspecified()) => {
            "127.0.0.1".to_owned()
        }
        Ok(IpAddr::V6(ip)) if ip.is_unspecified() => "[::1]".to_owned(),
        Ok(IpAddr::V6(ip)) => format!("[{ip}]"),
        _ => host.to_owned(),
    };
    if api.cert_file.is_empty() {
        return Ok((format!("http://{host}:{port}/v1"), None));
    }
    let pin = leaf_pin(&api.cert_file).map_err(|e| format!("cert_file: {e}"))?;
    Ok((format!("https://{host}:{port}/v1"), Some(pin)))
}

/// The SHA-256 of the first certificate of a PEM file, which must parse.
fn leaf_pin(path: &str) -> Result<[u8; 32], String> {
    let data = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    let certs = akio_x509::Certificate::from_pem(&data).map_err(|e| format!("{path}: {e}"))?;
    let leaf = certs
        .first()
        .ok_or_else(|| format!("{path}: no certificate in the file"))?;
    Ok(Sha256::digest(leaf.as_der()))
}

/// The transform `embed`.
pub struct EmbedTransform {
    conn: Conn,
    model: String,
    fields: Vec<String>,
    separator: String,
    into: String,
    dimensions: usize,
    batch_records: usize,
    max_parallel: usize,
    max_text_bytes: usize,
    attempts: u32,
    cache: Cache,
    salt: String,
    ctx: Ctx,
}

impl fmt::Debug for EmbedTransform {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EmbedTransform")
            .field("conn", &self.conn)
            .field("model", &self.model)
            .field("fields", &self.fields)
            .finish_non_exhaustive()
    }
}

/// A request's outcome for each of its texts: its vector, or why it has none.
type Answers = Vec<Result<Arc<[f32]>, String>>;

/// A text the batch needs a vector of.
struct Job {
    key: Key,
    text: String,
    vec: Option<Arc<[f32]>>,
    err: Option<String>,
}

/// What a record of the batch gets.
enum Slot {
    /// It passes as it is.
    Pass,
    /// It fails.
    Fail(String),
    /// The vector of job `i`.
    Job(usize),
}

impl EmbedTransform {
    /// Reads the key and the TLS files, and finds llm.proxy's API when given no URL (on the
    /// thread that loads the pipeline); nothing is sent until the first batch.
    ///
    /// # Errors
    ///
    /// A variable unset or empty, a TLS file that does not read: each named by its field.
    pub fn new(p: &Params, reg: &Registry) -> Result<EmbedTransform, String> {
        EmbedTransform::with_env(p, reg, &|name| std::env::var(name).ok())
    }

    /// [`new`](EmbedTransform::new), the key read by `env`: the tests', which cannot set the
    /// process's environment (Rust's `set_var` is `unsafe`, which akit forbids).
    ///
    /// # Errors
    ///
    /// As [`new`](EmbedTransform::new)'s.
    pub fn with_env(
        p: &Params,
        reg: &Registry,
        env: &dyn Fn(&str) -> Option<String>,
    ) -> Result<EmbedTransform, String> {
        let mut errs = Vec::new();
        if p.fields.is_empty() {
            errs.push("fields: no fields".to_owned());
        }
        let mut headers = vec![("Content-Type".to_owned(), "application/json".to_owned())];
        if !p.api_key_env.is_empty() {
            if let Some(k) = secret("api_key_env", &p.api_key_env, env, &mut errs) {
                headers.push(("Authorization".to_owned(), format!("Bearer {k}")));
            }
        }
        let mut url = p.url.clone();
        let mut pin = None;
        if url.is_empty() {
            match &p.proxy {
                None => errs.push(
                    "url: no url, and this config runs no llm.proxy with an api to call".into(),
                ),
                Some(api) => match proxy_url(api) {
                    Ok((u, k)) => (url, pin) = (u, k),
                    Err(e) => errs.push(format!("url: llm.proxy's api: {e}")),
                },
            }
        }
        let vc = VectorConn {
            url: if url.is_empty() {
                // Errors are reported already; a URL for the rest of the checks.
                "http://127.0.0.1".into()
            } else {
                url
            },
            ca_file: p.ca_file.clone(),
            server_name: p.server_name.clone(),
            timeout: p.timeout(),
            ..VectorConn::default()
        };
        let mut conn = connect(&vc, headers, reg.engine_ref(), errs)?
            .with_max_response_bytes(MAX_RESPONSE_BYTES);
        if let Some(pin) = pin {
            let tls = ClientConfig::builder()
                .pin_sha256(vec![pin])
                .build()
                .map_err(|e| format!("url: llm.proxy's api: TLS: {e}"))?;
            conn = conn.with_tls(tls);
        }
        Ok(EmbedTransform {
            conn,
            model: p.model.clone(),
            fields: p.fields.clone(),
            separator: p.separator().to_owned(),
            into: p.into_field().to_owned(),
            dimensions: p.dimensions,
            batch_records: p.batch_records().max(1),
            max_parallel: p.max_parallel().max(1),
            max_text_bytes: usize::try_from(p.max_text_bytes()).unwrap_or(usize::MAX),
            attempts: u32::try_from(p.attempts()).unwrap_or(u32::MAX),
            cache: Cache::new(p.cache_bytes()),
            salt: format!("{}\0{}\0", p.model, p.dimensions),
            ctx: Ctx::new(),
        })
    }

    /// The transform with the backoff between tries from `first`, doubling, to `most`: the
    /// tests', which shorten it (fit's `fibrest.BackoffFirst` and `BackoffMost`).
    #[doc(hidden)]
    #[must_use]
    pub fn with_backoff(
        mut self,
        first: std::time::Duration,
        most: std::time::Duration,
    ) -> EmbedTransform {
        self.conn = self.conn.with_backoff(first, most);
        self
    }

    /// How many vectors the cache holds: the tests'.
    #[doc(hidden)]
    #[must_use]
    pub fn cached(&self) -> usize {
        self.cache.len()
    }

    /// The text `r`'s vector is of; `Ok(None)` when `r` gets none: not an insert, update or
    /// message, a row that is not a map, or none of the fields.
    fn text(&self, r: &Record) -> Result<Option<String>, String> {
        if !matches!(r.op, Some(Op::Insert | Op::Update | Op::Message)) {
            return Ok(None);
        }
        if !matches!(r.after, Value::Map(_)) {
            return Ok(None);
        }
        let mut b = String::new();
        let mut n = 0usize;
        for f in &self.fields {
            let Some(v) = r.after.get(f).filter(|v| !v.is_null()) else {
                continue;
            };
            if n > 0 {
                b.push_str(&self.separator);
            }
            n = n.saturating_add(1);
            b.push_str(&String::from_utf8_lossy(&text_of(v)));
        }
        if n == 0 {
            return Ok(None);
        }
        if b.len() > self.max_text_bytes {
            return Err(format!(
                "embed: the text is {} bytes, more than max_text_bytes",
                b.len()
            ));
        }
        Ok(Some(b))
    }

    /// Asks the API for `todo`'s vectors, in requests of `batch_records`, `max_parallel` at
    /// once, and caches them.
    fn fetch(&mut self, jobs: &mut [Job], todo: &[usize]) {
        if todo.is_empty() {
            return;
        }
        let parts: Vec<&[usize]> = todo.chunks(self.batch_records).collect();
        let texts: Vec<Vec<&str>> = parts
            .iter()
            .map(|p| {
                p.iter()
                    .filter_map(|&i| jobs.get(i).map(|j| j.text.as_str()))
                    .collect()
            })
            .collect();
        let mut got: Vec<Option<Answers>> = vec![None; parts.len()];
        let workers = self.max_parallel.min(parts.len());
        let me = &*self;
        if workers <= 1 {
            for (i, t) in texts.iter().enumerate() {
                if let Some(g) = got.get_mut(i) {
                    *g = Some(me.request(t, true));
                }
            }
        } else {
            let next = AtomicUsize::new(0);
            let run = || {
                let mut mine = Vec::new();
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(t) = texts.get(i) else { break };
                    mine.push((i, me.request(t, true)));
                }
                mine
            };
            std::thread::scope(|s| {
                // The dispatcher is a worker too; the others are threads of the batch's own.
                let others: Vec<_> = (1..workers)
                    .filter_map(|_| {
                        std::thread::Builder::new()
                            .name("akit-sync-embed".into())
                            .spawn_scoped(s, run)
                            .ok()
                    })
                    .collect();
                let mut all = run();
                for h in others {
                    if let Ok(m) = h.join() {
                        all.extend(m);
                    }
                }
                for (i, r) in all {
                    if let Some(g) = got.get_mut(i) {
                        *g = Some(r);
                    }
                }
            });
        }
        for (p, g) in parts.iter().zip(got) {
            let results = g.unwrap_or_default();
            for (k, &ji) in p.iter().enumerate() {
                let Some(j) = jobs.get_mut(ji) else { continue };
                match results.get(k) {
                    Some(Ok(v)) => {
                        j.vec = Some(Arc::clone(v));
                        self.cache.put(j.key, Arc::clone(v));
                    }
                    Some(Err(e)) => j.err = Some(e.clone()),
                    None => j.err = Some(Stopped.to_string()),
                }
            }
        }
    }

    /// Asks for `texts`' vectors, one result for each; a request refused for what it carries
    /// (400, 413, 422) is asked again text by text with `split`, so that one text the API
    /// refuses fails its records alone.
    fn request(&self, texts: &[&str], split: bool) -> Answers {
        let req = Request {
            method: Method::Post,
            path: "/embeddings".into(),
            headers: Vec::new(),
            body: self.body(texts).into_bytes(),
        };
        let err = match self.conn.send_retry(&self.ctx, &req, self.attempts) {
            Ok(resp) => match resp.status {
                200 => match parse(texts.len(), &resp.body) {
                    Ok(vecs) => return vecs.into_iter().map(Ok).collect(),
                    Err(e) => e,
                },
                400 | 413 | 422 if split && texts.len() > 1 => {
                    return texts
                        .iter()
                        .flat_map(|t| self.request(std::slice::from_ref(t), false))
                        .collect();
                }
                st => status_error(WHAT, st, &resp.body),
            },
            Err(e) => format!("{WHAT}: {e}"),
        };
        texts.iter().map(|_| Err(err.clone())).collect()
    }

    /// The request's body, as Go's `json.Marshal` writes fit's map: its keys sorted.
    fn body(&self, texts: &[&str]) -> String {
        let mut b = String::from("{");
        if self.dimensions > 0 {
            b.push_str(&format!("\"dimensions\":{},", self.dimensions));
        }
        b.push_str("\"encoding_format\":\"float\",\"input\":[");
        for (i, t) in texts.iter().enumerate() {
            if i > 0 {
                b.push(',');
            }
            append_string(&mut b, t);
        }
        b.push_str("],\"model\":");
        append_string(&mut b, &self.model);
        b.push('}');
        b
    }
}

/// An answer's vectors (fit's `parse`), by their index: as many as texts, each once, none
/// empty, none longer than [`MAX_EMBED_DIMENSIONS`].
fn parse(n: usize, body: &[u8]) -> Result<Vec<Arc<[f32]>>, String> {
    let bad = |e: &str| format!("{WHAT}'s answer: {e}: {}", clip(body));
    let doc = std::str::from_utf8(body).map_err(|_| bad("not UTF-8"))?;
    let v = parse_plain(doc).map_err(|e| bad(&e))?;
    let data = match &v {
        Value::Map(_) => match v.get("data") {
            None | Some(Value::Null) => &[][..],
            Some(Value::Array(a)) => a.as_slice(),
            Some(_) => return Err(bad("data is not an array")),
        },
        _ => return Err(bad("not an object")),
    };
    if data.len() != n {
        return Err(format!(
            "{WHAT} answered {} vectors for {n} texts",
            data.len()
        ));
    }
    let mut out: Vec<Option<Arc<[f32]>>> = vec![None; n];
    for d in data {
        if !matches!(d, Value::Map(_)) {
            return Err(bad("an element of data is not an object"));
        }
        let index = match d.get("index") {
            None | Some(Value::Null) => Some(0),
            Some(Value::Int(i)) => usize::try_from(*i).ok(),
            Some(Value::Uint(u)) => usize::try_from(*u).ok(),
            Some(_) => return Err(bad("an index is not an integer")),
        };
        let emb = match d.get("embedding") {
            None | Some(Value::Null) => &[][..],
            Some(Value::Array(a)) => a.as_slice(),
            Some(_) => return Err(bad("an embedding is not an array")),
        };
        let slot = index.and_then(|i| out.get_mut(i));
        let shown = match d.get("index") {
            Some(Value::Int(i)) => i.to_string(),
            Some(Value::Uint(u)) => u.to_string(),
            _ => "0".to_owned(),
        };
        let Some(slot) = slot.filter(|s| s.is_none() && !emb.is_empty()) else {
            return Err(format!(
                "{WHAT} answered a vector of index {shown}, twice, or empty"
            ));
        };
        if emb.len() > MAX_EMBED_DIMENSIONS {
            return Err(format!(
                "{WHAT} answered a vector of {} numbers, more than {MAX_EMBED_DIMENSIONS}",
                emb.len()
            ));
        }
        let mut vec = Vec::with_capacity(emb.len());
        for e in emb {
            #[allow(clippy::cast_precision_loss)]
            let f = match e {
                Value::Float(f) => *f,
                Value::Int(i) => *i as f64,
                Value::Uint(u) => *u as f64,
                Value::Decimal(s) => s.parse::<f64>().map_err(|_| bad("not a number"))?,
                _ => return Err(bad("an embedding holds what is not a number")),
            };
            if !f.is_finite() {
                return Err(format!("{WHAT} answered {f}"));
            }
            #[allow(clippy::cast_possible_truncation)]
            vec.push(f as f32);
        }
        *slot = Some(Arc::from(vec));
    }
    Ok(out.into_iter().flatten().collect())
}

/// `row` with field `name` set to `vec`, in place or added last.
fn with(row: &Value, name: &str, vec: &[f32]) -> Value {
    let v = Value::Array(vec.iter().map(|f| Value::Float(f64::from(*f))).collect());
    let mut fs: Vec<Field> = match row {
        Value::Map(fs) => fs.clone(),
        _ => Vec::new(),
    };
    match fs.iter_mut().find(|f| f.name == name) {
        Some(f) => f.value = v,
        None => fs.push(Field {
            name: name.to_owned(),
            value: v,
        }),
    }
    Value::Map(fs)
}

impl BatchTransform for EmbedTransform {
    /// Sets the vector of each record's text, asking the API for those not cached, and emits
    /// the records in order; a record whose request failed is failed, which `on_error` takes.
    fn apply_batch(
        &mut self,
        input: &[Arc<Record>],
        emit: &mut dyn FnMut(usize, Arc<Record>),
        fail: &mut dyn FnMut(usize, String),
    ) -> Result<(), String> {
        if self.ctx.is_done() {
            return Err(Stopped.to_string());
        }
        let mut slots = Vec::with_capacity(input.len());
        let mut jobs: Vec<Job> = Vec::new();
        let mut by_key: HashMap<Key, usize> = HashMap::new();
        let mut todo = Vec::new();
        for r in input {
            let text = match self.text(r) {
                Ok(Some(t)) => t,
                Ok(None) => {
                    slots.push(Slot::Pass);
                    continue;
                }
                Err(e) => {
                    slots.push(Slot::Fail(e));
                    continue;
                }
            };
            let mut keyed = String::with_capacity(self.salt.len().saturating_add(text.len()));
            keyed.push_str(&self.salt);
            keyed.push_str(&text);
            let key = Sha256::digest(keyed.as_bytes());
            let ji = match by_key.get(&key) {
                Some(&ji) => ji,
                None => {
                    let ji = jobs.len();
                    let vec = self.cache.get(&key);
                    if vec.is_none() {
                        todo.push(ji);
                    }
                    jobs.push(Job {
                        key,
                        text,
                        vec,
                        err: None,
                    });
                    by_key.insert(key, ji);
                    ji
                }
            };
            slots.push(Slot::Job(ji));
        }
        self.fetch(&mut jobs, &todo);
        if self.ctx.is_done() {
            return Err(Stopped.to_string());
        }
        for (i, (r, slot)) in input.iter().zip(slots).enumerate() {
            match slot {
                Slot::Pass => emit(i, Arc::clone(r)),
                Slot::Fail(e) => fail(i, e),
                Slot::Job(ji) => match jobs.get(ji) {
                    Some(Job { vec: Some(v), .. }) => {
                        let mut o = Record::own(Arc::clone(r));
                        o.after = with(&o.after, &self.into, v);
                        emit(i, Arc::new(o));
                    }
                    Some(Job { err: Some(e), .. }) => fail(i, e.clone()),
                    _ => fail(i, Stopped.to_string()),
                },
            }
        }
        Ok(())
    }
}

impl Transform for EmbedTransform {
    /// Embeds one record, as [`apply_batch`](BatchTransform::apply_batch) does a batch of one.
    fn apply(&mut self, r: Arc<Record>, emit: &mut dyn FnMut(Arc<Record>)) -> Result<(), String> {
        let mut err = None;
        self.apply_batch(&[r], &mut |_, o| emit(o), &mut |_, e| err = Some(e))?;
        err.map_or(Ok(()), Err)
    }

    fn as_batch(&mut self) -> Option<&mut dyn BatchTransform> {
        Some(self)
    }

    fn bind(&mut self, ctx: &Ctx) {
        self.ctx = ctx.clone();
    }
}
