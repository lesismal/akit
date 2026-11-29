//! fit's `assistant/cluster_test.go` and `levelcap_test.go`: on a manager, the cluster tools read
//! it as the user and the read tools read a member through it, redacted, with no member's
//! credential; the reads end with their waits; the propose tools plan on the manager and add
//! nothing to the conversation's proposal; the level capped by the manager's roles; the cluster's
//! skills run; nothing of a cluster where there is none. Against a stand-in manager whose
//! members' Admin API is the tests' stand-in of akit's.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::too_many_lines
)]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use akit_config::assistant::Level;
use akit_config::value::{Value, parse};

use super::{
    CLUSTER_OP_PROPOSE, Cluster, DRIFT_FIX_PROPOSE, LogQuery, MEMBER_TOOLS, MemberAnswer,
    NO_CLUSTER, ROLLOUT_PROPOSE, masks,
};
use crate::external::{External, ExternalResult, SOURCE_MCP};
use crate::json::Obj;
use crate::registry::Call;
use crate::skills::CLUSTER_SKILLS;
use crate::standin;
use crate::testkit::{Fake, Fx, answer, arr, b, base, calls, s, start, start_with, system, text};
use crate::{Api, ApiAnswer};

/// A member's credential as a manager keeps it, which the stand-in's answers carry where a
/// careless manager would, and no request to a model may.
const MEMBER_SECRET: &str = "pa55-w0rd-of-the-member";

/// A manager as the cluster tools reach it: canned answers, each call recorded with its user, a
/// member's Admin API served by `api`, and refusals for the user "opal", an operator who may
/// not.
struct FakeCluster {
    api: Fake,
    calls: Mutex<Vec<String>>,
    plan: Mutex<String>,
    slow: AtomicBool,
}

const FORBIDDEN: &str = "\"opal\" may not do this: it needs the role admin cluster-wide";

impl FakeCluster {
    fn new() -> Arc<FakeCluster> {
        Arc::new(FakeCluster {
            api: Fake::new(&base()),
            calls: Mutex::default(),
            plan: Mutex::default(),
            slow: AtomicBool::new(false),
        })
    }

    fn record(&self, s: String) {
        self.calls.lock().unwrap().push(s);
    }

    fn called(&self) -> String {
        self.calls.lock().unwrap().join("\n")
    }
}

fn list(v: &[String]) -> String {
    format!("[{}]", v.join(" "))
}

impl Cluster for FakeCluster {
    fn members(
        &self,
        user: &str,
        group: &str,
        selector: &str,
        status: &str,
    ) -> Result<String, String> {
        self.record(format!("members {user} {group} {selector} {status}"));
        Ok(format!(
            r#"{{"members":[{{"name":"m1","status":"up","groups":["edge"],"credentials":{{"password":"{MEMBER_SECRET}"}}}},{{"name":"m2","status":"down"}}],"by_status":{{"up":1,"down":1}}}}"#
        ))
    }

    fn templates(&self, user: &str, name: &str) -> Result<String, String> {
        self.record(format!("templates {user} {name}"));
        if name == "nope" {
            return Err("no template is named \"nope\"".into());
        }
        Ok(r#"{"template":{"name":"api","parts":["routes[api]"]},"config":{"routes":[{"name":"api","api_key":"[secret]"}]}}"#.into())
    }

    fn rollouts(&self, user: &str, id: &str) -> Result<String, String> {
        self.record(format!("rollouts {user} {id}"));
        if id == "bad" {
            return Ok("not json".into());
        }
        Ok(r#"{"rollouts":[{"id":"r1","state":"failed","batches":[{"index":1,"state":"failed"}]}],"operations":[]}"#.into())
    }

    fn metrics(
        &self,
        user: &str,
        group: &str,
        nodes: &[String],
        wait: Duration,
    ) -> Result<String, String> {
        self.record(format!("metrics {user} {group} {}", list(nodes)));
        if self.slow.load(Ordering::SeqCst) {
            // A member that does not answer: the read ends with its wait.
            std::thread::sleep(wait);
            return Ok(r#"{"members":[{"node":"m2","error":{"kind":"timeout"}}]}"#.into());
        }
        Ok(r#"{"members":[{"node":"m1","requests":10}],"by_group":{"edge":{"members":1}}}"#.into())
    }

    fn certs(
        &self,
        user: &str,
        group: &str,
        nodes: &[String],
        within_days: u64,
        _wait: Duration,
    ) -> Result<String, String> {
        self.record(format!(
            "certs {user} {group} {} {within_days}",
            list(nodes)
        ));
        Ok(r#"{"certificates":[{"node":"m1","names":["a.example"],"days_left":3}]}"#.into())
    }

    fn logs(&self, user: &str, q: &LogQuery, _wait: Duration) -> Result<String, String> {
        self.record(format!(
            "logs {user} {} {} {} {} {} {}",
            q.group,
            list(&q.nodes),
            q.logger,
            q.level,
            q.contains,
            q.limit
        ));
        Ok(r#"{"records":[{"node":"m1","seq":3,"level":"error","logger":"server","message":"dial: refused, Authorization: Bearer abcdefghijklmnop1234"}],"nodes":[{"name":"m1","count":1}]}"#.into())
    }

    fn plan_rollout(&self, user: &str, req: &str, _wait: Duration) -> Result<String, String> {
        self.record(format!("plan {user}"));
        req.clone_into(&mut self.plan.lock().unwrap());
        if user == "opal" {
            return Err(FORBIDDEN.into());
        }
        Ok(r##"{"link":"#/cluster/rollout/r9","id":"r9","state":"planned","members":[{"node":"m1","status":"ready","changes":[{"path":"log"}]}]}"##.into())
    }

    fn check_op(&self, user: &str, req: &str) -> Result<String, String> {
        self.record(format!("op {user} {req}"));
        Ok(
            r##"{"op":"reload","members":["m1"],"link":"#/cluster/ops?op=reload&members=m1"}"##
                .into(),
        )
    }

    fn fix_drift(&self, user: &str, nodes: &[String], _wait: Duration) -> Result<String, String> {
        self.record(format!("fix {user} {}", list(nodes)));
        Ok(r##"{"link":"#/cluster/rollout/r10","rollout":{"id":"r10"}}"##.into())
    }

    fn member_call(
        &self,
        user: &str,
        member: &str,
        method: &str,
        path: &str,
        body: Vec<u8>,
        wait: Duration,
    ) -> MemberAnswer {
        self.record(format!("member {user} {member} {method} {path}"));
        let ok = |a: ApiAnswer, note: &str| MemberAnswer {
            answer: Ok(a),
            note: note.to_owned(),
        };
        match member {
            "down" => {
                return MemberAnswer {
                    answer: Err("the member \"down\": unreachable: connection refused".to_owned()),
                    note: String::new(),
                };
            }
            "slow" => {
                std::thread::sleep(wait);
                return MemberAnswer {
                    answer: Err(
                        "the member \"slow\" did not answer in time: deadline exceeded".to_owned(),
                    ),
                    note: String::new(),
                };
            }
            "bare" if path == "/node" => return ok(answer(200, "[]"), ""),
            "bare" => return ok(answer(200, "{}"), ""),
            _ => {}
        }
        if path == "/node" {
            return ok(
                answer(200, r#"{"roles":["llm.hub"],"uptime_seconds":42}"#),
                "",
            );
        }
        let note = if member == "old" {
            "the member's config schema is not this manager's"
        } else {
            ""
        };
        ok(self.api.call(method, path, body), note)
    }
}

/// An assistant on the manager `fc` with the settings `extra` (and `data.send_logs`), the
/// users' levels capped at `cap` when given, whose model answers `turns`.
fn start_cluster(
    extra: &str,
    cap: Option<Level>,
    turns: Vec<standin::Turn>,
) -> (Fx, Arc<FakeCluster>) {
    let fc = FakeCluster::new();
    let c2: Arc<dyn Cluster> = fc.clone();
    let f = start_with(
        &format!(r#", "data": {{"send_logs": true}}{extra}"#),
        turns,
        |o| {
            o.cluster = Some(c2);
            if let Some(l) = cap {
                o.level_cap = Some(Arc::new(move |_: &str| l));
            }
        },
    );
    (f, fc)
}

/// The tool `name` called by `user` (ada when empty) at the user's level, as an outside caller
/// calls it.
fn tool(f: &Fx, user: &str, name: &str, args: &str) -> ExternalResult {
    let user = if user.is_empty() { "ada" } else { user };
    let x = External {
        user: user.to_owned(),
        level: f.a.level(user),
        source: "test".to_owned(),
        ..External::default()
    };
    f.a.call_tool(&x, name, args, None)
}

/// The tools a request to the model offers, sorted.
fn offered(r: &standin::Req) -> Vec<String> {
    let v = r.json().unwrap();
    let mut out: Vec<String> = arr(&v, "tools")
        .iter()
        .filter_map(|t| t.get("function").map(|f| s(f, "name").to_owned()))
        .collect();
    out.sort();
    out
}

fn no_member_secret(f: &Fx) {
    for (i, r) in f.model.requests().iter().enumerate() {
        assert!(
            !String::from_utf8_lossy(&r.body).contains(MEMBER_SECRET),
            "request {i} carries a member's credential"
        );
    }
}

/// fit's `TestClusterToolsRead`: on a manager, the cluster tools read it as the user, and the
/// read tools read a member through it; what reaches the model is redacted, and carries no
/// member's credential.
#[test]
fn cluster_tools_read() {
    let turns = vec![
        calls(&[
            (
                "cluster_members",
                r#"{"group": "edge", "selector": "role=edge", "status": "up"}"#,
            ),
            ("cluster_templates", r#"{"template": "api"}"#),
            ("cluster_rollouts", r#"{"rollout": "r1"}"#),
            ("cluster_metrics", r#"{"group": "edge"}"#),
            ("cluster_certs", r#"{"nodes": ["m1"], "within_days": 30}"#),
            ("config_get", r#"{"member": "m1", "members": ["routes"]}"#),
            ("config_get", r#"{"member": "m1", "format": "conf"}"#),
            ("status_get", r#"{"member": "m1"}"#),
            ("upstream_health", r#"{"member": "old"}"#),
            ("certs_list", r#"{"member": "m1"}"#),
            ("metrics_query", r#"{"member": "old", "name": "requests"}"#),
            ("cache_zones", r#"{"member": "down"}"#),
            ("consistency_check", "{}"),
            ("status_get", r#"{"member": "bare"}"#),
            (
                "cluster_log_tail",
                r#"{"nodes": ["m1"], "level": "warn", "contains": "dial", "limit": 5}"#,
            ),
        ]),
        text("m2 is down."),
    ];
    let (f, fc) = start_cluster("", None, turns);
    let c = f.chat(r#"{"message": "how is the fleet?"}"#);
    assert_eq!(
        c.end().map(|e| s(e, "reason")),
        Some("answer"),
        "{:?}",
        c.err()
    );
    let res = c.of("tool_result");
    assert_eq!(res.len(), 15, "{res:?}");
    let want: [&[&str]; 15] = [
        &[
            r#""name":"m1""#,
            r#""password":"[redacted]""#,
            r#""by_status""#,
        ],
        &[r#""api_key":"[redacted]""#, r#""routes[api]""#],
        &[r#""state":"failed""#],
        &[r#""requests":10"#],
        &[r#""days_left":3"#],
        &[
            r#""member":"m1""#,
            r#""result":{"routes":["#,
            r#""password_hash":"[redacted]""#,
        ],
        &["member m1:\n", "route api {"],
        &[
            r#""member":"m1""#,
            r#""roles":["llm.hub"]"#,
            r#""uptime_seconds":42"#,
            r#""listeners""#,
        ],
        &[
            r#""member":"old""#,
            r#""note":"the member's config schema is not this manager's""#,
            r#""upstreams""#,
        ],
        &[r#""member":"m1""#, r#""certificates""#],
        &[
            r#""member":"old""#,
            r#""note":"the member's config schema is not this manager's""#,
            "akit_requests_total",
        ],
        &[r#"the member "down": unreachable"#],
        &[r#""differences""#],
        &["the answer is not what it should be"],
        &[r#""message":"dial: refused, Authorization: [redacted]"#],
    ];
    for (i, w) in want.iter().enumerate() {
        for x in *w {
            assert!(
                s(res[i], "content").contains(x),
                "{} lacks {x}: {}",
                s(res[i], "name"),
                s(res[i], "content")
            );
        }
    }
    for (i, r) in res.iter().enumerate() {
        assert_eq!(b(r, "error"), i == 11 || i == 13, "{r:?}");
    }
    let got = fc.called();
    for w in [
        "members ada edge role=edge up",
        "templates ada api",
        "rollouts ada r1",
        "metrics ada edge []",
        "certs ada  [m1] 30",
        "member ada m1 GET /config",
        "member ada m1 POST /config/render?format=conf",
        "member ada m1 GET /status",
        "member ada m1 GET /node",
        "member ada old GET /status",
        "member ada down GET /cache",
        "logs ada  [m1]  warn dial 5",
    ] {
        assert!(got.contains(w), "the manager was not asked {w:?}:\n{got}");
    }
    // Without member, the read tool reads this akit: no member is read for it.
    assert_eq!(got.matches("member ada").count(), 11, "{got}");
    f.no_secrets();
    no_member_secret(&f);
    let reqs = f.model_calls();
    let sys = system(&reqs[0]);
    assert!(
        sys.contains("manager of other akits") && sys.contains(ROLLOUT_PROPOSE),
        "{sys}"
    );
    // The Functions page lists the cluster tools, and member on the read tools that read the
    // Admin API.
    let (_, body) = f.get("/api/tools");
    let v = parse(&body).unwrap();
    let tools = arr(&v, "tools");
    let find = |n: &str| tools.iter().find(|t| s(t, "name") == n);
    let takes_member = |n: &str| {
        find(n).is_some_and(|t| {
            t.get("parameters")
                .and_then(|p| p.get("properties"))
                .and_then(|p| p.get("member"))
                .is_some()
        })
    };
    for n in MEMBER_TOOLS {
        if f.a.registry().get(n).is_some() {
            assert!(takes_member(n), "{n} takes no member");
        }
    }
    assert!(!takes_member("log_tail") && !takes_member("schema_describe"));
    assert_eq!(
        find("cluster_members").map(|t| s(t, "group")),
        Some("cluster")
    );
    assert_eq!(find(ROLLOUT_PROPOSE).map(|t| s(t, "group")), Some("change"));
    // The cluster's skills are offered.
    for n in CLUSTER_SKILLS {
        assert!(f.a.enabled_skill(n).is_some(), "no skill {n}");
    }
}

/// fit's `TestClusterReadBounds`: a read across members ends with its wait, and a member's read
/// with its own, whatever the manager does.
#[test]
fn cluster_read_bounds() {
    let (f, fc) = start_cluster("", None, vec![text("-")]);
    f.a.0
        .cluster
        .as_ref()
        .unwrap()
        .set_waits(Duration::from_millis(100), Duration::from_millis(100));
    fc.slow.store(true, Ordering::SeqCst);
    let start = Instant::now();
    let r = tool(&f, "", "cluster_metrics", "{}");
    assert!(
        !r.error
            && r.text.contains(r#""kind":"timeout""#)
            && start.elapsed() < Duration::from_secs(5),
        "{r:?}"
    );
    let r = tool(&f, "", "status_get", r#"{"member": "slow"}"#);
    assert!(
        r.error && r.text.contains("did not answer in time"),
        "{r:?}"
    );
}

/// fit's `TestClusterPropose`: the cluster's propose tools plan a rollout or check an operation
/// on the manager, as the user, and add nothing to the conversation's proposal: Apply never
/// starts them. A secret copied as read goes as the manager's mask; one written is refused.
#[test]
fn cluster_propose() {
    let p1 = r#"{"summary": "Debug logs on edge", "kind": "patch", "group": "edge", "config": {"log": {"level": "debug"},
        "upstreams": [{"name": "api", "health_check": {"headers": {"Authorization": "[redacted]"}}, "tls": {"client_key": "[redacted]"}}]},
        "strategy": {"mode": "canary", "canary": 1}}"#;
    let turns = vec![
        calls(&[
            (ROLLOUT_PROPOSE, p1),
            (
                CLUSTER_OP_PROPOSE,
                r#"{"summary": "Reload them", "op": "reload", "group": "edge", "members": ["m1"], "purge": null}"#,
            ),
            (
                DRIFT_FIX_PROPOSE,
                r#"{"summary": "Fix m1", "nodes": ["m1"]}"#,
            ),
            (
                ROLLOUT_PROPOSE,
                r#"{"summary": "Set a key", "kind": "patch", "nodes": ["m1"], "config": {"log": {"api_key": "s3cret-written"}}}"#,
            ),
            (ROLLOUT_PROPOSE, r#"{"kind": "sync"}"#),
            (
                ROLLOUT_PROPOSE,
                r#"{"summary": "x", "kind": "patch", "config": [1]}"#,
            ),
            (CLUSTER_OP_PROPOSE, r#"{"op": "reload"}"#),
            (DRIFT_FIX_PROPOSE, r#"{"nodes": ["m1"]}"#),
            (
                ROLLOUT_PROPOSE,
                r#"{"summary": "Sync them", "kind": "template", "template": "api", "nodes": ["m1"], "from": "m2", "paths": ["log"], "description": "the api template"}"#,
            ),
            (
                CLUSTER_OP_PROPOSE,
                r#"{"summary": "Purge", "op": "purge", "purge": {"all": true}}"#,
            ),
        ]),
        text("Planned: start it on the Rollouts page."),
    ];
    let (f, fc) = start_cluster(r#", "default_level": "propose""#, None, turns);
    let c = f.chat(r#"{"message": "turn on debug logs on the edge group"}"#);
    assert_eq!(
        c.end().map(|e| s(e, "reason")),
        Some("answer"),
        "{:?}",
        c.err()
    );
    let res = c.of("tool_result");
    assert_eq!(res.len(), 10, "{res:?}");
    for (i, w) in [
        r##""link":"#/cluster/rollout/r9""##,
        r##""link":"#/cluster/ops?op=reload&members=m1""##,
        r##""link":"#/cluster/rollout/r10""##,
        "which the assistant never writes",
        "summary says what the rollout does",
        "config is a JSON object",
        "summary says what the operation does",
        "summary says what the fix does",
        r#""state":"planned""#,
        r#""op":"reload""#,
    ]
    .iter()
    .enumerate()
    {
        assert!(
            s(res[i], "content").contains(w) && b(res[i], "error") == (3..=7).contains(&i),
            "{w}: {:?}",
            res[i]
        );
    }
    assert!(
        c.of("proposal").is_empty(),
        "a cluster tool joined the proposal"
    );
    let (_, v, _) = f.view(&c.conv());
    assert!(v.is_none(), "the conversation has a proposal: {v:?}");
    let plan = fc.plan.lock().unwrap().clone();
    assert!(
        plan.contains(r#""kind":"template""#)
            && plan.contains(r#""description":"the api template""#)
            && plan.contains(r#""from":"m2""#),
        "{plan}"
    );
    let got = fc.called();
    assert!(
        got.matches("plan ada").count() == 2
            && got.contains(r#"op ada {"group":"edge","members":["m1"],"op":"reload"}"#)
            && got.contains("fix ada [m1]")
            && got.contains(r#"op ada {"op":"purge","purge":{"all":true}}"#),
        "{got}"
    );
    for r in f.model_calls() {
        let raw = String::from_utf8_lossy(&r.body);
        // The written secret is in the model's own call, and nowhere else.
        assert!(
            raw.matches("s3cret-written").count() <= 1,
            "a refused secret went somewhere"
        );
    }

    // The first plan's config, as the manager got it: masks for the secrets read, in the order
    // written.
    let (f2, fc2) = start_cluster(r#", "default_level": "propose""#, None, vec![text("-")]);
    let r = tool(
        &f2,
        "",
        ROLLOUT_PROPOSE,
        &p1.replace("Debug logs on edge", "Debug"),
    );
    assert!(
        !r.error && r.link == "#/cluster/rollout/r9" && r.conversation.is_empty(),
        "{r:?}"
    );
    assert_eq!(
        *fc2.plan.lock().unwrap(),
        r#"{"config":{"log":{"level":"debug"},"upstreams":[{"name":"api","health_check":{"headers":{"Authorization":"[secret]"}},"tls":{"client_key":"[secret]"}}]},"description":"Debug","group":"edge","kind":"patch","strategy":{"mode":"canary","canary":1}}"#
    );
    // Over MCP, an operator the manager refuses gets its refusal.
    let x = External {
        user: "opal".to_owned(),
        level: Level::Propose,
        source: SOURCE_MCP.to_owned(),
        token: "t".to_owned(),
        ..External::default()
    };
    let r = f2.a.call_tool(
        &x,
        ROLLOUT_PROPOSE,
        r#"{"summary": "x", "kind": "template", "template": "api", "config": {"routes": []}}"#,
        None,
    );
    assert!(
        r.error && r.text.contains("may not") && r.link.is_empty(),
        "{r:?}"
    );
}

/// fit's `TestClusterLevels`: the assistant's level, capped by the manager's roles, and the
/// roles themselves both bound the cluster tools: a user the roles cap at read has no propose
/// tool, whatever the settings give.
#[test]
fn cluster_levels() {
    let (f, _) = start_cluster(
        r#", "default_level": "apply""#,
        Some(Level::Read),
        vec![
            calls(&[(ROLLOUT_PROPOSE, r#"{"summary": "x", "kind": "sync"}"#)]),
            text("no"),
        ],
    );
    let c = f.chat(r#"{"message": "sync them"}"#);
    let reqs = f.model_calls();
    let got = offered(&reqs[0]);
    assert!(
        !got.iter().any(|t| t == ROLLOUT_PROPOSE) && got.iter().any(|t| t == "cluster_members"),
        "{got:?}"
    );
    let res = c.of("tool_result");
    assert!(
        res.len() == 1
            && b(res[0], "error")
            && s(res[0], "content").contains("no tool rollout_propose you may call"),
        "{res:?}"
    );
    let level = f.a.level("ada");
    assert_eq!(level, Level::Read);
    for t in f.a.external_tools(level) {
        assert!(
            t.level != Level::Propose,
            "{} is offered at {level:?}",
            t.name
        );
    }
}

/// fit's `TestClusterSkillsRun`: each cluster skill, run by `/name` with its first example,
/// offers its tools (narrowed to its own and the user's level), and does its first read against
/// the recorded model; the planners plan.
#[test]
fn cluster_skills_run() {
    let runs: [(&str, Vec<(&str, &str)>); 3] = [
        (
            "fleet-health",
            vec![
                ("cluster_members", "{}"),
                ("cluster_certs", r#"{"within_days": 30}"#),
                ("status_get", r#"{"member": "m1"}"#),
            ],
        ),
        (
            "rollout-planner",
            vec![
                ("cluster_members", r#"{"group": "eu"}"#),
                (
                    ROLLOUT_PROPOSE,
                    r#"{"summary": "Raise the timeout", "kind": "patch", "group": "eu", "config": {"upstreams": [{"name": "api", "timeout": "30s"}]}}"#,
                ),
            ],
        ),
        (
            "cluster-drift",
            vec![
                ("cluster_members", "{}"),
                (
                    DRIFT_FIX_PROPOSE,
                    r#"{"summary": "Fix node-3", "nodes": ["node-3"]}"#,
                ),
            ],
        ),
    ];
    for (name, run) in runs {
        let (f, fc) = start_cluster(
            r#", "default_level": "propose""#,
            None,
            vec![calls(&run), text("Done.")],
        );
        let sk = f.a.enabled_skill(name).unwrap();
        let body = Obj::new()
            .str("message", &format!("/{name} {}", sk.examples[0]))
            .end();
        let c = f.chat(&body);
        assert_eq!(
            c.end().map(|e| s(e, "reason")),
            Some("answer"),
            "{name}: {:?}",
            c.err()
        );
        for r in c.of("tool_result") {
            assert!(
                !b(r, "error"),
                "{name}: {}: {}",
                s(r, "name"),
                s(r, "content")
            );
        }
        let reqs = f.model_calls();
        let sys = system(&reqs[0]);
        assert!(
            sys.contains(&format!("The current skill is {name}")),
            "{sys}"
        );
        let mut want = vec!["ask_user".to_owned()];
        want.extend(sk.tools.iter().cloned());
        want.sort();
        assert_eq!(offered(&reqs[0]), want, "{name}");
        let got = fc.called();
        assert_eq!(got.contains("plan"), name == "rollout-planner", "{got}");
        assert_eq!(got.contains("fix ada"), name == "cluster-drift", "{got}");
        no_member_secret(&f);
    }
}

/// fit's `TestNoCluster`: an akit that manages none has no cluster tools, no member argument,
/// no cluster skills and no word of a cluster in its prompt; the tools made without a manager
/// refuse.
#[test]
fn no_cluster() {
    let f = start("", vec![text("hi")]);
    let c = f.chat(r#"{"message": "hi"}"#);
    assert!(c.end().is_some(), "{:?}", c.err());
    assert!(!system(&f.model_calls()[0]).contains("manager of other akits"));
    assert!(f.a.registry().get("cluster_members").is_none());
    assert!(
        !f.a.registry()
            .get("config_get")
            .unwrap()
            .parameters
            .contains("\"member\"")
    );
    for n in CLUSTER_SKILLS {
        assert!(f.a.enabled_skill(n).is_none(), "the skill {n}");
    }
    let settings = f.a.settings();
    for t in super::tools() {
        let call = Call {
            a: &f.a,
            args: Value::Object(Vec::new()),
            user: "ada",
            settings: &settings,
            conv: "",
            expired: None,
            chat: None,
            on_proposal: None,
        };
        let r = (t.run.unwrap())(&call);
        assert!(matches!(&r, Err(e) if e == NO_CLUSTER), "{}: {r:?}", t.name);
    }
    assert!(f.a.member_api("GET", "/status", Vec::new()).is_err());
}

/// fit's `TestClusterToolArgs`: what the cluster tools refuse before asking the manager.
#[test]
fn cluster_tool_args() {
    let (f, fc) = start_cluster(r#", "default_level": "propose""#, None, vec![text("-")]);
    for (t, args, err) in [
        (
            "cluster_members",
            r#"{"group": 1}"#,
            "not what the tool takes",
        ),
        (
            "cluster_templates",
            r#"{"template": 1}"#,
            "not what the tool takes",
        ),
        (
            "cluster_templates",
            r#"{"template": "nope"}"#,
            "no template",
        ),
        (
            "cluster_rollouts",
            r#"{"rollout": 1}"#,
            "not what the tool takes",
        ),
        (
            "cluster_rollouts",
            r#"{"rollout": "bad"}"#,
            "the manager's answer is not JSON",
        ),
        (
            "cluster_metrics",
            r#"{"nodes": "m1"}"#,
            "not what the tool takes",
        ),
        (
            "cluster_certs",
            r#"{"within_days": "x"}"#,
            "not what the tool takes",
        ),
        (
            "cluster_log_tail",
            r#"{"limit": "x"}"#,
            "not what the tool takes",
        ),
        (ROLLOUT_PROPOSE, r#"{"kind": 1}"#, "not what the tool takes"),
        (
            ROLLOUT_PROPOSE,
            r#"{"summary": "x", "kind": "patch", "config": {"log": {"x_token": 7}}}"#,
            "never writes",
        ),
        (
            CLUSTER_OP_PROPOSE,
            r#"{"op": 1}"#,
            "not what the tool takes",
        ),
        (
            DRIFT_FIX_PROPOSE,
            r#"{"nodes": "m1"}"#,
            "not what the tool takes",
        ),
        (
            "config_get",
            r#"{"member": "m1", "source": "nope"}"#,
            "source is base or effective",
        ),
        ("config_get", r#"{"member": 1}"#, "member is not a string"),
    ] {
        let r = tool(&f, "", t, args);
        assert!(r.error && r.text.contains(err), "{t} {args}: {r:?}");
    }
    assert!(!fc.called().contains("plan"), "{}", fc.called());
    assert!(masks(&parse("[1]").unwrap()).is_err());
    assert!(masks(&parse(r#""x""#).unwrap()).is_err());
    // A call given up on plans nothing.
    let gone = AtomicBool::new(true);
    let settings = f.a.settings();
    for name in [ROLLOUT_PROPOSE, DRIFT_FIX_PROPOSE] {
        let call = Call {
            a: &f.a,
            args: parse(r#"{"summary": "x", "kind": "sync", "nodes": ["m1"]}"#).unwrap(),
            user: "ada",
            settings: &settings,
            conv: "",
            expired: Some(&gone),
            chat: None,
            on_proposal: None,
        };
        let r = (f.a.registry().get(name).unwrap().run.unwrap())(&call);
        assert!(
            matches!(&r, Err(e) if e.contains("given up")),
            "{name}: {r:?}"
        );
    }
    assert!(!fc.called().contains("plan") && !fc.called().contains("fix"));
}

/// fit's `TestLevelCap`: a user's level is the settings' bounded by the cap, as a manager's
/// roles bound it.
#[test]
fn level_cap() {
    let f = start_with(
        r#", "default_level": "propose", "users": [{"username": "ada", "level": "read"}]"#,
        vec![text("-")],
        |o| {
            o.level_cap = Some(Arc::new(|u: &str| {
                if u == "bob" {
                    Level::Read
                } else {
                    Level::Apply
                }
            }));
        },
    );
    for (user, want) in [
        ("ada", Level::Read),
        ("bob", Level::Read),
        ("cy", Level::Propose),
    ] {
        assert_eq!(f.a.level(user), want, "{user}");
    }
    let g = start(r#", "default_level": "propose""#, vec![text("-")]);
    assert_eq!(g.a.level("cy"), Level::Propose);
}
