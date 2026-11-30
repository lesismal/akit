# The Admin API and reloads

[English](admin-api.md) | [简体中文](admin-api.zh-CN.md)

A running akit takes a new config in three ways, all applied the same way: SIGHUP reads its files
again, `akit run -watch` reads them each time one changes, and the Admin API takes a config, or a
change to one, over HTTP. A config that does not load leaves the running one in place, and says why.
Listeners that did not change keep their connections; one that changed is bound anew and the old one
drained; requests under way finish on the config they started with. The
[reference](../reference/config.md#admin-api) has every field.

## Reloading

```bash
akit run -c /etc/akit
kill -HUP "$(pidof akit)"
akit run -watch -c /etc/akit
```

With `-watch`, a file of the config changed, added to its directory or taken out applies the config
again, looked at every `-watch-interval` (1s). Certificate files are watched on their own
(`-watch-certs`, on by default). SIGINT and SIGTERM stop akit gracefully, letting requests under way
finish for up to `-shutdown-timeout` (30s).

## The Admin API

```fit
admin {
	address 127.0.0.1:2019
	token_file admin.token
}

metrics {}

listener web :8080

route hello {
	match { path /hello }
	handler respond { body "hello\n" }
}
```

The API listens on 127.0.0.1:2019 by default, or on a Unix socket (`unix//run/akit/admin.sock`,
made 0600). With `token_file`, every request carries the token as `Authorization: Bearer <token>`.
With `cert_file` and `key_file` it is served over TLS, 1.2 or later, and with `client_ca_file` only
to clients whose certificate chains to one of its CAs. An address off loopback needs both a token and
TLS, so that the token never crosses a network in the clear; without them, reach the API from the
host, through an SSH tunnel, or with `docker exec`. Its settings are read when akit starts, but for
`access`, which follows every config applied, and the certificate files: with `-watch-certs` they are
looked at every `-watch-interval`, and SIGHUP reads them again, and a certificate renewed outside
akit is served to new connections without a restart. Files that do not load, as when a certificate
is written and its key not yet, are logged in the `admin` logger, and the running certificate stays
until they change again.

What it serves:

| Request | What it does |
| --- | --- |
| `GET /config`, `GET /config/<pointer>` | the running config in fit's native JSON, or the value at a JSON pointer, with its `ETag` |
| `POST /load` | a whole config, in fit's native JSON (`akit adapt` converts the other formats) |
| `PUT`, `PATCH`, `DELETE /config/<pointer>` | a change to the value at a pointer; `PATCH` takes a JSON merge patch |
| `POST /reload` | the running config applied again, as a new version: certificate files and the like read again |
| `GET /versions`, `GET /versions/{n}`, `POST /rollback/{n}` | the configs applied, one of them, and a rollback to it, applied as a new version |
| `GET /config/effective` | the config with the providers' parts merged, and where each came from |
| `GET /status` | listeners, upstreams and their addresses' health, certificates, reloads |
| `GET /metrics` | metrics in Prometheus's text format |
| `GET /cache`, `POST /cache/purge` | what each cache zone keeps, and purges ([caching](caching.md)) |
| `GET /logs`, `POST /logs/rotate`, `POST /logs/cleanup` | the log files of `log` and `access_log` with their rotation and files on disk, one rotated now, and what its retention removes, removed or (`dry_run`) listed |
| `GET /logs/recent?level=&logger=&contains=&limit=&after=` | the latest messages of akit's own log, from the last 1,000 it keeps in memory, oldest first, those numbered after `after`; a cluster manager tails them across its members |
| `POST /config/render?format=`, `POST /config/parse?format=` | a config fragment, a JSON object, written as `.conf`, `yaml` or `json`; and the JSON of such a text |
| `PUT /config/text?format=&members=` | a text applied as the whole config, or as those top-level members only, the rest kept; `If-Match` and `dry_run` as `PUT /config`; its errors placed at their lines in the text |
| `POST /config/export`, `POST /config/import?format=&members=` | the config (`admin` left out, secrets redacted), or some members, as a file; and a file applied, `admin` kept |
| `GET /dashboard/` | a read-only dashboard of the status and the config |
| `GET /tokens`, `GET` and `POST /tokens/{member}`, `PATCH` and `DELETE /tokens/{member}/{id}` | the link tokens the tunnel's hub and the LLM roles' listeners issue (`tunnel.hub`, `llm.hub`, `llm.node`, `llm.proxy`): listed with their expiry, last use, members and links; issued (`{name, note, ttl \| expires_at}`, the token shown once, `akitt1.<id>.<secret>`); their expiry changed; revoked. Each change is an edit of the member, logged to the `admin` logger; `akit token` calls them |
| `/bittorrent/...` | the BitTorrent roles' torrents, events and statistics ([below](#bittorrent)); `akit bt` calls them |
| `/sync/...` | the sync role's pipelines: their state, pause and resume, a new snapshot, the checkpoint, connection tests and dry runs ([below](#sync)); `akit sync` calls them |
| `/cluster/...` | on a cluster manager (`admin.cluster`), its members, states, groups, drift, diffs, series, certificates, logs and rollouts, acting as a cluster-wide admin named `Admin API` ([the cluster guide](cluster.md#akit-cluster)); `akit cluster` calls them; 404 on an akit that manages no members |

A change sent with `If-Match: <etag>` is refused with 412 if the config changed since it was read,
so that two clients cannot overwrite each other. With `?dry_run=1` it is checked through the whole
path an apply takes and answered as an apply would be, with nothing applied.

Secrets written inline in the config, under a member whose name says it holds one (a
`password_hash`, a `secret`, a `token`, an `Authorization` header a route sets), are answered as
`[redacted]` by every read: `GET /config`, its pointers, `GET /versions/{n}` and
`GET /config/effective`, as fit's console shows them. A change that sends `[redacted]` back keeps
the secret the running config holds at that place, so a config read, edited and loaded again loses
none; `[redacted]` where no secret is kept is refused with 400. To change a secret, send the new
value. Secrets kept in files (`token_file`, `password_file`, `key_file`) are never in the config;
akit warns at start, and on each change, of such a file its group or others may read
([decision 035](../decisions/035-admin-api-redacts-secrets.md)).

```bash
TOKEN=$(cat admin.token)
curl -H "Authorization: Bearer $TOKEN" localhost:2019/config/routes/0
curl -H "Authorization: Bearer $TOKEN" -X PATCH \
  -H 'Content-Type: application/merge-patch+json' \
  -d '{"body": "hello again\n"}' localhost:2019/config/routes/0/handler/params
curl -H "Authorization: Bearer $TOKEN" -X POST 'localhost:2019/load?dry_run=1' \
  -H 'Content-Type: application/json' -d @akit.json
curl -H "Authorization: Bearer $TOKEN" localhost:2019/versions
curl -H "Authorization: Bearer $TOKEN" -X POST localhost:2019/rollback/1
```

A config loaded through the API is not written back to the files: a SIGHUP afterwards applies the
files again. Keep the files the source of truth, or load every change
through the API.

`admin.access` says which client addresses the API serves, before the global `access`, which
applies to the API too ([access lists](../reference/config.md#access-lists)); unlike the rest of
`admin` it follows every config applied. A global `allow` that leaves out `127.0.0.1` shuts local
clients out of the API as well, unless the API's own allows them:

```fit
access { allow 10.0.0.0/8 }

admin {
	address 127.0.0.1:2019
	access { allow 127.0.0.1 ::1 }
}

route { match { host example.com }; handler respond { body hello } }
```

## Link tokens

The tunnel's hub and the LLM roles' listeners take links from members that hold a token they
issued, in place of a password every member shares (fit's decision 035, [decision
038](../decisions/038-tunnel-and-llm.md)). A token is `akitt1.<id>.<secret>`: the config keeps its
ID, name, times, note, the members bound to it and a hash, never the token, which is shown once.
`akit token` manages them through the Admin API of a running akit, its address, token and TLS
read from the config's `admin`:

```sh
akit token create -c akit.json -role tunnel.hub -name lab -ttl 90d   # prints the token, once
akit token list   -c akit.json -role tunnel.hub                      # expiry, last use, members, links
akit token expiry -c akit.json -role tunnel.hub -id fdd44d906b8e6ce2 -never
akit token revoke -c akit.json -role tunnel.hub -id fdd44d906b8e6ce2
```

A token fit issued is the same token with akit's prefix: `fitt1.<id>.<secret>` is written
`akitt1.<id>.<secret>`. Unlike fit's, the endpoints work on the member the running config sets
whether or not its role runs yet; the running role adds each token's last use and links.

## BitTorrent

With `bittorrent.client` running, the API serves its torrents below `/bittorrent/` (fit's
`/bittorrent/...`, [decision 042](../decisions/042-bittorrent.md)); with `bittorrent.tracker`, the
tracker's statistics. An endpoint of a role that does not run answers 404 saying so.

| Endpoint | What it does |
| --- | --- |
| `GET /bittorrent/torrents` | the torrents in queue order, `{torrents, total, offset}`; `state` (states with commas), `category`, `q` (in the name), `offset`, `limit` (1,000 by default, 10,000 at most) |
| `POST /bittorrent/torrents` | add one: JSON `{magnet \| url \| torrent (base64), category, paused, peers, limits}`; a .torrent file as `application/x-bittorrent`, `category` and `paused` in the query; or a form, `multipart/form-data`, the file in the part `torrent`. 201 with `Location` |
| `GET`, `POST`, `PATCH`, `DELETE /bittorrent/torrents/{id}` | one with its files; `{"action": "pause" \| "resume" \| "recheck"}`; a change of `paused`, `category`, `limits` (`null` clears them), `queue_position`; removed, `?delete_data=1` with its files |
| `GET /bittorrent/torrents/{id}/files`, `/peers`, `/trackers` | its files, its peers, its trackers and web seeds |
| `GET`, `PUT /bittorrent/alt_speed` | the alternative rates; `{"mode": "auto" \| "on" \| "off"}` |
| `GET /bittorrent/publish`, `/publish/{name}`, `/publish/{name}/torrents/{id}` | the publish entries, one, and a .torrent file one publishes |
| `GET /bittorrent/events` | the client's events as server-sent events (`added`, `removed`, `state`, `completed`, `error`, `seed_limit`, `alt_speed`, `rss_added`); `Last-Event-ID` (or `?after=`) replays those missed of the last 1,024, `reset` when some are gone; a comment every 15 s; 32 streams at most |
| `GET /bittorrent/rss` | the RSS auto-download (I159): each feed's last poll, result and counts (its URL without its user and query), and the rules |
| `GET /bittorrent/rss/items` | the items seen, the newest first, `{items, total}`; `feed`, `outcome` (`added`, `exists`, `duplicate`, `unmatched`, `no_source`, `failed`), `limit` (100 by default, 1,000 at most) |
| `POST /bittorrent/rss/feeds/{name}/poll` | poll a feed now, enabled or not, and answer what the poll did; 409 while it is polled |
| `PUT /bittorrent/rss/feeds/{name}`, `/bittorrent/rss/rules/{name}` | `{"enabled": true \| false \| null}`: a feed's polling, or a rule, on or off whatever the config says, or back to it; kept in `data_dir/rss.json` |
| `GET /bittorrent/tracker/stats`, `/tracker/torrents`, `/tracker/torrents/{hash}` | the tracker's totals, the allow-list's swarms or a public tracker's (`offset`, or `after` and `next`), one swarm |

A torrent's `{id}` is its v1 info hash in hex, or its v2 hash (64 hex digits). `GET /metrics`
carries the client's `akit_bittorrent_*` families (bytes, rates, peers and torrents in each state
by category, the alternative rates, the event streams, the published torrents, the RSS feeds' polls and items) and the tracker's
`akit_bittorrent_tracker_*`. `akit bt` calls these endpoints, as `akit token` does its own:

```sh
akit bt add -c akit.json -category tv ubuntu.torrent 'magnet:?xt=urn:btih:...'
akit bt ls -c akit.json -state downloading,seeding
akit bt info -c akit.json ubuntu        # by name, ID, or 4 hex digits or more of it
akit bt limit -c akit.json -up 512K -seed-time 12h ubuntu
akit bt alt -c akit.json on
akit bt rss poll -c akit.json shows    # then: akit bt rss items -c akit.json -outcome added
akit bt rm -c akit.json -delete-data ubuntu
```

A torrent downloads its pieces in order when asked (`sequential` on an add or a PATCH, akio's
A320), kept in `torrents.json` as fit keeps it, and each file's `completed` is its bytes had. A torrent's
`max_conns` and `upload_slots` are set with its limits (akio's A284). Files' priorities are fib's 0 to 7 (akio's A287: 0 skips a
file, 1 to 4 are normal, 5 to 7 come first). A torrent's trackers come with
the state of their announces, its peers by source and its web seeds' state, and a recheck checks
every piece in place, the torrent keeping its place, counters and pause (akio's A288). `akit bt rss` (fit's `fit bt rss`) lists the feeds and the rules, the items seen,
polls a feed and turns a feed or a rule (`-rule`) on, off or back to the config.

## Sync

With `sync` running, the API serves its pipelines below `/sync/` (fit's I188, the same paths and
bodies), on akio's logical pool: a control that restarts a pipeline waits for it to write what it
holds.

| Endpoint | What |
| --- | --- |
| `GET /sync/pipelines`, `GET /sync/pipelines/{name}` | every pipeline's state, `{pipelines}`, or one's: its state (`paused` while held), checkpoint, queue against its bounds, records read, acknowledged and failed since it started, throughput over the last ten seconds, the lag from a record's commit time to its acknowledgement, how far behind its server a source says it is, each sink's records and bytes written, batches, errors, retries and records failed (`sinks`), the dead letters written, not written and replayed and the `dead_letters` file's (`dead_letters`), and its errors with the last |
| `POST /sync/pipelines/{name}` | `{"action": "pause"}` holds its source (what it read is still written and its checkpoint saved); `"resume"` lets it go on, and starts again one that stopped on an error; `{"action": "snapshot", "confirm": true}` removes its checkpoint and runs it at once from its source's start |
| `GET`, `PUT`, `DELETE /sync/pipelines/{name}/checkpoint` | the checkpoint file, `{"checkpoint"}`; set it, `{"position", "confirm"}`, the pipeline restarted from it; reset it, `?confirm=1`, the source starting where its params say |
| `POST /sync/pipelines/{name}/test` | each connector's connection tested, as it reaches its server, writing nothing: `{ok, results: [{part, module, tested, ok, error, warnings, took_ms}]}` |
| `POST /sync/pipelines/{name}/dry-run` | its first records read through its transforms, writing nothing and saving no position: `{"limit"` (10, at most 1,000), `"timeout"` (5s, at most 1m), `"from": "checkpoint" \| "start"}` |
| `POST /sync/test`, `POST /sync/dry-run` | the same for a pipeline's config not applied, `{"pipeline": {...}}`, which needs no running role; a dry run reads it from its source's start |
| `GET /sync/pipelines/{name}/dead-letters` | the dead letters its `dead_letters` sink keeps, oldest first, `?after=ID&limit=N` (100, at most 1,000): `{letters: [{id, saved, error, at, attempts, record}], store, more}` |
| `POST /sync/pipelines/{name}/dead-letters/replay` | `{"ids": [...]}` or `{"all": true}`: their records written again to the sinks they failed at (through the transforms when a transform failed them), the pipeline stopped meanwhile and started again after; those written are dropped: `{replayed, failed: [{id, error}], status}` |
| `DELETE /sync/pipelines/{name}/dead-letters` | `?id=ID&id=...` or `?all=1`: drops them, `{dropped}` |

A change of the checkpoint that would skip or replay records (another position, a reset or a
snapshot while there is a checkpoint) is answered 409, with what the checkpoint is, unless it says
`confirm`. A pause is the runtime's, not the config's: it holds across the pipeline's restarts and
reloads that leave it as it is, not across one that changes it or akit starting again. A pipeline
the role does not run is 404, and so the dead letters of one whose `dead_letter` sink is not
`dead_letters`; one whose checkpoint file cannot be read, 500. A replay writes a record as it was: a
later change of its key that reached the sink is overwritten. `akit sync` calls these endpoints:

```sh
akit sync status -c akit.json            # every pipeline, a line each; akit sync status orders, one in full
akit sync pause -c akit.json orders      # then: akit sync resume -c akit.json orders
akit sync checkpoint -c akit.json -set '{"file": "binlog.000042", "pos": 4}' -confirm orders
akit sync test -c akit.json orders       # exits 1 when a test failed
akit sync dry-run -c akit.json -limit 5 -from-start orders
akit sync dead-letters -c akit.json orders              # then -replay orders 4 7, or -drop -all orders
```

## Metrics and tracing

`GET /metrics` serves akit's metrics: upstreams and their addresses, certificates, connections,
reloads, akio's engine, the sync role's pipelines (`akit_sync_*`: state, records read,
acknowledged and failed, errors, the queue, lag, each sink's records, bytes, batches, errors,
retries and failures, and the dead letters), and, with `metrics {}`, requests by listener and route. `telemetry` exports
traces of requests and the same metrics over OTLP/HTTP to a collector
([telemetry](../reference/config.md#telemetry)).

## Not supported yet

fit's assistant is not supported yet: akit refuses it by name. The
[console](console.md), the encrypted store (`admin.store`, which `akit run` keeps the config in, and
the `store` format of `/config/export` and `/config/import`) and `akit run -admin` are supported.
