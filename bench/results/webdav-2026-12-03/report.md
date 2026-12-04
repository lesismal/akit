# WebDAV against fit, 2026-12-03

akit `0ed68f7e` (I216-I221, akio `78e11e30`) against fit `85a71a95` (fib v1.11.0), one config
([`cfg.json`](cfg.json)) served by each in turn: `webdav` at `/dav`, `webdav` with Redis
`shared_locks` at `/rdav`, `library` at `/media` (5 directories of 1,000 items), `static` at
`/static` on `/dav`'s directory. No authentication. On gpu51 under `quiet.sh run` (exclusive
`/root/bench.lock`, the host's services stopped): the server on CPUs 0-7, the load generator
([`bench/webdav/loadgen`](../../webdav/loadgen), Go, HTTP/1.1 keep-alive) on 8-15; Redis 7.4 in
Docker on loopback. Each case 3 s warm-up and 10 s measured; two rounds, fit then akit and akit
then fit; the mean of the rounds. akit on epoll (akio's default) here; io_uring below. Raw lines:
[`fit-akit-epoll.jsonl`](fit-akit-epoll.jsonl), [`akit-uring.jsonl`](akit-uring.jsonl).

Cases: `get-*` GET of a 1 KiB, 1 MiB and 64 MiB file (64 connections, 8 for 64 MiB);
`put-len-*` and `put-chk-*` PUT of the same sizes with a length and chunked (64, 32 and 8
connections, each its own file); `propfind-1k`/`-10k` Depth 1 on a collection of 1,000 and 10,000
entries (16 and 8); `lock-mem`/`lock-redis` a LOCK and its UNLOCK as one operation (64);
`lib-propfind` Depth 1 on a library directory of 1,000 items (16), `lib-get` GET of a 9 KB item (64).

## fit and akit (akit on epoll)

| case | fit ops/s | akit ops/s | akit/fit | fit MB/s | akit MB/s | fit p99 ms | akit p99 ms | spread fit/akit % | errors fit/akit |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| get-dav-1k | 247,098 | 221,439 | 0.90 | 253 | 227 | 0.9 | 1.9 | 0/1 | 0/0 |
| get-dav-1m | 25,998 | 26,707 | 1.03 | 27,261 | 28,004 | 11.6 | 11.6 | 3/1 | 0/0 |
| get-dav-64m | 371 | 381 | 1.03 | 24,886 | 25,553 | 34.0 | 32.5 | 2/4 | 0/0 |
| get-static-1k | 386,574 | 353,362 | 0.91 | 396 | 362 | 0.6 | 0.7 | 0/0 | 0/0 |
| get-static-1m | 35,563 | 32,092 | 0.90 | 37,290 | 33,651 | 7.2 | 8.4 | 1/1 | 0/0 |
| get-static-64m | 362 | 374 | 1.03 | 24,295 | 25,130 | 34.3 | 32.7 | 1/2 | 0/0 |
| put-len-1k | 24,801 | 25,143 | 1.01 | 25 | 26 | 4.8 | 4.4 | 0/0 | 0/0 |
| put-len-1m | 913 | 1,521 | 1.67 | 958 | 1,595 | 597.4 | 108.2 | 167/11 | 0/0 |
| put-len-64m | 15 | 11 | 0.71 | 1,020 | 725 | 1194.8 | 777.7 | 51/7 | 0/0 |
| put-chk-1k | 22,372 | 22,672 | 1.01 | 23 | 23 | 5.1 | 4.6 | 0/2 | 0/0 |
| put-chk-1m | 699 | 705 | 1.01 | 733 | 739 | 109.4 | 109.3 | 1/1 | 0/0 |
| put-chk-64m | 14 | 12 | 0.85 | 953 | 805 | 1168.5 | 829.7 | 37/13 | 0/0 |
| propfind-1k | 500 | 1,531 | 3.06 | 362 | 1,047 | 66.4 | 21.1 | 1/0 | 0/0 |
| propfind-10k | 51 | 142 | 2.78 | 372 | 977 | 164.4 | 83.4 | 2/1 | 0/0 |
| lock-mem | 125,468 | 117,197 | 0.93 | 54 | 52 | 1.2 | 1.7 | 2/0 | 0/0 |
| lock-redis | 15,131 | 12,058 | 0.80 | 7 | 5 | 4.7 | 8.6 | 1/0 | 0/0 |
| lib-propfind | 465 | 4,983 | 10.71 | 312 | 3,147 | 69.1 | 9.3 | 1/1 | 0/0 |
| lib-get | 157,879 | 202,114 | 1.28 | 1,428 | 1,828 | 1.6 | 2.1 | 0/0 | 0/0 |

ready_s: fit 0.5, akit 0.5 (rounds: fit [0.515377439, 0.516230314], akit [0.519011609, 0.519626652])

vmhwm_kb: fit 269,182.0, akit 595,286.0 (rounds: fit [276008.0, 262356.0], akit [587384.0, 603188.0])

Spread is (max - min) / mean of the two rounds' requests a second.

## akit, io_uring against epoll

Two rounds of akit with `AKIO_DEFAULT_BACKEND=uring`, the same cases, against the epoll rounds
above. Every PUT left complete files (64 MiB of the body's bytes, checked after the run).

| case | akit epoll ops/s | akit io_uring ops/s | io_uring/epoll | epoll p99 ms | io_uring p99 ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| get-dav-1k | 221,439 | 210,745 | 0.95 | 1.9 | 1.7 |
| get-dav-1m | 26,707 | 26,771 | 1.00 | 11.6 | 11.6 |
| get-dav-64m | 381 | 370 | 0.97 | 32.5 | 34.2 |
| get-static-1k | 353,362 | 389,339 | 1.10 | 0.7 | 0.6 |
| get-static-1m | 32,092 | 32,998 | 1.03 | 8.4 | 7.8 |
| get-static-64m | 374 | 384 | 1.02 | 32.7 | 32.0 |
| put-len-1k | 25,143 | 25,703 | 1.02 | 4.4 | 4.3 |
| put-len-1m | 1,521 | 5,292 | 3.48 | 108.2 | 15.7 |
| put-len-64m | 11 | 66 | 6.08 | 777.7 | 178.0 |
| put-chk-1k | 22,672 | 25,563 | 1.13 | 4.6 | 4.2 |
| put-chk-1m | 705 | 5,609 | 7.96 | 109.3 | 16.1 |
| put-chk-64m | 12 | 68 | 5.63 | 829.7 | 178.0 |
| propfind-1k | 1,531 | 1,526 | 1.00 | 21.1 | 21.3 |
| propfind-10k | 142 | 142 | 0.99 | 83.4 | 83.6 |
| lock-mem | 117,197 | 116,702 | 1.00 | 1.7 | 1.6 |
| lock-redis | 12,058 | 12,044 | 1.00 | 8.6 | 8.6 |
| lib-propfind | 4,983 | 4,955 | 0.99 | 9.3 | 8.7 |
| lib-get | 202,114 | 192,146 | 0.95 | 2.1 | 1.8 |

## What it says

- **GET**: webdav on par with fit for 1 MiB and 64 MiB (1.03), 0.90 for 1 KiB (p99 1.9 ms against
  0.9). akit's `static` is 0.91 of fit's at 1 KiB and 1 MiB on epoll; on io_uring it serves 389k a second at 1 KiB, fit's 387k.
- **PUT on epoll**: 1 KiB on par; 1 MiB by length 1.67 but fit's rounds differ by 167% (its p99
  597 ms; the disk's writeback); 1 MiB chunked on par (705 against 699); 64 MiB 0.71 and 0.85, about
  730-800 MB/s against fit's 950-1,020. The io_uring rounds' 3.5-8 times faster PUTs were the
  disk's, not the backend's: see [PUT without the disk](#put-without-the-disk) below. PUTs of
  1 MiB and more are bound by this disk here, for both servers.
- **PROPFIND**: akit 3.1 and 2.8 times fit's at 1,000 and 10,000 entries; `library` 10.7 times
  (akit's tree is built once a catalog; p99 9 ms against 69).
- **LOCK/UNLOCK**: in memory 0.93; with Redis 0.80 (12,058 against 15,131 a second, p99 8.6 ms
  against 4.7). Not the client: akit ran fit's lock script 4 times a LOCK and UNLOCK, fit 3
  (UNLOCK looked the lock up twice), and Redis's one thread bounds both. Since akio's
  `LockSystem::release` (pinned at `bcc7879e`) akit runs it 3 times: 15,204 a second against fit's
  15,192 on a later run of the two cases alone (12,083 before it), p99 6.5 ms against 4.6. In memory
  akit was 1.03 that run.
- **Memory**: akit's peak RSS 595 MB against fit's 269 MB on epoll (730 MB on io_uring). A run of
  akit alone reading VmHWM after each case put it at PROPFIND Depth 1 of 10,000 entries, 8 at once:
  175 MB before, 570 MB after, and not given back (fit's peak, 335 MB in that run, is its PUTs').
  akio's ADR-239 (akit pinned at `5ac4ae9f`) streams a multistatus past 256 entries; on the same
  three PROPFIND cases the peak went 55, 313 and 495 MB to 29, 79 and 116 MB, throughput level
  (1,000 entries 3.7% lower). The table above is from before it.
  The multistatus is built whole per request; streaming it, or the allocator's retention, is the
  follow-up.
- **The library's first scan** (5,000 items): ready in 0.52 s for both.

## PUT without the disk

A follow-up the same day ([`put-followup.txt`](put-followup.txt), raw): akit at `c2da38cf`'s tree
(akio `78d9e2fc`), fit `0c02dbdf`, 2 s warm-up, 6 s measured, one round.

- **On the disk** (the dav root under `/root`, ext4 on the NVMe, 84% full), akit alone: 64 MiB by
  length at 8 connections ran 12 a second on epoll and 10.7 on io_uring, then 24.3 on epoll and
  12.0 on io_uring with perf on: the same binary twice as fast from one run to the next. vmstat
  showed 600-800 MB/s written and 5-34% iowait with the CPUs 60-90% idle, and perf the same
  profile on both backends (memmove, the kernel's copies and page allocation). The disk sets the
  rate, and which backend gets the better minute of it is chance.
- **On `/dev/shm`** ([`put-shm.sh`](../../webdav/put-shm.sh)): no disk under the files.

| case | fit ops/s | akit epoll | akit io_uring | epoll/fit | io_uring/epoll | p99 ms fit / epoll / io_uring |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| put-len-1m (c 32) | 4,682 | 9,803 | 8,629 | 2.09 | 0.88 | 20.4 / 22.8 / 18.3 |
| put-chk-1m (c 32) | 4,326 | 7,644 | 7,610 | 1.77 | 1.00 | 23.1 / 19.6 / 18.4 |
| put-len-64m (c 8) | 95.3 | 132.3 | 129.7 | 1.39 | 0.98 | 112.7 / 82.3 / 88.7 |
| put-chk-64m (c 8) | 97.8 | 116.7 | 125.0 | 1.19 | 1.07 | 108.0 / 97.3 / 85.2 |

  akit's upload path is 1.2-2.1 times fit's with the disk out of the way (8.9 GB/s at 64 MiB on
  epoll, fit's 6.4), and epoll and io_uring are on par: nothing in akio-webdav's upload path to fix
  for epoll. The server's CPU over the four cases: fit 211 s, akit 246 s on epoll, 241 s on io_uring,
  for 1.2-2.1 times the bytes.

## Not measured

The pool's queue under a slow disk; `library` against the `vod` handler's file route; Redis
across a link (only loopback here); h2c and TLS; fit on its other settings.
