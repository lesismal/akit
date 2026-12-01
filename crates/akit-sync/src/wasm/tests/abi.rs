//! fit's `plugin/wasm/syncabi_test.go` and `syncbinary_test.go`, ported: the sync ABI as
//! plugins a compiler would not build use it, modules of the tests' own that call the host
//! functions with what they like.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use akit_plugin::encode::{
    BLOCK_EMPTY, Func, Import, Module, OP_BR, OP_CALL, OP_DROP, OP_END, OP_LOCAL_GET, OP_LOOP,
    OP_UNREACHABLE, i32_const,
};

use super::support::{Server, T, engine, js, records, with_form};
use crate::binary::{append_record, append_uvarint};
use crate::wasm::host::Call;
use crate::wasm::pool::{Opts, SyncPool, compile};
use crate::wasm::{
    EXPORT_DECODE, EXPORT_ENCODE, EXPORT_FORM, EXPORT_POLL, EXPORT_TRANSFORM, EXPORT_WRITE,
    FORM_BINARY, FORM_JSON, HOST_MODULE, MAX_CHECKPOINT, MAX_LOGS, SYNC_FAILED, SYNC_MODULE,
    SYNC_OK, WasmCodec, WasmSink, WasmSource, WasmTransform,
};
use crate::{BatchTransform, Codec, Ctx, Record, Run, Sink, Source, Stopped, Transform};

// The imports of every module `abi_module` makes, by index.
const IMP_INPUT: u32 = 0;
const IMP_RECORD_EMIT: u32 = 1;
const IMP_FAIL: u32 = 2;
const IMP_OUTPUT: u32 = 3;
const IMP_CHECKPOINT: u32 = 4;
const IMP_HTTP_REQUEST: u32 = 5;
const IMP_HTTP_RESPONSE: u32 = 6;
const IMP_HTTP_HEADER: u32 = 7;
const IMP_SLEEP: u32 = 8;
const IMP_LOG: u32 = 9;

fn abi_imports() -> Vec<Import> {
    [
        (SYNC_MODULE, "input", 2, 1),
        (SYNC_MODULE, "record_emit", 3, 0),
        (SYNC_MODULE, "fail", 3, 0),
        (SYNC_MODULE, "output", 2, 0),
        (SYNC_MODULE, "checkpoint", 2, 0),
        (SYNC_MODULE, "http_request", 2, 1),
        (SYNC_MODULE, "http_response", 3, 1),
        (SYNC_MODULE, "http_header", 4, 1),
        (SYNC_MODULE, "sleep", 1, 0),
        (HOST_MODULE, "log", 3, 0),
    ]
    .iter()
    .map(|(m, n, p, r)| Import::new(m, n, *p, *r))
    .collect()
}

/// The instructions that call import `f` with `args`.
fn call(f: u32, args: &[i32]) -> Vec<u8> {
    let mut b = Vec::new();
    for a in args {
        b.extend(i32_const(*a));
    }
    b.push(OP_CALL);
    b.push(u8::try_from(f).unwrap());
    b
}

fn cat(parts: &[&[u8]]) -> Vec<u8> {
    parts.concat()
}

fn i32c(v: u32) -> Vec<u8> {
    i32_const(v as i32)
}

/// A module's strings, laid out in its memory from offset 16.
#[derive(Default)]
struct Data {
    segs: Vec<(u32, Vec<u8>)>,
    next: u32,
}

impl Data {
    /// Places `s`, and returns its offset and length.
    fn str(&mut self, s: &str) -> (i32, i32) {
        if self.next == 0 {
            self.next = 16;
        }
        let off = self.next;
        self.segs.push((off, s.as_bytes().to_vec()));
        self.next += s.len() as u32 + 16;
        (off as i32, s.len() as i32)
    }
}

/// A plugin of one page of memory holding `d`'s strings, whose export runs `body` (which leaves
/// its status), and whose `_initialize` runs `init`, when it is set.
fn abi_module(export: &str, d: &Data, body: Vec<u8>, init: Option<Vec<u8>>) -> Vec<u8> {
    let mut m = Module {
        imports: abi_imports(),
        funcs: vec![Func::export(export, 1, 1, body)],
        pages: 1,
        data: d.segs.clone(),
    };
    if let Some(init) = init {
        m.funcs.push(Func::export("_initialize", 0, 0, init));
    }
    m.encode()
}

/// The options of the tests' pools: `export`, one instance, generous bounds.
fn opts(export: &'static str) -> Opts {
    let mut o = Opts::new("plugin.wasm", "", export);
    o.timeout = Duration::from_secs(20);
    o.max_memory = 64 << 20;
    o.max_output = 1 << 20;
    o
}

fn pool(code: &[u8], o: &Opts) -> Result<SyncPool, String> {
    SyncPool::start_module(o, compile(code)?)
}

const ABI_RECORD: &str = r#"{"namespace":"abi","op":"insert","key":{"map":{"id":{"int":1}}}}"#;

/// fit's `TestSyncABIMisuse`: each misuse of a host function fails the call with what it did
/// wrong, and the next call, on an instance made again, runs.
#[test]
fn sync_abi_misuse() {
    type Body = fn(&mut Data) -> Vec<u8>;
    let allow = |o: &mut Opts| o.allow = Some(vec!["example.com".into()]);
    let cases: Vec<(&str, Body, usize, &str, fn(&mut Opts), String)> = vec![
        (
            "input outside memory",
            |_| cat(&[&call(IMP_INPUT, &[-256, 100]), &[OP_DROP]]),
            0,
            "abc",
            |_| {},
            "a buffer outside the plugin's memory".into(),
        ),
        (
            "output past max_output_bytes",
            |_| call(IMP_OUTPUT, &[0, 10]),
            0,
            "",
            |o| o.max_output = 4,
            "more than max_output_bytes (4)".into(),
        ),
        (
            "output outside memory",
            |_| call(IMP_OUTPUT, &[-256, 10]),
            0,
            "",
            |_| {},
            "a string outside the plugin's memory".into(),
        ),
        (
            "emit going back",
            |d| {
                let (off, n) = d.str(ABI_RECORD);
                cat(&[
                    &call(IMP_RECORD_EMIT, &[1, off, n]),
                    &call(IMP_RECORD_EMIT, &[0, off, n]),
                ])
            },
            2,
            "",
            |_| {},
            "record_emit went back, to record 0".into(),
        ),
        (
            "emit of no record",
            |d| {
                let (off, n) = d.str(r#"{"op":"#);
                call(IMP_RECORD_EMIT, &[0, off, n])
            },
            1,
            "",
            |_| {},
            "record_emit: ".into(),
        ),
        (
            "fail out of range",
            |d| {
                let (off, n) = d.str("no");
                call(IMP_FAIL, &[5, off, n])
            },
            1,
            "",
            |_| {},
            "fail names record 5 of 1".into(),
        ),
        (
            "more fails than records",
            |d| {
                let (off, n) = d.str("no");
                cat(&[&call(IMP_FAIL, &[0, off, n]), &call(IMP_FAIL, &[0, off, n])])
            },
            1,
            "",
            |_| {},
            "more fails than records".into(),
        ),
        (
            "checkpoint too long",
            |_| call(IMP_CHECKPOINT, &[0, MAX_CHECKPOINT as i32 + 1]),
            0,
            "",
            |_| {},
            "a checkpoint longer than 64 KiB".into(),
        ),
        (
            "checkpoint not JSON",
            |d| {
                let (off, n) = d.str(r#"{"after":"#);
                call(IMP_CHECKPOINT, &[off, n])
            },
            0,
            "",
            |_| {},
            "a checkpoint that is not JSON".into(),
        ),
        (
            "request not JSON",
            |d| {
                let (off, n) = d.str("GET /");
                cat(&[&call(IMP_HTTP_REQUEST, &[off, n]), &[OP_DROP]])
            },
            0,
            "",
            allow,
            "http_request: ".into(),
        ),
        (
            "request not http",
            |d| {
                let (off, n) = d.str(r#"{"url":"ftp://example.com/x"}"#);
                cat(&[&call(IMP_HTTP_REQUEST, &[off, n]), &[OP_DROP]])
            },
            0,
            "",
            allow,
            r#""ftp://example.com/x" is not an http or https URL"#.into(),
        ),
        (
            "sleep in a transform",
            |_| call(IMP_SLEEP, &[1]),
            0,
            "",
            |_| {},
            "only a source's or a sink's plugin may sleep".into(),
        ),
        (
            "header in a transform",
            |d| {
                let (off, n) = d.str("x");
                cat(&[&call(IMP_HTTP_HEADER, &[off, n, 0, 0]), &[OP_DROP]])
            },
            0,
            "",
            |_| {},
            "only a source's or a sink's plugin may make HTTP requests".into(),
        ),
    ];
    for (name, body, n, input, tweak, want) in cases {
        let mut d = Data::default();
        let body = cat(&[&body(&mut d), &i32c(SYNC_OK)]);
        let mut o = opts(EXPORT_TRANSFORM);
        tweak(&mut o);
        let p = pool(&abi_module(EXPORT_TRANSFORM, &d, body, None), &o).unwrap();
        for again in [false, true] {
            let (r, _) = p.call(Call::new(input.as_bytes().to_vec(), n), None);
            let e = r.unwrap_err();
            assert!(
                e.contains(&want),
                "{name} (again {again}): {e}, want {want:?}"
            );
        }
    }
}

/// fit's `TestSyncABIOutsideACall`: a sync host function called while the plugin starts,
/// outside any call, fails it, and a plugin that is not one or that traps as it starts is not
/// loaded.
#[test]
fn sync_abi_outside_a_call() {
    let o = opts(EXPORT_TRANSFORM);
    let init = cat(&[&call(IMP_INPUT, &[0, 0]), &[OP_DROP]]);
    let d = Data::default();
    let e = pool(&abi_module(EXPORT_TRANSFORM, &d, i32c(0), Some(init)), &o).unwrap_err();
    assert!(e.contains("outside a sync call"), "{e}");
    let e = pool(
        &abi_module(EXPORT_TRANSFORM, &d, i32c(0), Some(vec![OP_UNREACHABLE])),
        &o,
    )
    .unwrap_err();
    assert!(e.contains("unreachable"), "{e}");
    let e = pool(b"\0asm but not really", &o).unwrap_err();
    assert!(e.contains("compiling the plugin"), "{e}");
}

/// fit's `TestSyncABIWithoutEngine`: a connector run without an engine has no HTTP client: its
/// request fails, and says why, and there is no response nor field.
#[test]
fn sync_abi_without_engine() {
    const WHY: &str = "no HTTP client: the pipeline runs without an engine";
    let mut d = Data::default();
    let (req, req_n) = d.str(r#"{"url":"http://example.com/"}"#);
    let (name, name_n) = d.str("Content-Type");
    let request = cat(&[&call(IMP_HTTP_REQUEST, &[req, req_n]), &[OP_DROP]]);
    let mut o = opts(EXPORT_WRITE);
    o.allow = Some(vec!["example.com".into()]);
    for (what, body, want, out) in [
        (
            "status",
            call(IMP_HTTP_REQUEST, &[req, req_n]),
            u32::MAX,
            "",
        ),
        (
            "error",
            cat(&[
                &request,
                &call(IMP_HTTP_RESPONSE, &[1, 4096, 256]),
                &call(IMP_OUTPUT, &[4096, WHY.len() as i32]),
            ]),
            WHY.len() as u32,
            WHY,
        ),
        (
            "body",
            cat(&[&request, &call(IMP_HTTP_RESPONSE, &[0, 4096, 256])]),
            u32::MAX,
            "",
        ),
        (
            "field",
            cat(&[&request, &call(IMP_HTTP_HEADER, &[name, name_n, 4096, 256])]),
            u32::MAX,
            "",
        ),
        (
            "no part",
            cat(&[&request, &call(IMP_HTTP_RESPONSE, &[7, 4096, 256])]),
            u32::MAX,
            "",
        ),
    ] {
        let p = pool(&abi_module(EXPORT_WRITE, &d, body, None), &o).unwrap();
        let (r, c) = p.call(Call::default(), None);
        assert_eq!(r, Ok(want), "{what}");
        assert_eq!(String::from_utf8_lossy(&c.output), out, "{what}");
    }
}

/// fit's `TestSyncABIHTTP`: a connector's request through the engine's client: a response's
/// field read back, a request it cannot make, and one to a host that is not there, which says
/// why.
#[test]
fn sync_abi_http() {
    let srv = Server::new(|_| {
        (
            200,
            vec![("X-Akit".into(), "yes".into())],
            b"hello".to_vec(),
        )
    });
    let gone = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        format!("http://{}/", l.local_addr().unwrap())
    };
    let mut o = opts(EXPORT_WRITE);
    o.allow = Some(vec!["127.0.0.1".into()]);
    o.engine = Some(engine());
    o.max_response = 1 << 20;

    let mut d = Data::default();
    let (req, req_n) = d.str(&format!(r#"{{"url":{:?}}}"#, srv.url("/x")));
    let (name, name_n) = d.str("x-akit");
    let body = cat(&[
        &call(IMP_HTTP_REQUEST, &[req, req_n]),
        &[OP_DROP],
        &call(IMP_HTTP_HEADER, &[name, name_n, 4096, 256]),
        &call(IMP_OUTPUT, &[4096, 3]),
        &[OP_DROP],
        &call(IMP_HTTP_RESPONSE, &[0, 8192, 256]),
        &call(IMP_OUTPUT, &[8192, 5]),
    ]);
    let p = pool(&abi_module(EXPORT_WRITE, &d, body, None), &o).unwrap();
    let (r, c) = p.call(Call::default(), None);
    assert_eq!(r, Ok(5));
    assert_eq!(String::from_utf8_lossy(&c.output), "yeshello");

    let mut d = Data::default();
    let (req, req_n) = d.str(&format!(
        r#"{{"method":"BAD METHOD","url":{:?}}}"#,
        srv.url("/")
    ));
    let p = pool(
        &abi_module(
            EXPORT_WRITE,
            &d,
            call(IMP_HTTP_REQUEST, &[req, req_n]),
            None,
        ),
        &o,
    )
    .unwrap();
    let e = p.call(Call::default(), None).0.unwrap_err();
    assert!(e.contains("invalid method"), "{e}");

    let mut d = Data::default();
    let (req, req_n) = d.str(&format!(r#"{{"url":{gone:?}}}"#));
    let body = cat(&[
        &call(IMP_HTTP_REQUEST, &[req, req_n]),
        &[OP_DROP],
        &call(IMP_HTTP_RESPONSE, &[1, 4096, 0]),
    ]);
    let p = pool(&abi_module(EXPORT_WRITE, &d, body, None), &o).unwrap();
    // The export returns the error's length, from http_response.
    let (r, c) = p.call(Call::default(), None);
    let err = c.http_err.unwrap_or_default();
    assert!(!err.is_empty(), "{r:?}");
    assert_eq!(r, Ok(err.len() as u32), "{err}");
}

/// fit's `TestSyncABISleepAndLog`: a connector sleeps and logs within its call, and a plugin's
/// lines past `MAX_LOGS` a second are dropped.
#[test]
fn sync_abi_sleep_and_log() {
    let mut d = Data::default();
    let (msg, msg_n) = d.str("a line of the plugin's");
    let body = cat(&[
        &call(IMP_SLEEP, &[1]),
        &call(IMP_LOG, &[8, msg, msg_n]),
        &i32c(SYNC_OK),
    ]);
    let mut o = opts(EXPORT_WRITE);
    o.allow = Some(vec!["example.com".into()]);
    let p = pool(&abi_module(EXPORT_WRITE, &d, body, None), &o).unwrap();
    assert_eq!(p.call(Call::default(), None).0, Ok(SYNC_OK));
    assert_eq!(p.shared.logs().1, 1);
    p.shared.set_logs(MAX_LOGS);
    assert_eq!(p.call(Call::default(), None).0, Ok(SYNC_OK));
    // One past the bound, unless the second turned and the count began again.
    let n = p.shared.logs().1;
    assert!(n == MAX_LOGS + 1 || n == 1, "{n} lines");
}

/// fit's `TestSyncABICancel`: a call waiting for an instance, or running, stops when its
/// context ends, with the pipeline's stop.
#[test]
fn sync_abi_cancel() {
    let spin = cat(&[&[OP_LOOP, BLOCK_EMPTY, OP_BR, 0, OP_END], &i32c(SYNC_OK)]);
    let p = pool(
        &abi_module(EXPORT_WRITE, &Data::default(), spin, None),
        &opts(EXPORT_WRITE),
    )
    .unwrap();
    let ctx = Ctx::new();
    ctx.cancel();
    let started = std::time::Instant::now();
    assert_eq!(
        p.call(Call::default(), Some(&ctx)).0,
        Err(Stopped.to_string())
    );
    let ctx = Ctx::new();
    let c = ctx.clone();
    let t = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(20));
        c.cancel();
    });
    assert_eq!(
        p.call(Call::default(), Some(&ctx)).0,
        Err(Stopped.to_string())
    );
    t.join().unwrap();
    assert!(started.elapsed() < T, "the calls did not stop");
    // The plugin spins to its 20 s timeout unless stopped: each call stopped frees its instance
    // at once (akio's A327), taken out of its queue unrun or its run interrupted.
    let until = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        let s = p.stats();
        if s.running == 0 && s.queued == 0 && s.traps.interrupted + s.withdrawn == 2 {
            assert_eq!(s.traps.deadline, 0);
            break;
        }
        assert!(
            std::time::Instant::now() < until,
            "the stopped calls still hold their instances: {s:?}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// fit's `TestSyncABIModules`: what the sync modules make of a plugin's status, failures and
/// records.
#[test]
fn sync_abi_modules() {
    let ctx = Ctx::new();
    let w = opts(EXPORT_WRITE);
    // A sink's failures: the earliest record named, else the status.
    let mut d = Data::default();
    let (no, no_n) = d.str("refused");
    let body = cat(&[
        &call(IMP_FAIL, &[2, no, no_n]),
        &call(IMP_FAIL, &[0, no, no_n]),
        &i32c(SYNC_FAILED),
    ]);
    let s = WasmSink::of(pool(&abi_module(EXPORT_WRITE, &d, body, None), &w).unwrap());
    let e = s.write(&ctx, &records(0, 3)).unwrap_err();
    assert_eq!(e.index, Some(0));
    assert_eq!(e.error, "wasm sink: refused");
    let s = WasmSink::of(
        pool(
            &abi_module(EXPORT_WRITE, &Data::default(), i32c(SYNC_FAILED), None),
            &w,
        )
        .unwrap(),
    );
    let e = s.write(&ctx, &records(0, 2)).unwrap_err();
    assert_eq!(e.index, None);
    assert_eq!(e.error, "wasm sink: the plugin returned 2");

    // A transform's status fails each record of its call; a record it emits goes to apply's
    // emit.
    let t = opts(EXPORT_TRANSFORM);
    let mut tr = WasmTransform::of(
        pool(
            &abi_module(EXPORT_TRANSFORM, &Data::default(), i32c(SYNC_FAILED), None),
            &t,
        )
        .unwrap(),
        2,
    );
    let mut fails = Vec::new();
    tr.apply_batch(
        &records(0, 3),
        &mut |_, _| panic!("emitted"),
        &mut |i, e| {
            if e == "the plugin returned 2" {
                fails.push(i);
            }
        },
    )
    .unwrap();
    assert_eq!(fails, [0, 1, 2]);
    let mut d = Data::default();
    let (rec, rec_n) = d.str(ABI_RECORD);
    let body = cat(&[&call(IMP_RECORD_EMIT, &[0, rec, rec_n]), &i32c(SYNC_OK)]);
    let mut tr = WasmTransform::of(
        pool(&abi_module(EXPORT_TRANSFORM, &d, body, None), &t).unwrap(),
        1,
    );
    let mut got = Vec::new();
    tr.apply(records(0, 1).remove(0), &mut |r| {
        got.push(r.namespace.clone());
    })
    .unwrap();
    assert_eq!(got, ["abi"]);

    // A codec without an export says so; one whose encode traps fails.
    let none = WasmCodec::of(None, None);
    let e = none.decode(b"x", &mut |_| {}).unwrap_err();
    assert!(e.contains(EXPORT_DECODE), "{e}");
    let mut b = b"#".to_vec();
    let e = none.encode(&mut b, &records(0, 1)).unwrap_err();
    assert!(e.contains(EXPORT_ENCODE), "{e}");
    assert_eq!(b, b"#");
    let c = WasmCodec::of(
        None,
        Some(
            pool(
                &abi_module(EXPORT_ENCODE, &Data::default(), vec![OP_UNREACHABLE], None),
                &opts(EXPORT_ENCODE),
            )
            .unwrap(),
        ),
    );
    let e = c.encode(&mut b, &records(0, 1)).unwrap_err();
    assert!(e.starts_with("wasm codec: "), "{e}");
    assert_eq!(b, b"#");
}

/// fit's `TestSyncABIUnwritableBatch`: a batch that cannot be written as JSON, for a plugin that
/// takes it so, fails as a whole before any call: a transform's every record, a sink's write and
/// a codec's encode.
#[test]
fn sync_abi_unwritable_batch() {
    let mut bad: Vec<Record> = records(0, 2).iter().map(|r| (**r).clone()).collect();
    bad[1].position = Some("not JSON".into());
    let bad: Vec<Arc<Record>> = bad.into_iter().map(Arc::new).collect();
    let trap = || vec![OP_UNREACHABLE];
    let mut tr = WasmTransform::of(
        pool(
            &abi_module(EXPORT_TRANSFORM, &Data::default(), trap(), None),
            &opts(EXPORT_TRANSFORM),
        )
        .unwrap(),
        8,
    );
    let mut fails = Vec::new();
    tr.apply_batch(&bad, &mut |_, _| panic!("emitted"), &mut |i, e| {
        if e.contains("record 1: position: ") {
            fails.push(i);
        }
    })
    .unwrap();
    assert_eq!(fails, [0, 1]);
    let s = WasmSink::of(
        pool(
            &abi_module(EXPORT_WRITE, &Data::default(), trap(), None),
            &opts(EXPORT_WRITE),
        )
        .unwrap(),
    );
    let e = s.write(&Ctx::new(), &bad).unwrap_err();
    assert!(e.error.contains("record 1: position: "), "{e}");
    let c = WasmCodec::of(
        None,
        Some(
            pool(
                &abi_module(EXPORT_ENCODE, &Data::default(), trap(), None),
                &opts(EXPORT_ENCODE),
            )
            .unwrap(),
        ),
    );
    let mut b = b"#".to_vec();
    let e = c.encode(&mut b, &bad).unwrap_err();
    assert!(e.contains("record 1: position: "), "{e}");
    assert_eq!(b, b"#");
}

/// fit's `TestSyncABISource`: a source plugin's failures end its run, a refused record ends it
/// with emit's error, and one with nothing to give waits `poll_interval`, until its context ends.
#[test]
fn sync_abi_source() {
    let src = |body: Vec<u8>, d: &Data| {
        let mut o = opts(EXPORT_POLL);
        o.allow = Some(Vec::new());
        WasmSource::of(
            pool(&abi_module(EXPORT_POLL, d, body, None), &o).unwrap(),
            Duration::from_secs(3600),
        )
    };
    let ok = |_: Record| Ok(());
    fn run<'a>(emit: &'a (dyn Fn(Record) -> Result<(), Stopped> + Sync)) -> Run<'a> {
        Run::new(None, false, "p", emit)
    }
    let ctx = Ctx::new();
    let e = src(vec![OP_UNREACHABLE], &Data::default())
        .run(&ctx, &run(&ok))
        .unwrap_err();
    assert!(
        e.starts_with("wasm source: ") && e.contains("unreachable"),
        "{e}"
    );
    let mut d = Data::default();
    let (boom, boom_n) = d.str("the API is down");
    let e = src(
        cat(&[&call(IMP_FAIL, &[-1, boom, boom_n]), &i32c(SYNC_FAILED)]),
        &d,
    )
    .run(&ctx, &run(&ok))
    .unwrap_err();
    assert_eq!(e, "wasm source: the API is down");
    let mut d = Data::default();
    let (rec, rec_n) = d.str(ABI_RECORD);
    let refuse = |r: Record| {
        assert_eq!(r.source, "wasm");
        Err(Stopped)
    };
    let e = src(
        cat(&[&call(IMP_RECORD_EMIT, &[0, rec, rec_n]), &i32c(SYNC_OK)]),
        &d,
    )
    .run(&ctx, &run(&refuse))
    .unwrap_err();
    assert_eq!(e, Stopped.to_string());
    // Nothing to give: it waits poll_interval, an hour, until its context ends.
    let s = src(i32c(SYNC_OK), &Data::default());
    let ctx = Ctx::new();
    let c = ctx.clone();
    let t = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(20));
        c.cancel();
    });
    let started = std::time::Instant::now();
    assert_eq!(s.run(&ctx, &run(&ok)), Err(Stopped.to_string()));
    assert!(started.elapsed() < T);
    t.join().unwrap();
}

/// fit's `echoCodec`: a codec plugin whose decode hands the bytes it is given back to
/// `records_emit`, as records in the binary form, and whose `akit_sync_form` has `form` as its
/// body.
fn echo_codec(form: Option<Vec<u8>>) -> Vec<u8> {
    let mut m = Module {
        imports: vec![
            Import::new(SYNC_MODULE, "input", 2, 1),
            Import::new(SYNC_MODULE, "records_emit", 2, 0),
        ],
        funcs: vec![Func::export(
            EXPORT_DECODE,
            1,
            1,
            cat(&[
                &i32_const(0),
                &[OP_LOCAL_GET, 0, OP_CALL, 0, OP_DROP],
                &i32_const(0),
                &[OP_LOCAL_GET, 0, OP_CALL, 1],
                &i32c(SYNC_OK),
            ]),
        )],
        pages: 1,
        data: Vec::new(),
    };
    if let Some(form) = form {
        m.funcs.push(Func::export(EXPORT_FORM, 1, 1, form));
    }
    m.encode()
}

fn take_offered() -> Vec<u8> {
    vec![OP_LOCAL_GET, 0]
}

fn emitted(index: u64, r: &Record) -> Vec<u8> {
    let mut b = Vec::new();
    append_uvarint(&mut b, index);
    append_record(&mut b, r);
    b
}

/// fit's `TestSyncBinaryEmit`: `records_emit` reads the records of the binary form a plugin
/// hands back, each after its index, and refuses what is not.
#[test]
fn sync_binary_emit() {
    let decode = |code: &[u8]| WasmCodec::of(Some(pool(code, &opts(EXPORT_DECODE)).unwrap()), None);
    let c = decode(&echo_codec(Some(take_offered())));
    assert_eq!(c.decode_form(), Some(FORM_BINARY));
    let rec = records(3, 4).remove(0);
    let mut got = Vec::new();
    c.decode(&emitted(0, &rec), &mut |r| got.push(r)).unwrap();
    assert_eq!(got.len(), 1);
    assert_eq!(js(&got[0]), js(&rec));
    c.decode(b"", &mut |_| panic!("a record of nothing"))
        .unwrap();
    let mut twice = emitted(0, &rec);
    twice.extend_from_slice(&emitted(0, &rec)[..3]);
    for (bad, want) in [
        (emitted(1, &rec), "records_emit names record 1 of 1"),
        (
            emitted(0, &rec)[..20].to_vec(),
            "records_emit: record 0: binary records cut short",
        ),
        (vec![0x80], "records_emit: binary records cut short"),
        (twice, "cut short"),
    ] {
        let e = c.decode(&bad, &mut |_| {}).unwrap_err();
        assert!(e.contains(want), "{bad:x?}: {e}, want {want:?}");
    }
    // Offered nothing, the plugin's records are JSON.
    let c = with_form(FORM_JSON, || decode(&echo_codec(Some(take_offered()))));
    assert_eq!(c.decode_form(), Some(FORM_JSON));
    // Neither does a plugin that exports no akit_sync_form.
    assert_eq!(decode(&echo_codec(None)).decode_form(), Some(FORM_JSON));
}

/// fit's `TestSyncFormNegotiation`: a plugin's `akit_sync_form` must take a form offered, alike
/// in every instance.
#[test]
fn sync_form_negotiation() {
    for (form, want) in [
        (
            i32_const(7),
            "akit_sync_form took a form akit did not offer",
        ),
        (
            vec![OP_UNREACHABLE],
            "akit_sync_form: wasm trap: unreachable",
        ),
    ] {
        let e = pool(&echo_codec(Some(form)), &opts(EXPORT_DECODE)).unwrap_err();
        assert!(e.contains(want), "{e}, want {want:?}");
    }
    // Every instance takes the form the first took: one made again after a failed call that
    // takes JSON, offered it, where the first took the binary form, fails. akio-wasm's pool then
    // fails as a whole, after its start attempts, where fit's goes on (see the progress log).
    let p = pool(&echo_codec(Some(take_offered())), &opts(EXPORT_DECODE)).unwrap();
    assert_eq!(p.form, FORM_BINARY);
    p.shared.offer.store(FORM_JSON, Ordering::Release);
    let (r, _) = p.call(Call::new(vec![0x80], 1), None);
    assert!(r.unwrap_err().contains("cut short"));
    let (r, _) = p.call(Call::new(Vec::new(), 1), None);
    let e = r.unwrap_err();
    assert!(e.contains("another record form"), "{e}");
}
