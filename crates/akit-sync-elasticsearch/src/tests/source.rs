//! fit's source tests (`source_test.go`, the source's part of `edges_test.go` and
//! `client_test.go`'s `TestConnTest`), ported against a stand-in cluster ([`FakeSearch`]).
//!
//! Every wait has a deadline: the stand-in's connections time out; a test that stops a run
//! cancels its `Ctx` on a condition (a record emitted, a request the stand-in sees), never after a
//! time; the source's backoff is 1 to 5 ms, as fit's tests have it.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use akit_config::sync::Source as SourceConf;
use akit_config::value::Value as Json;
use akit_sync::{Chunk, Chunker, Ctx, Kind, Op, Options, Record, Registry, Run, Source, Stopped};

use super::stand::{Reply, Req, Stand};
use super::{TempDir, env, lock};
use crate::source::{Position, raw};
use crate::{DEFAULT_MAX_RESPONSE_BYTES, ElasticsearchSource, PIT_GONE, register};

/// A document of the stand-in: its `_id`, version, cursor `n` and more of its source.
#[derive(Debug, Clone)]
struct FDoc {
    id: String,
    version: i64,
    n: i64,
    extra: String,
}

impl FDoc {
    fn source(&self) -> String {
        if self.extra.is_empty() {
            format!(r#"{{"n":{},"v":"{}-{}"}}"#, self.n, self.id, self.version)
        } else {
            format!(
                r#"{{"n":{},"v":"{}-{}",{}}}"#,
                self.n, self.id, self.version, self.extra
            )
        }
    }
}

/// A scroll's documents not read yet.
struct FScroll {
    docs: Vec<FDoc>,
    size: usize,
}

type FailFn = Box<dyn FnMut(&Req) -> u16 + Send>;
type AnswerFn = Box<dyn FnMut(&Req) -> Option<(u16, String)> + Send>;
type OnSearch = Box<dyn FnMut(&mut State, usize) + Send>;

/// A cluster of one index whose documents have a cursor `n`, searched as the source searches
/// (fit's `fakeSearch`): points in time frozen when opened, sorted by `_shard_doc`
/// (Elasticsearch) or `_id` (OpenSearch), sliced by a hash of the `_id`; cursor searches sorted by
/// `n`, equal values in an order of their own.
#[derive(Default)]
struct State {
    opensearch: bool,
    version: String,
    docs: Vec<FDoc>,
    pits: HashMap<String, Vec<FDoc>>,
    scrolls: HashMap<String, FScroll>,
    pit_n: usize,
    open: usize,
    closed: usize,
    searches: usize,
    sizes: Vec<usize>,
    /// Answers a request with a status instead, when not 0.
    fail: Option<FailFn>,
    /// Answers a request with a status and a body instead.
    answer: Option<AnswerFn>,
    /// Answers searches with a shard failed.
    shard_failed: bool,
    /// Makes every point in time and scroll gone.
    expire: bool,
    /// Called, under the lock, before each search is answered.
    on_search: Option<OnSearch>,
    /// Drops the connection of the requests to this path.
    drop_path: String,
}

impl State {
    /// Writes a document: a new one, or a new version of one there.
    fn put(&mut self, id: &str, n: i64, extra: &str) {
        if let Some(d) = self.docs.iter_mut().find(|d| d.id == id) {
            d.version += 1;
            d.n = n;
            d.extra = extra.into();
            return;
        }
        self.docs.push(FDoc {
            id: id.into(),
            version: 1,
            n,
            extra: extra.into(),
        });
    }

    fn serve(&mut self, r: &Req) -> Reply {
        if !self.drop_path.is_empty() && r.path == self.drop_path {
            return Reply::Drop;
        }
        if let Some(f) = self.fail.as_mut() {
            let st = f(r);
            if st != 0 {
                return Reply::Answer(st, r#"{"error": "made to fail"}"#.into());
            }
        }
        if let Some(f) = self.answer.as_mut() {
            if let Some(a) = f(r) {
                // A status of 0 drops the connection.
                return if a.0 == 0 {
                    Reply::Drop
                } else {
                    Reply::Answer(a.0, a.1)
                };
            }
        }
        let p = r.path.as_str();
        let post = r.method == "POST";
        let del = r.method == "DELETE";
        if p == "/" {
            let dist = if self.opensearch {
                r#", "distribution": "opensearch""#
            } else {
                ""
            };
            return ok(format!(
                r#"{{"version": {{"number": "{}"{dist}}}}}"#,
                self.version
            ));
        }
        if p.ends_with("/_mapping/field/n") {
            return ok(
                r#"{"idx": {"mappings": {"n": {"full_name": "n", "mapping": {"n": {"type": "long"}}}}}}"#
                    .into(),
            );
        }
        if p.ends_with("/_count") {
            return ok(format!(r#"{{"count": {}}}"#, self.docs.len()));
        }
        if post
            && ((p == "/idx/_pit" && !self.opensearch)
                || (p == "/idx/_search/point_in_time" && self.opensearch))
        {
            if !r.query.contains("keep_alive=") {
                return Reply::Answer(400, "no keep_alive".into());
            }
            self.pit_n += 1;
            self.open += 1;
            let id = format!("pit-{}", self.pit_n);
            self.pits.insert(id.clone(), self.docs.clone());
            let key = if self.opensearch { "pit_id" } else { "id" };
            return ok(format!(r#"{{"{key}": "{id}"}}"#));
        }
        if del
            && ((p == "/_pit" && !self.opensearch)
                || (p == "/_search/point_in_time" && self.opensearch))
        {
            let b = body(r);
            let mut ids = vec![text(b.get("id"))];
            if let Some(Json::Array(a)) = b.get("pit_id") {
                ids.extend(a.iter().map(|x| text(Some(x))));
            }
            for id in ids {
                if self.pits.remove(&id).is_some() {
                    self.closed += 1;
                }
            }
            return ok(r#"{"succeeded": true}"#.into());
        }
        if post && p == "/idx/_search" && r.query.contains("scroll=") {
            return self.scroll_start(r);
        }
        if p == "/_search/scroll" {
            return self.scroll_next(r);
        }
        if post && (p == "/_search" || p == "/idx/_search") {
            return self.search(r);
        }
        Reply::Answer(400, format!("no route {} {p}", r.method))
    }

    fn search(&mut self, r: &Req) -> Reply {
        self.searches += 1;
        if let Some(mut f) = self.on_search.take() {
            let n = self.searches;
            f(self, n);
            if self.on_search.is_none() {
                self.on_search = Some(f);
            }
        }
        let q = body(r);
        let size = usize::try_from(int(q.get("size"))).unwrap_or(0);
        let sort = match q.get("sort") {
            Some(Json::Array(a)) if a.len() == 1 => a[0].clone(),
            _ => return Reply::Answer(400, "bad search".into()),
        };
        if size == 0 {
            return Reply::Answer(400, "bad search".into());
        }
        self.sizes.push(size);
        let mut docs = self.docs.clone();
        let mut tie = "";
        if let Some(pit) = q.get("pit") {
            let id = text(pit.get("id"));
            match self.pits.get(&id) {
                Some(frozen) if !self.expire => docs = frozen.clone(),
                _ => {
                    return Reply::Answer(
                        404,
                        r#"{"error": {"type": "search_context_missing_exception"}, "status": 404}"#
                            .into(),
                    );
                }
            }
            tie = if self.opensearch { "_id" } else { "_shard_doc" };
            if sort.get(tie).is_none() {
                return Reply::Answer(400, format!("the point in time's sort is not {tie}"));
            }
        }
        let filter = q
            .get("query")
            .and_then(|x| x.get("bool"))
            .and_then(|x| x.get("filter"));
        let must_not = q
            .get("query")
            .and_then(|x| x.get("bool"))
            .and_then(|x| x.get("must_not"));
        // (document, its place, its sort value)
        let mut out: Vec<(FDoc, i64, Json)> = Vec::new();
        for (i, d) in docs.into_iter().enumerate() {
            if !matches(&d, filter, must_not) {
                continue;
            }
            let i = i64::try_from(i).unwrap();
            let sv = match tie {
                "_shard_doc" => Json::Number(i.to_string()),
                "_id" => Json::String(d.id.clone()),
                _ => Json::Number(d.n.to_string()),
            };
            out.push((d, i, sv));
        }
        let desc = sort.get("n").is_some_and(|n| raw(n).contains("desc"));
        let rev = |s: &str| s.chars().rev().collect::<String>();
        out.sort_by(|a, b| match tie {
            "_shard_doc" => a.1.cmp(&b.1),
            "_id" => a.0.id.cmp(&b.0.id),
            _ => {
                let c = if desc {
                    b.0.n.cmp(&a.0.n)
                } else {
                    a.0.n.cmp(&b.0.n)
                };
                // Equal values in an order of their own.
                c.then_with(|| rev(&a.0.id).cmp(&rev(&b.0.id)))
            }
        });
        if let Some(Json::Array(after)) = q.get("search_after") {
            if after.len() == 1 {
                match (&after[0], tie) {
                    (Json::String(s), "_id") => out.retain(|x| x.0.id > *s),
                    (Json::Number(n), _) => {
                        let a: i64 = n.parse().unwrap();
                        out.retain(|x| {
                            let v = if tie == "_shard_doc" { x.1 } else { x.0.n };
                            v > a
                        });
                    }
                    _ => {}
                }
            }
        }
        out.truncate(size);
        let hits: Vec<String> = out
            .iter()
            .map(|(d, _, sv)| {
                format!(
                    r#"{{"_index": "idx", "_id": "{}", "_version": {}, "_source": {}, "sort": [{}]}}"#,
                    d.id,
                    d.version,
                    d.source(),
                    raw(sv)
                )
            })
            .collect();
        let (failed, failures) = if self.shard_failed {
            (
                1,
                r#", "failures": [{"shard": 0, "reason": {"type": "made_to_fail"}}]"#,
            )
        } else {
            (0, "")
        };
        let pit = q.get("pit").map_or(String::new(), |p| {
            format!(r#""pit_id": "{}", "#, text(p.get("id")))
        });
        ok(format!(
            r#"{{{pit}"timed_out": false, "_shards": {{"failed": {failed}{failures}}}, "hits": {{"hits": [{}]}}}}"#,
            hits.join(",")
        ))
    }

    fn scroll_start(&mut self, r: &Req) -> Reply {
        let q = body(r);
        let size = usize::try_from(int(q.get("size"))).unwrap_or(0);
        let doc_sort = matches!(q.get("sort"), Some(Json::Array(a)) if a.len() == 1 && text(a.first()) == "_doc");
        if size == 0 || !doc_sort {
            return Reply::Answer(400, "bad scroll".into());
        }
        self.searches += 1;
        let slice = q
            .get("slice")
            .map(|s| (int(s.get("id")), int(s.get("max"))));
        let docs = self
            .docs
            .iter()
            .filter(|d| slice.is_none_or(|(id, max)| fnv(&d.id) % max == id))
            .cloned()
            .collect();
        self.pit_n += 1;
        self.open += 1;
        let id = format!("scroll-{}", self.pit_n);
        self.scrolls.insert(id.clone(), FScroll { docs, size });
        self.scroll_page(&id)
    }

    fn scroll_next(&mut self, r: &Req) -> Reply {
        let b = body(r);
        if r.method == "DELETE" {
            if let Some(Json::Array(ids)) = b.get("scroll_id") {
                for id in ids {
                    if self.scrolls.remove(&text(Some(id))).is_some() {
                        self.closed += 1;
                    }
                }
            }
            return ok(r#"{"succeeded": true}"#.into());
        }
        self.searches += 1;
        let id = text(b.get("scroll_id"));
        if !self.scrolls.contains_key(&id) || self.expire {
            return Reply::Answer(
                404,
                r#"{"error": {"type": "search_context_missing_exception"}, "status": 404}"#.into(),
            );
        }
        self.scroll_page(&id)
    }

    fn scroll_page(&mut self, id: &str) -> Reply {
        let sc = self.scrolls.get_mut(id).unwrap();
        let n = sc.size.min(sc.docs.len());
        let hits: Vec<String> = sc
            .docs
            .drain(..n)
            .map(|d| {
                format!(
                    r#"{{"_index": "idx", "_id": "{}", "_version": {}, "_source": {}, "sort": [0]}}"#,
                    d.id,
                    d.version,
                    d.source()
                )
            })
            .collect();
        ok(format!(
            r#"{{"_scroll_id": "{id}", "timed_out": false, "_shards": {{"failed": 0}}, "hits": {{"hits": [{}]}}}}"#,
            hits.join(",")
        ))
    }
}

fn ok(body: String) -> Reply {
    Reply::Answer(200, body)
}

fn body(r: &Req) -> Json {
    akit_config::value::parse(&String::from_utf8_lossy(&r.body)).unwrap_or(Json::Null)
}

fn text(v: Option<&Json>) -> String {
    match v {
        Some(Json::String(s)) => s.clone(),
        _ => String::new(),
    }
}

fn int(v: Option<&Json>) -> i64 {
    match v {
        Some(Json::Number(n)) => n.parse().unwrap_or(0),
        _ => 0,
    }
}

/// FNV-1a, 32 bits, as fit's stand-in slices by.
fn fnv(s: &str) -> i64 {
    let mut h: u32 = 0x811c_9dc5;
    for b in s.bytes() {
        h ^= u32::from(b);
        h = h.wrapping_mul(0x0100_0193);
    }
    i64::from(h)
}

/// Whether `d` passes the query's ranges of `n` and its `ids` left out (fit's `match`).
fn matches(d: &FDoc, filter: Option<&Json>, must_not: Option<&Json>) -> bool {
    if let Some(Json::Array(fs)) = filter {
        for c in fs {
            let Some(Json::Object(ops)) = c.get("range").and_then(|r| r.get("n")) else {
                continue;
            };
            for (op, v) in ops {
                // now-...: every document is old enough.
                let Json::Number(v) = v else { continue };
                let Ok(v) = v.parse::<i64>() else { continue };
                let out = match op.as_str() {
                    "gte" => d.n < v,
                    "gt" => d.n <= v,
                    "lte" => d.n > v,
                    _ => false,
                };
                if out {
                    return false;
                }
            }
        }
    }
    if let Some(Json::Array(ms)) = must_not {
        for m in ms {
            if let Some(Json::Array(vs)) = m.get("ids").and_then(|i| i.get("values")) {
                if vs.iter().any(|v| text(Some(v)) == d.id) {
                    return false;
                }
            }
        }
    }
    true
}

/// The stand-in cluster.
struct FakeSearch {
    st: Arc<Mutex<State>>,
    stand: Stand,
}

impl FakeSearch {
    fn new(opensearch: bool) -> FakeSearch {
        let st = Arc::new(Mutex::new(State {
            opensearch,
            version: if opensearch { "2.19.3" } else { "8.19.3" }.into(),
            ..State::default()
        }));
        let s = Arc::clone(&st);
        let stand = Stand::new(Arc::new(move |r| lock(&s).serve(r)));
        FakeSearch { st, stand }
    }

    fn url(&self) -> String {
        self.stand.url()
    }

    fn st(&self) -> std::sync::MutexGuard<'_, State> {
        lock(&self.st)
    }

    fn put(&self, id: &str, n: i64, extra: &str) {
        self.st().put(id, n, extra);
    }

    fn fail(&self, f: impl FnMut(&Req) -> u16 + Send + 'static) {
        self.st().fail = Some(Box::new(f));
    }

    fn answer(&self, f: impl FnMut(&Req) -> Option<(u16, String)> + Send + 'static) {
        self.st().answer = Some(Box::new(f));
    }
}

/// The source's config of `params`, or the config's error.
pub(super) fn conf(params: &str) -> Result<akit_config::sync::ElasticsearchSource, String> {
    let s = akit_config::from_json(
        &format!(
            r#"{{"sync": {{"state_dir": "x", "pipelines": [{{"name": "p", "source": {{"module": "elasticsearch", "params": {params}}}, "sinks": [{{"name": "s", "sink": {{"module": "memory"}}}}]}}]}}}}"#
        ),
        None,
    )
    .map_err(|e| e.to_string())?
    .sync
    .unwrap();
    match &s.pipelines[0].source {
        SourceConf::Elasticsearch(c) => Ok(c.clone()),
        other => panic!("{other:?}"),
    }
}

/// The source of `params`, its backoff 1ms to 5ms.
fn load(params: &str) -> ElasticsearchSource {
    let mut s =
        ElasticsearchSource::with_env(&conf(params).unwrap(), &Registry::standard(), &env).unwrap();
    s.backoff = (Duration::from_millis(1), Duration::from_millis(5));
    s
}

/// What a run emitted.
#[derive(Default)]
struct Got {
    recs: Vec<Record>,
    /// The last position emitted.
    last: Option<String>,
}

impl Got {
    fn ids(&self) -> Vec<String> {
        self.recs.iter().map(id_of).collect()
    }
}

fn id_of(r: &Record) -> String {
    r.key.fields()[0].value.text().to_owned()
}

fn sorted(mut v: Vec<String>) -> Vec<String> {
    v.sort();
    v
}

/// Runs `s` once from `from`, refusing the record after `stop` when `stop` is past 0, as a
/// pipeline stopping does; that refusal is no error.
fn run_ctx(
    s: &ElasticsearchSource,
    ctx: &Ctx,
    from: Option<&str>,
    once: bool,
    stop: usize,
) -> (Got, Result<(), String>) {
    let g = Mutex::new(Got::default());
    let emit = |r: Record| {
        let mut g = lock(&g);
        if stop > 0 && g.recs.len() == stop {
            return Err(Stopped);
        }
        if let Some(p) = &r.position {
            g.last = Some(p.clone());
        }
        g.recs.push(r);
        Ok(())
    };
    let run = Run::new(from.map(str::to_owned), once, "p", &emit);
    let mut res = s.run(ctx, &run);
    if stop > 0 && res.as_ref().err() == Some(&Stopped.to_string()) {
        res = Ok(());
    }
    (g.into_inner().unwrap(), res)
}

fn run(s: &ElasticsearchSource, from: Option<&str>, stop: usize) -> (Got, Result<(), String>) {
    run_ctx(s, &Ctx::new(), from, true, stop)
}

fn err_of(r: Result<(), String>) -> String {
    r.err().unwrap_or_default()
}

/// fit's `TestSourceSnapshot`.
#[test]
fn snapshot() {
    for os in [false, true] {
        let f = FakeSearch::new(os);
        for i in 0..2500 {
            f.put(&format!("d{:04}", 2499 - i), i, "");
        }
        let s = load(&format!(
            r#"{{"urls": ["{}"], "index": "idx", "page_size": 100}}"#,
            f.url()
        ));
        let (g, res) = run(&s, None, 0);
        res.unwrap();
        let want: Vec<String> = (0..2500)
            .map(|i| {
                if os {
                    format!("d{i:04}") // by _id
                } else {
                    format!("d{:04}", 2499 - i) // in the order written
                }
            })
            .collect();
        assert_eq!(g.ids(), want, "opensearch={os}");
        let r = &g.recs[7];
        assert_eq!(
            (r.op, r.namespace.as_str(), r.source.as_str()),
            (Some(Op::Insert), "idx", "elasticsearch")
        );
        assert_eq!(
            r.after.get("n").map(akit_sync::Value::kind),
            Some(Kind::Int)
        );
        assert_eq!(g.last.as_deref(), Some(r#"{"done":true}"#));
        assert!(g.recs.last().unwrap().position.is_some() && g.recs[0].position.is_none());
        {
            let st = f.st();
            assert_eq!((st.open, st.closed, st.searches), (1, 1, 26));
        }
        // The snapshot read, a restart reads nothing more.
        let (g2, res) = run(&s, g.last.as_deref(), 0);
        res.unwrap();
        assert!(g2.recs.is_empty());
    }
}

/// fit's `TestSourcePolls`: a snapshot during which documents change, then polls: the changes,
/// several at one cursor value across pages, are read after the snapshot, and a restart from the
/// checkpoint reads only what is new.
#[test]
fn polls() {
    let f = FakeSearch::new(false);
    for i in 0..50 {
        f.put(&format!("d{i:02}"), i / 10, "");
    }
    f.st().on_search = Some(Box::new(|st: &mut State, n| {
        if n == 3 {
            // The snapshot's first page.
            for i in 40..50 {
                st.put(&format!("d{i:02}"), 9, "");
            }
            st.put("new1", 9, "");
        }
    }));
    let s = load(&format!(
        r#"{{"urls": ["{}"], "index": "idx", "cursor": "n", "page_size": 3}}"#,
        f.url()
    ));
    let (g, res) = run(&s, None, 0);
    res.unwrap();
    let ids = g.ids();
    assert!(ids.len() >= 50 + 11, "{} records", ids.len());
    let (snap, polled) = ids.split_at(50);
    assert!(
        !snap.contains(&"new1".to_owned()),
        "the snapshot saw a document written after its point in time"
    );
    for id in ["new1", "d40", "d45", "d49"] {
        assert!(
            polled.contains(&id.to_owned()),
            "{id} was not polled: {polled:?}"
        );
    }
    let mut seen = BTreeMap::new();
    for r in &g.recs[50..] {
        let id = id_of(r);
        *seen.entry(id.clone()).or_insert(0) += 1;
        let want = if id == "new1" || id.as_str() < "d40" {
            Op::Insert
        } else {
            Op::Update
        };
        assert_eq!(r.op, Some(want), "{id}");
    }
    for (id, n) in &seen {
        assert_eq!(*n, 1, "{id} polled {n} times");
    }
    let pos = Position::parse(g.last.as_deref().unwrap()).unwrap();
    assert_eq!(
        (pos.cursor.as_deref(), pos.ids.len()),
        (Some("9"), 11),
        "{:?}",
        g.last
    );
    // More at the same value and later, then a restart from the checkpoint.
    f.put("d00", 9, "");
    f.put("d01", 10, "");
    f.put("d02", 10, "");
    let (g2, res) = run(&s, g.last.as_deref(), 0);
    res.unwrap();
    assert_eq!(sorted(g2.ids()), ["d00", "d01", "d02"]);
}

/// fit's `TestSourceEqualValues`: more documents with one cursor value than a position keeps:
/// the rest is read through a point in time, each once.
#[test]
fn equal_values() {
    for os in [false, true] {
        let f = FakeSearch::new(os);
        for i in 0..60 {
            f.put(&format!("d{i:02}"), 7, "");
        }
        f.put("e", 8, "");
        let mut s = load(&format!(
            r#"{{"urls": ["{}"], "index": "idx", "cursor": "n", "snapshot": "cursor", "page_size": 4}}"#,
            f.url()
        ));
        s.max_equal_ids = 5;
        let (g, res) = run(&s, None, 0);
        res.unwrap();
        let ids = g.ids();
        let mut uniq = sorted(ids.clone());
        uniq.dedup();
        assert!(
            ids.len() == 61 && uniq.len() == 61 && ids[60] == "e",
            "{} records: {ids:?}",
            ids.len()
        );
        {
            let st = f.st();
            assert_eq!((st.open, st.closed), (1, 1));
        }
        assert_eq!(g.last.as_deref(), Some(r#"{"cursor":8,"ids":["e"]}"#));
    }
}

/// fit's `TestSourceResumes`: a run stopped part way, as a crash would, and run again from the
/// last position emitted: every document is read, and only those after the position twice.
#[test]
fn resumes() {
    let f = FakeSearch::new(false);
    for i in 0..100 {
        f.put(&format!("d{i:03}"), i / 4, "");
    }
    let s = load(&format!(
        r#"{{"urls": ["{}"], "index": "idx", "cursor": "n", "snapshot": "cursor", "page_size": 7}}"#,
        f.url()
    ));
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    let mut from: Option<String> = None;
    loop {
        let (g, res) = run(&s, from.as_deref(), 23);
        res.unwrap();
        // What follows the last position is lost, as in a crash.
        let mut n = g.recs.len();
        while n > 0 && g.recs[n - 1].position.is_none() {
            n -= 1;
        }
        for r in &g.recs[..n] {
            *seen.entry(id_of(r)).or_insert(0) += 1;
        }
        if g.recs.len() < 23 {
            break;
        }
        from = g.last;
    }
    assert_eq!(seen.len(), 100);
    for (id, n) in &seen {
        assert_eq!(*n, 1, "{id} read {n} times up to the positions");
    }
}

/// fit's `TestSourcePITGone`.
#[test]
fn pit_gone() {
    let f = FakeSearch::new(true);
    for i in 0..30 {
        f.put(&format!("d{i:02}"), i, "");
    }
    f.st().on_search = Some(Box::new(|st: &mut State, n| {
        if n == 2 {
            st.expire = true;
        }
    }));
    let s = load(&format!(
        r#"{{"urls": ["{}"], "index": "idx", "page_size": 10}}"#,
        f.url()
    ));
    let e = err_of(run(&s, None, 0).1);
    assert!(e.contains(PIT_GONE), "{e}");
    {
        let mut st = f.st();
        st.expire = false;
        st.on_search = None;
    }
    let (g, res) = run(&s, None, 0);
    res.unwrap();
    assert_eq!(g.recs.len(), 30);
    assert_eq!(f.st().open, 2);
    // A job's scroll gone after its first page fails the chunk, and is cleared.
    let st = Arc::clone(&f.st);
    let chunk = Chunk {
        lo: Some(r#"{"slice":0,"of":2}"#.into()),
        ..Chunk::default()
    };
    let e = s
        .read_chunk(&Ctx::new(), &chunk, None, &mut |_| {
            lock(&st).expire = true;
            Ok(())
        })
        .unwrap_err();
    assert!(e.contains(PIT_GONE), "{e}");
    assert!(f.st().scrolls.is_empty());
    let past = Chunk {
        lo: Some(r#"{"slice":2,"of":2}"#.into()),
        ..Chunk::default()
    };
    let e = s
        .read_chunk(&Ctx::new(), &past, None, &mut |_| Ok(()))
        .unwrap_err();
    assert!(e.contains("is not a slice"), "a slice past the chunks: {e}");
}

/// fit's `TestSourceErrors`, its runs (the params' refusals are akit-config's
/// `elasticsearch_source`).
#[test]
fn errors() {
    let f = FakeSearch::new(false);
    f.put("a", 1, "");
    f.st().shard_failed = true;
    let s = load(&format!(r#"{{"urls": ["{}"], "index": "idx"}}"#, f.url()));
    let e = err_of(run(&s, None, 0).1);
    assert!(
        e.contains("failed on 1 shards") && e.contains("made_to_fail"),
        "a shard failed: {e}"
    );
    f.st().shard_failed = false;
    f.fail(|r| if r.path == "/_search" { 400 } else { 0 });
    let e = err_of(run(&s, None, 0).1);
    assert!(e.contains("answered 400"), "a refused search: {e}");
    {
        let st = f.st();
        assert_eq!(st.open, st.closed);
    }
    for (os, version) in [(false, "7.11.2"), (true, "2.3.0"), (true, "1.3.19")] {
        let old = FakeSearch::new(os);
        old.st().version = version.into();
        let s = load(&format!(r#"{{"urls": ["{}"], "index": "idx"}}"#, old.url()));
        let e = err_of(run(&s, None, 0).1);
        assert!(e.contains("no point in time"), "{version}: {e}");
    }
    for p in [
        r#""index": "a/b""#,
        r#""index": "_all""#,
        r#""index": "i", "snapshot": "cursor""#,
        r#""index": "i", "cursor": "_id""#,
    ] {
        assert!(
            conf(&format!(r#"{{"urls": ["http://x"], {p}}}"#)).is_err(),
            "{p} loaded"
        );
    }
}

/// fit's `TestSourceBusyAndFailover`: searches answered 429 three times, behind a first URL that
/// answers 503: the source moves on and waits the 429s out.
#[test]
fn busy_and_failover() {
    let down = Stand::answering(503, "");
    let f = FakeSearch::new(false);
    for i in 0..20 {
        f.put(&format!("d{i:02}"), i, "");
    }
    let busy = Arc::new(AtomicUsize::new(3));
    let b = Arc::clone(&busy);
    f.fail(move |r| {
        if r.path == "/_search" && b.load(Ordering::Acquire) > 0 {
            b.fetch_sub(1, Ordering::AcqRel);
            return 429;
        }
        0
    });
    let s = load(&format!(
        r#"{{"urls": ["{}", "{}"], "index": "idx", "page_size": 8}}"#,
        down.url(),
        f.url()
    ));
    let (g, res) = run(&s, None, 0);
    res.unwrap();
    assert_eq!((g.recs.len(), busy.load(Ordering::Acquire)), (20, 0));
}

/// fit's `TestSourcePageBytes`.
#[test]
fn page_bytes() {
    let f = FakeSearch::new(false);
    let pad = format!(r#""pad":"{}""#, "x".repeat(100));
    for i in 0..200 {
        f.put(&format!("d{i:03}"), i, &pad);
    }
    let s = load(&format!(
        r#"{{"urls": ["{}"], "index": "idx", "page_size": 64, "max_page_bytes": 2000}}"#,
        f.url()
    ));
    let (g, res) = run(&s, None, 0);
    res.unwrap();
    assert_eq!(g.recs.len(), 200);
    // 64 documents of about 150 bytes make 9.6KB: the size halves to 8, whose 1.2KB stay under
    // the bound, and doubles at the last pages.
    let sizes = f.st().sizes.clone();
    assert_eq!(sizes[..4], [64, 32, 16, 8], "sizes asked for {sizes:?}");
    assert_eq!(
        sizes[4..sizes.len() - 2].iter().max(),
        Some(&8),
        "sizes asked for {sizes:?}"
    );
}

/// fit's `TestSourceDeletedField`.
#[test]
fn deleted_field() {
    let f = FakeSearch::new(false);
    f.put("a", 1, r#""gone":true"#);
    f.put("b", 2, r#""gone":false"#);
    f.put("c", 3, r#""gone":null"#);
    f.put("d", 4, r#""gone":"2026-11-08""#);
    let s = load(&format!(
        r#"{{"urls": ["{}"], "index": "idx", "deleted_field": "gone"}}"#,
        f.url()
    ));
    let (g, res) = run(&s, None, 0);
    res.unwrap();
    let mut ops = Vec::new();
    for r in &g.recs {
        ops.push(r.op.map_or("", Op::name));
        if r.op == Some(Op::Delete) {
            assert!(r.after.is_null() && !r.before.is_null(), "delete {r:?}");
        }
    }
    assert_eq!(ops.join(","), "delete,insert,insert,delete");
}

/// fit's `TestSourceCursorBounds`.
#[test]
fn cursor_bounds() {
    let p =
        |extra: &str| format!(r#"{{"urls": ["http://x"], "index": "i", "cursor": "u"{extra}}}"#);
    let s = load(&p(""));
    s.set_cursor_type("date_nanos");
    assert_eq!(
        s.bound(Some("1794096000123456785"), &["gte", "lte"]),
        r#"{"range":{"u":{"format":"epoch_millis","gte":"1794096000123.456785","lte":"1794096000123.456785"}}}"#
    );
    let t = s.cursor_time("1794096000123456785").unwrap();
    assert_eq!((t.secs, t.nanos), (1_794_096_000, 123_456_785));
    s.set_cursor_type("date");
    let mut f = s.filters();
    f.push(s.bound(Some("1794096000123"), &["gt"]));
    assert_eq!(
        format!("[{}]", f.join(",")),
        r#"[{"exists":{"field":"u"}},{"range":{"u":{"lte":"now-2s"}}},{"range":{"u":{"format":"epoch_millis","gt":1794096000123}}}]"#
    );
    let t = s.cursor_time("1794096000123").unwrap();
    assert_eq!((t.secs, t.nanos), (1_794_096_000, 123_000_000));
    for (d, want) in [("1500ms", 2), ("0s", 1)] {
        let s = load(&p(&format!(r#", "delay": "{d}""#)));
        s.set_cursor_type("date");
        let f = s.filters();
        assert_eq!(f.len(), want, "delay {d}: {f:?}");
        if want == 2 {
            assert!(f[1].contains("now-2s"), "delay {d}: {f:?}");
        }
    }
    s.set_cursor_type("long");
    let mut f = s.filters();
    f.push(s.bound(Some("7"), &["gte"]));
    assert_eq!(
        format!("[{}]", f.join(",")),
        r#"[{"exists":{"field":"u"}},{"range":{"u":{"gte":7}}}]"#
    );
    assert!(s.cursor_time("7").is_none());
}

/// fit's `TestSourceChunks`: a job's snapshot split into slices and run as a pipeline: every
/// document is written once.
#[test]
fn chunks() {
    for os in [false, true] {
        let f = FakeSearch::new(os);
        for i in 0..1000 {
            f.put(&format!("d{i:04}"), i, "");
        }
        let params = format!(
            r#"{{"urls": ["{}"], "index": "idx", "chunk_documents": 300, "page_size": 50}}"#,
            f.url()
        );
        let plan = load(&params).chunks(&Ctx::new()).unwrap();
        assert_eq!(plan.len(), 4, "{plan:?}");
        assert_eq!(plan.iter().map(|c| c.rows).sum::<i64>(), 1000);
        assert_eq!(plan[3].lo.as_deref(), Some(r#"{"slice":3,"of":4}"#));
        let store = format!("akit-es-chunks-{os}");
        let mem = akit_sync::testconn::memory_store(&store);
        mem.reset();
        let dir = TempDir::new();
        let src = format!(
            r#"{{"sync": {{"state_dir": {:?}, "pipelines": [{{"name": "job", "mode": "once", "job": {{"max_parallel": 3}},
            "source": {{"module": "elasticsearch", "params": {params}}},
            "sinks": [{{"name": "m", "sink": {{"module": "memory", "params": {{"store": {store:?}}}}}}}]}}]}}}}"#,
            dir.join("state")
        );
        let cfg = akit_config::from_json(&src, None).unwrap();
        let opts = Options {
            registry: register(Registry::standard()),
            ..Options::default()
        };
        let st =
            akit_sync::run_pipeline(cfg.sync.as_ref().unwrap(), "job", opts, &Ctx::new()).unwrap();
        assert_eq!(st.state, "finished", "{st:?}");
        assert_eq!(st.job.as_ref().map(|j| j.chunks_done), Some(4), "{st:?}");
        let mut seen = BTreeMap::new();
        for r in mem.records() {
            assert!(
                seen.insert(id_of(&r), ()).is_none(),
                "{} written twice",
                id_of(&r)
            );
        }
        {
            let st = f.st();
            assert_eq!(
                (seen.len(), st.open, st.closed, st.scrolls.len()),
                (1000, 4, 4, 0)
            );
        }
        mem.reset();
        let with_cursor = load(&format!(
            r#"{{"urls": ["{}"], "index": "idx", "cursor": "n"}}"#,
            f.url()
        ));
        assert!(with_cursor.chunks(&Ctx::new()).unwrap().is_empty());
    }
}

/// fit's `TestSourceMapping`: the cursor's type from the mapping: a cursor no index maps yet is
/// polled as a long, asked again at every poll; a mapping the source cannot poll by fails the run.
#[test]
fn mapping() {
    let f = FakeSearch::new(false);
    for i in 0..3 {
        f.put(&format!("d{i}"), i + 1, "");
    }
    let mapping = Arc::new(Mutex::new(String::new()));
    let asked = Arc::new(AtomicUsize::new(0));
    let (m, a) = (Arc::clone(&mapping), Arc::clone(&asked));
    f.answer(move |r| {
        if !r.path.ends_with("/_mapping/field/n") {
            return None;
        }
        a.fetch_add(1, Ordering::AcqRel);
        let m = lock(&m).clone();
        if m.is_empty() {
            return Some((404, "{}".into()));
        }
        let (st, body) = m.split_once(' ').unwrap();
        Some((st.parse().unwrap(), body.into()))
    });
    let s = load(&format!(
        r#"{{"urls": ["{}"], "index": "idx", "cursor": "n", "snapshot": "none", "timeout": "30s"}}"#,
        f.url()
    ));
    let (g, res) = run(&s, None, 0);
    res.unwrap();
    assert_eq!(g.ids(), ["d2"]);
    assert_eq!(asked.load(Ordering::Acquire), 2);
    assert_eq!(s.cursor_type(), "");
    assert!(
        s.sort_by("asc").contains(r#""unmapped_type":"long""#),
        "{}",
        s.sort_by("asc")
    );
    for (m, want) in [
        (r#"500 {"error": "boom"}"#, "the cursor's mapping: 500"),
        ("200 nope", "the cursor's mapping: invalid"),
        (
            r#"200 {"idx": {"mappings": {"n": {"mapping": {"n": {"type": "text"}}}}}}"#,
            "a date, date_nanos, a number or keyword is needed",
        ),
        (
            r#"200 {"a": {"mappings": {"n": {"mapping": {"n": {"type": "long"}}}}}, "b": {"mappings": {"n": {"mapping": {"n": {"type": "date"}}}}}}"#,
            "in one index and a",
        ),
    ] {
        *lock(&mapping) = m.into();
        let e = err_of(run(&s, None, 0).1);
        assert!(e.contains(want), "{m}: {e}, want {want:?}");
    }
}

/// fit's `TestSourceRunFails`: a run failed at each of its steps leaves no point in time open,
/// and an emit refused stops the run where it is.
#[test]
fn run_fails() {
    let f = FakeSearch::new(false);
    for i in 0..20 {
        f.put(&format!("d{i:02}"), i, "");
    }
    let s = load(&format!(
        r#"{{"urls": ["{}"], "index": "idx", "page_size": 6}}"#,
        f.url()
    ));
    let e = err_of(run(&s, Some("nope"), 0).1);
    assert!(e.contains("the checkpoint nope"), "a bad checkpoint: {e}");
    // Refused within the snapshot, and at its last record.
    for stop in [5, 19] {
        let (g, res) = run(&s, None, stop);
        res.unwrap();
        assert_eq!((g.recs.len(), g.last), (stop, None), "stopped at {stop}");
    }
    // A search's answer the source cannot read.
    let bad = Arc::new(Mutex::new(String::new()));
    let b = Arc::clone(&bad);
    f.answer(move |r| {
        let b = lock(&b).clone();
        (r.path == "/_search" && !b.is_empty()).then_some((200, b))
    });
    for (body, want) in [
        ("nope", "a search's answer"),
        (
            r#"{"_shards": {"failed": 0}, "hits": {"hits": [{"_index": "idx", "_id": "a", "_source": {}}]}}"#,
            "without its sort values",
        ),
    ] {
        *lock(&bad) = body.into();
        let e = err_of(run(&s, None, 0).1);
        assert!(e.contains(want), "{body}: {e}, want {want:?}");
    }
    lock(&bad).clear();
    // The cluster busy until the run's context ends: the stand-in stops it at the third 429.
    let ctx = Ctx::new();
    let (c, busy) = (ctx.clone(), Arc::new(AtomicUsize::new(0)));
    let bz = Arc::clone(&busy);
    f.fail(move |r| {
        if r.path == "/_search" {
            if bz.fetch_add(1, Ordering::AcqRel) == 2 {
                c.cancel();
            }
            return 429;
        }
        0
    });
    let (_, res) = run_ctx(&s, &ctx, None, true, 0);
    assert_eq!(res, Err(Stopped.to_string()), "busy");
    assert!(busy.load(Ordering::Acquire) >= 3);
    f.st().fail = None;
    // The root endpoint failing, and a point in time refused.
    f.answer(|r| (r.path == "/").then(|| (500, "down".to_owned())));
    let s = load(&format!(r#"{{"urls": ["{}"], "index": "idx"}}"#, f.url()));
    let e = err_of(run(&s, None, 0).1);
    assert!(e.contains("root endpoint answered 500"), "root: {e}");
    f.st().answer = None;
    f.fail(|r| if r.path == "/idx/_pit" { 500 } else { 0 });
    let e = err_of(run(&s, None, 0).1);
    assert!(
        e.contains("opening a point in time of idx: 500"),
        "a point in time refused: {e}"
    );
    f.st().fail = None;
    let st = f.st();
    assert_eq!(st.open, st.closed);
}

/// fit's `TestSourceEmptyPattern`: an OpenSearch pattern matching no index, whose point in time
/// OpenSearch refuses: an empty snapshot.
#[test]
fn empty_pattern() {
    let f = FakeSearch::new(true);
    f.fail(|r| {
        if r.path.ends_with("/_search/point_in_time") || r.path.ends_with("/_count") {
            404
        } else {
            0
        }
    });
    let s = load(&format!(r#"{{"urls": ["{}"], "index": "idx"}}"#, f.url()));
    let (g, res) = run(&s, None, 0);
    res.unwrap();
    assert!(g.recs.is_empty());
    f.fail(|r| if r.path.ends_with("/_count") { 500 } else { 0 });
    let e = s.chunks(&Ctx::new()).unwrap_err();
    assert!(e.contains("counting idx: 500"), "a count refused: {e}");
}

/// fit's `TestSourcePollFails`: polls failing, and a stream stopped between them.
#[test]
fn poll_fails() {
    let f = FakeSearch::new(false);
    for i in 0..10 {
        f.put(&format!("d{i}"), i, "");
    }
    let params = format!(
        r#"{{"urls": ["{}"], "index": "idx", "cursor": "n", "snapshot": "cursor", "page_size": 2, "poll_interval": "1h"}}"#,
        f.url()
    );
    let s = load(&params);
    let (g, res) = run(&s, None, 1);
    res.unwrap();
    assert_eq!((g.recs.len(), g.last), (1, None), "an emit refused");
    // The second search, a poll, answers a document without sort values.
    let searches = Arc::new(AtomicUsize::new(0));
    let sc = Arc::clone(&searches);
    f.answer(move |r| {
        if r.path != "/idx/_search" {
            return None;
        }
        (sc.fetch_add(1, Ordering::AcqRel) == 1).then(|| {
            (200, r#"{"_shards": {"failed": 0}, "hits": {"hits": [{"_index": "idx", "_id": "a", "_source": {}}]}}"#.to_owned())
        })
    });
    let e = err_of(run(&s, None, 0).1);
    assert!(e.contains("without its sort values"), "no sort values: {e}");
    f.st().answer = None;
    f.fail(|r| if r.path == "/idx/_search" { 500 } else { 0 });
    let e = err_of(run(&s, None, 0).1);
    assert!(e.contains("answered 500"), "a poll refused: {e}");
    let none = load(&format!(
        r#"{{"urls": ["{}"], "index": "idx", "cursor": "n", "snapshot": "none"}}"#,
        f.url()
    ));
    let e = err_of(run(&none, None, 0).1);
    assert!(e.contains("answered 500"), "the highest value refused: {e}");
    f.st().fail = None;
    // No document has the cursor yet: polling starts from its lowest.
    let empty = FakeSearch::new(false);
    let s2 = load(&format!(
        r#"{{"urls": ["{}"], "index": "idx", "cursor": "n", "snapshot": "none"}}"#,
        empty.url()
    ));
    let (g, res) = run(&s2, None, 0);
    res.unwrap();
    assert!(g.recs.is_empty());
    // A stream waits poll_interval once it has read everything (a page short of page_size),
    // until its context ends.
    let s = load(&params.replace(r#""page_size": 2"#, r#""page_size": 3"#));
    let ctx = Ctx::new();
    let n = AtomicUsize::new(0);
    let c = ctx.clone();
    let emit = |_: Record| {
        if n.fetch_add(1, Ordering::AcqRel) + 1 == 10 {
            c.cancel();
        }
        Ok(())
    };
    let res = s.run(&ctx, &Run::new(None, false, "p", &emit));
    assert_eq!(res, Err(Stopped.to_string()));
    assert_eq!(n.load(Ordering::Acquire), 10);
}

/// fit's `TestSourceDrainEdges`: values shared by more documents than a position keeps: exactly
/// as many (nothing left to drain), a drain refused part way, and a drain's search failing.
#[test]
fn drain_edges() {
    let f = FakeSearch::new(false);
    for i in 0..5 {
        f.put(&format!("d{i:02}"), 7, "");
    }
    let mut s = load(&format!(
        r#"{{"urls": ["{}"], "index": "idx", "cursor": "n", "snapshot": "cursor", "page_size": 5}}"#,
        f.url()
    ));
    s.max_equal_ids = 5;
    let (g, res) = run(&s, None, 0);
    res.unwrap();
    assert_eq!((g.recs.len(), f.st().open), (5, 1), "five at one value");
    for i in 5..12 {
        f.put(&format!("d{i:02}"), 7, "");
    }
    let (g, res) = run(&s, None, 7);
    res.unwrap();
    assert_eq!(g.recs.len(), 7, "a drain refused");
    f.fail(|r| if r.path == "/_search" { 500 } else { 0 });
    let e = err_of(run(&s, None, 0).1);
    assert!(e.contains("answered 500"), "a drain's search refused: {e}");
    let st = f.st();
    assert_eq!(st.open, st.closed);
}

/// fit's `TestSourceChunkEdges`: chunks of uneven sizes and of the default size, and chunks
/// failing part way.
#[test]
fn chunk_edges() {
    let f = FakeSearch::new(false);
    for i in 0..1001 {
        f.put(&format!("d{i:04}"), i, "");
    }
    let plan = load(&format!(
        r#"{{"urls": ["{}"], "index": "idx", "chunk_documents": 300}}"#,
        f.url()
    ))
    .chunks(&Ctx::new())
    .unwrap();
    assert_eq!(
        (plan.len(), plan[0].rows, plan[1].rows),
        (4, 251, 250),
        "{plan:?}"
    );
    let s = load(&format!(
        r#"{{"urls": ["{}"], "index": "idx", "page_size": 100}}"#,
        f.url()
    ));
    let plan = s.chunks(&Ctx::new()).unwrap();
    assert_eq!((plan.len(), plan[0].rows), (1, 1001), "by default");
    let mut n = 0;
    s.read_chunk(&Ctx::new(), &plan[0], None, &mut |_| {
        n += 1;
        Ok(())
    })
    .unwrap();
    assert_eq!(n, 1001, "one slice, the whole index");
    let e = s
        .read_chunk(&Ctx::new(), &plan[0], None, &mut |_| Err(Stopped))
        .unwrap_err();
    assert_eq!(e, Stopped.to_string(), "an emit refused");
    assert!(f.st().scrolls.is_empty());
    f.fail(|r| if r.query.contains("scroll=") { 500 } else { 0 });
    let e = s
        .read_chunk(&Ctx::new(), &plan[0], None, &mut |_| Ok(()))
        .unwrap_err();
    assert!(e.contains("answered 500"), "a scroll refused: {e}");
    f.fail(|r| if r.path.ends_with("/_count") { 404 } else { 0 });
    let plan = s.chunks(&Ctx::new()).unwrap();
    assert_eq!((plan.len(), plan[0].rows), (1, 0), "no index");
}

/// fit's `TestSourceConnectionDrops`: each request the source makes fails the run when its
/// connection drops, with the node's error.
#[test]
fn connection_drops() {
    let f = FakeSearch::new(false);
    for i in 0..5 {
        f.put(&format!("d{i}"), i, "");
    }
    let host = f.stand.host();
    // The cursor's mapping, at the start.
    f.st().drop_path = "/idx/_mapping/field/n".into();
    let s = load(&format!(
        r#"{{"urls": ["{}"], "index": "idx", "cursor": "n", "snapshot": "none"}}"#,
        f.url()
    ));
    let e = err_of(run(&s, None, 0).1);
    assert!(e.contains(&host), "mapping: {e}");
    // The count a job's chunks are planned by.
    f.st().drop_path = "/idx/_count".into();
    let s = load(&format!(r#"{{"urls": ["{}"], "index": "idx"}}"#, f.url()));
    let e = s.chunks(&Ctx::new()).unwrap_err();
    assert!(e.contains(&host), "count: {e}");
    // The point in time a snapshot reads through.
    f.st().drop_path = "/idx/_pit".into();
    let e = err_of(run(&s, None, 0).1);
    assert!(e.contains(&host), "point in time: {e}");
    f.st().drop_path.clear();
    let (g, res) = run(&s, None, 0);
    res.unwrap();
    assert_eq!(g.recs.len(), 5);
}

/// fit's `TestSourceMappingLater`: while no index maps the cursor, each poll asks for the mapping
/// again, and a failure then fails the run.
#[test]
fn mapping_later() {
    let f = FakeSearch::new(false);
    let asked = Arc::new(AtomicUsize::new(0));
    let a = Arc::clone(&asked);
    f.answer(move |r| {
        if !r.path.ends_with("/_mapping/field/n") {
            return None;
        }
        // Every ask after the first drops its connection.
        if a.fetch_add(1, Ordering::AcqRel) + 1 >= 2 {
            return Some((0, String::new()));
        }
        Some((404, r#"{"error": "no such index"}"#.into()))
    });
    let s = load(&format!(
        r#"{{"urls": ["{}"], "index": "idx", "cursor": "n", "snapshot": "none"}}"#,
        f.url()
    ));
    let e = err_of(run(&s, None, 0).1);
    assert!(!e.is_empty() && asked.load(Ordering::Acquire) >= 2, "{e}");
    assert_eq!(s.cursor_type(), "");
}

/// fit's `TestSourceHighestWithoutSort`: the highest value's search answering a document without
/// sort values starts polling from the lowest, as when no document has the cursor.
#[test]
fn highest_without_sort() {
    let f = FakeSearch::new(false);
    for i in 0..4 {
        f.put(&format!("d{i}"), i, "");
    }
    let first = Arc::new(AtomicUsize::new(0));
    f.answer(move |r| {
        (r.path == "/idx/_search" && first.fetch_add(1, Ordering::AcqRel) == 0).then(|| {
            (200, r#"{"_shards": {"failed": 0}, "hits": {"hits": [{"_index": "idx", "_id": "d3", "_source": {}}]}}"#.to_owned())
        })
    });
    let s = load(&format!(
        r#"{{"urls": ["{}"], "index": "idx", "cursor": "n", "snapshot": "none"}}"#,
        f.url()
    ));
    let (g, res) = run(&s, None, 0);
    res.unwrap();
    assert_eq!(sorted(g.ids()), ["d0", "d1", "d2", "d3"]);
}

/// fit's `TestSourceAnswerPastClientBound`: an answer past the client's 64 MiB is asked again for
/// half the documents; a scroll's next page, whose size is fixed, fails and halves the searches
/// after; a search of one document cannot ask for fewer, and fails.
#[test]
fn answer_past_client_bound() {
    let huge = Arc::new(format!(
        r#"{{"pad": "{}"}}"#,
        "x".repeat(DEFAULT_MAX_RESPONSE_BYTES + 1024)
    ));
    let f = FakeSearch::new(false);
    for i in 0..5 {
        f.put(&format!("d{i}"), i, "");
    }
    let big_at = Arc::new(Mutex::new(String::new()));
    let (b, h) = (Arc::clone(&big_at), Arc::clone(&huge));
    f.answer(move |r| {
        let mut b = lock(&b);
        if !b.is_empty() && r.path == *b {
            b.clear();
            return Some((200, h.as_str().to_owned()));
        }
        None
    });
    let set = |p: &str| {
        *lock(&big_at) = p.into();
        f.st().sizes.clear();
    };
    // A point in time's search, its size adapting.
    let s = load(&format!(
        r#"{{"urls": ["{}"], "index": "idx", "page_size": 4}}"#,
        f.url()
    ));
    set("/_search");
    let (g, res) = run(&s, None, 0);
    res.unwrap();
    let sizes = f.st().sizes.clone();
    assert_eq!((g.recs.len(), sizes.first()), (5, Some(&2)), "{sizes:?}");
    // A scroll's next page.
    let s = load(&format!(
        r#"{{"urls": ["{}"], "index": "idx", "page_size": 2}}"#,
        f.url()
    ));
    set("/_search/scroll");
    let chunk = Chunk {
        lo: Some(r#"{"slice":0,"of":1}"#.into()),
        ..Chunk::default()
    };
    let e = s
        .read_chunk(&Ctx::new(), &chunk, None, &mut |_| Ok(()))
        .unwrap_err();
    assert!(e.contains("too large"), "{e}");
    assert_eq!(s.page(), 1);
    // One document at a time already.
    let s = load(&format!(
        r#"{{"urls": ["{}"], "index": "idx", "page_size": 1}}"#,
        f.url()
    ));
    set("/_search");
    let e = err_of(run(&s, None, 0).1);
    assert!(e.contains("too large"), "{e}");
}

/// fit's `TestConnTest`, the source's part: the root endpoint asked each time, and the index
/// counted.
#[test]
fn conn_test() {
    let f = FakeSearch::new(false);
    let s = load(&format!(r#"{{"urls": ["{}"], "index": "idx"}}"#, f.url()));
    let ctx = Ctx::new();
    s.test(&ctx).unwrap();
    f.fail(|r| if r.path == "/" { 401 } else { 0 });
    let e = s.test(&ctx).unwrap_err();
    assert!(e.contains("answered 401"), "refused: {e}");
    for (status, want) in [(404u16, ""), (403, "counting idx: 403")] {
        f.fail(move |r| {
            if r.path.ends_with("/_count") {
                status
            } else {
                0
            }
        });
        let res = s.test(&ctx);
        if want.is_empty() {
            res.unwrap();
        } else {
            let e = res.unwrap_err();
            assert!(e.contains(want), "count {status}: {e}");
        }
    }
}

/// New: the checkpoint is fit's bytes, read back in any case and with members fit's struct does
/// not have; a source's `register` makes the source of its config.
#[test]
fn positions() {
    let p = Position {
        done: false,
        // A keyword cursor, as a search answers it, written as Go writes a raw message.
        cursor: Some(raw(&Json::String("a<b".into()))),
        ids: vec!["x&y".into(), "z".into()],
        past: true,
    };
    let m = p.marshal();
    assert_eq!(
        m,
        r#"{"cursor":"a\u003cb","ids":["x\u0026y","z"],"past":true}"#
    );
    assert_eq!(Position::parse(&m).unwrap(), p);
    assert_eq!(
        Position::parse(r#"{"Done": true, "other": 1}"#).unwrap(),
        Position {
            done: true,
            ..Position::default()
        }
    );
    assert_eq!(
        Position::parse(r#"{"cursor":1794096000123456785,"ids":["a"]}"#)
            .unwrap()
            .marshal(),
        r#"{"cursor":1794096000123456785,"ids":["a"]}"#
    );
    assert!(Position::parse(r#"{"ids": [1]}"#).is_err());
    assert_eq!(Position::default().marshal(), "{}");
    let reg = register(Registry::standard());
    let cfg = akit_config::from_json(
        r#"{"sync": {"state_dir": "x", "pipelines": [{"name": "p", "source": {"module": "elasticsearch", "params": {"urls": ["http://127.0.0.1:1"], "index": "i"}}, "sinks": [{"name": "s", "sink": {"module": "memory"}}]}]}}"#,
        None,
    )
    .unwrap();
    akit_sync::check(cfg.sync.as_ref(), &reg).unwrap();
}
