#!/usr/bin/env python3
"""gen.py PACK_DIR -> markdown tables on stdout (composite, per test, akio A/B)."""
import json, sys, statistics as st, re
from collections import defaultdict

D = sys.argv[1]
rows = json.load(open(f"{D}/rows.json"))
for _r in rows:
    _r["fw"] = {"h6-akit": "akit", "h6-akit-tuned": "akit-tuned", "h6-akit-evloop": "akit-evloop", "h6-fit-main": "fit-main"}.get(_r["fw"], _r["fw"])
FWS = ["akit", "akit-tuned", "akit-evloop", "fit-main", "fit", "nginx", "okena", "naati"]
DISP = {"h6-akit": "akit", "h6-akit-tuned": "akit-tuned", "h6-akit-evloop": "akit-evloop", "h6-fit-main": "fit-main"}
FAM = ["h1", "h2", "h3", "grpc", "ws"]
comp = {t: json.load(open(f"{D}/composite-{t}.json")) for t in ("r1", "r2", "r3", "median")}
pts = json.load(open(f"{D}/points-median.json"))["points"]
comp = {t: {DISP.get(k, k): v for k, v in c.items()} for t, c in comp.items()}
pts = {DISP.get(k, k): v for k, v in pts.items()}


def mib(s):
    m = re.match(r"([\d.]+)(KiB|MiB|GiB|B)", s or "")
    return float(m.group(1)) * {"B": 1 / 2**20, "KiB": 1 / 1024, "MiB": 1, "GiB": 1024}[m.group(2)] if m else None


def fnum(v):
    if v is None:
        return "–"
    if v >= 1e6:
        return f"{v / 1e6:.2f}M"
    if v >= 1e4:
        return f"{v / 1e3:.0f}k"
    if v >= 1e3:
        return f"{v / 1e3:.1f}k"
    return f"{v:.0f}"


def flat(v):
    if v is None:
        return "–"
    return f"{v * 1000:.0f}µs" if v < 1 else (f"{v:.2f}ms" if v < 10 else f"{v:.1f}ms")


print("## composite\n")
print("| framework | " + " | ".join(f"{f} (median results; r1/r2/r3)" for f in FAM) + " | sum |")
print("|---|" + "---:|" * (len(FAM) + 1))
tot = {}
for fw in FWS:
    cells = []
    s = 0
    for f in FAM:
        vals = [comp[t].get(fw, {}).get(f, {}).get("score") for t in ("r1", "r2", "r3")]
        if vals[0] is None:
            cells.append("—")
            continue
        m = comp["median"][fw][f]["score"]  # same source as the rank: the scorer run on the median results
        s += m
        rk = comp["median"][fw][f]["rank"]
        cells.append(f"**{m:.0f}** (#{rk}) <sub>{'/'.join(f'{v:.0f}' if v is not None else '–' for v in vals)}</sub>")
    tot[fw] = s
    print(f"| {fw} | " + " | ".join(cells) + f" | {s:.0f} |")

print("\n## points per scored profile (median-of-rounds results through HttpArena's scorer, 0–1000)\n")
pids = sorted({p for f in pts for p in pts[f]})
print("| profile | " + " | ".join(FWS) + " |")
print("|---|" + "---:|" * len(FWS))
for p in pids:
    print(f"| {p} | " + " | ".join(f"{pts.get(fw, {}).get(p):.0f}" if pts.get(fw, {}).get(p) is not None else "—" for fw in FWS) + " |")

g = defaultdict(list)
for r in rows:
    g[(r["prof"], r["conns"], r["fw"])].append(r)
keys = []
for r in rows:
    k = (r["prof"], r["conns"])
    if k not in keys:
        keys.append(k)
order = ["baseline", "pipelined", "limited-conn", "async", "latency-10k", "latency-1m", "json-comp", "json-tls", "8gbit", "static-tls",
         "baseline-h2", "static-h2", "baseline-h2c", "json-h2c", "baseline-h3", "static-h3", "unary-grpc", "unary-grpc-tls",
         "echo-ws", "echo-ws-pipeline", "echo-ws-limited"]
keys.sort(key=lambda k: (order.index(k[0]), k[1]))


def med(rs, k):
    v = [r[k] for r in rs if r.get(k) is not None]
    return st.median(v) if v else None


print("\n## per test\n")
print("Median of 3 rounds (each round's figure is benchmark.sh's best of 3 runs). `±` half the min–max spread of the rounds. "
      "CPU = HttpArena's average docker-stats CPU% during the best run (800% = all 8 server CPUs); Mem = its peak. "
      "Fixed-rate rows give CPU µs per request (exact, cgroup) and the achieved rate ratio.\n")
for prof, conns in keys:
    fixed = prof in ("latency-10k", "latency-1m", "8gbit")
    print(f"\n### {prof} · {conns}c\n")
    if fixed:
        print("| framework | achieved req/s | rate ratio | CPU µs/req | p50 | p99 | mean | Mem peak |")
        print("|---|---:|---:|---:|---:|---:|---:|---:|")
    else:
        print("| framework | req/s | ± | p50 | p99 | CPU % | Mem peak |")
        print("|---|---:|---:|---:|---:|---:|---:|")
    present = [fw for fw in FWS if g.get((prof, conns, fw))]
    best = max((med(g[(prof, conns, fw)], "rps") or 0) for fw in present) if present else 0
    for fw in present:
        rs = g[(prof, conns, fw)]
        rps = med(rs, "rps")
        v = [r["rps"] for r in rs]
        mem = st.median([mib(r["mem"]) for r in rs])
        if fixed:
            print(f"| {fw} | {fnum(rps)} | {med(rs, 'rate_ratio'):.3f} | {med(rs, 'cpu_per_req'):.2f} | {flat(med(rs, 'p50'))} | {flat(med(rs, 'p99'))} | {flat(med(rs, 'mean'))} | {mem:.0f} MiB |")
        else:
            pm = (max(v) - min(v)) / 2 / rps * 100 if rps else 0
            b = "**" if rps == best else ""
            print(f"| {fw} | {b}{fnum(rps)}{b} | {pm:.1f}% | {flat(med(rs, 'p50'))} | {flat(med(rs, 'p99'))} | {med(rs, 'cpu'):.0f} | {mem:.0f} MiB |")
    missing = [fw for fw in FWS if fw not in present]
    if missing:
        print(f"\nNot subscribed: {', '.join(missing)}.")

print("\n## akit entries against akit-evloop (event loops + epoll)\n")
print("| test | akit req/s | akit-tuned req/s | akit-evloop req/s | akit / evloop | tuned / evloop | akit p99 | tuned p99 | evloop p99 |")
print("|---|---:|---:|---:|---:|---:|---:|---:|---:|")
for prof, conns in keys:
    a, t, b = (g.get((prof, conns, f)) for f in ("akit", "akit-tuned", "akit-evloop"))
    if not a or not t or not b:
        continue
    fixed = prof in ("latency-10k", "latency-1m", "8gbit")
    k = "cpu_per_req" if fixed else "rps"
    lab = "cpu/req " if fixed else ""
    print(f"| {prof} {conns}c | {fnum(med(a, 'rps'))} | {fnum(med(t, 'rps'))} | {fnum(med(b, 'rps'))} | {lab}{med(a, k) / med(b, k):.3f} | {lab}{med(t, k) / med(b, k):.3f} | {flat(med(a, 'p99'))} | {flat(med(t, 'p99'))} | {flat(med(b, 'p99'))} |")
