#!/bin/bash
# prep.sh: 2026-12-06 HttpArena infrastructure run: akit main b5b17819 in akio's three modes,
# fit main 2d623d65 (fit-main); nginx, okena and fit are HttpArena's own entries, untouched.
set -e
D=/root/arena/ha1206; F=/root/arena/lesismal/frameworks; A=/root/arena/akit-ha/akit
REV=b5b17819e881221d850b35fde41d481a60d64305
mkakit() { # NAME DISPLAY SCHEDULING ENV...
  n=$1; disp=$2; sch=$3; shift 3
  rm -rf $F/$n; cp -r $A $F/$n
  sed -i "s/rev = \"[0-9a-f]*\"/rev = \"$REV\"/" $F/$n/Cargo.toml
  sed -i "s/^\tscheduling .*/\tscheduling $sch/" $F/$n/akit.conf
  sed -i '/^ENV AKIO_/d' $F/$n/Dockerfile
  for e in "$@"; do sed -i "/^EXPOSE/i ENV $e" $F/$n/Dockerfile; done
  sed -i "s/\"display_name\": \"[^\"]*\"/\"display_name\": \"$disp\"/" $F/$n/meta.json
  sed -i "s/akit main 67427efb (akio 78e11e30)/akit main b5b17819 (akio bcc7879e)/" $F/$n/meta.json
}
mkakit h6-akit akit work_stealing AKIO_DEFAULT_BACKEND=epoll
mkakit h6-akit-tuned akit-tuned event_loops AKIO_DEFAULT_BACKEND=uring
mkakit h6-akit-evloop akit-evloop event_loops AKIO_DEFAULT_BACKEND=epoll
rm -rf $F/h6-fit-main; cp -r $F/fit $F/h6-fit-main
sed -i "s/\"display_name\": \"[^\"]*\"/\"display_name\": \"fit-main\"/" $F/h6-fit-main/meta.json
docker run --rm -v $F/h6-fit-main:/app -w /app golang:1.27.3-alpine sh -c 'apk add -q git >/dev/null; go get github.com/lesismal/fit@2d623d6564bd464e7e1ba6df1a9e84489099701a && go mod tidy'
grep -E "lesismal/(fit|fib)" $F/h6-fit-main/go.mod
for n in h6-akit h6-akit-tuned h6-akit-evloop; do echo "== $n"; grep -E "^ENV|^CMD" $F/$n/Dockerfile; grep scheduling $F/$n/akit.conf | tail -1; grep -c $REV $F/$n/Cargo.toml; done
