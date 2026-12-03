#!/bin/bash
# WebDAV benchmark setup on gpu51: data, builds (shared bench lock), Redis.
set -eu
source ~/.cargo/env
W=/root/wdbench
mkdir -p $W/bin $W/data/dav/put $W/data/rdav $W/data/media $W/results
cd $W/data/dav
[ -f f1k ] || head -c 1024 /dev/urandom > f1k
[ -f f1m ] || head -c 1048576 /dev/urandom > f1m
[ -f f64m ] || head -c 67108864 /dev/urandom > f64m
if [ ! -d d1k ]; then mkdir d1k; for i in $(seq 0 999); do echo "file $i" > d1k/f$i; done; fi
if [ ! -d d10k ]; then mkdir d10k; for i in $(seq 0 9999); do echo "file $i" > d10k/f$i; done; fi
cd $W/data/media
SRC=$W/akit/crates/akit-media/tests/data/medialib/lib/films/bbb.mp4
for l in 0 1 2 3 4; do
  [ -d lib$l ] && continue
  mkdir lib$l; for i in $(seq 0 999); do cp $SRC lib$l/item$i.mp4; done
done
echo "data: $(du -sh $W/data | cut -f1)"
cd $W/loadgen && go build -o $W/bin/loadgen . && echo loadgen built
cd $W/fit && flock -s /root/bench.lock go build -o $W/bin/fit ./cmd/fit && echo fit built
cd $W/akit && CARGO_TARGET_DIR=$W/target flock -s /root/bench.lock cargo build --release -p akit -q && cp $W/target/release/akit $W/bin/akit && echo akit built
docker rm -f wdbench-redis >/dev/null 2>&1 || true
docker run -d --rm --name wdbench-redis -p 127.0.0.1:16379:6379 redis:7.4 --maxmemory-policy noeviction --save "" --appendonly no >/dev/null && echo redis up
