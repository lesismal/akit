"""Summarize a wdbench run's JSONL: one row per case, fit and akit means of the rounds."""
import json
import sys
from collections import defaultdict

import re
rows = [json.loads(re.sub(r"(:)(\.\d)", r"\g<1>0\2", l)) for l in open(sys.argv[1]) if l.strip().startswith("{")]
cases = defaultdict(lambda: defaultdict(list))
extra = defaultdict(lambda: defaultdict(list))
order = []
for r in rows:
    s = r["server"]
    if "case" in r:
        c = r["case"]
        if c["label"] not in order:
            order.append(c["label"])
        cases[c["label"]][s].append(c)
    for k in ("ready_s", "vmhwm_kb"):
        if k in r:
            extra[k][s].append(float(r[k]))


def mean(xs):
    return sum(xs) / len(xs) if xs else 0.0


def spread(xs):
    m = mean(xs)
    return (max(xs) - min(xs)) / m * 100 if m else 0.0


print("| case | fit ops/s | akit ops/s | akit/fit | fit MB/s | akit MB/s | fit p99 ms | akit p99 ms | spread fit/akit % | errors fit/akit |")
print("| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |")
for label in order:
    f, a = cases[label]["fit"], cases[label]["akit"]
    fo, ao = [x["ops_s"] for x in f], [x["ops_s"] for x in a]
    mb = lambda xs: mean([x["down_MB_s"] + x["up_MB_s"] for x in xs])
    ratio = mean(ao) / mean(fo) if mean(fo) else 0
    print(
        f"| {label} | {mean(fo):,.0f} | {mean(ao):,.0f} | {ratio:.2f} | {mb(f):,.0f} | {mb(a):,.0f} "
        f"| {mean([x['p99_ms'] for x in f]):.1f} | {mean([x['p99_ms'] for x in a]):.1f} "
        f"| {spread(fo):.0f}/{spread(ao):.0f} | {sum(x['errors'] for x in f)}/{sum(x['errors'] for x in a)} |"
    )
for k, v in extra.items():
    print(f"\n{k}: fit {mean(v['fit']):,.1f}, akit {mean(v['akit']):,.1f} (rounds: fit {v['fit']}, akit {v['akit']})")
