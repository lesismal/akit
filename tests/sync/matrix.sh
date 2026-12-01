#!/bin/sh
# Sync's interoperability and recovery matrix (I199, fit's I192 and test/sync/run.sh's matrix
# family): one server of each kind in Docker, started through each family's own script, then
#
#   cargo test -p akit-sync-matrix --test matrix -- --nocapture
#
# with the environment the test reads and AKIT_SYNC_INTEROP=required, and everything removed at
# the end (KEEP=1 keeps the servers and prints how to remove them). The servers:
#
#   the sinks'   PostgreSQL 17 (tests/sync/postgres.sh), MySQL 8.4 (tests/sync/mysql.sh),
#                MongoDB 8 (crates/akit-sync-mongo/tests/mongo.sh), Elasticsearch 8
#                (ES_IMAGE), ClickHouse (CH_IMAGE), Redis (REDIS_IMAGE)
#   the sources' those, and Kafka (crates/akit-sync-kafka/tests/kafka.sh, three brokers), TiDB
#                and TiCDC (tests/sync/tidb.sh), RabbitMQ 4.1
#                (crates/akit-sync-rabbitmq/tests/rabbitmq.sh), NATS 2.11 (tests/sync/nats.sh),
#                Pulsar 4 (crates/akit-sync-pulsar/tests/pulsar.sh), Mosquitto 2 and EMQX 5
#                (crates/akit-sync-mqtt/tests/mqtt.sh), SQL Server 2022 (crates/akit-sync-mssql/tests/mssql.sh) and Doris
#                (DORIS_IMAGE_TAG, a frontend and a backend sharing a network namespace, the
#                frontend's MySQL port published)
#
# AKIT_SYNC_MATRIX_SOURCES picks the sources' families (postgres, mysql, mongo, tidb, kafka,
# rabbitmq, nats, pulsar, mqtt, mssql, doris), every one when unset, and only their servers and
# the sinks' are started; AKIT_SYNC_MATRIX=full runs the larger load. The containers are named akit-mx-*, their host ports are MX_PORT (29500) and
# up, apart from the other interop scripts' defaults, so that a family's own run can go beside
# this one. AKIO_TEST_BACKEND and AKIO_DEFAULT_BACKEND are passed on (both "uring" for io_uring,
# rule 25). Load tests and benchmarks are not run here; this is the interop matrix, for the
# benchmark host (rules 23 and 30).
set -eu

ROOT=$(cd "$(dirname "$0")/../.." && pwd)
MX_PORT=${MX_PORT:-29500}
PREFIX=akit-mx-
ES_IMAGE=${ES_IMAGE:-docker.elastic.co/elasticsearch/elasticsearch:8.19.3}
CH_IMAGE=${CH_IMAGE:-clickhouse/clickhouse-server:25.8}
REDIS_IMAGE=${REDIS_IMAGE:-redis:7.4}
DORIS_TAG=${DORIS_IMAGE_TAG:-2.1.10}
PASSWORD='Akit-sync-1nterop!'
STATE=$(mktemp -d)
REMOVE=$STATE/remove.sh
: >"$REMOVE"

# picks FAMILY: whether AKIT_SYNC_MATRIX_SOURCES (commas or spaces) picks it; every one when unset.
picks() {
	[ -z "${AKIT_SYNC_MATRIX_SOURCES:-}" ] && return 0
	echo ",$AKIT_SYNC_MATRIX_SOURCES," | tr ' ' ',' | grep -q ",$1,"
}

cleanup() {
	code=$?
	if [ "${KEEP:-}" = 1 ]; then
		echo "matrix.sh: kept; remove with: sh $REMOVE; rm -rf $STATE" >&2
		exit $code
	fi
	sh "$REMOVE" >/dev/null 2>&1 || true
	ids=$(docker ps -aq --filter "name=^${PREFIX}")
	# shellcheck disable=SC2086
	[ -z "$ids" ] || docker rm -f -v $ids >/dev/null 2>&1 || true
	nets=$(docker network ls -q --filter "name=^${PREFIX}")
	# shellcheck disable=SC2086
	[ -z "$nets" ] || docker network rm $nets >/dev/null 2>&1 || true
	rm -rf "$STATE" "${TMPDIR:-/tmp}/${PREFIX}"*
	exit $code
}
trap cleanup EXIT
trap 'exit 130' INT TERM

# kept SCRIPT ENV...: runs a family's script that keeps its servers (KEEP=1) and prints their
# environment as "kept: export" lines, and how to remove them as "remove with:".
kept() {
	s=$1
	shift
	env KEEP=1 "$@" sh "$ROOT/$s" 2>"$STATE/out" >/dev/null || {
		cat "$STATE/out" >&2
		echo "matrix.sh: $s failed" >&2
		exit 1
	}
	sed -n 's/^kept: export //p' "$STATE/out" >"$STATE/vars"
	while read -r vars; do
		eval "export $vars"
	done <"$STATE/vars"
	sed -n 's/^remove with: //p' "$STATE/out" >>"$REMOVE"
}

# up SCRIPT ENV...: runs a family's "up", which prints export lines; its "down" removes them.
up() {
	s=$1
	shift
	out=$(env "$@" PREFIX=$PREFIX sh "$ROOT/$s" up) || {
		echo "matrix.sh: $s up failed" >&2
		exit 1
	}
	eval "$out"
	echo "env $* PREFIX=$PREFIX sh $ROOT/$s down" >>"$REMOVE"
}

# The sinks' servers, and the sources' that are the same.
kept tests/sync/postgres.sh PG_SERVERS=17 TESTS=' ' PG_PORT=$((MX_PORT)) PG_PREFIX=${PREFIX}pg-
kept tests/sync/mysql.sh START_ONLY=1 MYSQL_SERVERS=mysql84 TIDB=0 MYSQL_PORT=$((MX_PORT + 20)) \
	MYSQL_PREFIX=${PREFIX}my-
mkdir -p "$STATE/mongo"
MONGO_VERSIONS=8 sh "$ROOT/crates/akit-sync-mongo/tests/mongo.sh" "$PREFIX" $((MX_PORT + 30)) "$STATE/mongo" \
	>"$STATE/mongo.env"
echo "MONGO_VERSIONS=8 sh $ROOT/crates/akit-sync-mongo/tests/mongo.sh rm $PREFIX" >>"$REMOVE"
while read -r l; do
	export "$l"
done <"$STATE/mongo.env"
export AKIT_SYNC_MONGO_PASSWORD="$PASSWORD"

docker run -d --name "${PREFIX}es" -p "127.0.0.1:$((MX_PORT + 140)):9200" -e discovery.type=single-node \
	-e xpack.security.enabled=false -e ingest.geoip.downloader.enabled=false -e ES_JAVA_OPTS="-Xms1g -Xmx1g" \
	"$ES_IMAGE" >/dev/null
docker run -d --name "${PREFIX}ch" -p "127.0.0.1:$((MX_PORT + 141)):8123" -e CLICKHOUSE_USER=akit \
	-e CLICKHOUSE_PASSWORD="$PASSWORD" --ulimit nofile=262144:262144 "$CH_IMAGE" >/dev/null
docker run -d --name "${PREFIX}redis" -p "127.0.0.1:$((MX_PORT + 142)):6379" "$REDIS_IMAGE" >/dev/null
export AKIT_SYNC_ES_URL=http://127.0.0.1:$((MX_PORT + 140))
export AKIT_SYNC_CH_URL=http://127.0.0.1:$((MX_PORT + 141)) AKIT_SYNC_CH_USER=akit AKIT_SYNC_CH_PASSWORD="$PASSWORD"
export AKIT_SYNC_REDIS_ADDRS=127.0.0.1:$((MX_PORT + 142))

# The sources' own.
if picks kafka || picks tidb; then
	up crates/akit-sync-kafka/tests/kafka.sh REDPANDA=0 KAFKA_PORT=$((MX_PORT + 40))
fi
if picks tidb; then
	up tests/sync/tidb.sh TIDB_CDC_PORT=$((MX_PORT + 60))
fi
if picks rabbitmq; then
	up crates/akit-sync-rabbitmq/tests/rabbitmq.sh RABBITMQ_IMAGES=4.1=rabbitmq:4.1 RABBITMQ_PORT=$((MX_PORT + 70))
fi
if picks nats; then
	kept tests/sync/nats.sh START_ONLY=1 NATS_VERSIONS=2.11 NATS_PORT=$((MX_PORT + 80)) NATS_PREFIX=${PREFIX}nats-
fi
if picks pulsar; then
	up crates/akit-sync-pulsar/tests/pulsar.sh PULSAR_VERSIONS=4 PULSAR_AUTH=0 PULSAR_PORT=$((MX_PORT + 150))
fi
if picks mqtt; then
	up crates/akit-sync-mqtt/tests/mqtt.sh MQTT_PORT=$((MX_PORT + 120))
fi
if picks mssql; then
	up crates/akit-sync-mssql/tests/mssql.sh MSSQL_VERSIONS=2022 MSSQL_STRICT=0 MSSQL_KRB5=0 \
		MSSQL_PORT=$((MX_PORT + 90))
fi
if picks doris; then
	docker run -d --name "${PREFIX}doris-fe" -p "127.0.0.1:$((MX_PORT + 143)):9030" \
		-e FE_SERVERS=fe1:127.0.0.1:9010 -e FE_ID=1 "apache/doris:fe-$DORIS_TAG" >/dev/null
	docker run -d --name "${PREFIX}doris-be" --network "container:${PREFIX}doris-fe" -e SKIP_CHECK_ULIMIT=true \
		-e FE_SERVERS=fe1:127.0.0.1:9010 -e BE_ADDR=127.0.0.1:9050 "apache/doris:be-$DORIS_TAG" >/dev/null
	export AKIT_SYNC_DORIS_ADDR=127.0.0.1:$((MX_PORT + 143))
fi

# wait_for WHAT SECONDS CMD...: until CMD succeeds.
wait_for() {
	what=$1 secs=$2
	shift 2
	i=0
	until "$@" >/dev/null 2>&1; do
		i=$((i + 1))
		if [ $i -gt "$secs" ]; then
			echo "matrix.sh: $what did not start:" >&2
			docker logs --tail 40 "${PREFIX}$what" >&2 || true
			exit 1
		fi
		sleep 1
	done
}
wait_for es 300 curl -fs "$AKIT_SYNC_ES_URL/_cluster/health?wait_for_status=yellow&timeout=1s"
wait_for ch 120 curl -fs -u "akit:$PASSWORD" "$AKIT_SYNC_CH_URL/?query=SELECT+1"
wait_for redis 60 docker exec "${PREFIX}redis" redis-cli ping
if picks doris; then
	# A live backend, then a table of one replica made (a backend reported alive may not take
	# tablets yet), as tests/sync/olap.sh waits.
	probe='CREATE DATABASE IF NOT EXISTS akit_mx_probe; DROP TABLE IF EXISTS akit_mx_probe.t;
CREATE TABLE akit_mx_probe.t (id BIGINT) DUPLICATE KEY(id) DISTRIBUTED BY HASH(id) BUCKETS 1 PROPERTIES ("replication_num" = "1");
DROP DATABASE akit_mx_probe'
	wait_for doris-fe 600 docker exec "${PREFIX}doris-fe" mysql -h127.0.0.1 -P9030 -uroot -e "$probe"
fi

cd "$ROOT"
# A hung test binary is reported and killed (rule 31); the matrix runs for minutes.
triple=$(rustc -vV | sed -n 's/^host: //p' | tr 'a-z-' 'A-Z_')
export "CARGO_TARGET_${triple}_RUNNER=$ROOT/tools/test-timeout.sh"
export AKIT_TEST_BINARY_TIMEOUT=${AKIT_TEST_BINARY_TIMEOUT:-3600}
AKIT_SYNC_INTEROP=required cargo test -p akit-sync-matrix --test matrix -- --nocapture "$@"
