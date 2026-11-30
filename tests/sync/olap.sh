#!/bin/sh
# Apache Doris and StarRocks in Docker for akit-sync-doris's interop tests (I209, fit's
# test/sync/olap.sh), the run the progress log's I209 entry describes: Doris 2.1.10 as a frontend
# (apache/doris:fe-2.1.10) and a backend (be-2.1.10) sharing one network namespace, the backend
# registered as 127.0.0.1, and StarRocks 3.4.8 (starrocks/allin1-ubuntu:3.4.8), started as fit's
# olap.sh starts them but with no port published. The test binary, built here with
#
#   cargo test -p akit-sync-doris --lib --no-run
#
# runs inside each server's network namespace (nsenter -n, so as root: sudo when not), with
#
#   <binary> --ignored --test-threads=1 [args]
#
# so that every load goes to the frontend (127.0.0.1:8030), StarRocks's too, and follows its
# Stream Load redirect to the backend (127.0.0.1:8040), the SQL to the frontend's 9030, with the
# environment the tests read:
#
#   AKIT_SYNC_DORIS_URL / AKIT_SYNC_DORIS_ADDR          http://127.0.0.1:8030, 127.0.0.1:9030
#   AKIT_SYNC_STARROCKS_URL / AKIT_SYNC_STARROCKS_ADDR  the same, in StarRocks's namespace
#   AKIT_SYNC_INTEROP=required                          a missing server is a failure
#
# AKIO_TEST_BACKEND and AKIO_DEFAULT_BACKEND are passed on (both "uring" for io_uring, rule 25).
# The containers (akit-sync-olap-doris-fe, -doris-be, -starrocks) are removed at exit; KEEP=1
# keeps them, and a second run reuses them. OLAP ("doris starrocks") picks the systems, PREFIX
# (akit-sync-olap-), DORIS_IMAGE_TAG (2.1.10) and STARROCKS_IMAGE the rest. The backends ask
# for vm.max_map_count of 2000000; Doris's check is skipped (SKIP_CHECK_ULIMIT), which is
# enough for the tests. Linux only (nsenter). Load tests and benchmarks are not run here; this
# is the sink's and the source's interop, for the benchmark host (rules 23 and 30).
set -eu

PREFIX=${PREFIX:-akit-sync-olap-}
OLAP=${OLAP:-doris starrocks}
DORIS_TAG=${DORIS_IMAGE_TAG:-2.1.10}
STARROCKS_IMAGE=${STARROCKS_IMAGE:-starrocks/allin1-ubuntu:3.4.8}
ROOT=$(cd "$(dirname "$0")/../.." && pwd)

SUDO=
if [ "$(id -u)" != 0 ]; then
	SUDO=sudo
fi

names() {
	for s in $OLAP; do
		case $s in
		doris) printf '%s ' "${PREFIX}doris-be" "${PREFIX}doris-fe" ;;
		starrocks) printf '%s ' "${PREFIX}starrocks" ;;
		*)
			echo "olap.sh: unknown system $s: doris or starrocks" >&2
			exit 2
			;;
		esac
	done
}
NAMES=$(names)

cleanup() {
	if [ "${KEEP:-}" != 1 ]; then
		# shellcheck disable=SC2086
		docker rm -f $NAMES >/dev/null 2>&1 || true
	fi
}
trap cleanup EXIT INT TERM

# up name args...: starts the container, or the one kept from a run before.
up() {
	name=$1
	shift
	if docker inspect "$name" >/dev/null 2>&1; then
		docker start "$name" >/dev/null
		return 0
	fi
	docker run -d --name "$name" "$@" >/dev/null
}

# wait_sql name: waits, at most 6 minutes for each step, until the frontend sees a live backend
# and can make a table of one replica (a backend reported alive may not take tablets yet).
wait_sql() {
	name=$1
	sql() {
		timeout 30 docker exec "$name" mysql -h127.0.0.1 -P9030 -uroot "$@"
	}
	i=0
	until sql -N -e "SHOW BACKENDS" 2>/dev/null | grep -q true; do
		i=$((i + 1))
		if [ $i -gt 180 ]; then
			echo "olap.sh: $name has no live backend after 6 minutes" >&2
			docker logs --tail 50 "$name" >&2
			exit 1
		fi
		sleep 2
	done
	probe="CREATE DATABASE IF NOT EXISTS akit_olap_probe; DROP TABLE IF EXISTS akit_olap_probe.t;
CREATE TABLE akit_olap_probe.t (id BIGINT) DUPLICATE KEY(id) DISTRIBUTED BY HASH(id) BUCKETS 1 PROPERTIES (\"replication_num\" = \"1\");
DROP DATABASE akit_olap_probe"
	i=0
	until sql -e "$probe" >/dev/null 2>&1; do
		i=$((i + 1))
		if [ $i -gt 180 ]; then
			echo "olap.sh: $name cannot make a table after 6 minutes" >&2
			docker logs --tail 50 "$name" >&2
			exit 1
		fi
		sleep 2
	done
}

for s in $OLAP; do
	case $s in
	doris)
		up "${PREFIX}doris-fe" -e FE_SERVERS=fe1:127.0.0.1:9010 -e FE_ID=1 \
			"apache/doris:fe-$DORIS_TAG"
		up "${PREFIX}doris-be" --network "container:${PREFIX}doris-fe" -e SKIP_CHECK_ULIMIT=true \
			-e FE_SERVERS=fe1:127.0.0.1:9010 -e BE_ADDR=127.0.0.1:9050 "apache/doris:be-$DORIS_TAG"
		;;
	starrocks)
		up "${PREFIX}starrocks" "$STARROCKS_IMAGE"
		;;
	esac
done

# The test binary, built while the servers start.
cd "$ROOT"
BIN=$(cargo test -p akit-sync-doris --lib --no-run --message-format=json |
	sed -n 's/.*"executable":"\([^"]*\)".*/\1/p' | tail -n 1)
if [ -z "$BIN" ] || [ ! -x "$BIN" ]; then
	echo "olap.sh: the test binary of akit-sync-doris was not found" >&2
	exit 1
fi

# Passed on only when set: an empty value is not the default.
pass=
for v in AKIO_TEST_BACKEND AKIO_DEFAULT_BACKEND AKIT_TEST_BINARY_TIMEOUT; do
	eval "val=\${$v:-}"
	if [ -n "$val" ]; then
		pass="$pass $v=$val"
	fi
done

failed=
for s in $OLAP; do
	case $s in
	doris)
		fe=${PREFIX}doris-fe
		vars="AKIT_SYNC_DORIS_URL=http://127.0.0.1:8030 AKIT_SYNC_DORIS_ADDR=127.0.0.1:9030"
		;;
	starrocks)
		fe=${PREFIX}starrocks
		vars="AKIT_SYNC_STARROCKS_URL=http://127.0.0.1:8030 AKIT_SYNC_STARROCKS_ADDR=127.0.0.1:9030"
		;;
	esac
	wait_sql "$fe"
	pid=$(docker inspect -f '{{.State.Pid}}' "$fe")
	echo "olap.sh: $s: $BIN --ignored --test-threads=1 $*, in $fe's network namespace" >&2
	# A hung test binary is reported and killed (rule 31).
	# shellcheck disable=SC2086
	if ! $SUDO nsenter -t "$pid" -n -- env $vars $pass AKIT_SYNC_INTEROP=required \
		"$ROOT/tools/test-timeout.sh" "$BIN" --ignored --test-threads=1 "$@"; then
		failed="$failed $s"
	fi
done

if [ "${KEEP:-}" = 1 ]; then
	echo "kept: $NAMES; remove with: docker rm -f $NAMES" >&2
fi
if [ -n "$failed" ]; then
	echo "olap.sh: failed:$failed" >&2
	exit 1
fi
echo "olap.sh: passed: $OLAP" >&2
