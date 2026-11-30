#!/bin/sh
# The golden files of akit's change-event codecs (I192b, crates/akit-sync/src/cdc/testdata),
# written by fit's codecs themselves: builds tools/cdc-golden/main.go against fit (beside akit or
# at FIT_DIR, offline from Go's module cache) and runs it in UTC. Rerun when fit's codecs change,
# after copying fit's sync/kafka/testdata/ticdc-*.jsonl to crates/akit-sync/src/cdc/testdata.
#
#   tools/cdc-golden/run.sh
set -eu
root=$(cd "$(dirname "$0")/../.." && pwd)
fit=$(cd "${FIT_DIR:-$root/../fit}" && pwd)
out=$root/target/cdc-golden
mkdir -p "$out/src"
cp "$root"/tools/cdc-golden/*.go "$fit/go.sum" "$out/src/"
cat >"$out/src/go.mod" <<MOD
module cdcgolden

go 1.24

require github.com/lesismal/fit v0.0.0

replace github.com/lesismal/fit => $fit
MOD
(cd "$out/src" && GOFLAGS=-mod=mod GOPROXY=${GOPROXY:-off} go build -o "$out/fit-cdc" .)
data=$root/crates/akit-sync/src/cdc/testdata
TZ=UTC "$out/fit-cdc" "$data" "$data"
rm -rf "$out"
