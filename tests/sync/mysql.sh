#!/bin/sh
# MySQL 5.7, 8.0 and 8.4, MariaDB 10.11 and 11, and TiDB in Docker for akit-sync-mysql's interop
# tests (the client's, I179, the source's, I181, its snapshot's, I182, and the sink's, I183; fit's
# test/sync/mysql.sh):
# each server with TLS (a CA and a server certificate for localhost and 127.0.0.1, made with
# openssl, the host's or a mysql image's), a root password,
# mysql_native_password enabled (8.4), a max_allowed_packet of 64 MiB, the binlog on in row
# format (GTIDs on for MySQL; MariaDB has its own always) and secure_file_priv off. Run alone, it
# starts the servers, runs
#
#   cargo test -p akit-sync-mysql --test interop --test interop_source --test interop_snapshot \
#     --test interop_sink -- --test-threads=4
#
# (cargo runs the binaries one after the other: the source's test purges binlogs, which the
# client's replica test must not be reading meanwhile) with the environment the tests read, and removes the servers (KEEP=1 keeps them, and a second
# run reuses them):
#
#   AKIT_SYNC_MYSQL           mysql57=127.0.0.1:29210,mysql80=127.0.0.1:29211,...
#   AKIT_SYNC_MYSQL_PASSWORD  root's password
#   AKIT_SYNC_MYSQL_CA        the CA's PEM, which every server's certificate chains to
#   AKIT_SYNC_TIDB            127.0.0.1:29217, TiDB (root without a password or TLS), for the
#                             sink's test; none with TIDB=0
#   AKIT_SYNC_INTEROP=required  a missing server is a failure, not a skip
#
# MYSQL_SERVERS ("mysql57 mysql80 mysql84 mariadb1011 mariadb11") picks the servers; MYSQL_PORT
# (29210, the first of five host ports, one a server in that order) and MYSQL_PREFIX
# (akit-sync-my-) choose the rest. TiDB (TIDB_IMAGE, pingcap/tidb:v8.5.3, standalone on its own
# storage) runs beside them as ${MYSQL_PREFIX}tidb on TIDB_PORT (29217), for the sink's test, as
# fit's; TIDB=0 leaves it out. Load tests and benchmarks are not run here; this is the client's,
# the source's and the sink's interop, for the benchmark host (rules 23 and 30).
set -eu

MYSQL_SERVERS=${MYSQL_SERVERS:-mysql57 mysql80 mysql84 mariadb1011 mariadb11}
MYSQL_PREFIX=${MYSQL_PREFIX:-akit-sync-my-}
MYSQL_PORT=${MYSQL_PORT:-29210}
MYSQL_PASSWORD=${MYSQL_PASSWORD:-Akit-sync-1nterop!}
TIDB=${TIDB:-1}
TIDB_IMAGE=${TIDB_IMAGE:-pingcap/tidb:v8.5.3}
TIDB_PORT=${TIDB_PORT:-29217}
ROOT=$(cd "$(dirname "$0")/../.." && pwd)

names() {
	for s in $MYSQL_SERVERS; do
		printf '%s ' "$MYSQL_PREFIX$s"
	done
	[ "$TIDB" != 1 ] || printf '%s ' "${MYSQL_PREFIX}tidb"
}

# mysql_image name: the server's image and its options.
mysql_image() {
	case $1 in
	mysql57) echo "--platform linux/amd64 mysql:5.7" ;;
	mysql80) echo "mysql:8.0" ;;
	mysql84) echo "mysql:8.4" ;;
	mariadb1011) echo "mariadb:10.11" ;;
	mariadb11) echo "mariadb:11" ;;
	*)
		echo "unknown server $1" >&2
		exit 1
		;;
	esac
}

TLS_DIR=$(mktemp -d)
cleanup() {
	if [ "${KEEP:-}" != 1 ]; then
		docker rm -f $(names) >/dev/null 2>&1 || true
		# The servers read their certificates from it: kept with them.
		rm -rf "$TLS_DIR"
	fi
}
trap cleanup EXIT INT TERM

# The CA and the server's certificate: the host's openssl, or that of a mysql image.
CERTS='set -e; cd "$D"
openssl req -x509 -newkey rsa:2048 -nodes -days 30 -subj /CN=akit-sync-test-ca -keyout ca-key.pem -out ca.pem 2>/dev/null
openssl req -newkey rsa:2048 -nodes -subj /CN=localhost -keyout server-key.pem -out server.csr 2>/dev/null
printf "subjectAltName=DNS:localhost,IP:127.0.0.1\n" > ext.cnf
openssl x509 -req -in server.csr -CA ca.pem -CAkey ca-key.pem -CAcreateserial -days 30 -sha256 -extfile ext.cnf -out server.pem 2>/dev/null
chmod 644 ./*'
if command -v openssl >/dev/null 2>&1; then
	D=$TLS_DIR sh -c "$CERTS"
else
	docker run --rm -v "$TLS_DIR:/w" -e D=/w --entrypoint sh mysql:8.0 -c "$CERTS"
fi
# The servers run as their image's mysql user: the directory must be readable by others.
chmod 755 "$TLS_DIR"

port=$MYSQL_PORT
addrs=
for s in mysql57 mysql80 mysql84 mariadb1011 mariadb11; do
	case " $MYSQL_SERVERS " in
	*" $s "*) ;;
	*)
		port=$((port + 1))
		continue
		;;
	esac
	name=$MYSQL_PREFIX$s
	case $s in
	mysql57) extra="--server-id=1 --log-bin=mysql-bin --gtid-mode=ON --enforce-gtid-consistency=ON" ;;
	mysql80) extra="--gtid-mode=ON --enforce-gtid-consistency=ON" ;;
	mysql84) extra="--gtid-mode=ON --enforce-gtid-consistency=ON --mysql-native-password=ON" ;;
	*) extra="--server-id=1 --log-bin=mysql-bin" ;;
	esac
	docker rm -f "$name" >/dev/null 2>&1 || true
	# UMASK: MariaDB's and 5.7's LOAD_FILE read only files readable by all.
	# shellcheck disable=SC2046
	docker run -d --name "$name" -p "127.0.0.1:$port:3306" \
		-e MYSQL_ROOT_PASSWORD="$MYSQL_PASSWORD" -e UMASK=0644 -v "$TLS_DIR:/certs:ro" \
		$(mysql_image $s) --ssl-ca=/certs/ca.pem --ssl-cert=/certs/server.pem \
		--ssl-key=/certs/server-key.pem --max-allowed-packet=64M \
		--binlog-format=ROW --secure-file-priv= $extra >/dev/null
	addrs="$addrs${addrs:+,}$s=127.0.0.1:$port"
	port=$((port + 1))
done

for s in $MYSQL_SERVERS; do
	name=$MYSQL_PREFIX$s
	i=0
	# The image's first start runs a server without networking, then the real one: wait for
	# TCP inside the container.
	until docker exec "$name" sh -c 'c=mysql; command -v mysql >/dev/null || c=mariadb;
		$c -h127.0.0.1 -uroot -p"$MYSQL_ROOT_PASSWORD" -e "SELECT 1"' >/dev/null 2>&1; do
		i=$((i + 1))
		if [ $i -gt 180 ]; then
			echo "$name did not start:" >&2
			docker logs --tail 50 "$name" >&2
			exit 1
		fi
		sleep 1
	done
done

# TiDB: the image has no client, so its log says when it listens.
tidb=none
if [ "$TIDB" = 1 ]; then
	name=${MYSQL_PREFIX}tidb
	if ! docker inspect "$name" >/dev/null 2>&1; then
		docker run -d --name "$name" -p "127.0.0.1:$TIDB_PORT:4000" "$TIDB_IMAGE" >/dev/null
	fi
	i=0
	until docker logs "$name" 2>&1 | grep -q 'server is running MySQL protocol'; do
		i=$((i + 1))
		if [ $i -gt 180 ]; then
			echo "$name did not start:" >&2
			docker logs --tail 50 "$name" >&2
			exit 1
		fi
		sleep 1
	done
	tidb=127.0.0.1:$TIDB_PORT
fi

CA=$TLS_DIR/ca.pem
if [ "${KEEP:-}" = 1 ]; then
	echo "kept: export AKIT_SYNC_MYSQL='$addrs' AKIT_SYNC_MYSQL_PASSWORD='$MYSQL_PASSWORD' AKIT_SYNC_MYSQL_CA='$CA' AKIT_SYNC_TIDB='$tidb'" >&2
	echo "remove with: docker rm -f $(names); rm -rf $TLS_DIR" >&2
fi

# START_ONLY=1, with KEEP=1, starts the servers and runs no test (tests/sync/matrix.sh).
[ "${START_ONLY:-}" != 1 ] || exit 0

cd "$ROOT"
# A hung test binary is reported and killed (rule 31).
triple=$(rustc -vV | sed -n 's/^host: //p' | tr 'a-z-' 'A-Z_')
export "CARGO_TARGET_${triple}_RUNNER=$ROOT/tools/test-timeout.sh"
AKIT_SYNC_MYSQL=$addrs AKIT_SYNC_MYSQL_PASSWORD=$MYSQL_PASSWORD AKIT_SYNC_MYSQL_CA=$CA \
	AKIT_SYNC_TIDB=$tidb AKIT_SYNC_INTEROP=${AKIT_SYNC_INTEROP:-required} \
	cargo test -p akit-sync-mysql --test interop --test interop_source --test interop_snapshot \
	--test interop_sink -- --test-threads=4 "$@"
