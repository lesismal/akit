//! What the sync plugin tests share: the guest, the forms, records, an engine, a small HTTP
//! server and a pipeline run to its end.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::Duration;

use crate::testconn::generate_record;
use crate::wasm::pool::OFFER;
use crate::wasm::{FORM_BINARY, FORM_JSON};
use crate::{Options, Record, Registry, Runtime, Status};

/// The longest any test waits for anything.
pub(crate) const T: Duration = Duration::from_secs(60);

/// A directory of the test's own, removed when it is dropped.
pub(crate) struct TempDir(PathBuf);

impl TempDir {
    pub(crate) fn new() -> TempDir {
        static N: AtomicU64 = AtomicU64::new(0);
        let p = std::env::temp_dir().join(format!(
            "akit-sync-wasm-test-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        TempDir(p)
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }

    pub(crate) fn s(&self) -> String {
        self.0.to_string_lossy().into_owned()
    }

    /// Writes `code` as `name` in the directory, and returns its path.
    pub(crate) fn file(&self, name: &str, code: &[u8]) -> String {
        let p = self.0.join(name);
        std::fs::write(&p, code).unwrap();
        p.to_string_lossy().into_owned()
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// fit's test plugin, built for akit's ABI, unpacked once into a file of its own.
pub(crate) fn guest() -> String {
    static PATH: OnceLock<String> = OnceLock::new();
    PATH.get_or_init(|| {
        let gz = std::fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/guests/sync-akit.wasm.gz"),
        )
        .unwrap();
        let code = akio_deflate::decompress(akio_deflate::Format::Gzip, &gz, 64 << 20).unwrap();
        // One file a build of the plugin, shared by the runs rather than left behind by each:
        // written beside and renamed, so that runs at once never read half of it.
        let p = std::env::temp_dir().join(format!("akit-sync-guest-{}.wasm", gz.len()));
        if std::fs::read(&p).ok().as_deref() != Some(&code[..]) {
            let tmp = p.with_extension(format!("{}.tmp", std::process::id()));
            std::fs::write(&tmp, &code).unwrap();
            std::fs::rename(&tmp, &p).unwrap();
        }
        p.to_string_lossy().into_owned()
    })
    .clone()
}

/// Runs `f` with the pools it makes offering `form`.
pub(crate) fn with_form<R>(form: u32, f: impl FnOnce() -> R) -> R {
    let old = OFFER.with(|o| o.replace(form));
    let r = f();
    OFFER.with(|o| o.set(old));
    r
}

/// Runs `f` once offering the binary form and once offering none, as a plugin built before it
/// sees fit (fit's `eachGuest`), with the form's name.
pub(crate) fn each_form(f: impl Fn(&str)) {
    for (name, form) in [("binary", FORM_BINARY), ("json", FORM_JSON)] {
        with_form(form, || f(name));
    }
}

/// fit's `GenerateRecord` of namespace `shop.orders`, `from` to `to`.
pub(crate) fn records(from: u64, to: u64) -> Vec<Arc<Record>> {
    (from..to)
        .map(|n| Arc::new(generate_record("shop.orders", n, 0, 1)))
        .collect()
}

pub(crate) fn key_id(r: &Record) -> i64 {
    r.key.get("id").map_or(-1, crate::Value::as_int)
}

pub(crate) fn js(r: &Record) -> String {
    r.to_json().unwrap()
}

/// An engine for the connectors' HTTP clients, for every test.
pub(crate) fn engine() -> Arc<akio::Engine> {
    static E: OnceLock<Arc<akio::Engine>> = OnceLock::new();
    Arc::clone(E.get_or_init(|| {
        let e = akio::Engine::builder().client_threads(1).build().unwrap();
        e.start().unwrap();
        Arc::new(e)
    }))
}

/// A request the test server got.
#[derive(Debug, Clone)]
pub(crate) struct Req {
    pub(crate) method: String,
    pub(crate) target: String,
    pub(crate) body: Vec<u8>,
}

type Handler = dyn Fn(&Req) -> (u16, Vec<(String, String)>, Vec<u8>) + Send + Sync;

/// A small HTTP/1.1 server on a thread of its own: one request a connection, answered by its
/// handler; stopped when dropped.
pub(crate) struct Server {
    pub(crate) addr: SocketAddr,
    stop: Arc<AtomicBool>,
}

impl Server {
    pub(crate) fn new(
        h: impl Fn(&Req) -> (u16, Vec<(String, String)>, Vec<u8>) + Send + Sync + 'static,
    ) -> Server {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let st = Arc::clone(&stop);
        let h: Arc<Handler> = Arc::new(h);
        thread::spawn(move || {
            for c in l.incoming() {
                if st.load(Ordering::Acquire) {
                    return;
                }
                let Ok(c) = c else { continue };
                let h = Arc::clone(&h);
                thread::spawn(move || serve(c, &*h));
            }
        });
        Server { addr, stop }
    }

    pub(crate) fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.addr)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = TcpStream::connect(self.addr);
    }
}

fn serve(c: TcpStream, h: &Handler) {
    c.set_read_timeout(Some(T)).unwrap();
    c.set_write_timeout(Some(T)).unwrap();
    let mut r = BufReader::new(c.try_clone().unwrap());
    let mut line = String::new();
    if r.read_line(&mut line).unwrap_or(0) == 0 {
        return;
    }
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_owned();
    let target = parts.next().unwrap_or_default().to_owned();
    let mut len = 0usize;
    loop {
        let mut l = String::new();
        if r.read_line(&mut l).unwrap_or(0) == 0 {
            return;
        }
        let l = l.trim_end();
        if l.is_empty() {
            break;
        }
        if let Some((k, v)) = l.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                len = v.trim().parse().unwrap_or(0);
            }
        }
    }
    let mut body = vec![0; len];
    if r.read_exact(&mut body).is_err() {
        return;
    }
    let (status, headers, out) = h(&Req {
        method,
        target,
        body,
    });
    let mut w = c;
    let mut head = format!(
        "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n",
        out.len()
    );
    for (k, v) in headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    // Head and body in one write: written apart, Nagle holds the body until
    // the client's delayed ACK of the head, 40 ms a request on Linux.
    let mut all = head.into_bytes();
    all.extend_from_slice(&out);
    let _ = w.write_all(&all);
}

/// fit's `pagedAPI`: a paged HTTP API of items, `GET ?after=N` two at a time, and a sink of
/// posted batches.
#[derive(Default)]
pub(crate) struct PagedApi {
    pub(crate) items: Mutex<Vec<String>>,
    pub(crate) posted: Mutex<Vec<String>>,
}

impl PagedApi {
    pub(crate) fn add(&self, names: &[&str]) {
        self.items
            .lock()
            .unwrap()
            .extend(names.iter().map(|s| (*s).to_owned()));
    }

    pub(crate) fn posted(&self) -> usize {
        self.posted.lock().unwrap().len()
    }

    pub(crate) fn serve(self: &Arc<PagedApi>) -> Server {
        let a = Arc::clone(self);
        Server::new(move |r| {
            if r.method == "POST" {
                let body = String::from_utf8_lossy(&r.body).into_owned();
                let Ok(crate::json::Kind::Arr(items)) = crate::json::parse(&body).map(|n| n.kind)
                else {
                    return (400, vec![], b"not a JSON array".to_vec());
                };
                let mut posted = a.posted.lock().unwrap();
                posted.extend(items.iter().map(|n| n.raw(&body).to_owned()));
                return (200, vec![], vec![]);
            }
            let after: usize = r
                .target
                .split_once("after=")
                .and_then(|(_, n)| n.parse().ok())
                .unwrap_or(0);
            let items = a.items.lock().unwrap();
            let mut page = Vec::new();
            let mut id = after + 1;
            while id <= items.len() && page.len() < 2 {
                page.push(format!(r#"{{"id":{id},"name":{:?}}}"#, items[id - 1]));
                id += 1;
            }
            let more = after + page.len() < items.len();
            (
                200,
                vec![("Content-Type".into(), "application/json".into())],
                format!(r#"{{"items":[{}],"more":{more}}}"#, page.join(",")).into_bytes(),
            )
        })
    }
}

/// A config of one pipeline, `p`, read and checked as `akit validate` does.
pub(crate) fn sync_config(dir: &str, pipeline: &str) -> akit_config::sync::Sync {
    let src = format!(r#"{{"sync": {{"state_dir": {dir:?}, "pipelines": [{pipeline}]}}}}"#);
    let c = akit_config::from_json(&src, None).unwrap_or_else(|e| panic!("{e}\n{src}"));
    c.sync.unwrap()
}

/// Runs `s`'s pipeline until it finishes or stops, and returns its status.
pub(crate) fn run_once(s: &akit_config::sync::Sync) -> Status {
    let rt = Runtime::new(Options {
        registry: Registry::standard().engine(engine()),
        log: Some(Arc::new(|_, _| {})),
        ..Options::default()
    });
    rt.apply(Some(s)).unwrap();
    let name = s.pipelines[0].name.clone();
    assert!(
        rt.wait(T, |all| all.iter().any(
            |st| st.name == name && matches!(st.state, "finished" | "stopped")
        )),
        "still running: {:?}",
        rt.pipeline(&name)
    );
    let st = rt.pipeline(&name).unwrap();
    rt.close(T);
    st
}

/// Runs the first pipeline of `s` as `akit sync run` does (I174): a finished job runs again, as
/// a new job going on from where the last ended.
pub(crate) fn run_job_again(s: &akit_config::sync::Sync) -> Status {
    let opts = Options {
        registry: Registry::standard().engine(engine()),
        log: Some(Arc::new(|_, _| {})),
        ..Options::default()
    };
    crate::run_pipeline(s, &s.pipelines[0].name, opts, &crate::Ctx::new()).unwrap()
}

/// A memory sink of `store`, written at once.
pub(crate) fn mem_sink(store: &str) -> String {
    format!(
        r#"{{"name": "m", "sink": {{"module": "memory", "params": {{"store": {store:?}}}}}, "batch": {{"max_wait": "1ms"}}}}"#
    )
}

/// The params of the test plugin with `conf` its config and `extra` params beside.
pub(crate) fn params(conf: &str, extra: &str) -> String {
    let mut p = format!(r#""path": {:?}, "config": {conf:?}"#, guest());
    if !extra.is_empty() {
        p.push_str(", ");
        p.push_str(extra);
    }
    format!("{{{p}}}")
}

/// A memory store of the test's own.
pub(crate) fn mem_store(test: &str) -> (Arc<crate::testconn::MemStore>, String) {
    static N: AtomicU64 = AtomicU64::new(0);
    let name = format!("wasm-{test}-{}", N.fetch_add(1, Ordering::Relaxed));
    let s = crate::testconn::memory_store(&name);
    s.reset();
    (s, name)
}

pub(crate) fn ids(recs: &[Arc<Record>]) -> String {
    recs.iter()
        .map(|r| key_id(r).to_string())
        .collect::<Vec<_>>()
        .join(" ")
}
