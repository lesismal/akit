#!/bin/bash
# pack1205.sh: parse and score the 2026-12-06 rerun.
D=/root/arena/ha1206; T=/root/arena/ha1202/tools
rm -rf $D/pack; mkdir -p $D/pack
python3 $T/parse.py $D/pack /root/arena/logs/ha1206-r1 /root/arena/logs/ha1206-r2 /root/arena/logs/ha1206-r3 || { echo PARSEFAIL; exit 1; }
cd /root/arena/lesismal/scripts || exit 1
for t in r1 r2 r3 median; do
  python3 $D/composite_infra.py $D/pack/results-$t h6-akit h6-akit-tuned h6-akit-evloop h6-fit-main fit nginx okena naati > $D/pack/composite-$t.json || echo FAIL $t
done
cp $D/pack/results-median/points.json $D/pack/points-median.json 2>/dev/null || echo NOPOINTS
python3 $D/gen1206.py $D/pack > $D/pack/tables.md && wc -l $D/pack/tables.md
