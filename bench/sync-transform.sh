#!/bin/sh
# sync-transform.sh runs the WASM transform's benchmark on the benchmark host (I172b, fit's
# I165b's): akit's crates/akit-sync/benches/sync_transform.rs and fit's BenchmarkSyncTransform
# (plugin/wasm/sync_test.go, at bench/FIT_REV) one after the other, each alone on the host. It
# waits for both to end and keeps their output in bench/results/sync-transform-<time>.
#
#   bench/sync-transform.sh [options] [REF]   akit at REF (default: work, the working tree)
#
# Options:
#
#   -secs S       how long each of akit's cases runs        (default: 2)
#   -records N    the records of akit's pipelines            (default: 200000)
#   -count N      fit's -count, and akit's runs              (default: 3)
#
# Builds take /root/bench.lock shared; the measured runs take it alone, through the host's
# quiet.sh (docs/rules.md, rule 23). Only the maintainer runs it (rule 30).
set -eu
. "$(cd "$(dirname "$0")" && pwd)/lib.sh"

secs=2
records=200000
count=3
while [ $# -gt 1 ] || { [ $# -eq 1 ] && case "$1" in -*) true ;; *) false ;; esac; }; do
	case "$1" in
	-secs) secs=$2 ;;
	-records) records=$2 ;;
	-count) count=$2 ;;
	*) die "unknown option $1" ;;
	esac
	shift 2
done
ref=${1:-work}

id=sync-transform-$(date +%Y%m%d-%H%M%S)
git -C "$FIT_REPO" cat-file -e "$fit_rev^{commit}" 2>/dev/null ||
	die "fit $fit_rev is not in $FIT_REPO (set FIT_REPO, or fetch it there)"
fit_dir="$BENCH_DIR/fit-$(echo "$fit_rev" | cut -c1-12)"
if ! $BENCH_SSH "test -e $fit_dir/.staged"; then
	echo "sync-transform: uploading fit $(echo "$fit_rev" | cut -c1-8)"
	git -C "$FIT_REPO" archive --format=tar "$fit_rev" |
		$BENCH_SSH "mkdir -p $fit_dir && tar xf - -C $fit_dir && touch $fit_dir/.staged"
fi
src="$BENCH_DIR/src-$id"
upload_akit "$ref" "$src"
echo "sync-transform: building akit $desc and fit's test binary on the host"
bench_env="BENCH_SECS=$secs BENCH_RECORDS=$records"
$BENCH_SSH "$host_path; flock -s /root/bench.lock sh -c '
	cd $src && cargo bench -q -p akit-sync --features bench --bench sync_transform \
		--target-dir $BENCH_DIR/target --no-run &&
	cd $fit_dir && go test -c -o $src/fit-wasm.test ./plugin/wasm'" ||
	die "building the benchmarks on the host failed"

out="$here/results/$id"
mkdir -p "$out"
echo "$desc" > "$out/ref"
echo "secs=$secs records=$records count=$count fit=$fit_rev" > "$out/params"
echo "sync-transform: running akit's benchmark ($count runs)"
$BENCH_SSH "$host_path; cd $src && for i in \$(seq 1 $count); do
	echo \"# run \$i\"
	$QUIET run env $bench_env cargo bench -q -p akit-sync --features bench --bench sync_transform \
		--target-dir $BENCH_DIR/target
done" 2>&1 | grep -v '^stopped\|^restored' | tee "$out/akit.txt"
echo "sync-transform: running fit's BenchmarkSyncTransform (-count $count)"
$BENCH_SSH "cd $fit_dir/plugin/wasm && $QUIET run $src/fit-wasm.test -test.run '^\$' \
	-test.bench BenchmarkSyncTransform -test.benchmem -test.count $count" 2>&1 |
	grep -v '^stopped\|^restored' | tee "$out/fit.txt"
# Rule 29: what the run made goes when it ends.
$BENCH_SSH "rm -rf $src"
echo "sync-transform: results in bench/results/$id"
