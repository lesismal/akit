#!/bin/sh
# overlay.sh adds akit to a copy of fit's sync benchmark (fit's bench/sync, at bench/FIT_REV),
# leaving fit's own files in fit's repository as they are (akit's bench/sync/README.md):
#
#   bench/sync/overlay.sh FIT_BENCH_SYNC
#
# FIT_BENCH_SYNC is the copy's bench/sync. It gets akit's configs (configs/akit) and, in its
# run.sh:
#   - the movers akit and akit-base (mover.sh), before the arm that refuses an unknown mover;
#   - akit among the movers of each scenario akit runs (SCENARIOS below), and akit-base after it
#     when AKIT_BASE_IMAGE is set, so that plan.sh's items and a run.sh without -movers measure
#     them beside fit and the others;
#   - akit's commit (AKIT_REV) and image (AKIT_IMAGE), and akit-base's when there is one, in the
#     results' params and images.
# It refuses a run.sh it does not recognize, so that a change of fit's harness is seen, not
# overlaid wrongly. Run again on the same copy, it changes nothing more.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
# The scenarios akit runs: every one of fit's run.sh (MQTT's, mqtt-kafka and mqtt-influxdb, since
# I205 brought the mqtt source).
SCENARIOS="files files-loki mysql-es mysql-kafka pg-kafka mysql-batch rabbitmq-kafka mqtt-kafka mssql-kafka mqtt-influxdb"

[ $# -eq 1 ] || {
	sed -n '2,/^set -eu/p' "$0" | sed '$d; s/^# \{0,1\}//' >&2
	exit 2
}
dst=$1
run=$dst/run.sh
[ -f "$run" ] || {
	echo "overlay.sh: no $run" >&2
	exit 1
}
mkdir -p "$dst/configs/akit"
cp "$here"/configs/akit/*.conf "$dst/configs/akit/"
grep -q 'akit | akit-base)' "$run" && exit 0

# Each anchor once, or fit's run.sh changed: look at it before overlaying.
for a in '^mover_up() {$' '^	\*)$' 'has no mover \$1' '-param "size=\$SIZE"' '^movers=\${movers:-\$all}$'; do
	n=$(grep -c -e "$a" "$run" || true)
	case $a in '^	\*)$') [ "$n" -ge 1 ] ;; *) [ "$n" -eq 1 ] ;; esac || {
		echo "overlay.sh: $run is not the run.sh overlay.sh knows (\"$a\" found $n times)" >&2
		exit 1
	}
done

tmp=$run.akit
# The movers: mover.sh, before the "*)" arm that refuses an unknown mover in mover_up.
awk -v mover="$here/mover.sh" '
	/^mover_up\(\) \{$/ { inup = 1 }
	inup && /^	\*\)$/ { held = $0; next }
	held != "" {
		if ($0 ~ /has no mover \$1/) {
			while ((getline l < mover) > 0) print l
			close(mover)
			inup = 0
		}
		print held
		held = ""
	}
	{ print }
' "$run" >"$tmp"
grep -q 'akit | akit-base)' "$tmp" || {
	echo "overlay.sh: the movers did not go into $run" >&2
	rm -f "$tmp"
	exit 1
}
# akit among each scenario's movers, after fit: a line of scenarios split where akit runs some
# and not others; akit's commit and images in the results.
awk -v runs=" $SCENARIOS " '
	/^[a-z| -]+\) all=fit,[a-z,-]+ ;;$/ {
		i = index($0, ")")
		pats = substr($0, 1, i - 1)
		rest = substr($0, i + 1)
		n = split(pats, p, / \| /)
		with = ""
		without = ""
		for (k = 1; k <= n; k++) {
			if (index(runs, " " p[k] " ")) with = with (with == "" ? "" : " | ") p[k]
			else without = without (without == "" ? "" : " | ") p[k]
		}
		if (with != "") {
			r = rest
			sub(/all=fit,/, "all=fit,akit,${AKIT_BASE_IMAGE:+akit-base,}", r)
			print with ")" r
		}
		if (without != "") print without ")" rest
		next
	}
	{ print }
' "$tmp" | sed \
	-e 's/-param "size=\$SIZE"/& -param "akit=${AKIT_REV:-unknown}" ${AKIT_BASE_REV:+-param "akit_base=$AKIT_BASE_REV"}/' \
	-e 's/^images="-image base=\$BASE_IMAGE"$/images="-image base=$BASE_IMAGE${AKIT_IMAGE:+ -image akit=$AKIT_IMAGE}${AKIT_BASE_IMAGE:+ -image akit-base=$AKIT_BASE_IMAGE}"/' \
	>"$run"
rm -f "$tmp"
for s in $SCENARIOS; do
	grep -Eq "^([a-z| -]* )?$s( |\)).*all=fit,akit,[$]" "$run" || {
		echo "overlay.sh: akit did not go among $s's movers in $run" >&2
		exit 1
	}
done
grep -q 'akit=${AKIT_REV' "$run" && grep -q ' -image akit=\$AKIT_IMAGE}' "$run" || {
	echo "overlay.sh: akit's params did not go into $run" >&2
	exit 1
}
