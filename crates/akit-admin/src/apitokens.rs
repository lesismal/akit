//! Admin API tokens kept in the encrypted store beside `admin.token_file` (I224, fit's I251 /
//! decision 040): named bearer tokens stored only by their SHA-256 hash in section
//! [`SECTION_API_TOKENS`] (`"api_tokens"`), checked on every Admin API request with a lock-free
//! hash lookup.
//!
//! ```text
//! GET    /api-tokens        list tokens, whether a store keeps them, token_file and enforced
//! POST   /api-tokens        issue one: {name, note, expires_at | ttl}, token shown once
//! PATCH  /api-tokens/{id}   change its expiry: {expires_at | ttl}
//! DELETE /api-tokens/{id}   revoke it
//! ```

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};

use akio_crypto::hash::Sha256;
use akio_http::{Context, Method, Response};
use akit_config::value::{Value, write_string};
use akit_roles::linktoken::{self, parse_ttl, unix_now};

use crate::server::{Shared, error, json, not_allowed};

/// The store's section that keeps the Admin API's tokens (fit's `SectionAPITokens`).
pub const SECTION_API_TOKENS: &str = "api_tokens";

/// The format version written to [`SECTION_API_TOKENS`].
const API_TOKENS_VERSION: u32 = 1;

/// Prefix of every API token akit issues (decision 037: `akit` for fit's `fitad1.`).
pub const PREFIX: &str = "akitad1.";

/// Secret size in bytes (256 random bits).
pub const SECRET_SIZE: usize = 32;

/// Token ID size in bytes (16 lowercase hex digits).
pub const ID_SIZE: usize = 8;

/// Maximum tokens an Admin API keeps.
pub const MAX_TOKENS: usize = 256;

/// Maximum token name length in Unicode scalar values.
pub const MAX_NAME: usize = 64;

/// Maximum token note length in bytes.
pub const MAX_NOTE: usize = 1024;

/// Writes a store section's JSON bytes (empty slice removes the section).
pub type SaveSection = Box<dyn Fn(&[u8]) -> Result<(), String> + Send + Sync>;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn read_lock<T>(l: &RwLock<T>) -> RwLockReadGuard<'_, T> {
    l.read().unwrap_or_else(PoisonError::into_inner)
}

fn write_lock<T>(l: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
    l.write().unwrap_or_else(PoisonError::into_inner)
}

/// SHA-256 of a bearer token string.
#[must_use]
pub fn hash_of(tok: &str) -> [u8; 32] {
    Sha256::digest(tok.as_bytes())
}

/// Whether `id` is 16 lowercase hex digits.
#[must_use]
pub fn valid_id(id: &str) -> bool {
    id.len() == ID_SIZE.saturating_mul(2)
        && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn valid_name(name: &str) -> bool {
    let n = name.chars().count();
    n > 0 && n <= MAX_NAME && !name.chars().any(char::is_control)
}

/// Raw unpadded base64url encoder (RFC 4648 §5).
fn base64url(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let cap = data
        .len()
        .saturating_mul(4)
        .saturating_div(3)
        .saturating_add(2);
    let mut out = String::with_capacity(cap);
    let ch = |idx: usize| char::from(TABLE.get(idx).copied().unwrap_or(b'A'));
    for chunk in data.chunks(3) {
        let b0 = usize::from(chunk.first().copied().unwrap_or(0));
        let b1 = usize::from(chunk.get(1).copied().unwrap_or(0));
        let b2 = usize::from(chunk.get(2).copied().unwrap_or(0));
        out.push(ch(b0 >> 2));
        out.push(ch(((b0 & 0x03) << 4) | (b1 >> 4)));
        if chunk.len() > 1 {
            out.push(ch(((b1 & 0x0f) << 2) | (b2 >> 6)));
        }
        if chunk.len() > 2 {
            out.push(ch(b2 & 0x3f));
        }
    }
    out
}

/// A stored API token record (never holds the secret).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiTokenRecord {
    /// 16 lowercase hex digits.
    pub id: String,
    /// Human-readable name.
    pub name: String,
    /// Optional note.
    pub note: String,
    /// Lowercase hex SHA-256 of the full bearer token string.
    pub hash: String,
    /// Unix seconds when created.
    pub created_at: i64,
    /// Unix seconds when it expires (0 = never).
    pub expires_at: i64,
}

impl ApiTokenRecord {
    fn check(&self) -> Result<[u8; 32], String> {
        if !valid_id(&self.id) {
            return Err("the ID is 16 lowercase hex digits".to_owned());
        }
        if !valid_name(&self.name) {
            return Err(format!(
                "the name is 1 to {MAX_NAME} characters, without control characters"
            ));
        }
        if self.note.len() > MAX_NOTE {
            return Err(format!("the note is up to {MAX_NOTE} bytes"));
        }
        if self.created_at < 0 || self.expires_at < 0 {
            return Err("the times are seconds since 1970, not negative".to_owned());
        }
        let Some(bytes) = linktoken::unhex(&self.hash).filter(|b| b.len() == 32) else {
            return Err("the hash is 64 hex digits".to_owned());
        };
        let mut out = [0u8; 32];
        out.copy_from_slice(&bytes);
        Ok(out)
    }
}

/// A token as listed by the API.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiTokenView {
    /// Token ID.
    pub id: String,
    /// Name.
    pub name: String,
    /// Note.
    pub note: String,
    /// Created timestamp (Unix seconds).
    pub created_at: i64,
    /// Expiry timestamp (Unix seconds, 0 = never).
    pub expires_at: i64,
    /// Whether expired at `now`.
    pub expired: bool,
    /// Last used timestamp (Unix seconds, 0 = never).
    pub last_used: i64,
    /// Last remote address that used the token.
    pub last_addr: String,
}

impl ApiTokenView {
    fn write_fields(&self, out: &mut String) {
        out.push_str("\"id\":");
        write_string(out, &self.id);
        out.push_str(",\"name\":");
        write_string(out, &self.name);
        if !self.note.is_empty() {
            out.push_str(",\"note\":");
            write_string(out, &self.note);
        }
        if self.created_at != 0 {
            out.push_str(&format!(",\"created_at\":{}", self.created_at));
        }
        if self.expires_at != 0 {
            out.push_str(&format!(",\"expires_at\":{}", self.expires_at));
        }
        out.push_str(&format!(",\"expired\":{}", self.expired));
        if self.last_used != 0 {
            out.push_str(&format!(",\"last_used\":{}", self.last_used));
        }
        if !self.last_addr.is_empty() {
            out.push_str(",\"last_addr\":");
            write_string(out, &self.last_addr);
        }
    }

    fn to_json(&self) -> String {
        let mut out = String::from("{");
        self.write_fields(&mut out);
        out.push('}');
        out
    }
}

/// A newly issued token (the bearer `token` string is shown once).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiTokenIssued {
    /// Full bearer token string.
    pub token: String,
    /// Token metadata view.
    pub view: ApiTokenView,
}

impl ApiTokenIssued {
    fn to_json(&self) -> String {
        let mut out = String::from("{\"token\":");
        write_string(&mut out, &self.token);
        out.push(',');
        self.view.write_fields(&mut out);
        out.push('}');
        out
    }
}

/// Why an API token mutation failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApiTokenError {
    /// 404: unknown token ID.
    NotFound,
    /// 400: invalid request parameters.
    Bad(String),
    /// 500: store write or RNG failure.
    Internal(String),
}

impl ApiTokenError {
    fn into_response(self) -> Response {
        match self {
            ApiTokenError::NotFound => error(404, "no such API token"),
            ApiTokenError::Bad(msg) => error(400, &msg),
            ApiTokenError::Internal(msg) => error(500, &msg),
        }
    }
}

struct LiveToken {
    rec: ApiTokenRecord,
    last_used: AtomicI64,
    last_addr: Mutex<String>,
}

impl LiveToken {
    fn new(rec: ApiTokenRecord) -> LiveToken {
        LiveToken {
            rec,
            last_used: AtomicI64::new(0),
            last_addr: Mutex::new(String::new()),
        }
    }

    fn touch(&self, now: i64, addr: &str) {
        if self.last_used.load(Ordering::Relaxed) == now {
            return;
        }
        self.last_used.store(now, Ordering::Relaxed);
        if !addr.is_empty() {
            addr.clone_into(&mut lock(&self.last_addr));
        }
    }

    fn view(&self, now: i64) -> ApiTokenView {
        ApiTokenView {
            id: self.rec.id.clone(),
            name: self.rec.name.clone(),
            note: self.rec.note.clone(),
            created_at: self.rec.created_at,
            expires_at: self.rec.expires_at,
            expired: self.rec.expires_at > 0 && now >= self.rec.expires_at,
            last_used: self.last_used.load(Ordering::Relaxed),
            last_addr: lock(&self.last_addr).clone(),
        }
    }
}

#[derive(Default)]
struct Snapshot {
    by_hash: HashMap<[u8; 32], Arc<LiveToken>>,
    list: Vec<Arc<LiveToken>>,
}

struct StoreHook {
    save: Option<SaveSection>,
    loaded: bool,
}

/// The Admin API's stored tokens: lock-free `len()`, read-locked `verify()` on I/O threads, and
/// serialized store-backed mutations on the pool.
pub struct ApiTokens {
    mu: Mutex<StoreHook>,
    snap: RwLock<Snapshot>,
    count: AtomicUsize,
}

impl std::fmt::Debug for ApiTokens {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ApiTokens")
            .field("count", &self.len())
            .finish_non_exhaustive()
    }
}

impl Default for ApiTokens {
    fn default() -> Self {
        Self::new()
    }
}

impl ApiTokens {
    /// An empty in-memory token set.
    #[must_use]
    pub fn new() -> ApiTokens {
        ApiTokens {
            mu: Mutex::new(StoreHook {
                save: None,
                loaded: false,
            }),
            snap: RwLock::new(Snapshot::default()),
            count: AtomicUsize::new(0),
        }
    }

    /// Loads `initial` (the store's `api_tokens` section, if any) and keeps `save` for writes.
    ///
    /// # Errors
    ///
    /// A section that is not valid JSON, written by a newer version, or holds invalid records.
    pub fn load(&self, initial: Option<&[u8]>, save: SaveSection) -> Result<(), String> {
        let mut hook = lock(&self.mu);
        if hook.loaded {
            return Ok(());
        }
        let records = parse_section(initial)?;
        hook.save = Some(save);
        self.set_records(records);
        hook.loaded = true;
        Ok(())
    }

    /// How many tokens exist: while > 0 (or `token_file` is set), every request needs a token.
    #[must_use]
    pub fn len(&self) -> usize {
        self.count.load(Ordering::Acquire)
    }

    /// Whether there are no stored tokens.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Whether a store backs the tokens.
    #[must_use]
    pub fn kept(&self) -> bool {
        lock(&self.mu).save.is_some()
    }

    /// Checks whether `token` matches an active (unexpired) stored token and records its use.
    #[must_use]
    pub fn verify(&self, token: &str, addr: &str) -> bool {
        let key = hash_of(token);
        let snap = read_lock(&self.snap);
        let Some(tok) = snap.by_hash.get(&key) else {
            return false;
        };
        let now = unix_now();
        if tok.rec.expires_at > 0 && now >= tok.rec.expires_at {
            return false;
        }
        tok.touch(now, addr);
        true
    }

    /// Lists all tokens in insertion order.
    #[must_use]
    pub fn list(&self) -> Vec<ApiTokenView> {
        let now = unix_now();
        read_lock(&self.snap)
            .list
            .iter()
            .map(|t| t.view(now))
            .collect()
    }

    /// Looks up one token view by `id`.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<ApiTokenView> {
        let now = unix_now();
        read_lock(&self.snap)
            .list
            .iter()
            .find(|t| t.rec.id == id)
            .map(|t| t.view(now))
    }

    /// Issues a new token, persisting to the store if configured.
    ///
    /// # Errors
    ///
    /// Invalid name/note/expiry, token cap reached, or store write failure.
    pub fn issue(
        &self,
        name: &str,
        note: &str,
        expires_at: i64,
        ttl: &str,
    ) -> Result<ApiTokenIssued, ApiTokenError> {
        let name = name.trim();
        let note = note.trim();
        let now = unix_now();
        let exp = resolve_expiry(expires_at, ttl, now)?;
        if !valid_name(name) {
            return Err(ApiTokenError::Bad(format!(
                "a token's name is 1 to {MAX_NAME} characters, without control characters"
            )));
        }
        if note.len() > MAX_NOTE {
            return Err(ApiTokenError::Bad(format!(
                "a token's note is up to {MAX_NOTE} bytes"
            )));
        }
        let mut id_bytes = [0u8; ID_SIZE];
        let mut secret = [0u8; SECRET_SIZE];
        akio_crypto::rand::fill_random(&mut id_bytes)
            .and_then(|()| akio_crypto::rand::fill_random(&mut secret))
            .map_err(|e| ApiTokenError::Internal(format!("random: {e}")))?;
        let id = linktoken::hex(&id_bytes);
        let full = format!("{PREFIX}{id}.{}", base64url(&secret));
        let hash = linktoken::hex(&hash_of(&full));
        let rec = ApiTokenRecord {
            id: id.clone(),
            name: name.to_owned(),
            note: note.to_owned(),
            hash,
            created_at: now,
            expires_at: exp,
        };
        self.change(|mut records| {
            if records.len() >= MAX_TOKENS {
                return Err(ApiTokenError::Bad(format!(
                    "the API has {} tokens, as many as it may: revoke one first",
                    records.len()
                )));
            }
            records.push(rec);
            Ok(records)
        })?;
        let view = self
            .get(&id)
            .ok_or_else(|| ApiTokenError::Internal("issued token missing".to_owned()))?;
        Ok(ApiTokenIssued { token: full, view })
    }

    /// Updates token `id`'s expiry (`expires_at` or `ttl`; both empty/0 clears expiry).
    ///
    /// # Errors
    ///
    /// Unknown ID, invalid expiry, or store write failure.
    pub fn set_expiry(
        &self,
        id: &str,
        expires_at: i64,
        ttl: &str,
    ) -> Result<ApiTokenView, ApiTokenError> {
        let exp = resolve_expiry(expires_at, ttl, unix_now())?;
        self.change(|mut records| {
            let Some(rec) = records.iter_mut().find(|r| r.id == id) else {
                return Err(ApiTokenError::NotFound);
            };
            rec.expires_at = exp;
            Ok(records)
        })?;
        self.get(id).ok_or(ApiTokenError::NotFound)
    }

    /// Revokes token `id`.
    ///
    /// # Errors
    ///
    /// Unknown ID or store write failure.
    pub fn revoke(&self, id: &str) -> Result<(), ApiTokenError> {
        self.change(|mut records| {
            let Some(pos) = records.iter().position(|r| r.id == id) else {
                return Err(ApiTokenError::NotFound);
            };
            records.remove(pos);
            Ok(records)
        })
    }

    fn change(
        &self,
        edit: impl FnOnce(Vec<ApiTokenRecord>) -> Result<Vec<ApiTokenRecord>, ApiTokenError>,
    ) -> Result<(), ApiTokenError> {
        let hook = lock(&self.mu);
        let cur: Vec<ApiTokenRecord> = read_lock(&self.snap)
            .list
            .iter()
            .map(|t| t.rec.clone())
            .collect();
        let next = edit(cur)?;
        if let Some(save) = &hook.save {
            let data = encode_section(&next);
            save(data.as_bytes())
                .map_err(|e| ApiTokenError::Internal(format!("the store: {e}")))?;
        }
        self.set_records(next);
        Ok(())
    }

    fn set_records(&self, records: Vec<ApiTokenRecord>) {
        let mut by_hash = HashMap::with_capacity(records.len());
        let mut list = Vec::with_capacity(records.len());
        for rec in records {
            if let Ok(key) = rec.check() {
                let tok = Arc::new(LiveToken::new(rec));
                by_hash.insert(key, Arc::clone(&tok));
                list.push(tok);
            }
        }
        let len = list.len();
        *write_lock(&self.snap) = Snapshot { by_hash, list };
        self.count.store(len, Ordering::Release);
    }
}

fn resolve_expiry(expires_at: i64, ttl: &str, now: i64) -> Result<i64, ApiTokenError> {
    if expires_at != 0 && !ttl.is_empty() {
        return Err(ApiTokenError::Bad(
            "give expires_at or ttl, not both".to_owned(),
        ));
    }
    if expires_at < 0 {
        return Err(ApiTokenError::Bad(
            "expires_at is seconds since 1970, not negative".to_owned(),
        ));
    }
    if expires_at != 0 && expires_at <= now {
        return Err(ApiTokenError::Bad("expires_at is in the past".to_owned()));
    }
    if !ttl.is_empty() {
        let d = parse_ttl(ttl).map_err(ApiTokenError::Bad)?;
        let secs = i64::try_from(d.as_secs()).unwrap_or(i64::MAX);
        return Ok(now.saturating_add(secs));
    }
    Ok(expires_at)
}

fn encode_section(records: &[ApiTokenRecord]) -> String {
    let mut b = format!("{{\"version\":{API_TOKENS_VERSION},\"tokens\":[");
    for (i, r) in records.iter().enumerate() {
        if i > 0 {
            b.push(',');
        }
        b.push_str("{\"id\":");
        write_string(&mut b, &r.id);
        b.push_str(",\"name\":");
        write_string(&mut b, &r.name);
        if !r.note.is_empty() {
            b.push_str(",\"note\":");
            write_string(&mut b, &r.note);
        }
        b.push_str(",\"hash\":");
        write_string(&mut b, &r.hash);
        if r.created_at != 0 {
            b.push_str(&format!(",\"created_at\":{}", r.created_at));
        }
        if r.expires_at != 0 {
            b.push_str(&format!(",\"expires_at\":{}", r.expires_at));
        }
        b.push('}');
    }
    b.push_str("]}");
    b
}

fn parse_section(data: Option<&[u8]>) -> Result<Vec<ApiTokenRecord>, String> {
    let Some(data) = data.filter(|d| !d.is_empty()) else {
        return Ok(Vec::new());
    };
    let text = std::str::from_utf8(data).map_err(|e| format!("not UTF-8: {e}"))?;
    let val = akit_config::value::parse(text)
        .map_err(|e| format!("the section is not a JSON object: {e}"))?;
    if !matches!(val, Value::Object(_)) {
        return Err("the section is not a JSON object".to_owned());
    }
    let version = get_i64(&val, "version")?;
    if version > i64::from(API_TOKENS_VERSION) {
        return Err(format!(
            "the section is version {version}, written by a newer akit; this akit reads version \
             {API_TOKENS_VERSION}"
        ));
    }
    let Some(tokens_val) = val.get("tokens") else {
        return Ok(Vec::new());
    };
    let Value::Array(items) = tokens_val else {
        return Err("tokens is not an array".to_owned());
    };
    if items.len() > MAX_TOKENS {
        return Err(format!("{} tokens, more than {MAX_TOKENS}", items.len()));
    }
    let mut seen = HashSet::with_capacity(items.len());
    let mut out = Vec::with_capacity(items.len());
    for (i, item) in items.iter().enumerate() {
        if !matches!(item, Value::Object(_)) {
            return Err(format!("tokens[{i}]: not an object"));
        }
        let rec = ApiTokenRecord {
            id: get_str(item, "id")?,
            name: get_str(item, "name")?,
            note: get_str(item, "note")?,
            hash: get_str(item, "hash")?,
            created_at: get_i64(item, "created_at")?,
            expires_at: get_i64(item, "expires_at")?,
        };
        rec.check().map_err(|e| format!("tokens[{i}]: {e}"))?;
        if !seen.insert(rec.id.clone()) {
            return Err(format!("tokens[{i}]: the ID {:?} is used twice", rec.id));
        }
        out.push(rec);
    }
    Ok(out)
}

fn get_str(v: &Value, key: &str) -> Result<String, String> {
    match v.get(key) {
        None | Some(Value::Null) => Ok(String::new()),
        Some(Value::String(s)) => Ok(s.clone()),
        Some(_) => Err(format!("{key} must be a string")),
    }
}

fn get_i64(v: &Value, key: &str) -> Result<i64, String> {
    match v.get(key) {
        None | Some(Value::Null) => Ok(0),
        Some(Value::Number(s)) => s
            .parse::<i64>()
            .map_err(|_| format!("{key} must be an integer")),
        Some(_) => Err(format!("{key} must be an integer")),
    }
}

/// Serves `/api-tokens` and `/api-tokens/{id}` on the Admin API.
pub(crate) fn serve(shared: &Arc<Shared>, ctx: &mut Context, path: &str) {
    let method = ctx.method().clone();
    if path == "/api-tokens" {
        match method {
            Method::Get | Method::Head => {
                let ts = shared.configs.api_tokens();
                let list = ts.list();
                let enforced = shared.token.is_some() || !ts.is_empty();
                let mut b = String::from("{\"tokens\":[");
                for (i, v) in list.iter().enumerate() {
                    if i > 0 {
                        b.push(',');
                    }
                    b.push_str(&v.to_json());
                }
                b.push_str(&format!(
                    "],\"store\":{},\"token_file\":{},\"enforced\":{}}}\n",
                    ts.kept(),
                    shared.token.is_some(),
                    enforced
                ));
                ctx.respond(json(200, b));
            }
            Method::Post => {
                let body = match parse_json_body(ctx.body()) {
                    Ok(v) => v,
                    Err(msg) => return ctx.respond(error(400, &msg)),
                };
                let (name, note, expires_at, ttl) = match (
                    get_str(&body, "name"),
                    get_str(&body, "note"),
                    get_i64(&body, "expires_at"),
                    get_str(&body, "ttl"),
                ) {
                    (Ok(a), Ok(b), Ok(c), Ok(d)) => (a, b, c, d),
                    (Err(e), _, _, _)
                    | (_, Err(e), _, _)
                    | (_, _, Err(e), _)
                    | (_, _, _, Err(e)) => return ctx.respond(error(400, &e)),
                };
                let shared = Arc::clone(shared);
                ctx.detach_to_pool(move |d| {
                    let resp = match shared
                        .configs
                        .api_tokens()
                        .issue(&name, &note, expires_at, &ttl)
                    {
                        Ok(issued) => json(200, format!("{}\n", issued.to_json())),
                        Err(e) => e.into_response(),
                    };
                    d.respond(resp);
                });
            }
            _ => ctx.respond(not_allowed("GET, HEAD, POST")),
        }
        return;
    }

    let Some(id) = path
        .strip_prefix("/api-tokens/")
        .filter(|s| !s.is_empty() && !s.contains('/'))
    else {
        ctx.respond(error(404, "there is no such endpoint"));
        return;
    };
    let id = id.to_owned();
    match method {
        Method::Patch => {
            let body = match parse_json_body(ctx.body()) {
                Ok(v) => v,
                Err(msg) => return ctx.respond(error(400, &msg)),
            };
            let (expires_at, ttl) = match (get_i64(&body, "expires_at"), get_str(&body, "ttl")) {
                (Ok(a), Ok(b)) => (a, b),
                (Err(e), _) | (_, Err(e)) => return ctx.respond(error(400, &e)),
            };
            let shared = Arc::clone(shared);
            ctx.detach_to_pool(move |d| {
                let resp = match shared
                    .configs
                    .api_tokens()
                    .set_expiry(&id, expires_at, &ttl)
                {
                    Ok(view) => json(200, format!("{}\n", view.to_json())),
                    Err(e) => e.into_response(),
                };
                d.respond(resp);
            });
        }
        Method::Delete => {
            let shared = Arc::clone(shared);
            ctx.detach_to_pool(move |d| {
                let resp = match shared.configs.api_tokens().revoke(&id) {
                    Ok(()) => json(200, "{\"ok\":true}\n".to_owned()),
                    Err(e) => e.into_response(),
                };
                d.respond(resp);
            });
        }
        _ => ctx.respond(not_allowed("PATCH, DELETE")),
    }
}

fn parse_json_body(body: &[u8]) -> Result<Value, String> {
    if body.is_empty() {
        return Ok(Value::Object(Vec::new()));
    }
    let text = std::str::from_utf8(body).map_err(|e| format!("the body is not UTF-8: {e}"))?;
    let val = akit_config::value::parse(text).map_err(|e| format!("the body is not JSON: {e}"))?;
    if !matches!(val, Value::Object(_)) {
        return Err("the body must be a JSON object".to_owned());
    }
    Ok(val)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn issue_verify_expiry_and_revoke() {
        let saved: Arc<Mutex<Vec<u8>>> = Arc::new(Mutex::new(Vec::new()));
        let saved2 = Arc::clone(&saved);
        let ts = ApiTokens::new();
        ts.load(
            None,
            Box::new(move |data| {
                *lock(&saved2) = data.to_vec();
                Ok(())
            }),
        )
        .unwrap();
        assert!(ts.kept());
        assert_eq!(ts.len(), 0);

        let issued = ts.issue("ci", "deploy bot", 0, "1h").unwrap();
        assert!(issued.token.starts_with(PREFIX));
        assert!(valid_id(&issued.view.id));
        assert_eq!(issued.view.name, "ci");
        assert_eq!(issued.view.note, "deploy bot");
        assert!(issued.view.expires_at > issued.view.created_at);
        assert!(!issued.view.expired);
        assert_eq!(ts.len(), 1);

        assert!(ts.verify(&issued.token, "127.0.0.1:12345"));
        assert!(!ts.verify("wrong", "127.0.0.1:12345"));
        let v = ts.get(&issued.view.id).unwrap();
        assert!(v.last_used > 0);
        assert_eq!(v.last_addr, "127.0.0.1:12345");

        // Reload from saved store section.
        let persisted = lock(&saved).clone();
        let ts2 = ApiTokens::new();
        ts2.load(Some(&persisted), Box::new(|_| Ok(()))).unwrap();
        assert_eq!(ts2.len(), 1);
        assert!(ts2.verify(&issued.token, "127.0.0.1:9999"));

        // Clear expiry.
        let updated = ts.set_expiry(&issued.view.id, 0, "").unwrap();
        assert_eq!(updated.expires_at, 0);

        // Revoke.
        ts.revoke(&issued.view.id).unwrap();
        assert_eq!(ts.len(), 0);
        assert!(!ts.verify(&issued.token, "127.0.0.1:12345"));
        assert_eq!(ts.revoke(&issued.view.id), Err(ApiTokenError::NotFound));
    }

    #[test]
    fn validation_refuses_bad_inputs() {
        let ts = ApiTokens::new();
        assert!(matches!(
            ts.issue("", "", 0, ""),
            Err(ApiTokenError::Bad(_))
        ));
        assert!(matches!(
            ts.issue("bad\nname", "", 0, ""),
            Err(ApiTokenError::Bad(_))
        ));
        assert!(matches!(
            ts.issue("ok", "", 100, "1h"),
            Err(ApiTokenError::Bad(_))
        ));
        assert!(matches!(
            ts.issue("ok", "", 1, ""),
            Err(ApiTokenError::Bad(_))
        ));
        assert!(parse_section(Some(br#"{"version":99,"tokens":[]}"#)).is_err());
    }
}
