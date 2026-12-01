#!/bin/sh
# Sync's interop tests against real servers in Docker, by family (I213, fit's test/sync/run.sh and
# its I222 families): each family's servers are started through its own script, its connectors'
# interop tests run with AKIT_SYNC_INTEROP=required (a server missing is a failure, not a skip)
# through tools/test-timeout.sh, and its servers removed before the next family starts (KEEP=1
# keeps them and prints how to remove them).
#
#   tests/sync/run.sh                          every family but the matrix, one after another
#   SYNC_FAMILIES="mq obs" tests/sync/run.sh   those families
#
# The families, and what each runs:
#
#   search    Elasticsearch 8, OpenSearch 2, ClickHouse, Redis 7, Valkey 8, MinIO and SeaweedFS
#             (tests/sync/search.sh): akit-sync-elasticsearch's, -clickhouse's and -s3's
#             ignored tests, akit-sync-redis's interop
#   mysql     MySQL 5.7, 8.0, 8.4, MariaDB 10.11 and 11, TiDB (tests/sync/mysql.sh, which runs
#             akit-sync-mysql's interop tests)
#   postgres  PostgreSQL 13 to 17 (tests/sync/postgres.sh, which runs akit-sync-postgres's)
#   mongo     MongoDB 6, 7 and 8, replica sets (crates/akit-sync-mongo/tests/mongo.sh):
#             akit-sync-mongo's interop
#   kafka     three Kafka brokers and Redpanda (crates/akit-sync-kafka/tests/kafka.sh):
#             akit-sync-kafka's interop
#   tidb      TiDB with TiCDC (tests/sync/tidb.sh) on Kafka, and PostgreSQL 17, which the test
#             writes into: akit-sync-tidb's interop
#   mq        RabbitMQ 3.13 and 4.1, Pulsar 3 and 4, Mosquitto 2 and EMQX 5 (each crate's
#             script): akit-sync-rabbitmq's, -pulsar's and -mqtt's interop; NATS 2.10 and 2.11
#             (tests/sync/nats.sh, which runs akit-sync-nats's). MQ_SYSTEMS ("rabbitmq nats
#             pulsar mqtt") picks them
#   mssql     SQL Server 2022 and 2019, 2025 for TDS 8 strict, and a KDC
#             (crates/akit-sync-mssql/tests/mssql.sh): akit-sync-mssql's interop
#   olap      Doris 2.1 and StarRocks 3.4 (tests/sync/olap.sh, which runs akit-sync-doris's
#             tests in the servers' network namespaces: Linux and root, or sudo)
#   obs       Loki, the OpenTelemetry Collector, InfluxDB 2 and 3, TDengine 3, Qdrant and
#             Milvus (tests/sync/obs.sh), with PostgreSQL 17 and Mosquitto, which two of its
#             tests read from: akit-sync-loki's, -otlp's, -influxdb's, -tdengine's, -qdrant's
#             and -milvus's ignored tests, and akit-sync-matrix's obs (the PostgreSQL source
#             through embed into Qdrant and Milvus, and MQTT into InfluxDB, across kills)
#   matrix    the interoperability and recovery matrix (I199, tests/sync/matrix.sh), only when
#             named; AKIT_SYNC_MATRIX_SOURCES and AKIT_SYNC_MATRIX are passed on
#
# Each script's own variables pick versions and ports (PG_SERVERS, MYSQL_SERVERS,
# MONGO_VERSIONS, RABBITMQ_IMAGES, NATS_VERSIONS, PULSAR_VERSIONS, EMQX, MSSQL_VERSIONS, OLAP,
# and the *_PORT of each), and are passed on; PREFIX (akit-sync-) names the containers. The
# default ports of the scripts are apart, so that families can run beside each other on one host
# under different PREFIXes, as CI's jobs run them on runners of their own
# (.github/workflows/sync-interop.yml). AKIO_TEST_BACKEND and AKIO_DEFAULT_BACKEND are passed on
# (both "uring" for io_uring, rule 25). AKIT_TEST_BINARY_TIMEOUT (1800) bounds each test binary
# (rule 31). Load tests and benchmarks are not run here; this is the connectors' interop, for the
# benchmark host and CI (rules 23 and 30).
set -eu

ROOT=$(cd "$(dirname "$0")/../.." && pwd)
cd "$ROOT"
FAMILIES=${SYNC_FAMILIES:-search mysql postgres mongo kafka tidb mq mssql olap obs}
MQ_SYSTEMS=${MQ_SYSTEMS:-rabbitmq nats pulsar mqtt}
PREFIX=${PREFIX:-akit-sync-}
export PREFIX
for f in $FAMILIES; do
	case $f in
	search | mysql | postgres | mongo | kafka | tidb | mq | mssql | olap | obs | matrix) ;;
	*)
		echo "run.sh: SYNC_FAMILIES: no family $f" >&2
		exit 2
		;;
	esac
done

STATE=$(mktemp -d)
REMOVE=$STATE/remove.sh
: >"$REMOVE"

# remove: removes the servers the family started, the last started first.
remove() {
	if [ "${KEEP:-}" = 1 ]; then
		if [ -s "$REMOVE" ]; then
			cp "$REMOVE" "$STATE/kept-$1.sh"
			echo "run.sh: $1 kept; remove with: sh $STATE/kept-$1.sh" >&2
		fi
	else
		sed '1!G;h;$!d' "$REMOVE" | sh >/dev/null 2>&1 || true
	fi
	: >"$REMOVE"
}
cleanup() {
	code=$?
	remove last
	[ "${KEEP:-}" = 1 ] || rm -rf "$STATE"
	exit $code
}
trap cleanup EXIT
trap 'exit 130' INT TERM

# up SCRIPT ENV...: a family's script's "up", which prints export lines; its "down" removes
# them.
up() {
	s=$1
	shift
	echo "env $* sh $ROOT/$s down" >>"$REMOVE"
	out=$(env "$@" sh "$ROOT/$s" up) || {
		echo "run.sh: $s up failed" >&2
		return 1
	}
	eval "$out"
}

# kept SCRIPT ENV...: a script that runs its tests itself, here starting its servers alone
# (KEEP=1 and no tests), its "kept: export" lines read and its "remove with:" kept.
kept() {
	s=$1
	shift
	env KEEP=1 "$@" sh "$ROOT/$s" 2>"$STATE/out" >/dev/null || {
		cat "$STATE/out" >&2
		echo "run.sh: $s failed" >&2
		return 1
	}
	sed -n 's/^remove with: //p' "$STATE/out" >>"$REMOVE"
	sed -n 's/^kept: export //p' "$STATE/out" >"$STATE/vars"
	while read -r vars; do
		eval "export $vars"
	done <"$STATE/vars"
}

mq_has() {
	case " $MQ_SYSTEMS " in *" $1 "*) return 0 ;; esac
	return 1
}

fam_search() {
	up tests/sync/search.sh
	# The variable ClickHouse's job test names in its password_env (a test cannot set one).
	export AKIT_TEST_SYNC_CH_PASSWORD="$AKIT_SYNC_CH_PASSWORD"
	code=0
	cargo test --no-fail-fast -p akit-sync-elasticsearch -p akit-sync-clickhouse -p akit-sync-s3 --lib -- --ignored || code=$?
	cargo test -p akit-sync-redis --test interop || code=$?
	return $code
}
fam_mysql() { sh tests/sync/mysql.sh; }
fam_postgres() { sh tests/sync/postgres.sh; }
fam_mongo() {
	mkdir -p "$STATE/mongo"
	MONGO_PORT=${MONGO_PORT:-29600}
	echo "sh $ROOT/crates/akit-sync-mongo/tests/mongo.sh rm ${PREFIX}sync" >>"$REMOVE"
	sh crates/akit-sync-mongo/tests/mongo.sh "${PREFIX}sync" "$MONGO_PORT" "$STATE/mongo" >"$STATE/mongo.env"
	while read -r l; do
		export "$l"
	done <"$STATE/mongo.env"
	export AKIT_SYNC_MONGO_PASSWORD="${MONGO_PASSWORD:-Akit-sync-1nterop!}"
	cargo test -p akit-sync-mongo --test interop
}
fam_kafka() {
	up crates/akit-sync-kafka/tests/kafka.sh
	cargo test -p akit-sync-kafka --test interop
}
fam_tidb() {
	up crates/akit-sync-kafka/tests/kafka.sh REDPANDA=0
	kept tests/sync/postgres.sh PG_SERVERS=17 TESTS=' '
	up tests/sync/tidb.sh
	cargo test -p akit-sync-tidb --test interop
}
fam_mq() {
	pkgs=
	if mq_has rabbitmq; then
		up crates/akit-sync-rabbitmq/tests/rabbitmq.sh
		pkgs="$pkgs -p akit-sync-rabbitmq"
	fi
	if mq_has pulsar; then
		up crates/akit-sync-pulsar/tests/pulsar.sh
		pkgs="$pkgs -p akit-sync-pulsar"
	fi
	if mq_has mqtt; then
		up crates/akit-sync-mqtt/tests/mqtt.sh
		pkgs="$pkgs -p akit-sync-mqtt"
	fi
	# shellcheck disable=SC2086 # the packages are words
	[ -z "$pkgs" ] || cargo test --no-fail-fast $pkgs --test interop
	if mq_has nats; then sh tests/sync/nats.sh; fi
}
fam_mssql() {
	up crates/akit-sync-mssql/tests/mssql.sh
	cargo test -p akit-sync-mssql --test interop
}
fam_olap() { sh tests/sync/olap.sh; }
fam_obs() {
	up tests/sync/obs.sh
	kept tests/sync/postgres.sh PG_SERVERS=17 TESTS=' '
	# Mosquitto alone, for MQTT into InfluxDB.
	up crates/akit-sync-mqtt/tests/mqtt.sh EMQX=0
	# The variable Milvus's pipeline test names in its token_env.
	export AKIT_TEST_MILVUS_TOKEN="$AKIT_SYNC_MILVUS_TOKEN"
	code=0
	cargo test --no-fail-fast -p akit-sync-loki -p akit-sync-otlp -p akit-sync-influxdb -p akit-sync-tdengine \
		-p akit-sync-qdrant -p akit-sync-milvus --lib -- --ignored || code=$?
	cargo test -p akit-sync-matrix --test obs -- --nocapture || code=$?
	return $code
}
fam_matrix() { sh tests/sync/matrix.sh; }

# A hung test binary is reported and killed (rule 31).
triple=$(rustc -vV | sed -n 's/^host: //p' | tr 'a-z-' 'A-Z_')
export "CARGO_TARGET_${triple}_RUNNER=$ROOT/tools/test-timeout.sh"
export AKIT_TEST_BINARY_TIMEOUT=${AKIT_TEST_BINARY_TIMEOUT:-1800}
export AKIT_SYNC_INTEROP=required

failed=
for f in $FAMILIES; do
	echo "run.sh: == $f ($(date -u +%H:%M:%S))" >&2
	# Each family in a subshell of its own, so that one's environment is not the next one's;
	# set -e holds in it, as its status is not tested where it runs.
	set +e
	(
		set -e
		"fam_$f"
	)
	code=$?
	set -e
	remove "$f"
	if [ $code = 0 ]; then
		echo "run.sh: $f passed" >&2
	else
		echo "run.sh: $f FAILED ($code)" >&2
		failed="$failed $f"
	fi
done
if [ -n "$failed" ]; then
	echo "run.sh: failed:$failed" >&2
	exit 1
fi
echo "run.sh: every family passed: $FAMILIES" >&2
