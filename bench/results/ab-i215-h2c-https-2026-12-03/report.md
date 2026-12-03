# I215 A/B over h2c and HTTPS, 2026-12-03

The second half of [I215's A/B](../ab-i215-2026-12-03/report.md): I215 (`18a1b907`) against the commit before it (`34c83777`), both the standard build, over h2c, HTTPS/1.1 and h2. `bench/ab.sh -scenarios fixed,static,proxy -protocols h2c,https/1.1,h2 -rounds 5 34c83777 18a1b907` on gpu51, the measured rounds under `/root/bench.lock` alone through `quiet.sh` (the host's services stopped for the run).

```
A: 34c83777 (34c83777)
B: 18a1b907 (18a1b907)
scenarios=fixed,static,proxy protocols=h2c,https/1.1,h2 rounds=5 duration=10s warmup=2s args= env_a= env_b= fit=7daee573b102d87837cc10f033e4cc5894769210

scenario protocol     A req/s    B req/s   change  A µs/req B µs/req    A p99   B p99  rounds  verdict
fixed    h2             5213k      5189k    -0.5%      1.32     1.33     0.00    0.00  5/5     within noise
fixed    h2c            5642k      5628k    -0.2%      1.23     1.23     0.00    0.00  5/5     within noise
fixed    https/1.1       608k       608k    -0.0%     10.29    10.35     0.44    0.44  5/5     within noise
proxy    h2              239k       238k    -0.2%     27.68    27.68     0.00    0.00  5/5     within noise
proxy    h2c             245k       245k    -0.0%     26.50    26.76     0.00    0.00  5/5     within noise
proxy    https/1.1       254k       253k    -0.3%     25.96    26.11     1.13    1.11  5/5     within noise
static   h2             2701k      2698k    -0.1%      2.57     2.57     0.00    0.00  5/5     within noise
static   h2c            3001k      2986k    -0.5%      2.31     2.33     0.00    0.00  5/5     within noise
static   https/1.1       576k       577k    +0.1%     11.19    11.24     0.46    0.46  5/5     within noise
```

The HTTP/2 runs report no p99 (fitbench's HTTP/2 load generator gives none), so they are judged by requests a second alone.

Requests a second each round (thousands), A then B:

| scenario | protocol | A | B |
| --- | --- | --- | --- |
| fixed | h2 | 5205, 5244, 5197, 5192, 5229 | 5199, 5254, 5153, 5214, 5124 |
| fixed | h2c | 5650, 5648, 5628, 5663, 5619 | 5644, 5612, 5621, 5620, 5641 |
| fixed | https/1.1 | 605, 609, 610, 608, 606 | 609, 608, 607, 607, 607 |
| proxy | h2 | 238, 239, 239, 239, 239 | 239, 240, 235, 239, 240 |
| proxy | h2c | 244, 244, 246, 244, 246 | 245, 246, 241, 245, 246 |
| proxy | https/1.1 | 253, 253, 254, 255, 254 | 254, 254, 251, 253, 254 |
| static | h2 | 2713, 2708, 2690, 2716, 2677 | 2709, 2691, 2714, 2689, 2688 |
| static | h2c | 2995, 2992, 3020, 3002, 2995 | 2957, 3002, 2993, 2980, 2999 |
| static | https/1.1 | 576, 575, 575, 577, 577 | 577, 577, 576, 578, 578 |

Every change is under the 1% noise and the rounds' ranges overlap. With the HTTP/1.1 run, moving code between crates changed none of the four protocols.
