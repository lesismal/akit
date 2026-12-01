#!/bin/sh
# nats-server 2.10 and 2.11 in Docker for akit-sync-nats's interop tests (I203, fit's
# test/sync/nats.sh): for each version a cluster of three JetStream nodes on a network of its
# own, which advertises none of its nodes' inside addresses (a client on the host reconnects only
# to the ports it was given), and one JetStream node with TLS (a CA and a server certificate for
# localhost and 127.0.0.1, made with openssl); every node takes a user akit with a password. Run
# alone, it starts the servers, runs
#
#   cargo test -p akit-sync-nats --test interop -- --test-threads=1
#
# (one at a time: a test restarts a node) with the environment the tests read, and removes the
# servers (KEEP=1 keeps them):
#
#   AKIT_SYNC_NATS_210, AKIT_SYNC_NATS_211   each cluster's servers, 127.0.0.1:port, comma
#                                            separated
#   AKIT_SYNC_NATS_CONTAINERS_210, _211      its nodes' containers (docker restart <name>)
#   AKIT_SYNC_NATS_TLS_210, _211             the TLS node, 127.0.0.1:port
#   AKIT_SYNC_NATS_CA                        the CA's PEM, which the TLS nodes' certificates chain to
#   AKIT_SYNC_NATS_USER                      the user, akit
#   AKIT_SYNC_NATS_PASSWORD                  its password, the variable the connectors read
#   AKIT_SYNC_INTEROP=required               a missing server is a failure, not a skip
#
# NATS_VERSIONS ("2.10 2.11") picks the images (nats:<version>, pulled on the host); NATS_PORT
# (29440; 2.10's nodes on 29440-29442 and its TLS node on 29443, 2.11's on 29444-29447, each
# node's monitoring port 100 above) and NATS_PREFIX (akit-sync-nats-) choose the rest. openssl is
# the host's, or the one of OPENSSL_IMAGE (postgres:17) when the host has none. Load tests and
# benchmarks are not run here; this is the client's interop, for the benchmark host (rules 23
# and 30).
set -eu

NATS_VERSIONS=${NATS_VERSIONS:-2.10 2.11}
NATS_PREFIX=${NATS_PREFIX:-akit-sync-nats-}
NATS_PORT=${NATS_PORT:-29440}
NATS_PASSWORD=${NATS_PASSWORD:-Akit-sync-1nterop!}
OPENSSL_IMAGE=${OPENSSL_IMAGE:-postgres:17}
ROOT=$(cd "$(dirname "$0")/../.." && pwd)

# 2.10 -> 210
tag() {
	echo "$1" | tr -d .
}

names() {
	for v in $NATS_VERSIONS; do
		t=$(tag "$v")
		printf '%s ' "${NATS_PREFIX}$t-1" "${NATS_PREFIX}$t-2" "${NATS_PREFIX}$t-3" "${NATS_PREFIX}$t-tls"
	done
}

networks() {
	for v in $NATS_VERSIONS; do
		printf '%s ' "${NATS_PREFIX}$(tag "$v")-net"
	done
}

STATE=$(mktemp -d)
cleanup() {
	if [ "${KEEP:-}" != 1 ]; then
		docker rm -f $(names) >/dev/null 2>&1 || true
		docker network rm $(networks) >/dev/null 2>&1 || true
		rm -rf "$STATE"
	fi
}
trap cleanup EXIT INT TERM

# The CA and the TLS nodes' certificate.
mkcerts='set -e; cd "$0"
openssl req -x509 -newkey rsa:2048 -nodes -days 30 -subj /CN=akit-sync-test-ca -keyout ca.key -out ca.crt 2>/dev/null
openssl req -newkey rsa:2048 -nodes -subj /CN=localhost -keyout server.key -out server.csr 2>/dev/null
printf "subjectAltName=DNS:localhost,IP:127.0.0.1\n" > ext
openssl x509 -req -in server.csr -CA ca.crt -CAkey ca.key -CAcreateserial -days 30 -sha256 -extfile ext -out server.crt 2>/dev/null
chmod 644 ./*'
mkdir -p "$STATE/tls"
if command -v openssl >/dev/null 2>&1; then
	sh -c "$mkcerts" "$STATE/tls"
else
	docker run --rm -v "$STATE/tls:/w" "$OPENSSL_IMAGE" sh -c "$mkcerts" /w
fi

# A node's config: its client port 4222, monitoring 8222, JetStream in /data, the user; a
# cluster's node its routes, a TLS node its certificate.
conf() { # file name extra
	cat >"$1" <<EOF
server_name: $2
port: 4222
http_port: 8222
max_payload: 1MB
jetstream { store_dir: /data }
authorization { user: akit, password: "$NATS_PASSWORD" }
$3
EOF
}

k=0
for v in $NATS_VERSIONS; do
	t=$(tag "$v")
	net=${NATS_PREFIX}$t-net
	docker network inspect "$net" >/dev/null 2>&1 || docker network create "$net" >/dev/null
	routes=""
	for i in 1 2 3; do
		routes="$routes${routes:+, }nats://${NATS_PREFIX}$t-$i:6222"
	done
	servers="" containers=""
	for i in 1 2 3 tls; do
		name=${NATS_PREFIX}$t-$i
		p=$((NATS_PORT + k))
		k=$((k + 1))
		if [ "$i" = tls ]; then
			conf "$STATE/$name.conf" "t$t" "tls { cert_file: /tls/server.crt, key_file: /tls/server.key }"
			eval "TLS_$t=127.0.0.1:$p"
		else
			conf "$STATE/$name.conf" "n$i" "cluster {
  name: c$t
  port: 6222
  no_advertise: true
  routes: [ $routes ]
}"
			servers="$servers${servers:+,}127.0.0.1:$p"
			containers="$containers${containers:+,}$name"
		fi
		docker rm -f "$name" >/dev/null 2>&1 || true
		docker run -d --name "$name" --hostname "$name" --network "$net" \
			-p "127.0.0.1:$p:4222" -p "127.0.0.1:$((p + 100)):8222" \
			-v "$STATE/$name.conf:/etc/nats/akit.conf:ro" -v "$STATE/tls:/tls:ro" \
			"nats:$v" -c /etc/nats/akit.conf >/dev/null
	done
	eval "SERVERS_$t='$servers' CONTAINERS_$t='$containers'"
done

# Every node healthy: the full healthz (a stream of three replicas needs all three in the meta
# group), asked from the host, as the images have no shell.
healthy() {
	if command -v curl >/dev/null 2>&1; then
		curl -fsS "http://127.0.0.1:$1/healthz" >/dev/null 2>&1
	else
		wget -qO- "http://127.0.0.1:$1/healthz" >/dev/null 2>&1
	fi
}
k=0
for v in $NATS_VERSIONS; do
	for i in 1 2 3 tls; do
		p=$((NATS_PORT + k + 100))
		k=$((k + 1))
		n=0
		until healthy "$p"; do
			n=$((n + 1))
			if [ $n -gt 120 ]; then
				name=${NATS_PREFIX}$(tag "$v")-$i
				echo "$name did not start:" >&2
				docker logs --tail 50 "$name" >&2
				exit 1
			fi
			sleep 1
		done
	done
done

# The CA outlives STATE when the servers are kept.
CA=$STATE/tls/ca.crt
if [ "${KEEP:-}" = 1 ]; then
	CA=$ROOT/target/akit-sync-nats-ca.pem
	mkdir -p "$ROOT/target"
	cp "$STATE/tls/ca.crt" "$CA"
	for v in $NATS_VERSIONS; do
		t=$(tag "$v")
		eval "echo \"kept: export AKIT_SYNC_NATS_$t='\$SERVERS_$t' AKIT_SYNC_NATS_CONTAINERS_$t='\$CONTAINERS_$t' AKIT_SYNC_NATS_TLS_$t='\$TLS_$t'\"" >&2
	done
	echo "kept: export AKIT_SYNC_NATS_CA='$CA' AKIT_SYNC_NATS_USER=akit AKIT_SYNC_NATS_PASSWORD='$NATS_PASSWORD'" >&2
	echo "remove with: docker rm -f $(names); docker network rm $(networks); rm -rf $STATE" >&2
fi

# START_ONLY=1, with KEEP=1, starts the servers and runs no test (tests/sync/matrix.sh).
[ "${START_ONLY:-}" != 1 ] || exit 0

cd "$ROOT"
# A hung test binary is reported and killed (rule 31).
triple=$(rustc -vV | sed -n 's/^host: //p' | tr 'a-z-' 'A-Z_')
export "CARGO_TARGET_${triple}_RUNNER=$ROOT/tools/test-timeout.sh"
for v in $NATS_VERSIONS; do
	t=$(tag "$v")
	eval "export AKIT_SYNC_NATS_$t=\"\$SERVERS_$t\" AKIT_SYNC_NATS_CONTAINERS_$t=\"\$CONTAINERS_$t\" AKIT_SYNC_NATS_TLS_$t=\"\$TLS_$t\""
done
export AKIT_SYNC_NATS_CA=$CA AKIT_SYNC_NATS_USER=akit AKIT_SYNC_NATS_PASSWORD=$NATS_PASSWORD \
	AKIT_SYNC_INTEROP=${AKIT_SYNC_INTEROP:-required}
cargo test -p akit-sync-nats --test interop -- --test-threads=1
