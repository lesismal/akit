# Tests seen failing only under load

[English](known-flaky.md) | [简体中文](known-flaky.zh-CN.md)

A test that fails in a whole-suite run is rerun alone before it blocks anything
([rule 31](rules.md#15-no-run-hangs-unnoticed)); one that ever fails alone is a bug to fix. These
are the ones that failed under load, passed every time alone, and what was done to find out.

| Test | Seen | Alone | Status |
| --- | --- | --- | --- |
| `akit-media` `pages::watcher_cut_and_slow` | once, macOS `make check` beside another workspace run (2026-11-30) | 25 of 25 | load only; watched |
| `akit-assistant` `mcp::tests::legacy` | once, macOS `make check` of I196's tree (2026-12-01): 200 where 404 was expected | 5 of 5 | load only; watched |
| `akit-llm` `e2e::an_expired_token_closes_its_links` | once, the Linux io_uring suite of I200's tree (2026-12-01): `Closed` where the mesh's call was expected (`tests/support/mod.rs:404`) | 5 of 5 | load only; watched |
| `akit-sync-s3` lib tests: every one that talks to the stand-in server at once | hung 4 h in one macOS `make check` (2026-11-30, akio `6c62a356`) | see below | not reproduced; `make test` now leaves stacks |

## akit-sync-s3: the hang that did not come back

In one `make check` on macOS, 14 of the crate's 29 tests (every one that sends a request to the
stand-in S3 server: `conn_test`, `round_trip`, the `sink_*` and `source_*` tests and the others)
were still running after 60 s and for four hours after, until the binary was killed; the tests
that send nothing had passed. A run of the same crate started meanwhile passed in 1.2 s.

What was run, none of it hanging:

- macOS, the current binary: 40 runs at 8 at once, 120 runs at 24 at once, 200 runs beside a
  whole-workspace test run;
- macOS, the binary that hung (akio `6c62a356`): 120 runs at 24 at once and 1000 runs one at a
  time, the default thread count, as `make check` runs it;
- macOS with the file descriptor limit at 256, 128 and 96;
- gpu51, epoll and io_uring: 224 runs each at 32 at once, with gdb's stacks on a stall.

The gpu51 runs found something else: every run took 50 s there against 1.2 s on macOS, all of it
in `source_listing`, about 1200 requests at 40 ms each. The stand-in server wrote a response's
head and its body in two writes, and Nagle held the body until the client's delayed ACK of the
head, 40 ms on Linux. It now writes them in one, and the crate's run there takes 0.5 s. This does
not explain a four-hour stop: every request was still answered.

Ruled out: clashing ports or files (every listener on port 0, every directory named by the pid),
the machine sleeping (power assertions held it awake), the timer wheel akio changed in
`2dae28ca` (read through: placement, cascades, revolutions and cancels agree). Each test has its
own stand-in server and its own akio engine; the only waits without a bound in the tests (the
stand-in's accept thread joined on drop, a run's thread joined) come after steps bounded by 60 s,
and the requests are bounded by their own timeouts. A whole process stopping fits what was seen
better than a deadlock, but without its stacks this is a guess, and no code was changed on it.

So that the next hang leaves its evidence, `make test` runs every test binary through
[`tools/test-timeout.sh`](../tools/test-timeout.sh), which now writes every thread's stack (gdb on
Linux, `sample` on macOS) to the log before it kills a binary past `AKIT_TEST_BINARY_TIMEOUT`.
