#!/bin/bash
# PUTs with the dav root on /dev/shm, no disk under them: fit, akit on epoll, akit on io_uring.
# After setup.sh; run under /root/akio-bench/quiet.sh run (exclusive). cpu_ticks is the server's
# utime+stime over the four cases.
set -u
W=/root/wdbench; B=http://127.0.0.1:18800
sed "s#$W/data/dav#/dev/shm/wdput#" $W/cfg.json > $W/cfg-shm.json
LG="taskset -c 8-15 $W/bin/loadgen -warm 2s -d 6s"
for s in fit epoll uring; do
  rm -rf /dev/shm/wdput; mkdir -p /dev/shm/wdput/put
  if [ $s = fit ]; then taskset -c 0-7 $W/bin/fit run -c $W/cfg-shm.json > $W/results/shm-$s.log 2>&1 &
  else AKIO_DEFAULT_BACKEND=$s taskset -c 0-7 $W/bin/akit run -c $W/cfg-shm.json > $W/results/shm-$s.log 2>&1 & fi
  pid=$!
  for i in $(seq 1 100); do curl -s -o /dev/null -X PROPFIND -H "Depth: 0" $B/dav/ && break; sleep 0.2; done
  echo "== $s io_uring fds: $(ls -la /proc/$pid/fd | grep -c io_uring)"
  t0=$(awk '{print $14+$15}' /proc/$pid/stat)
  $LG -label put-len-1m -mode put -c 32 -size 1048576 -url "$B/dav/put/w{w}"
  $LG -label put-chk-1m -mode put -c 32 -size 1048576 -chunked -url "$B/dav/put/w{w}"
  $LG -label put-len-64m -mode put -c 8 -size 67108864 -url "$B/dav/put/w{w}"
  $LG -label put-chk-64m -mode put -c 8 -size 67108864 -chunked -url "$B/dav/put/w{w}"
  echo "cpu_ticks $(( $(awk '{print $14+$15}' /proc/$pid/stat) - t0 ))"
  kill $pid; wait $pid 2>/dev/null
done
rm -rf /dev/shm/wdput
