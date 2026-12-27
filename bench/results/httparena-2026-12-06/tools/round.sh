#!/bin/bash
# round.sh R: one round of the 2026-12-06 HttpArena rerun (run under quiet.sh run).
# Frameworks in an order rotated by R (lbench.sh style), every profile each one subscribes to.
R=$1
FWS=(h6-akit h6-akit-tuned h6-akit-evloop h6-fit-main fit nginx okena)
PROFS=baseline,pipelined,limited-conn,async,latency-1m,latency-10k,json-comp,json-tls,8gbit,static-tls,baseline-h2,static-h2,baseline-h2c,json-h2c,baseline-h3,static-h3,unary-grpc,unary-grpc-tls
L=/root/arena/logs/ha1206-r$R; rm -rf $L; mkdir -p $L
cd /root/arena/lesismal
exec 8>/root/fitbench.lock 7>/root/wsfn/bench.lock
flock -x 8; flock -x 7
bash /root/arena/tune.sh
{ date -Is; uname -a; echo "governor(cpu0..15): $(cat /sys/devices/system/cpu/cpu*/cpufreq/scaling_governor | sort | uniq -c | tr "\n" " ")"
  sysctl net.core.rmem_max net.core.wmem_max net.ipv4.tcp_rmem net.ipv4.tcp_wmem net.ipv4.tcp_mem net.core.somaxconn
  uptime; } > $L/env.txt
export SKIP_TUNE=true LOADGEN_DOCKER=true GCANNON_CPUS=4-7,12-15 THREADS=8 ASYNC_THREADS=8 H2THREADS=8 H3THREADS=8
[ "$R" = 1 ] && for v in h6-akit h6-akit-tuned h6-akit-evloop h6-fit-main; do ./scripts/validate.sh $v > $L/validate_$v.log 2>&1; echo "validate $v rc=$?" >> $L/progress; done
n=${#FWS[@]}
for i in $(seq 0 $((n-1))); do
  fw=${FWS[$(( (i + R - 1) % n ))]}
  echo "$(date +%T) round $R $fw" >> $L/progress
  ./scripts/benchmark.sh $fw $PROFS > $L/r${R}_$fw.log 2>&1
done
echo done > $L/done
