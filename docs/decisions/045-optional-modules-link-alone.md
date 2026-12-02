# 045: A module's code links only with the module

[English](045-optional-modules-link-alone.md) | [简体中文](045-optional-modules-link-alone.zh-CN.md)

Status: proposed (2026-12-03), waiting for review ([decisions waiting for
review](../decisions-pending.md), rows 355–365). The plan is I215 in the
[development plan](../dev-plan.md#i215-a-modules-code-links-only-with-the-module); it follows
[fit's decision 038](https://github.com/lesismal/fit/blob/main/docs/decisions/038-optional-modules-link-alone.md)
(fit's I244).

## Context

`akit build -with/-without` (I70) picks the module crates an akit registers, but the `akit` crate
and `akit-admin` depended on every optional crate directly: the BitTorrent roles, sync and its
connectors, the media roles, the cache, the WebRTC, tunnel and LLM roles, the cluster manager and
the assistant, for their Admin API endpoints, console wiring, metrics and commands (`akit bt`,
`akit sync`, `akit cluster`, `akit media-token`). A build `-without` a crate left its modules out
of the registry and still linked all of its code: a static and proxy akit was as large as the
standard one. fit had the same shape and split it in its I244.

## Decision

1. **akit's core links no optional crate.** The core is the `akit` crate without its features,
   `akit-admin`, the new `akit-module`, and the crates under them (`akit-runtime`,
   `akit-listener`, `akit-config`, `akit-tls`, `akit-provider`, `akit-roles`, ...).
   `crates/akit/tests/no_optional_deps.rs` checks it with `cargo tree`, as fit's
   `TestNoOptionalDeps` does with `go list -deps`.
2. **Each optional crate is a feature of the `akit` crate of its own name** (`akit-bittorrent`,
   `akit-sync`, `akit-cluster`, ...), all of them in its default feature `standard`. akit's
   binary is built with `standard`; `akit build -without <crate>` generates a package that depends
   on akit with `default-features = false` and every other feature, so its binary links none of
   the crate's code. Rust has no `init`: `akit::standard()` lists, behind each feature, the
   crate's module list and its package, and the generated `main` passes them to `akit::main`.
3. **What a crate adds to akit is its `akit_module::Package`, exported by the crate**: its roles,
   its subcommands (listed in `akit help`), its check of a config (`akit validate`, `run`, every
   reload), what `GET /node` lists for it, and an `admin` hook `akit run` calls when it starts the
   Admin API. The hook adds to `akit_admin::Options`: endpoints, local endpoints, streamed
   prefixes, endpoints answered at once with a config's body limit (`json_endpoints`), drift
   checks of `/config/check` (`drift`), the console's media origins, the cluster's console module
   and endpoints, the assistant (`assistant`, a maker); and returns what it starts beside the API
   (`akit_module::Running`: told when the API listens, closed when akit stops), as the cluster's
   manager and a member's link (fit's `cli.RegisterRunHook`).
4. **What two optional crates share goes by name, not by a link**: `akit_module::Extras` carries
   values of core types between the packages' hooks (the LLM proxy's address to the assistant, a
   manager's level bound and its Users page's setter to the assistant). Only the cluster's
   `AssistantApi` as the assistant's `Cluster` needs both crates' types: that glue, and the sync
   role with its connectors' crates, are in `akit`'s `standard` module, behind both features.
5. **What commands share is in the core**: `akit_module::flags` (Go's `flag` command lines) and
   `akit_module::adminclient` (the Admin API reached as the bootstrap config's `admin` says), as
   fit's `cli/adminclient`.
6. **Only the structure changes.** The packages are read when the command line starts, when the
   Admin API starts and when `/metrics` is scraped; no request of the data path goes through
   them. Endpoints, answers, commands, flags and metric names stay as they were with the crate
   built in.

## Consequences

- An akit without a crate answers its Admin API paths 404, does not know its command (`akit:
  unknown command`), and refuses a config that needs it, naming it: a member of a role it does
  not run (`tunnel.hub: this akit was built without akit-tunnel, which runs this role`),
  `admin.cluster` or `admin.cluster_member` without akit-cluster. `admin.assistant` without
  akit-assistant is said once at start, as fit's, and the console runs without it.
- `GET /node` lists the capabilities of the packages built in: `cache` and `cache.prefix` with
  akit-cache, `sync` with akit-sync, and, new, `bittorrent` and `bittorrent.tracker_api` with
  akit-bittorrent and `media` with akit-media (fit's names).
- `akit help` lists akit's own commands, then the packages' (`media-token`, `bt`, `sync`,
  `cluster`), then `version` and `help`.
- The console's pages stay in akit-admin: they are fit's workbench as fit ships it (I214). What
  `GET /api/workbench` sends as `built` is the packages' roles and capabilities (fit's
  `builtRoles`), so a build without a crate hides its pages; fit's `RegisterConsolePages` (a
  build without the workbench, its console refused) is not followed.
- An `akit build -akit <revision>` of a revision before I215 is refused by cargo (its akit has no
  such features), as it now needs akit's `standard()`.
- Moving code changes where functions are placed in the binary; an A/B of HttpArena HTTP/1
  against the commit before is the one measurement this asks for, left to a benchmark task
  (rule 30).
