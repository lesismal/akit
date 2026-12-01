//! The sync benchmark's harness (I200, bench/sync): akit's config for each scenario of fit's sync
//! benchmark is one akit takes, with the passwords fit's run.sh gives its movers, and the
//! scenarios overlay.sh puts akit among are those it has a config for. The harness itself runs
//! only on the benchmark host (rules 23 and 30); this keeps its configs from going stale.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// How long one `akit validate` may take before the test fails (rules.md 31).
const COMMAND_TIMEOUT: Duration = Duration::from_secs(60);

fn sync_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../bench/sync")
}

/// The scenarios with a config in bench/sync/configs/akit.
fn configs() -> BTreeSet<String> {
    fs::read_dir(sync_dir().join("configs/akit"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter_map(|n| n.strip_suffix(".conf").map(str::to_owned))
        .collect()
}

#[test]
fn bench_sync_configs_validate() {
    let names = configs();
    assert!(
        names.contains("files"),
        "no configs in bench/sync/configs/akit"
    );
    for name in &names {
        let path = sync_dir().join(format!("configs/akit/{name}.conf"));
        let text = fs::read_to_string(&path).unwrap();
        assert!(
            !text
                .lines()
                .any(|l| l.starts_with("admin") || l.starts_with("pprof")),
            "{name}.conf: the harness's akit binds no port and takes no profile"
        );
        let mut child = Command::new(env!("CARGO_BIN_EXE_akit"))
            .args(["validate", "-c"])
            .arg(&path)
            // As fit's run.sh starts every mover.
            .envs(
                [
                    "MYSQL_PASSWORD",
                    "PG_PASSWORD",
                    "RABBITMQ_PASSWORD",
                    "MSSQL_PASSWORD",
                    "INFLUX_TOKEN",
                ]
                .map(|v| (v, "fit-syncbench-1")),
            )
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + COMMAND_TIMEOUT;
        while child.try_wait().unwrap().is_none() {
            if Instant::now() > deadline {
                let _ = child.kill();
                panic!("akit validate {name}.conf did not finish in {COMMAND_TIMEOUT:?}");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let out = child.wait_with_output().unwrap();
        assert!(
            out.status.success(),
            "akit validate {name}.conf: {}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[test]
fn bench_sync_overlay_names_the_configs() {
    let overlay = fs::read_to_string(sync_dir().join("overlay.sh")).unwrap();
    let line = overlay
        .lines()
        .find_map(|l| l.strip_prefix("SCENARIOS=\""))
        .and_then(|l| l.strip_suffix('"'))
        .expect("overlay.sh has no SCENARIOS line");
    let listed: BTreeSet<String> = line.split_whitespace().map(str::to_owned).collect();
    assert_eq!(
        listed,
        configs(),
        "overlay.sh's SCENARIOS and configs/akit differ"
    );
}
