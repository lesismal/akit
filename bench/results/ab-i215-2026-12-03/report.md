# I215 A/B, 2026-12-03

I215 (`18a1b907`, the optional crates split from the core) against the commit before it (`34c83777`), both the standard build. `bench/ab.sh -scenarios fixed,static,proxy -protocols http/1.1 -rounds 5 34c83777 18a1b907` on gpu51, the measured rounds under `/root/bench.lock` alone through `quiet.sh` (the host's services stopped for the run).

```
A: 34c83777 (34c83777)
B: 18a1b907 (18a1b907)
scenarios=fixed,static,proxy protocols=http/1.1 rounds=5 duration=10s warmup=2s args= env_a= env_b= fit=7daee573b102d87837cc10f033e4cc5894769210

scenario protocol     A req/s    B req/s   change  A µs/req B µs/req    A p99   B p99  rounds  verdict
fixed    http/1.1        804k       804k    -0.1%      8.43     8.39     0.33    0.34  5/5     within noise
proxy    http/1.1        258k       257k    -0.3%     25.19    25.39     1.13    1.12  5/5     within noise
static   http/1.1        747k       742k    -0.7%      8.37     8.43     0.49    0.61  5/5     within noise
```

Requests a second each round (thousands), A then B:

| scenario | A | B |
| --- | --- | --- |
| fixed | 808, 803, 802, 805, 804 | 805, 806, 800, 806, 803 |
| static | 746, 753, 744, 742, 749 | 742, 746, 744, 747, 730 |
| proxy | 261, 258, 258, 257, 257 | 258, 256, 258, 258, 257 |

Every change is under the 1% noise and the rounds' ranges overlap; `static`'s -0.7% and its higher p99 come from B's last round (730k). Moving code between crates did not change HTTP/1.1 serving.
