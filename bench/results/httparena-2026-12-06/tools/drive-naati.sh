#!/bin/bash
D=/root/arena/ha1206; S=$D/drive-naati.status
(cd /root/arena/lesismal/frameworks/naati && flock -s /root/bench.lock docker build -t httparena-naati . > $D/build-naati.log 2>&1) \
  && echo "$(date +%T) built naati" >> $S || { echo "$(date +%T) BUILDFAIL naati" >> $S; exit 1; }
while ! grep -q DRIVEDONE $D/drive.status; do sleep 30; done
for r in 1 2 3; do
  sleep 60
  echo "$(date +%T) queue naati round $r" >> $S
  /root/akio-bench/quiet.sh run $D/naati-round.sh $r >> $D/naati-round$r.out 2>&1
  echo "$(date +%T) naati round $r rc=$?" >> $S
done
echo NAATIDONE >> $S
