#!/bin/bash
# naati-round.sh R: naati alone, added after rounds 1-3 of the others, into the same round dir.
R=$1
L=/root/arena/logs/ha1206-r$R; mkdir -p $L
cd /root/arena/lesismal
exec 8>/root/fitbench.lock 7>/root/wsfn/bench.lock
flock -x 8; flock -x 7
bash /root/arena/tune.sh
{ date -Is; uptime; } > $L/env-naati.txt
export SKIP_TUNE=true LOADGEN_DOCKER=true GCANNON_CPUS=4-7,12-15 THREADS=8 ASYNC_THREADS=8 H2THREADS=8 H3THREADS=8
PROFS=baseline,pipelined,limited-conn,async,latency-1m,latency-10k,json-comp,json-tls,8gbit,static-tls,baseline-h2,static-h2,baseline-h2c,json-h2c,baseline-h3,static-h3,unary-grpc,unary-grpc-tls,echo-ws,echo-ws-pipeline,echo-ws-limited
[ "$R" = 1 ] && { ./scripts/validate.sh naati > $L/validate_naati.log 2>&1; echo "validate naati rc=$?" >> $L/progress; }
echo "$(date +%T) round $R naati" >> $L/progress
./scripts/benchmark.sh naati $PROFS > $L/r${R}_naati.log 2>&1
