#!/bin/sh
# The search family's servers in Docker, for the interop tests of akit-sync-elasticsearch,
# -clickhouse, -redis and -s3 (I175-I177, I186, I187; fit's test/sync/run.sh, its search family):
# Elasticsearch 8 and OpenSearch 2, each a single node with security on (TLS from a CA of its own,
# copied out of the container, and basic authentication) and a write thread pool of one thread and
# a queue of one, so that parallel bulks get 429s; ClickHouse with a user akit over HTTP; Redis 7
# and Valkey 8; MinIO and SeaweedFS's S3 gateway, each with an access key of its own.
#
#   eval "$(tests/sync/search.sh up)"   start (or reuse) them, print the env
#   tests/sync/search.sh down           remove them
#
# The tests read AKIT_SYNC_ES_URL, AKIT_SYNC_ES_CA, AKIT_SYNC_ES_PASSWORD (the user elastic),
# AKIT_SYNC_OS_URL, AKIT_SYNC_OS_CA, AKIT_SYNC_OS_PASSWORD (admin), AKIT_SYNC_CH_URL,
# AKIT_SYNC_CH_USER, AKIT_SYNC_CH_PASSWORD, AKIT_SYNC_REDIS_ADDRS (Redis's and Valkey's),
# AKIT_SYNC_MINIO_URL, AKIT_SYNC_MINIO_ACCESS_KEY, AKIT_SYNC_MINIO_SECRET_KEY and the same of
# AKIT_SYNC_SEAWEED_; tests/sync/run.sh's search family runs them.
#
# PREFIX (akit-sync-) names the containers (<prefix>search-es and so on); ES_PORT (29200),
# OS_PORT (29201), CH_PORT (29202), REDIS_PORT (29386), VALKEY_PORT (29388), MINIO_PORT (29215)
# and SEAWEED_PORT (29216) are their ports on the host; STATE (${TMPDIR}/<prefix>search) holds the
# CAs and SeaweedFS's identities. Load tests and benchmarks are not run here; this is the
# connectors' interop, for the benchmark host (rules 23 and 30).
set -eu

P=${PREFIX:-akit-sync-}search
ES_IMAGE=${ES_IMAGE:-docker.elastic.co/elasticsearch/elasticsearch:8.19.3}
OS_IMAGE=${OS_IMAGE:-opensearchproject/opensearch:2.19.3}
CH_IMAGE=${CH_IMAGE:-clickhouse/clickhouse-server:25.8}
REDIS_IMAGE=${REDIS_IMAGE:-redis:7.4}
VALKEY_IMAGE=${VALKEY_IMAGE:-valkey/valkey:8-alpine}
MINIO_IMAGE=${MINIO_IMAGE:-pgsty/minio:RELEASE.2026-08-04T00-00-00Z}
SEAWEED_IMAGE=${SEAWEED_IMAGE:-chrislusf/seaweedfs:4.50}
ES_PORT=${ES_PORT:-29200}
OS_PORT=${OS_PORT:-29201}
CH_PORT=${CH_PORT:-29202}
REDIS_PORT=${REDIS_PORT:-29386}
VALKEY_PORT=${VALKEY_PORT:-29388}
MINIO_PORT=${MINIO_PORT:-29215}
SEAWEED_PORT=${SEAWEED_PORT:-29216}
PASSWORD='Akit-sync-1nterop!'
STATE=${TMPDIR:-/tmp}/$P

case "${1:-}" in
up) ;;
down)
	for c in es os ch redis valkey minio seaweed; do
		docker rm -f -v "$P-$c" >/dev/null 2>&1 || true
	done
	rm -rf "$STATE"
	exit 0
	;;
*)
	echo "usage: $0 up | down" >&2
	exit 2
	;;
esac

mkdir -p "$STATE"
chmod 755 "$STATE"
running() { [ "$(docker inspect -f '{{.State.Running}}' "$1" 2>/dev/null)" = true ]; }
# start NAME ARGS...: a container started anew unless it runs.
start() {
	n=$1
	shift
	running "$n" && return 0
	docker rm -f -v "$n" >/dev/null 2>&1 || true
	docker run -d --name "$n" "$@" >/dev/null
}

start "$P-es" -p "127.0.0.1:$ES_PORT:9200" \
	-e discovery.type=single-node -e ELASTIC_PASSWORD="$PASSWORD" \
	-e ES_JAVA_OPTS="-Xms512m -Xmx512m" -e xpack.ml.enabled=false \
	-e thread_pool.write.size=1 -e thread_pool.write.queue_size=1 \
	-e cluster.routing.allocation.disk.threshold_enabled=false \
	"$ES_IMAGE"
start "$P-os" -p "127.0.0.1:$OS_PORT:9200" \
	-e discovery.type=single-node -e OPENSEARCH_INITIAL_ADMIN_PASSWORD="$PASSWORD" \
	-e OPENSEARCH_JAVA_OPTS="-Xms512m -Xmx512m" \
	-e thread_pool.write.size=1 -e thread_pool.write.queue_size=1 \
	-e cluster.routing.allocation.disk.threshold_enabled=false \
	"$OS_IMAGE"
start "$P-ch" -p "127.0.0.1:$CH_PORT:8123" \
	-e CLICKHOUSE_USER=akit -e CLICKHOUSE_PASSWORD="$PASSWORD" \
	--ulimit nofile=262144:262144 "$CH_IMAGE"
start "$P-redis" -p "127.0.0.1:$REDIS_PORT:6379" "$REDIS_IMAGE"
start "$P-valkey" -p "127.0.0.1:$VALKEY_PORT:6379" "$VALKEY_IMAGE"
start "$P-minio" -p "127.0.0.1:$MINIO_PORT:9000" \
	-e MINIO_ROOT_USER=akitminio -e MINIO_ROOT_PASSWORD="$PASSWORD" \
	"$MINIO_IMAGE" server /data
# SeaweedFS reads its S3 identities from a file, copied in before it starts.
if ! running "$P-seaweed"; then
	docker rm -f -v "$P-seaweed" >/dev/null 2>&1 || true
	printf '{"identities":[{"name":"akit","credentials":[{"accessKey":"akitseaweed","secretKey":"%s"}],"actions":["Admin","Read","Write","List","Tagging"]}]}' "$PASSWORD" >"$STATE/s3.json"
	docker create --name "$P-seaweed" -p "127.0.0.1:$SEAWEED_PORT:8333" \
		"$SEAWEED_IMAGE" server -s3 -s3.config=/etc/akit-s3.json -dir=/data >/dev/null
	docker cp "$STATE/s3.json" "$P-seaweed:/etc/akit-s3.json"
	docker start "$P-seaweed" >/dev/null
fi

# until_ok NAME SECONDS CMD...: until CMD succeeds.
until_ok() {
	n=$1 secs=$2
	shift 2
	i=0
	until "$@" >/dev/null 2>&1; do
		i=$((i + 1))
		if [ $i -gt "$secs" ]; then
			echo "$n did not start:" >&2
			docker logs --tail 50 "$n" >&2 || true
			exit 1
		fi
		sleep 1
	done
}
# secure NAME USER PORT CA_IN_CONTAINER CA: until the node answers its root over TLS, its CA
# copied out once it has configured its security.
secure() {
	i=0
	until curl -fsS --cacert "$5" -u "$2:$PASSWORD" "https://localhost:$3/" >/dev/null 2>&1; do
		i=$((i + 1))
		if [ $i -gt 150 ]; then
			echo "$1 did not start:" >&2
			docker logs --tail 50 "$1" >&2 || true
			exit 1
		fi
		sleep 2
		docker cp "$1:$4" "$5" >/dev/null 2>&1 || true
	done
}
secure "$P-es" elastic "$ES_PORT" /usr/share/elasticsearch/config/certs/http_ca.crt "$STATE/es-ca.pem"
secure "$P-os" admin "$OS_PORT" /usr/share/opensearch/config/root-ca.pem "$STATE/os-ca.pem"
until_ok "$P-ch" 120 curl -fsS -u "akit:$PASSWORD" "http://localhost:$CH_PORT/?query=SELECT%201"
until_ok "$P-redis" 60 sh -c "docker exec $P-redis redis-cli ping | grep -q PONG"
until_ok "$P-valkey" 60 sh -c "docker exec $P-valkey valkey-cli ping | grep -q PONG"
# An S3 server answers 403 to a request with no signature: any answer will do.
until_ok "$P-minio" 120 curl -fsS "http://localhost:$MINIO_PORT/minio/health/ready"
until_ok "$P-seaweed" 120 curl -sS -o /dev/null "http://localhost:$SEAWEED_PORT/"

echo "export AKIT_SYNC_ES_URL=https://localhost:$ES_PORT AKIT_SYNC_ES_CA='$STATE/es-ca.pem' AKIT_SYNC_ES_PASSWORD='$PASSWORD'"
echo "export AKIT_SYNC_OS_URL=https://localhost:$OS_PORT AKIT_SYNC_OS_CA='$STATE/os-ca.pem' AKIT_SYNC_OS_PASSWORD='$PASSWORD'"
echo "export AKIT_SYNC_CH_URL=http://localhost:$CH_PORT AKIT_SYNC_CH_USER=akit AKIT_SYNC_CH_PASSWORD='$PASSWORD'"
echo "export AKIT_SYNC_REDIS_ADDRS=127.0.0.1:$REDIS_PORT,127.0.0.1:$VALKEY_PORT"
echo "export AKIT_SYNC_MINIO_URL=http://localhost:$MINIO_PORT AKIT_SYNC_MINIO_ACCESS_KEY=akitminio AKIT_SYNC_MINIO_SECRET_KEY='$PASSWORD'"
echo "export AKIT_SYNC_SEAWEED_URL=http://localhost:$SEAWEED_PORT AKIT_SYNC_SEAWEED_ACCESS_KEY=akitseaweed AKIT_SYNC_SEAWEED_SECRET_KEY='$PASSWORD'"
