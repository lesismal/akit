#!/bin/sh
# MQTT's interop brokers (fit's test/sync/mqtt.sh): run on the benchmark host
# to start (or, with "down", remove) the brokers of akit-sync-mqtt's interop
# tests (tests/interop.rs) in Docker, and print the environment the tests
# read, as `export` lines:
#
#   - Mosquitto 2, persistence on, with three listeners, a password file
#     (user akit) checked on each of them and anonymous clients let in, the
#     third over TLS (a CA of the script's own). Not per_listener_settings:
#     with it, Mosquitto 2 drops the messages of a persistent session while
#     its client is away;
#   - EMQX 5, one node, anonymous, with a topic rewrite rule: the filters
#     subscribed and the topics published under akit-rewrite/ are moved to
#     akit-rewritten/, so a message comes under a topic its subscription's
#     filter, as the client sent it, does not match;
#   - EMQX 5 again, with SCRAM-SHA-256 enhanced authentication (MQTT 5's
#     AUTH) as its only authenticator, the user akit added by its REST API:
#     an authenticator refuses the clients it cannot judge, anonymous ones
#     too, so it has a node of its own.
#
#   eval "$(crates/akit-sync-mqtt/tests/mqtt.sh up)"   start (or reuse) them, print the env
#   crates/akit-sync-mqtt/tests/mqtt.sh down           remove them, and their volumes
#
# PREFIX names the containers (akit-sync-); MQTT_PORT is the first of the
# host ports (29850: Mosquitto's three, then EMQX's at 29855, the SCRAM
# node's at 29856). The tests read AKIT_SYNC_MQTT_MOSQUITTO,
# AKIT_SYNC_MQTT_MOSQUITTO_AUTH, AKIT_SYNC_MQTT_MOSQUITTO_TLS,
# AKIT_SYNC_MQTT_CA, AKIT_SYNC_MQTT_USER, AKIT_SYNC_MQTT_PASSWORD (the
# connectors read it through password_env too), AKIT_SYNC_MQTT_WRONG_PASSWORD
# (a password the brokers refuse, for password_env), AKIT_SYNC_MQTT_EMQX and
# AKIT_SYNC_MQTT_EMQX_SCRAM. EMQX=0 leaves both EMQX nodes out, and their
# variables.
set -eu

PREFIX=${PREFIX:-akit-sync-}
MOSQUITTO_IMAGE=${MOSQUITTO_IMAGE:-eclipse-mosquitto:2}
EMQX_IMAGE=${EMQX_IMAGE:-emqx/emqx:5.8.6}
MQTT_PORT=${MQTT_PORT:-29850}
EMQX=${EMQX:-1}
PASSWORD='Akit-sync-1nterop!'
STATE=${TMPDIR:-/tmp}/${PREFIX}mqtt

case "${1:-}" in
up) ;;
down)
	docker rm -f -v "${PREFIX}mosquitto" "${PREFIX}emqx" "${PREFIX}emqx-scram" >/dev/null 2>&1 || true
	rm -rf "$STATE"
	exit 0
	;;
*)
	echo "usage: $0 up | down" >&2
	exit 2
	;;
esac

# A CA and the broker's certificate for localhost, Mosquitto's config and its
# password file.
if [ ! -f "$STATE/passwd" ]; then
	mkdir -p "$STATE"
	(
		cd "$STATE"
		openssl req -x509 -newkey rsa:2048 -sha256 -nodes -days 30 -subj /CN=akit-sync-ca \
			-keyout ca.key -out ca.pem >/dev/null 2>&1
		openssl req -newkey rsa:2048 -nodes -subj /CN=localhost \
			-keyout server.key -out server.csr >/dev/null 2>&1
		printf '%s\n' 'subjectAltName=DNS:localhost,IP:127.0.0.1' 'extendedKeyUsage=serverAuth' >ext.cnf
		openssl x509 -req -sha256 -in server.csr -CA ca.pem -CAkey ca.key -CAcreateserial -days 30 \
			-extfile ext.cnf -out server.pem >/dev/null 2>&1
		cat >mosquitto.conf <<EOF
persistence true
persistence_location /mosquitto/data/
max_queued_messages 100000
max_inflight_messages 1000
allow_anonymous true
password_file /akit/passwd

listener 1883

listener 1884

listener 8883
cafile /akit/ca.pem
certfile /akit/server.pem
keyfile /akit/server.key
EOF
		: >passwd
		chmod 755 . && chmod 644 ./*
	)
	docker run --rm -v "$STATE:/akit" "$MOSQUITTO_IMAGE" \
		sh -c "mosquitto_passwd -b /akit/passwd akit '$PASSWORD' && chmod 644 /akit/passwd" >/dev/null 2>&1
fi

M=${PREFIX}mosquitto
if ! docker inspect "$M" >/dev/null 2>&1; then
	docker run -d --name "$M" -v "$STATE:/akit:ro" \
		-p "127.0.0.1:$MQTT_PORT:1883" -p "127.0.0.1:$((MQTT_PORT + 1)):1884" -p "127.0.0.1:$((MQTT_PORT + 2)):8883" \
		"$MOSQUITTO_IMAGE" mosquitto -c /akit/mosquitto.conf >/dev/null
fi

E=${PREFIX}emqx
S=${PREFIX}emqx-scram
if [ "$EMQX" = 1 ]; then
	if ! docker inspect "$E" >/dev/null 2>&1; then
		docker run -d --name "$E" -p "127.0.0.1:$((MQTT_PORT + 5)):1883" \
			-e EMQX_MQTT__MAX_INFLIGHT=1000 -e EMQX_MQTT__MAX_MQUEUE_LEN=100000 \
			-e 'EMQX_REWRITE=[{action = all, source_topic = "akit-rewrite/#", re = "^akit-rewrite/(.+)$", dest_topic = "akit-rewritten/$1"}]' \
			"$EMQX_IMAGE" >/dev/null
	fi
	if ! docker inspect "$S" >/dev/null 2>&1; then
		docker run -d --name "$S" -p "127.0.0.1:$((MQTT_PORT + 6)):1883" \
			-e 'EMQX_AUTHENTICATION=[{mechanism = scram, backend = built_in_database, algorithm = sha256, iteration_count = 4096}]' \
			"$EMQX_IMAGE" >/dev/null
	fi
fi

i=0
until docker logs "$M" 2>&1 | grep -q 'running'; do
	i=$((i + 1))
	if [ $i -gt 60 ]; then
		echo "Mosquitto did not start:" >&2
		docker logs --tail 50 "$M" >&2
		exit 1
	fi
	sleep 1
done
ENV="AKIT_SYNC_MQTT_MOSQUITTO='127.0.0.1:$MQTT_PORT' AKIT_SYNC_MQTT_MOSQUITTO_AUTH='127.0.0.1:$((MQTT_PORT + 1))'"
ENV="$ENV AKIT_SYNC_MQTT_MOSQUITTO_TLS='127.0.0.1:$((MQTT_PORT + 2))' AKIT_SYNC_MQTT_CA='$STATE/ca.pem'"
ENV="$ENV AKIT_SYNC_MQTT_USER=akit AKIT_SYNC_MQTT_PASSWORD='$PASSWORD' AKIT_SYNC_MQTT_WRONG_PASSWORD=wrong"

if [ "$EMQX" = 1 ]; then
	i=0
	until docker exec "$E" emqx ctl status 2>/dev/null | grep -q 'is started'; do
		i=$((i + 1))
		if [ $i -gt 120 ]; then
			echo "EMQX did not start:" >&2
			docker logs --tail 50 "$E" >&2
			exit 1
		fi
		sleep 1
	done
	ENV="$ENV AKIT_SYNC_MQTT_EMQX='127.0.0.1:$((MQTT_PORT + 5))'"
	# The SCRAM node's user, added once its REST API answers (as the
	# dashboard's default admin), and found there on a node reused.
	i=0
	until docker exec "$S" sh -c '
		t=$(curl -sf -X POST localhost:18083/api/v5/login -H "Content-Type: application/json" \
			-d "{\"username\":\"admin\",\"password\":\"public\"}" | sed "s/.*\"token\":\"\([^\"]*\)\".*/\1/") &&
		out=$(curl -s -X POST localhost:18083/api/v5/authentication/scram%3Abuilt_in_database/users \
			-H "Authorization: Bearer $t" -H "Content-Type: application/json" \
			-d "{\"user_id\":\"akit\",\"password\":\"$1\"}") &&
		case $out in *user_id*|*ALREADY_EXISTS*) ;; *) exit 1 ;; esac' sh "$PASSWORD" >/dev/null 2>&1; do
		i=$((i + 1))
		if [ $i -gt 120 ]; then
			echo "EMQX's SCRAM node did not take its user:" >&2
			docker logs --tail 50 "$S" >&2
			exit 1
		fi
		sleep 1
	done
	ENV="$ENV AKIT_SYNC_MQTT_EMQX_SCRAM='127.0.0.1:$((MQTT_PORT + 6))'"
fi

echo "export $ENV"
