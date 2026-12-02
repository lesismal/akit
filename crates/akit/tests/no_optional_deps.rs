//! akit's core links no optional crate (I215, fit's `TestNoOptionalDeps`, decision 045): the akit
//! crate without its features, akit-admin and akit-module depend, through their normal
//! dependencies, on the core crates alone. An optional crate's code is added to akit from its
//! own crate, as an `akit_module::Package` the binary's `main` lists, so that a build without it
//! (`akit build -without`) links none of it. This fails when a core crate links one again: move
//! what it needs into the optional crate, or a crate of its own, instead.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;
use std::process::Command;

/// The crates of akit's core: what an akit built without any optional crate links.
const CORE: &[&str] = &[
    "akit",
    "akit-access",
    "akit-admin",
    "akit-config",
    "akit-l4",
    "akit-listener",
    "akit-module",
    "akit-observe",
    "akit-provider",
    "akit-roles",
    "akit-router",
    "akit-runtime",
    "akit-tls",
    "akit-upstream",
];

/// The akit crates `cargo tree` says `args` link through normal dependencies.
fn linked(args: &[&str]) -> Vec<String> {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.toml");
    let out = Command::new(cargo)
        .arg("tree")
        .arg("--manifest-path")
        .arg(&manifest)
        .args(["--locked", "--offline", "-e", "normal", "--prefix", "none"])
        .args(args)
        .output()
        .expect("cargo tree");
    assert!(
        out.status.success(),
        "cargo tree {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let mut names: Vec<String> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| l.split_whitespace().next())
        .filter(|n| n.starts_with("akit"))
        .map(str::to_owned)
        .collect();
    names.sort();
    names.dedup();
    names
}

#[test]
fn core_links_no_optional_crate() {
    for args in [
        &["-p", "akit", "--no-default-features"][..],
        &["-p", "akit-admin"][..],
        &["-p", "akit-module"][..],
    ] {
        let got = linked(args);
        let optional: Vec<&String> = got.iter().filter(|n| !CORE.contains(&n.as_str())).collect();
        assert!(
            optional.is_empty(),
            "{args:?} links {optional:?}, which are not core crates (decision 045)"
        );
    }
    // And the standard akit links them all: the check sees what it should.
    let all = linked(&["-p", "akit"]);
    for c in [
        "akit-sync",
        "akit-bittorrent",
        "akit-assistant",
        "akit-cluster",
    ] {
        assert!(all.iter().any(|n| n == c), "{c} in {all:?}");
    }
}
