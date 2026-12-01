#!/bin/sh
# run.sh runs fit's sync benchmark (fit's bench/sync, dev-plan I200 and fit's I193) on the
# benchmark host with akit among the movers, without waiting for it (docs/rules.md, rules 23-24
# and 30; bench/sync/README.md):
#
#   bench/sync/run.sh [options] [REF]   start a run of akit at REF (default: work, the working
#                                       tree); prints its id and returns
#   bench/sync/run.sh -report ID        fetch it into bench/results/ID and print its tables
#   bench/sync/run.sh -wait ID          wait for it to finish, then -report it
#
# Options:
#
#   -scenarios LIST   plan (default: fit's plan.sh, every item and the scored report), or
#                     scenarios of fit's run.sh, comma-separated: files, files-loki, mysql-es,
#                     mysql-kafka, pg-kafka, mysql-batch, rabbitmq-kafka, mssql-kafka (and
#                     mqtt-kafka, mqtt-influxdb, which akit does not run yet)
#   -n ROUNDS         rounds of each item, the movers' order alternating        (default: 3)
#   -movers LIST      the movers, comma-separated, for -scenarios other than plan (default:
#                     each scenario's: fit, akit, akit-base with -base, and fit's rivals)
#   -base REF         akit at REF too, as the mover akit-base, for a same-run comparison of two
#                     builds (the per-sink counters of I196: -base 80f0225a)
#   -env VARS         fit's run.sh's environment, as 'SIZE=smoke RECORDS=100000'
#   -dry              stage and build everything, print the run's script, start nothing and
#                     remove what was staged for it: a check of the harness that measures
#                     nothing (rule 30)
#
# The run waits on the host for /root/bench.lock alone (quiet.sh), so it measures a quiet host.
set -eu
. "$(cd "$(dirname "$0")/.." && pwd)/lib.sh"
sync_here="$here/sync"

report() {
	id=$1
	out="$here/results/$id"
	mkdir -p "$out"
	$BENCH_SSH "cd $BENCH_DIR/runs/$id && tar cf - params ref status run.log results 2>/dev/null" |
		tar xf - -C "$out" 2>/dev/null || true
	if [ -e "$out/status" ]; then
		echo "bench: $id: $(cat "$out/status"); akit $(cat "$out/ref")"
	else
		echo "bench: $id: still running"
	fi
	for f in tables.md scores.md; do
		[ -e "$out/results/$f" ] && cat "$out/results/$f"
	done
	return 0
}

case "${1:-}" in
-report)
	report "$2"
	exit 0
	;;
-wait)
	until $BENCH_SSH "test -e $BENCH_DIR/runs/$2/status"; do sleep 60; done
	report "$2"
	exit 0
	;;
esac

scenarios=plan rounds=3 movers="" base="" envs="" dry=""
while [ $# -gt 1 ] || { [ $# -eq 1 ] && case "$1" in -*) true ;; *) false ;; esac; }; do
	case "$1" in
	-scenarios) scenarios=$2 ;;
	-n) rounds=$2 ;;
	-movers) movers=$2 ;;
	-base) base=$2 ;;
	-env) envs=$2 ;;
	-dry)
		dry=1
		shift
		continue
		;;
	*) die "unknown option $1" ;;
	esac
	shift 2
done
ref=${1:-work}
case $rounds in '' | *[!0-9]*) die "-n takes a number, not $rounds" ;; esac
for v in $envs; do
	case $v in [A-Z_]*=*) ;; *) die "-env takes VAR=VALUE words, not $v" ;; esac
done
[ "$scenarios" = plan ] && [ -n "$movers" ] && die "-movers is for -scenarios other than plan"

id=sync-$(date +%Y%m%d-%H%M%S)
stage_fit
# fit's sync harness: syncbench built beside fit, and akit overlaid on fit's bench/sync
# (overlay.sh: the movers akit and akit-base, akit's configs).
COPYFILE_DISABLE=1 tar --no-xattrs -cf - -C "$sync_here" overlay.sh mover.sh configs/akit |
	$BENCH_SSH "rm -rf $BENCH_DIR/sync-overlay && mkdir -p $BENCH_DIR/sync-overlay && tar xf - -C $BENCH_DIR/sync-overlay"
$BENCH_SSH "$host_path; cd $fit_dir && flock -s /root/bench.lock sh -c '
	CGO_ENABLED=0 go build -o bin/syncbench ./bench/sync/syncbench &&
	sh $BENCH_DIR/sync-overlay/overlay.sh bench/sync'" ||
	die "staging fit's sync harness on the host failed"
desc=$(stage_akit "$ref" "$id")
akit_rev=$(echo "$desc" | sed -n 's/.*(\([0-9a-f]*\)).*/\1/p')
[ -n "$akit_rev" ] || akit_rev=$(git -C "$root" rev-parse --short HEAD)-work
base_env=""
if [ -n "$base" ]; then
	base_desc=$(stage_akit "$base" "$id-base")
	base_rev=$(echo "$base_desc" | sed -n 's/.*(\([0-9a-f]*\)).*/\1/p')
	base_env="AKIT_BASE_IMAGE=akit-bench:$id-base AKIT_BASE_REV=$base_rev"
	desc="$desc, base $base_desc"
fi

dir="$BENCH_DIR/runs/$id"
$BENCH_SSH "mkdir -p $dir && cat > $dir/params && echo '$desc' > $dir/ref" <<EOP
scenarios=$scenarios rounds=$rounds movers=$movers base=$base env=$envs fit=$fit_rev
EOP
# The run, on the host: fit's plan.sh, or fit's run.sh once a scenario, then benchreport's
# tables; the results under $dir/results. Everything fit's run.sh starts is labelled with
# PREFIX asb and removed as it ends (fit's cleanup); the images and sources made for the run go
# after it (rule 29).
if [ "$scenarios" = plan ]; then
	body="sh bench/sync/plan.sh -n $rounds $id && mv bench/results/sync-$id $dir/results"
else
	body="mkdir -p $dir/results && code=0 &&
for s in $(echo "$scenarios" | tr , ' '); do
	sh bench/sync/run.sh -n $rounds ${movers:+-movers $movers} -o $dir/results \$s >> $dir/run.log 2>&1 || code=\$?
done
for f in $dir/results/*.json; do
	[ -e \"\$f\" ] && bin/benchreport -in \"\$f\" >> $dir/results/tables.md 2>&1
done
exit \$code"
fi
$BENCH_SSH "cat > $dir/run.sh && chmod +x $dir/run.sh" <<EOP
#!/bin/sh
cd $fit_dir
export FIT_REV=$fit_rev BIN=$fit_dir/bin BENCHREPORT=$fit_dir/bin/benchreport PREFIX=asb
export AKIT_IMAGE=akit-bench:$id AKIT_REV=$akit_rev $base_env $envs
$QUIET run sh -c '$body' >> $dir/run.log 2>&1
code=\$?
echo "exit \$code" > $dir/status
docker rmi akit-bench:$id ${base:+akit-bench:$id-base} >/dev/null 2>&1 || true
rm -rf $BENCH_DIR/src-$id ${base:+$BENCH_DIR/src-$id-base}
EOP
if [ -n "$dry" ]; then
	$BENCH_SSH "cat $dir/run.sh; cd $fit_dir && grep -c 'akit | akit-base)' bench/sync/run.sh &&
		sh -n bench/sync/run.sh && ls bench/sync/configs/akit bin && docker image ls akit-bench | grep '$id';
		docker rmi akit-bench:$id ${base:+akit-bench:$id-base} >/dev/null; rm -rf $dir $BENCH_DIR/src-$id ${base:+$BENCH_DIR/src-$id-base}"
	echo "bench: $id staged and removed (-dry); nothing ran"
	exit 0
fi
$BENCH_SSH "cd $dir && setsid nohup ./run.sh > /dev/null 2>&1 < /dev/null &" </dev/null
echo "bench: started $id on the benchmark host; bench/sync/run.sh -report $id (or -wait $id)"
