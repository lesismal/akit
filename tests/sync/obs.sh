#!/bin/sh
# The observability, time series and vector databases sync's sinks write to, in Docker, for
# their interop tests (I210-I212, fit's test/sync/obs.sh): Grafana Loki 3.5 (its single-binary
# config, no authentication), the OpenTelemetry Collector (contrib, OTLP/HTTP in, every log record
# written as OTLP JSON to a file the tests read back, tests/sync/otelcol/config.yaml), InfluxDB 2
# (an org and a bucket fit, a token), InfluxDB 3 Core (no authentication, objects in memory),
# TDengine 3 (taosAdapter's REST port), Qdrant 1.x and Milvus 2.5 standalone (its etcd embedded,
# local storage, authentication off: any token is taken).
#
#   eval "$(tests/sync/obs.sh up)"   start (or reuse) them, print the env
#   tests/sync/obs.sh down           remove them
#
# The tests (`cargo test -p <crate> --lib -- --ignored` of akit-sync-loki, -otlp, -influxdb,
# -tdengine, -qdrant and -milvus) read AKIT_SYNC_LOKI_URL, AKIT_SYNC_OTLP_URL,
# AKIT_SYNC_OTLP_FILE, AKIT_SYNC_INFLUX2_URL, AKIT_SYNC_INFLUX2_TOKEN, AKIT_SYNC_INFLUX3_URL,
# AKIT_SYNC_TDENGINE_URL, AKIT_SYNC_TDENGINE_PASSWORD, AKIT_SYNC_QDRANT_URL,
# AKIT_SYNC_MILVUS_URL and AKIT_SYNC_MILVUS_TOKEN; tests/sync/run.sh's obs family runs them.
#
# PREFIX (akit-sync-) names the containers (<prefix>obs-loki and so on), and LOKI_PORT (23100),
# OTLP_PORT (24318), INFLUX2_PORT (28086), INFLUX3_PORT (28181), TDENGINE_PORT (26041),
# QDRANT_PORT (26333) and MILVUS_PORT (29760) are their ports on the host; OBS_DIR
# (${TMPDIR}/<prefix>obs) holds the Collector's file. Load tests and benchmarks are not run here;
# this is the sinks' interop, for the benchmark host (rules 23 and 30).
set -eu
cd "$(dirname "$0")/../.."

P=${PREFIX:-akit-sync-}obs
LOKI_PORT=${LOKI_PORT:-23100}
OTLP_PORT=${OTLP_PORT:-24318}
INFLUX2_PORT=${INFLUX2_PORT:-28086}
INFLUX3_PORT=${INFLUX3_PORT:-28181}
TDENGINE_PORT=${TDENGINE_PORT:-26041}
QDRANT_PORT=${QDRANT_PORT:-26333}
MILVUS_PORT=${MILVUS_PORT:-29760}
LOKI_IMAGE=${LOKI_IMAGE:-grafana/loki:3.5.5}
OTELCOL_IMAGE=${OTELCOL_IMAGE:-otel/opentelemetry-collector-contrib:0.137.0}
INFLUX2_IMAGE=${INFLUX2_IMAGE:-influxdb:2.7}
INFLUX3_IMAGE=${INFLUX3_IMAGE:-influxdb:3-core}
TDENGINE_IMAGE=${TDENGINE_IMAGE:-tdengine/tdengine:3.3.6.0}
QDRANT_IMAGE=${QDRANT_IMAGE:-qdrant/qdrant:v1.15.4}
MILVUS_IMAGE=${MILVUS_IMAGE:-milvusdb/milvus:v2.5.17}
OBS_DIR=${OBS_DIR:-${TMPDIR:-/tmp}/$P}
OBS_DIR=${OBS_DIR%/}

case "${1:-}" in
up) ;;
down)
	docker rm -f -v "$P-loki" "$P-otelcol" "$P-influx2" "$P-influx3" "$P-tdengine" "$P-qdrant" "$P-milvus" >/dev/null 2>&1 || true
	rm -rf "$OBS_DIR"
	exit 0
	;;
*)
	echo "usage: $0 up | down" >&2
	exit 2
	;;
esac

running() { [ "$(docker inspect -f '{{.State.Running}}' "$1" 2>/dev/null)" = true ]; }
# start NAME ARGS...: a container started anew unless it runs.
start() {
	n=$1
	shift
	running "$n" && return 0
	docker rm -f -v "$n" >/dev/null 2>&1 || true
	docker run -d --name "$n" "$@" >/dev/null
}

mkdir -p "$OBS_DIR"
chmod 777 "$OBS_DIR"
start "$P-loki" -p "127.0.0.1:$LOKI_PORT:3100" "$LOKI_IMAGE"
start "$P-otelcol" -p "127.0.0.1:$OTLP_PORT:4318" \
	-v "$PWD/tests/sync/otelcol/config.yaml:/etc/otelcol/config.yaml:ro" -v "$OBS_DIR:/out" \
	"$OTELCOL_IMAGE" --config /etc/otelcol/config.yaml
start "$P-influx2" -p "127.0.0.1:$INFLUX2_PORT:8086" \
	-e DOCKER_INFLUXDB_INIT_MODE=setup -e DOCKER_INFLUXDB_INIT_USERNAME=fit \
	-e DOCKER_INFLUXDB_INIT_PASSWORD=akit-sync-password -e DOCKER_INFLUXDB_INIT_ORG=fit \
	-e DOCKER_INFLUXDB_INIT_BUCKET=fit -e DOCKER_INFLUXDB_INIT_ADMIN_TOKEN=akit-sync-token \
	"$INFLUX2_IMAGE"
start "$P-influx3" -p "127.0.0.1:$INFLUX3_PORT:8181" "$INFLUX3_IMAGE" \
	influxdb3 serve --node-id n1 --object-store memory --without-auth
start "$P-tdengine" -p "127.0.0.1:$TDENGINE_PORT:6041" "$TDENGINE_IMAGE"
start "$P-qdrant" -p "127.0.0.1:$QDRANT_PORT:6333" "$QDRANT_IMAGE"
# Milvus's standalone_embed.sh, as a container: etcd in the process, segments on its disk.
start "$P-milvus" --security-opt seccomp:unconfined -p "127.0.0.1:$MILVUS_PORT:19530" \
	-e ETCD_USE_EMBED=true -e ETCD_DATA_DIR=/var/lib/milvus/etcd -e COMMON_STORAGETYPE=local \
	"$MILVUS_IMAGE" sh -c 'printf "listen-client-urls: http://0.0.0.0:2379\nadvertise-client-urls: http://0.0.0.0:2379\n" > /milvus/configs/embedEtcd.yaml && ETCD_CONFIG_PATH=/milvus/configs/embedEtcd.yaml exec milvus run standalone'

# wait_for NAME CMD...: until CMD succeeds, three minutes at most.
wait_for() {
	name=$1
	shift
	i=0
	until "$@" >/dev/null 2>&1; do
		i=$((i + 1))
		if [ $i -gt 180 ]; then
			echo "$P-$name did not start:" >&2
			docker logs --tail 50 "$P-$name" >&2 || true
			exit 1
		fi
		sleep 1
	done
}
# Loki answers /ready once its ingester has joined the ring; the Collector takes an empty export
# once its receiver listens.
wait_for loki curl -sf "http://127.0.0.1:$LOKI_PORT/ready"
wait_for otelcol curl -sf -X POST -H 'Content-Type: application/json' -d '{}' "http://127.0.0.1:$OTLP_PORT/v1/logs"
wait_for influx2 curl -sf "http://127.0.0.1:$INFLUX2_PORT/health"
wait_for influx3 curl -sf "http://127.0.0.1:$INFLUX3_PORT/health"
wait_for tdengine curl -sf -u root:taosdata -d 'SELECT SERVER_VERSION()' "http://127.0.0.1:$TDENGINE_PORT/rest/sql"
wait_for qdrant curl -sf "http://127.0.0.1:$QDRANT_PORT/readyz"
wait_for milvus curl -sf -X POST -H 'Content-Type: application/json' -d '{}' "http://127.0.0.1:$MILVUS_PORT/v2/vectordb/collections/list"

echo "export AKIT_SYNC_LOKI_URL=http://127.0.0.1:$LOKI_PORT AKIT_SYNC_OTLP_URL=http://127.0.0.1:$OTLP_PORT AKIT_SYNC_OTLP_FILE='$OBS_DIR/logs.json'"
echo "export AKIT_SYNC_INFLUX2_URL=http://127.0.0.1:$INFLUX2_PORT AKIT_SYNC_INFLUX2_TOKEN=akit-sync-token AKIT_SYNC_INFLUX3_URL=http://127.0.0.1:$INFLUX3_PORT"
echo "export AKIT_SYNC_TDENGINE_URL=http://127.0.0.1:$TDENGINE_PORT AKIT_SYNC_TDENGINE_PASSWORD=taosdata"
echo "export AKIT_SYNC_QDRANT_URL=http://127.0.0.1:$QDRANT_PORT AKIT_SYNC_MILVUS_URL=http://127.0.0.1:$MILVUS_PORT AKIT_SYNC_MILVUS_TOKEN=root:Milvus"
