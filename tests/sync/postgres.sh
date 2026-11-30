#!/bin/sh
# PostgreSQL 13 to 17 in Docker for akit-sync-postgres's interop tests (I184 to I187, fit's
# test/sync/postgres.sh): each server with TLS (a CA and a server certificate for localhost and
# 127.0.0.1, made with openssl in a postgres image), SCRAM-SHA-256 for a user akit, and
# wal_level=logical. Run alone, it starts the servers, runs
#
#   cargo test -p akit-sync-postgres --test interop -- --test-threads=4
#   cargo test -p akit-sync-postgres --test interop_source -- --test-threads=1
#   cargo test -p akit-sync-postgres --test interop_snapshot -- --test-threads=1
#   cargo test -p akit-sync-postgres --test interop_sink -- --test-threads=1
#
# (the source's tests one at a time, as one restarts the servers; the snapshot's and the sink's
# too, each loading every server), with the environment the
# tests read, and removes the servers (KEEP=1 keeps them):
#
#   AKIT_SYNC_POSTGRES           13=127.0.0.1:29333,14=127.0.0.1:29334,...
#   AKIT_SYNC_POSTGRES_PASSWORD  the user akit's password
#   AKIT_SYNC_POSTGRES_CA        the CA's PEM, which every server's certificate chains to
#   AKIT_SYNC_POSTGRES_PREFIX    the containers' prefix, for the source's test that restarts a
#                                server (docker restart <prefix><version>)
#   AKIT_SYNC_INTEROP=required   a missing server is a failure, not a skip
#
# interop_sink's MySQL-to-PostgreSQL test runs too when AKIT_SYNC_MYSQL, AKIT_SYNC_MYSQL_PASSWORD
# and AKIT_SYNC_MYSQL_CA are set (tests/sync/mysql.sh's servers, kept with KEEP=1), and is
# skipped otherwise.
#
# TESTS ("interop interop_source interop_snapshot interop_sink") picks the test targets.
#
# PG_SERVERS ("13 14 15 16 17") picks the versions; PG_PORT (29320; a version's port is PG_PORT
# plus the version) and PG_PREFIX (akit-sync-pg-) choose the rest. Load tests and benchmarks are
# not run here; this is the client's interop, for the benchmark host (rules 23 and 30).
set -eu

PG_SERVERS=${PG_SERVERS:-13 14 15 16 17}
PG_PREFIX=${PG_PREFIX:-akit-sync-pg-}
PG_PORT=${PG_PORT:-29320}
PG_PASSWORD=${PG_PASSWORD:-Akit-sync-1nterop!}
ROOT=$(cd "$(dirname "$0")/../.." && pwd)

names() {
	for v in $PG_SERVERS; do
		printf '%s ' "$PG_PREFIX$v"
	done
}

TLS_DIR=$(mktemp -d)
cleanup() {
	if [ "${KEEP:-}" != 1 ]; then
		docker rm -f $(names) >/dev/null 2>&1 || true
	fi
	rm -rf "$TLS_DIR"
}
trap cleanup EXIT INT TERM

# The CA and the server's certificate, made by the openssl of the first server's image.
first=$(echo "$PG_SERVERS" | awk '{print $1}')
docker run --rm -v "$TLS_DIR:/w" "postgres:$first" sh -c 'set -e; cd /w
openssl req -x509 -newkey rsa:2048 -nodes -days 30 -subj /CN=akit-sync-test-ca -keyout ca.key -out ca.crt 2>/dev/null
openssl req -newkey rsa:2048 -nodes -subj /CN=localhost -keyout server.key -out server.csr 2>/dev/null
printf "subjectAltName=DNS:localhost,IP:127.0.0.1\n" > ext
openssl x509 -req -in server.csr -CA ca.crt -CAkey ca.key -CAcreateserial -days 30 -sha256 -extfile ext -out server.crt 2>/dev/null
chmod 644 /w/*'

# The container takes its own copy of the certificate and key, owned by postgres as it wants.
PG_INIT='set -e
d=/var/lib/postgresql/tls
mkdir -p $d
cp /tls/server.crt /tls/server.key $d/
chown -R postgres $d && chmod 600 $d/server.key
exec docker-entrypoint.sh postgres -c ssl=on -c ssl_cert_file=$d/server.crt -c ssl_key_file=$d/server.key \
  -c wal_level=logical -c password_encryption=scram-sha-256 -c max_wal_senders=20 -c max_replication_slots=20'

for v in $PG_SERVERS; do
	name=$PG_PREFIX$v
	docker rm -f "$name" >/dev/null 2>&1 || true
	docker run -d --name "$name" -p "127.0.0.1:$((PG_PORT + v)):5432" -v "$TLS_DIR:/tls:ro" \
		-e POSTGRES_USER=akit -e POSTGRES_PASSWORD="$PG_PASSWORD" -e POSTGRES_DB=akit \
		-e POSTGRES_HOST_AUTH_METHOD=scram-sha-256 -e POSTGRES_INITDB_ARGS=--auth-host=scram-sha-256 \
		"postgres:$v" sh -c "$PG_INIT" >/dev/null
done

addrs=
for v in $PG_SERVERS; do
	name=$PG_PREFIX$v
	i=0
	# The entrypoint's first server listens on no TCP port, so an answer over TCP is the final one.
	until docker exec "$name" pg_isready -q -h 127.0.0.1 -U akit >/dev/null 2>&1; do
		i=$((i + 1))
		if [ $i -gt 120 ]; then
			echo "$name did not start:" >&2
			docker logs --tail 50 "$name" >&2
			exit 1
		fi
		sleep 1
	done
	addrs="$addrs${addrs:+,}$v=127.0.0.1:$((PG_PORT + v))"
done

# The CA outlives TLS_DIR when the servers are kept.
CA=$TLS_DIR/ca.crt
if [ "${KEEP:-}" = 1 ]; then
	CA=$ROOT/target/akit-sync-pg-ca.pem
	mkdir -p "$ROOT/target"
	cp "$TLS_DIR/ca.crt" "$CA"
	echo "kept: export AKIT_SYNC_POSTGRES='$addrs' AKIT_SYNC_POSTGRES_PASSWORD='$PG_PASSWORD' AKIT_SYNC_POSTGRES_CA='$CA' AKIT_SYNC_POSTGRES_PREFIX='$PG_PREFIX'" >&2
	echo "remove with: docker rm -f $(names)" >&2
fi

cd "$ROOT"
# A hung test binary is reported and killed (rule 31).
triple=$(rustc -vV | sed -n 's/^host: //p' | tr 'a-z-' 'A-Z_')
export "CARGO_TARGET_${triple}_RUNNER=$ROOT/tools/test-timeout.sh"
export AKIT_SYNC_POSTGRES=$addrs AKIT_SYNC_POSTGRES_PASSWORD=$PG_PASSWORD AKIT_SYNC_POSTGRES_CA=$CA \
	AKIT_SYNC_POSTGRES_PREFIX=$PG_PREFIX AKIT_SYNC_INTEROP=${AKIT_SYNC_INTEROP:-required}
for t in ${TESTS:-interop interop_source interop_snapshot interop_sink}; do
	threads=4
	if [ "$t" != interop ]; then
		threads=1
	fi
	cargo test -p akit-sync-postgres --test "$t" -- --test-threads=$threads
done
