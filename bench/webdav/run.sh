#!/bin/bash
# WebDAV benchmark: fit vs akit on one config; run under /root/akio-bench/quiet.sh run (exclusive).
set -u
W=/root/wdbench
OUT=$W/results/run-$(date +%Y%m%d-%H%M%S).jsonl
LG="taskset -c 8-15 $W/bin/loadgen -warm 3s -d 10s"
B=http://127.0.0.1:18800
cd $W
echo "out $OUT"
case_() { # server label args...
  local s=$1 l=$2; shift 2
  local r; r=$($LG -label "$l" "$@" 2>&1 | tail -1)
  echo "{\"server\":\"$s\",\"round\":$ROUND,\"case\":$r}" | tee -a $OUT
}
bench() { # server
  local s=$1 pid t0
  docker exec wdbench-redis redis-cli FLUSHALL >/dev/null
  rm -rf $W/data/dav/put/* $W/data/dav/l* $W/data/rdav/*
  t0=$(date +%s.%N)
  if [ $s = fit ]; then taskset -c 0-7 $W/bin/fit run -c $W/cfg.json > $W/results/$s.log 2>&1 &
  else taskset -c 0-7 $W/bin/akit run -c $W/cfg.json > $W/results/$s.log 2>&1 & fi
  pid=$!
  for i in $(seq 1 1200); do
    code=$(curl -s -o /dev/null -w '%{http_code}' -X PROPFIND -H 'Depth: 0' $B/media/lib4/ || true)
    [ "$code" = 207 ] && break; sleep 0.5
  done
  echo "{\"server\":\"$s\",\"round\":$ROUND,\"ready_s\":$(printf "%.3f" "$(echo "$(date +%s.%N) - $t0" | bc)"),\"code\":\"$code\"}" | tee -a $OUT
  case_ $s get-dav-1k   -mode get -c 64 -url $B/dav/f1k
  case_ $s get-dav-1m   -mode get -c 64 -url $B/dav/f1m
  case_ $s get-dav-64m  -mode get -c 8  -url $B/dav/f64m
  case_ $s get-static-1k  -mode get -c 64 -url $B/static/f1k
  case_ $s get-static-1m  -mode get -c 64 -url $B/static/f1m
  case_ $s get-static-64m -mode get -c 8  -url $B/static/f64m
  case_ $s put-len-1k   -mode put -c 64 -size 1024     -url "$B/dav/put/w{w}"
  case_ $s put-len-1m   -mode put -c 32 -size 1048576  -url "$B/dav/put/w{w}"
  case_ $s put-len-64m  -mode put -c 8  -size 67108864 -url "$B/dav/put/w{w}"
  case_ $s put-chk-1k   -mode put -c 64 -size 1024     -chunked -url "$B/dav/put/w{w}"
  case_ $s put-chk-1m   -mode put -c 32 -size 1048576  -chunked -url "$B/dav/put/w{w}"
  case_ $s put-chk-64m  -mode put -c 8  -size 67108864 -chunked -url "$B/dav/put/w{w}"
  case_ $s propfind-1k  -mode propfind -c 16 -url $B/dav/d1k/
  case_ $s propfind-10k -mode propfind -c 8  -url $B/dav/d10k/
  case_ $s lock-mem     -mode lock -c 64 -url "$B/dav/l{w}"
  case_ $s lock-redis   -mode lock -c 64 -url "$B/rdav/l{w}"
  case_ $s lib-propfind -mode propfind -c 16 -url $B/media/lib0/
  case_ $s lib-get      -mode get -c 64 -url "$B/media/lib0/item{w}.mp4"
  echo "{\"server\":\"$s\",\"round\":$ROUND,\"vmhwm_kb\":$(awk '/VmHWM/{print $2}' /proc/$pid/status)}" | tee -a $OUT
  kill $pid; wait $pid 2>/dev/null
}
for ROUND in 1 2; do
  if [ $ROUND = 1 ]; then order="fit akit"; else order="akit fit"; fi
  for s in $order; do bench $s; done
done
echo ALLDONE
