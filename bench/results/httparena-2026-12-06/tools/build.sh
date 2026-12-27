#!/bin/bash
D=/root/arena/ha1206; F=/root/arena/lesismal/frameworks
for n in h6-akit h6-akit-tuned h6-akit-evloop h6-fit-main fit nginx okena; do
  (cd $F/$n && flock -s /root/bench.lock docker build -t httparena-$n . > $D/build-$n.log 2>&1) \
    && echo "built $n $(date +%T)" >> $D/build.status || echo "BUILDFAIL $n $(date +%T)" >> $D/build.status
done
echo BUILDDONE >> $D/build.status
