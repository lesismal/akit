# HttpArena: akit (akio's three modes) against nginx, okena, naati and fit (2026-12-06, gpu51)

English | [简体中文](report.zh-CN.md)

## 0. Versions and method

- **HttpArena**: upstream `MDA2AV/HttpArena` main `6c452a315`, with one local change: the server cpuset in
  `scripts/lib/profiles.sh` is this host's `0-3,8-11`. Every entry is in the **infrastructure** league
  (reverse proxies and static-file servers), scored within that league by HttpArena's own scorer
  (`gen_leaderboard_data.py`).
- **akit**: main `b5b17819` (pinning akio `bcc7879e`), the same entry program as November's akit entry
  (`tools/Cargo.toml.akit-entry`, the same `.conf` as fit's entry), three images:

  | Entry | akio scheduling (`engine.scheduling`) | Backend |
  |---|---|---|
  | akit | `work_stealing` | epoll (`AKIO_DEFAULT_BACKEND=epoll`) |
  | akit-tuned | `event_loops` | io_uring (`AKIO_DEFAULT_BACKEND=uring`; 16 io_uring instances checked in the container) |
  | akit-evloop | `event_loops` | epoll |

- **fit-main**: HttpArena's fit entry program with fit at main `2d623d65` (and so fib v1.12.0).
- **Against (HttpArena's own entries, built as they are)**: nginx 1.31.4, okena `6855d0b`, naati v0.1.4, and fit
  (the entry's pin, fit v1.0.0 on fib v1.8.0, as a reference).
- **Method**: server cpuset `0-3,8-11` (8 CPUs), load generator `4-7,12-15`; `benchmark.sh` keeps the best of 3 runs
  per test; 3 rounds, framework order rotated, each round in its own exclusive `quiet.sh run` window. Every figure
  below is the median of the 3 rounds.
  - The first 7 entries: 2026-12-06 12:54–13:56, 14:06–15:02, 16:08–17:05 (another session's WS A/B and profile held
    the host for about an hour before round 3).
  - **naati was added later** and ran its own 3 rounds on the same host and settings: 17:16–17:36, 17:41–18:02,
    18:07–18:27, 1–5 hours after the others. The rounds' spread is within ±1% for nearly every entry and test; no
    host drift showed.
- **Subscriptions differ**: akit, fit and nginx subscribe to 11 tests; okena adds async, latency-10k/1m, json-comp,
  8gbit and gRPC (18); naati also WebSocket (21). **The infrastructure league scores 9 of them**: h1 = baseline,
  pipelined, limited-conn, json-tls, static-tls; h2 = baseline-h2, static-h2; h3 = baseline-h3, static-h3. h2c,
  json-h2c and the rest are for reference.
- **Scoring**: score and rank come from one computation: the scorer run once on each test's median of the 3 rounds
  (the 2026-12-05 akio report took them from two different ones). The scoring script also looked meta up by display
  name; renamed entries (h6-akit and so on) found none and fell outside the league. It now looks them up by entry
  directory.
- **Anomalies**: stock fit's static-h2 had 1–3 runs per round rejected (h2load saw failed requests; 4–5 per round),
  and the remaining valid run counts; akit (round 2) and akit-tuned (round 3) had one rejected run each, also with
  valid results.
- Cleaned up after the run: the h6-* entry directories and images, the naati image, temporary directories; sysctls
  restored from `/etc/sysctl.d`.

## 1. Composite (infrastructure league, median results of 3 rounds)

| Entry | h1 | h2 | h3 | **Total** |
|---|---:|---:|---:|---:|
| **okena** | 4492 #2 | **1856 #1** | 1928 #4 | **8276** |
| **akit-tuned** | 4472 #3 | 1692 #3 | **1949 #1** | **8113** |
| naati | **4913 #1** | 1346 #5 | 1770 #7 | 8028 |
| akit-evloop | 4336 #4 | 1720 #2 | 1948 #2 | 8004 |
| akit | 4225 #5 | 1690 #4 | 1944 #3 | 7860 |
| fit (v1.0.0) | 3752 #6 | 989 #6 | 1922 #5 | 6663 |
| fit-main | 3750 #7 | 971 #7 | 1864 #6 | 6584 |
| nginx | 3419 #8 | 454 #8 | 977 #8 | 4851 |

The rounds agree closely (most families within ±1%; naati's h2 was low in one round, 1248/1351/1352).

**Findings**:
- **akit-tuned is second**, 2.0% below okena and 1.1% above naati; akit-evloop and akit are fourth and fifth.
  All three akit modes lead fit (+18–23%) and nginx (+62–67%) clearly.
- **okena wins on h2**: baseline-h2 at 7.07–7.39M req/s on about 4 CPUs (~405%); akit does 5.1–5.3M on all 8.
  Per CPU okena does about 2.7× akit. okena's h1 trails naati's mostly on pipelined.
- **naati wins h1 on pipelined**: 13.93M req/s, 1.87× akit-tuned (7.46M) and 1.73× okena. Pipelined is scored in the
  infrastructure league (not in the framework leagues) and naati sets its maximum, so every other entry scores only
  0.09–0.58 there. naati's h2 (4.2–4.4M) and h3 trail akit's.
- **Where akit leads**: static-h2 (akit-evloop 827k/807k, okena 732k/668k, naati 715k/512k), static-h3 (403k),
  json-tls and static-tls (level with okena), baseline-h3 (akit 2.06M; okena 2.17M but on 1.3 CPUs).
- **fit-main is slightly below fit v1.0.0**: baseline-h2/h2c 1–7% lower, baseline-h3 4% lower, h1 and the static
  tests level. Worth a look on fit's side at fib v1.8.0 → v1.12.0's H/2 and H/3 paths.

### Points per scored test (0–1000, relative to the league's best)

| Test | akit | akit-tuned | akit-evloop | fit-main | fit | nginx | okena | naati |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| baseline | 809 | 961 | 846 | 738 | 730 | 784 | 920 | **1000** |
| pipelined | 493 | 536 | 504 | 321 | 328 | 88 | 577 | **1000** |
| limited-conn | 942 | 983 | 985 | 884 | 886 | 956 | **1000** | 987 |
| json-tls | 989 | 995 | **1000** | 832 | 834 | 856 | 994 | 954 |
| static-tls | 991 | 997 | **1000** | 974 | 975 | 735 | **1000** | 972 |
| baseline-h2 | 716 | 714 | 720 | 354 | 370 | 132 | **1000** | 595 |
| static-h2 | 974 | 978 | **1000** | 617 | 619 | 322 | 856 | 751 |
| baseline-h3 | 950 | 949 | 951 | 898 | 943 | 714 | **1000** | 837 |
| static-h3 | 994 | **1000** | 997 | 966 | 979 | 263 | 928 | 933 |

## 2. Per test: throughput / CPU% / peak memory (MiB)

CPU% is HttpArena's average `docker stats` CPU over the best run, 800% = all 8 server CPUs; memory is that run's
peak. Bold marks the best throughput. p50/p99 and each round's figures are in `raw/tables.md`.

### H/1.1 (scored: baseline, pipelined, limited-conn, json-tls, static-tls)

| Test | akit | akit-tuned | akit-evloop | fit-main | fit | nginx | okena | naati |
|---|---|---|---|---|---|---|---|---|
| baseline 4096c | 1.04M / 836 / 61 | 1.23M / 772 / 81 | 1.08M / 816 / 59 | 945k / 813 / 68 | 934k / 811 / 66 | 1.00M / 854 / 476 | 1.18M / 820 / 100 | **1.28M** / 769 / 242 |
| pipelined 4096c | 6.87M / 835 / 62 | 7.46M / 811 / 83 | 7.02M / 881 / 60 | 4.47M / 822 / 74 | 4.57M / 868 / 75 | 1.22M / 816 / 496 | 8.04M / 817 / 117 | **13.93M** / 776 / 237 |
| limited-conn 4096c | 832k / 794 / 70 | 869k / 731 / 85 | 870k / 798 / 69 | 781k / 792 / 74 | 783k / 790 / 73 | 845k / 759 / 479 | **884k** / 764 / 111 | 872k / 719 / 287 |
| json-tls 4096c | 439k / 710 / 109 | 441k / 618 / 120 | **444k** / 676 / 105 | 369k / 746 / 139 | 370k / 796 / 110 | 380k / 811 / 682 | 441k / 476 / 146 | 423k / 534 / 649 |
| static-tls 1024c | 329k / 621 / 55 | 331k / 480 / 81 | **332k** / 481 / 61 | 324k / 605 / 50 | 324k / 592 / 48 | 244k / 782 / 505 | 332k / 505 / 50 | 323k / 530 / 457 |

### H/2 (scored: baseline-h2, static-h2; h2c and json-h2c for reference)

| Test | akit | akit-tuned | akit-evloop | fit-main | fit | nginx | okena | naati |
|---|---|---|---|---|---|---|---|---|
| baseline-h2 256c | 5.22M / 778 / 31 | 5.22M / 798 / 42 | 5.29M / 805 / 31 | 2.95M / 802 / 143 | 3.08M / 803 / 140 | 966k / 803 / 461 | **7.39M** / 405 / 88 | 4.36M / 773 / 193 |
| baseline-h2 1024c | 5.13M / 765 / 57 | 5.11M / 764 / 68 | 5.13M / 765 / 54 | 2.17M / 763 / 453 | 2.26M / 766 / 469 | 944k / 804 / 508 | **7.07M** / 404 / 151 | 4.24M / 767 / 399 |
| static-h2 256c | 793k / 804 / 76 | 792k / 802 / 103 | **827k** / 803 / 78 | 541k / 774 / 401 | 545k / 801 / 346 | 265k / 820 / 504 | 732k / 775 / 248 | 715k / 748 / 501 |
| static-h2 1024c | 799k / 765 / 381 | 806k / 767 / 242 | **807k** / 769 / 387 | 467k / 801 / 1229 | 467k / 803 / 1126 | 261k / 785 / 626 | 668k / 805 / 770 | 512k / 795 / 1229 |
| baseline-h2c 256c | 6.52M / 805 / 27 | 6.57M / 800 / 39 | 6.60M / 803 / 26 | 3.83M / 803 / 120 | 4.12M / 806 / 164 | 664k / 803 / 450 | **7.83M** / 409 / 105 | 4.43M / 769 / 191 |
| baseline-h2c 1024c | 6.44M / 803 / 40 | 6.49M / 763 / 56 | 6.52M / 802 / 39 | 3.07M / 763 / 316 | 3.24M / 801 / 313 | 657k / 767 / 468 | **7.58M** / 407 / 196 | 4.40M / 767 / 227 |
| baseline-h2c 4096c | 6.17M / 788 / 76 | 6.24M / 776 / 106 | 6.24M / 784 / 77 | 2.87M / 804 / 905 | 2.89M / 754 / 955 | 658k / 803 / 542 | **6.69M** / 381 / 391 | 4.31M / 750 / 290 |
| json-h2c 1024c | 1.12M / 773 / 45 | 1.11M / 809 / 64 | 1.12M / 807 / 44 | 828k / 766 / 1843 | 841k / 765 / 2560 | 455k / 783 / 464 | **2.53M** / 806 / 143 | 1.34M / 803 / 230 |
| json-h2c 4096c | 1.10M / 809 / 96 | 1.10M / 812 / 119 | 1.10M / 812 / 96 | 748k / 803 / 3277 | 778k / 802 / 5837 | 423k / 827 / 525 | **2.39M** / 804 / 452 | 1.31M / 762 / 294 |

### H/3 (scored: baseline-h3, static-h3)

| Test | akit | akit-tuned | akit-evloop | fit-main | fit | nginx | okena | naati |
|---|---|---|---|---|---|---|---|---|
| baseline-h3 64c | 2.06M / 324 / 40 | 2.06M / 323 / 43 | 2.06M / 322 / 40 | 1.95M / 511 / 67 | 2.04M / 540 / 70 | 1.55M / 395 / 522 | **2.17M** / 134 / 246 | 1.81M / 320 / 516 |
| static-h3 64c | 401k / 583 / 230 | **403k** / 584 / 242 | 402k / 588 / 222 | 389k / 745 / 139 | 395k / 738 / 137 | 106k / 781 / 642 | 374k / 404 / 244 | 376k / 773 / 574 |

### Tests only okena and naati subscribe to (not scored)

| Test | okena | naati |
|---|---|---|
| async 32000c | 502k / 761 / 749 | **654k** / 814 / 2150 |
| json-comp 4096c | **272k** / 822 / 61 | 169k / 789 / 258 |
| json-comp 16384c | **270k** / 850 / 140 | 166k / 790 / 483 |
| unary-grpc 256c / 1024c | **3.05M** / 267 / 114; **2.98M** / 275 / 134 | 2.60M / 485 / 195; 2.52M / 490 / 233 |
| unary-grpc-tls 256c / 1024c | **2.96M** / 272 / 87; **2.85M** / 288 / 169 | 2.52M / 494 / 229; 2.41M / 486 / 429 |

Fixed rate (CPU µs per request / memory MiB): latency-10k okena 9.32 / 34, naati 9.93 / 162; latency-1m okena
7.26 / 37, naati 7.24 / 213; 8gbit okena 18.75 / 43, naati 19.50 / 243.

naati's WebSocket (only it subscribes): echo-ws 512/4096/16384c 1.51M / 1.48M / 1.16M (CPU 730–768%, memory
206–354 MiB); echo-ws-pipeline 23.25M / 22.24M / 17.73M (764–799%, 206–354 MiB); echo-ws-limited 860k / 839k.
For reference, 2026-12-05's akio-tuned did 20.94M on echo-ws-pipeline 512c and aegon 21.65M (another day, another
field).

### Memory

- **akit uses the least memory on most tests**: 26–120 MiB on h1, h2c and baseline-h2; static-h2 1024c and
  static-h3 are the exceptions (222–387 MiB).
- okena 50–770 MiB (async 749 MiB); naati 190–1229 MiB (async 2.1 GiB); nginx a steady 450–680 MiB.
- **fit's memory on H/2 is high**: json-h2c 4096c 3.3 GiB (fit-main) and 5.8 GiB (fit); static-h2 1024c 1.1–1.2 GiB.

## 3. akit's three modes (akit-evloop = 1)

| Test | akit (work stealing) / evloop | akit-tuned (io_uring) / evloop |
|---|---:|---:|
| baseline 4096c | 0.956 | **1.136** |
| pipelined 4096c | 0.978 | 1.063 |
| limited-conn 4096c | 0.957 | 0.998 |
| json-tls / static-tls | 0.989 / 0.991 | 0.995 / 0.997 |
| baseline-h2 256c / 1024c | 0.989 / 1.000 | 0.987 / 0.995 |
| static-h2 256c / 1024c | 0.959 / 0.990 | 0.957 / 0.999 |
| baseline-h2c, every connection count | 0.988–0.989 | 0.995–0.999 |
| json-h2c, H/3 | 0.997–1.004 | 0.993–1.003 |

- io_uring helps only plaintext HTTP/1.1 (baseline +13.6%, pipelined +6.3%); TLS, H/2 and H/3 throughput is level.
  On CPU, json-tls takes 618% on akit-tuned against 676% on akit-evloop (−9%); static-tls about 480% on both,
  621% with work stealing.
- Work stealing is 1–4% below event loops, and limited-conn's p99 is much higher (35.0 ms against 8.4 ms).

## 4. Distance to the best (scored tests)

| Test | Best | akit's best mode / best | Note |
|---|---|---:|---|
| pipelined | naati 13.93M | 0.54 | The largest gap, and the main reason akit's h1 trails naati's |
| baseline-h2 | okena 7.39M (405% CPU) | 0.72 | okena does ~2.7× akit per CPU; the only reason akit's h2 trails okena's |
| baseline | naati 1.28M | 0.96 | |
| baseline-h3 | okena 2.17M (134% CPU) | 0.95 | Load generator bound; okena uses 1.3 CPUs, akit 3.2 |
| limited-conn | okena 884k | 0.98 | |

Why okena's H/2 costs so little CPU is in the separate okena source analysis: no allocation per request, frames of
all streams written once per loop pass, and memos keyed on the previous request's bytes at every layer (HPACK block,
header fields, encoded response headers). The memos hit nearly always in a benchmark where h2load sends the same
bytes each time, and much less on real traffic.

## 5. Files

- `raw/tables.md`: every table (with p50/p99 and each round's scores), from `tools/gen1206.py`.
- `raw/rows.json`, `raw/results-r{1,2,3,median}/`, `raw/composite-*.json`, `raw/points-median.json`.
- `raw/logs.tar.gz`: the 3 rounds' benchmark.sh logs, `validate.sh` logs and `env.txt`.
- `tools/`: `prep.sh` (the three akit entries and fit-main), `build.sh`, `round.sh`, `drive.sh`, `drive-r3.sh`,
  `naati-round.sh`, `drive-naati.sh`, `pack1206.sh`, `gen1206.py`, `composite_infra.py` (infrastructure league
  scoring, meta looked up by entry directory), and the akit entries' Dockerfiles, akit.conf files and Cargo.toml,
  and fit-main's go.mod.
