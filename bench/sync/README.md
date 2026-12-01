# akit in the sync benchmark

[English](README.md) | [简体中文](README.zh-CN.md)

akit's sync is measured with fit's sync benchmark (fit's I193, akit's I200), not a copy of it: the
same scenarios, servers, rivals, load, counts at the sink, results and scored report
([fit's bench/sync/README.md](https://github.com/lesismal/fit/blob/main/bench/sync/README.md) says
what it measures and how), with akit added as a mover beside fit, Filebeat, Promtail, Alloy, Canal,
Debezium, Kafka Connect, DataX and Telegraf. As the HTTP harness ([../README.md](../README.md)),
it runs only on the benchmark host ([rule 23](../../docs/rules.md#10-load-testing)), and a feature
task does not run it ([rule 30](../../docs/rules.md#14-feature-work-and-benchmarks)): the runs are
the maintainer's benchmark tasks.

## How akit joins fit's sync harness

| File | What it is |
| --- | --- |
| [`overlay.sh`](overlay.sh) | adds akit to a copy of fit's `bench/sync` (fit's tree at [`../FIT_REV`](../FIT_REV)): the movers `akit` and `akit-base` in its `run.sh`, akit among each scenario's movers after fit (so fit's `plan.sh` measures it too), akit's commit and image in the results; it refuses a `run.sh` it does not recognize, and run again changes nothing |
| [`mover.sh`](mover.sh) | the movers' arm of `run.sh`'s `mover_up`: akit from the image `AKIT_IMAGE` (or `AKIT_BASE_IMAGE` for `akit-base`), on the mover's CPUs, with the scenario's config, the passwords fit's movers get, and the files' volume for the files scenarios |
| [`configs/akit`](configs/akit) | akit's config for each scenario: fit's own (fit's `bench/sync/configs/fit`), read by akit as it is, without the Admin API and `pprof`, which only take fit's profiles, so nothing binds a port; `crates/akit/tests/bench_sync.rs` validates them |
| [`run.sh`](run.sh) | a run on the benchmark host: stages fit's harness and akit there, starts it and returns |

fit's own files are not changed. `run.sh` stages fit's tree at `FIT_REV` on the host as the HTTP
harness does ([`../lib.sh`](../lib.sh), `stage_fit`), builds fit's `syncbench` beside fit and
`benchreport` there with Go, overlays akit on that copy's `bench/sync` (`overlay.sh`), and builds
akit at the ref asked for with cargo into the image `akit-bench:<id>` (`stage_akit`), and with
`-base` a second akit into `akit-bench:<id>-base`. The run waits for `/root/bench.lock` alone
through the host's `quiet.sh`; fit's `run.sh` names its containers, volumes and network with the
prefix `asb` and removes them as each round ends, and the run's images and sources are removed
when it ends ([rule 29](../../docs/rules.md#13-cleaning-up)).

The scenarios akit runs: `files`, `files-loki`, `mysql-es`, `mysql-kafka`, `pg-kafka`,
`mysql-batch`, `rabbitmq-kafka` and `mssql-kafka`. MQTT's (`mqtt-kafka`, `mqtt-influxdb`) wait for
akit's `mqtt` source (I205): fit and their rivals run them, akit's mover refuses them, and
`overlay.sh` leaves akit out of their movers. akit has no `pprof`, so its rounds have no CPU or
heap profiles; a benchmark task that needs one profiles the container with `perf` on the host.

## Running it

```bash
bench/sync/run.sh main
```

starts fit's plan (every item, 3 rounds each, fit, akit and the rivals alternating, then the
scored tables and ranking) with akit at `main` (a git ref, or `work` for the working tree), and
returns its id. `bench/sync/run.sh -report ID` fetches it into `bench/results/ID` (the results
under `results/`, with `tables.md` and `scores.md`) and prints the tables; `-wait ID` waits for it
first. Options: `-scenarios` (`plan`, or scenarios of fit's `run.sh`, comma-separated), `-n` (rounds,
3), `-movers` (for scenarios other than the plan), `-base REF` (akit at REF too, as the mover
`akit-base`), `-env` (fit's `run.sh`'s environment, as `-env 'SIZE=smoke RECORDS=100000'`) and
`-dry`. `BENCH_DIR` (default `/root/akit-bench`) is where on the host the scripts stage and run.

`-dry` stages and builds everything (fit's harness, `syncbench`, the overlay, akit's images),
prints the script the run would start, starts nothing and removes what it staged for the run:
the check that the harness is ready, which measures nothing.

## Two akit builds in one run

`-base REF` adds akit at REF as the mover `akit-base`, alternating with `akit` round by round in
the same run on the same servers, so that two builds compare on a loaded or changing host as
`bench/ab.sh` compares them for HTTP. It is how the per-sink counters of I196 (each record written
counts records and bytes in relaxed atomics beside I195's meter) are measured: `80f0225a` is the
commit before I196, `307b2d7a` the one that finished it.

```bash
bench/sync/run.sh -scenarios files,mysql-kafka -movers akit,akit-base -n 6 -base 80f0225a 307b2d7a
```

The files scenario at 128-byte lines is the most records a second akit moves, where a per-record
cost shows most; MySQL to Kafka is a stream's. The results' `records_per_sec` and `cpu_cores` of
`akit` against `akit-base` are the counters' cost; the dev plan's
[benchmark status](../../docs/dev-plan.md#benchmark-and-optimization-status) holds the row that
records it.
