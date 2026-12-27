# Config reference

[English](config.md) | [简体中文](config.zh-CN.md)

<!-- The tables between BEGIN GENERATED and END GENERATED are written by
tools/config-reference.py from fit's pinned schema, tests/compat/supported.txt (held equal to
akit-config's lists of fields) and tools/config-reference-notes.json; do not edit them. Regenerate
with: python3 tools/config-reference.py. The prose and the examples around them are written by hand;
every example is checked by crates/akit/tests/docs_examples.rs, which runs akit validate on it. -->

Every field of akit's config: what each part of a config is for, an example of it, and a table of
its fields, with each field's type, default and description. akit reads fit's config
([decision 002](../decisions/002-config-compatibility.md)): the same fields, defaults and meanings,
in the same three formats, a [.conf file](https://github.com/lesismal/fit/blob/main/docs/reference/fit.md),
YAML or JSON, any of them split across several files. Where akit differs from fit, the table says
so in a note marked **akit:**; nine defaults that name the gateway are akit's, `akit` where fit's
say `fit` ([decision 037](../decisions/037-akit-names.md)).

<!-- BEGIN GENERATED: summary -->
akit reads **3838** of the 3888 fields of fit's config (fit `6ddde2ca`, counted as [the compatibility page](../compatibility.md) counts them), refuses the rest by name as not supported yet, and adds **2** of its own. Of the 552 objects akit reads, each has its table below.
<!-- END GENERATED -->

How to read the tables:

- A field left out takes its default, when it has one; a field marked *required* must be written.
- A duration is a string such as `"1.5s"` or `"2m"`; bytes or percent is an integer of bytes or a
  share of memory such as `"50%"`; in a `.conf` file a size may be written `64KiB` or `1GiB`.
- `object` links to the object's own table.
- **Not supported yet**: a field fit reads and akit does not yet. akit refuses it by name, with
  `not supported yet: <path>`, and does not start; it never reads a field and ignores it. The
  [compatibility page](../compatibility.md) lists every field of fit's with whether akit reads it,
  the fields of the parts akit refuses whole among them.
- **akit's extension**: a field fit does not have ([below](#akits-extensions)).

Every example on this page is a whole config, checked by a test that runs `akit validate` on it.
Files they name are relative to the directory akit runs in: `public/` (a directory to serve),
`certs/example.com.pem` and `certs/example.com.key` (a certificate and its key), `certs/ca.pem` (a
CA), `admin.token` (a token), `lists/deny.txt` (a list of addresses), and `plugins/headers.wasm` and `plugins/http_headers.wasm` (WebAssembly plugins
of fit's ABI and of Proxy-Wasm's). `akit validate`
opens what a config names, as `akit run` does: a certificate that does not load, a static root that
is not there, a plugin that does not compile are errors.

## Contents

- [The config](#the-config)
- [Listeners](#listeners): [`listeners[]`](#cfg-listeners), [`tls`](#cfg-listeners-tls), [`tls.certificates[]`](#cfg-listeners-tls-certificates), [`tls.client_auth`](#cfg-listeners-tls-client-auth), [`socks`](#cfg-listeners-socks), [`proxy_protocol`](#cfg-listeners-proxy-protocol)
- [Routes](#routes): [`routes[]`](#cfg-routes), [`match`](#cfg-routes-match), [`handler`](#cfg-routes-handler), [`middleware[]`](#cfg-routes-middleware)
- [Upstreams](#upstreams): [`upstreams[]`](#cfg-upstreams), [`sticky_cookie`](#cfg-upstreams-sticky-cookie), [`health_check`](#cfg-upstreams-health-check)
- [Services](#services)
- [Access lists](#access-lists): [`access`](#cfg-access), [`listeners[].access`](#cfg-listeners-access), [`routes[].access`](#cfg-routes-access), [`services[].access`](#cfg-services-access), [`admin.access`](#cfg-admin-access)
- [Access log](#access-log)
- [Log](#log): [`log`](#cfg-log), [`rotate`](#cfg-log-rotate), [`loggers`](#cfg-log-loggers), [`loggers.*.rotate`](#cfg-log-loggers-rotate)
- [Telemetry](#telemetry)
- [Limits](#limits)
- [Engine](#engine)
- [Admin API](#admin-api): [`admin`](#cfg-admin), [`console`](#cfg-admin-console), [`console.users[]`](#cfg-admin-console-users), [`console.access`](#cfg-admin-console-access)
- [HTTPS by default](#https-by-default)
- [Metrics](#metrics)
- [ACME](#acme): [`acme`](#cfg-acme), [`on_demand`](#cfg-acme-on-demand), [`shared_storage`](#cfg-acme-shared-storage)
- [Providers](#providers): [`docker`](#cfg-providers-docker), [`consul`](#cfg-providers-consul), [`consul_kv`](#cfg-providers-consul-kv), [`etcd`](#cfg-providers-etcd), [`kubernetes`](#cfg-providers-kubernetes)
- [Tunnel](#tunnel): [`tunnel.hub`](#cfg-tunnel-hub), [`tunnel.node`](#cfg-tunnel-node), [`tunnel.proxy`](#cfg-tunnel-proxy)
- [LLM](#llm): [`llm.hub`](#cfg-llm-hub), [`llm.node`](#cfg-llm-node), [`llm.proxy`](#cfg-llm-proxy)
- [WebRTC](#webrtc): [`webrtc.turn`](#cfg-webrtc-turn), [`webrtc.media`](#cfg-webrtc-media), [`webrtc.proxy`](#cfg-webrtc-proxy)
- [Media auth](#media-auth): [`media_auth[]`](#cfg-media-auth)
- [Streaming](#streaming): [`streaming`](#cfg-streaming), [`rtmp`](#cfg-streaming-rtmp), [`rtsp`](#cfg-streaming-rtsp), [`srt`](#cfg-streaming-srt), [`webrtc`](#cfg-streaming-webrtc)
- [BitTorrent](#bittorrent): [`bittorrent.client`](#cfg-bittorrent-client), [`bittorrent.tracker`](#cfg-bittorrent-tracker)
- [Sync](#sync): [`sync.pipelines[]`](#cfg-sync-pipelines), [`sinks[]`](#cfg-sync-pipelines-sinks), [`dead_letter`](#cfg-sync-pipelines-dead-letter)
- [Handlers](#handlers): [`respond`](#respond), [`static`](#static), [`proxy`](#proxy), [`bt_publish`](#bt_publish), [`bt_tracker`](#bt_tracker), [`fastcgi`](#fastcgi), [`forward_proxy`](#forward_proxy), [`whip`](#whip), [`whep`](#whep), [`webrtc_proxy`](#webrtc_proxy), [`httpflv`](#httpflv), [`hls`](#hls), [`stream_whip`](#stream_whip), [`stream_whep`](#stream_whep), [`media_pages`](#media_pages)
- [Middleware](#middleware): [`basic_auth`](#basic_auth), [`body_limit`](#body_limit), [`cache`](#cache), [`circuit_breaker`](#circuit_breaker), [`client_cert`](#client_cert), [`compress`](#compress), [`concurrency_limit`](#concurrency_limit), [`forward_auth`](#forward_auth), [`headers`](#headers), [`jwt`](#jwt), [`rate_limit`](#rate_limit), [`redirect`](#redirect), [`rewrite`](#rewrite), [`wasm`](#wasm)
- [akit's extensions](#akits-extensions)
- [What akit does not read yet](#what-akit-does-not-read-yet)

## The config

A config is one object. Nothing in it is required: a config of a route alone, whose match names a
host, is served over HTTPS with a certificate obtained for that host ([HTTPS by
default](#https-by-default)). Names are matched exactly; an unknown field, a value of the wrong type
and a key written twice are errors, each reported with its file, line and column, and akit does not
start (or, on a reload, keeps the config it runs).

```fit
listener web :8080 http/1.1 h2c

route hello {
	match { path /hello }
	handler respond { body "hello from akit\n" }
}
```

The same config in YAML:

```yaml
listeners:
  - name: web
    address: :8080
    protocols: [http/1.1, h2c]
routes:
  - name: hello
    match:
      path: [/hello]
    handler:
      module: respond
      params:
        body: "hello from akit\n"
```

and in JSON, the form the Admin API reads and writes:

```json
{
  "listeners": [{"name": "web", "address": ":8080", "protocols": ["http/1.1", "h2c"]}],
  "routes": [
    {"name": "hello", "match": {"path": ["/hello"]},
     "handler": {"module": "respond", "params": {"body": "hello from akit\n"}}}
  ]
}
```

`akit adapt` converts between the three, as `fit adapt` does, and `akit fmt` writes a config's
files again in their own formats. A `.conf` file's `import` and `include` are not supported yet:
name every file on the command line (`-c` may be given again, or name a directory).

### `config`

<!-- BEGIN GENERATED: config -->
<a id="cfg-config"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `access` | [object](#cfg-access) |  | The client addresses akit serves, by allow (whitelist) and deny (blacklist) lists, for every listener, route, service and role, the Admin API and the consoles, that sets no access of its own that decides: a more specific one, set on a listener, route, service, role, admin or a console, decides first, and this one only for an address that one has no say on. Every address is served when left out. |
| `access_log` | [object](#cfg-access-log) |  | Where a line is written for each request, as JSON or, as its format says, text or line; no access log when left out. |
| `acme` | [object](#cfg-acme) |  | How certificates for the names listeners list in tls.acme are obtained and renewed; the defaults when left out. Its settings are read when akit starts: a change to them takes effect when akit restarts. The names follow every reload. |
| `admin` | [object](#cfg-admin) |  | The Admin API, through which the running config is read and replaced, and which serves metrics in Prometheus's text format at /metrics; off when left out. Its settings are read when akit starts: a change to them takes effect when akit restarts. |
| `auto_https` | [object](#cfg-auto-https) |  | HTTPS by default: a config that writes no listeners is served over HTTPS on port 443, with certificates obtained with acme for the host names its routes match, and over HTTP on port 80 only to be redirected; a listener whose tls is empty gets certificates for the host names of the routes it serves. On when left out. |
| `bittorrent` | [object](#cfg-bittorrent) |  | akit's BitTorrent roles, beside the gateway on its engine: a client that downloads and seeds torrents on one port for TCP and UDP, and a tracker. None when left out: no BitTorrent port and no state on disk. |
| `cache` | [object](#cfg-cache) |  | The cache middleware's defaults for every zone: the most memory a zone keeps, how long a response that names no lifetime stays fresh, and whether the least recently used responses go when a zone is full. A route's own cache params win over these. None when left out: the middleware's defaults, 128 MiB, a tenth of the Last-Modified age at most a day, and LRU eviction. |
| `certificates` | list of [object](#cfg-certificates) |  | Certificates from files that every TLS listener serves, in addition to its own: a client is given the first whose names match, the listener's certificates first, then these. They serve the listeners HTTPS by default makes too. Each may be turned off (disabled), kept in the config and not served; a listener whose own certificates are all off needs these, acme or on_demand. The workbench's certificates page manages them. |
| `disabled` | list of string |  | The roles to keep in this config but not run, by the path of their member: tunnel.hub, tunnel.node, tunnel.proxy, llm.hub, llm.node, llm.proxy, webrtc.turn, webrtc.media, webrtc.proxy, streaming, media_auth, media_library, sync, or bittorrent.client and bittorrent.tracker. A role listed here keeps all its settings and stops; removing it starts the role again. The workbench's role pages turn them off and on. A listener is turned off by its own disabled field. |
| `engine` | [object](#cfg-engine) |  | How akio, the network engine akit serves and dials on, is set up: its event loops, workers and buffers. akio's own defaults for what is left out, and for all of it when engine is. Read when akit starts: a change takes effect when akit restarts. |
| `hosts` | list of [object](#cfg-hosts) |  | Host names akit serves beyond those its routes match: HTTPS by default obtains certificates for them, and each names the listeners it belongs to and may note what it is for. The console's Host page lists them with the names the routes, listeners and services already serve. |
| `limits` | [object](#cfg-limits) |  | Limits that apply to every listener. |
| `listeners` | list of [object](#cfg-listeners) |  | The addresses akit listens on, and the protocols each one serves. When left out, HTTPS by default makes them from the routes' host names; see auto_https. |
| `llm` | [object](#cfg-llm) |  | The LLM feature's roles to run beside the gateway, on its engine: a hub, a node and a proxy, which share AI models among machines and serve them to agents. None when left out. What their web pages change is written back here. **akit:** Read and checked as fit's (I98). `akit run` refuses a config that sets a role until the LLM iterations run it (I104–I109). |
| `log` | [object](#cfg-log) |  | akit's own log: what it says about starting, reloading, certificates, providers and the engine, by logger, each with the least level written, and the format and output it writes in, as akio writes its own. Messages at info and debug to stdout and the rest to stderr, at info and above, as lines, when left out. |
| `media_auth` | list of [object](#cfg-media-auth) |  | Named policies of who may publish and play which streams, with tokens, users and keys for tokens akit signs: the handlers and roles that take media (whip, whep, webrtc_proxy) refer to one with their auth param. A handler without auth lets everyone in, as the route's middleware allow. **akit:** Applied by `akit run` (I121), each policy changed in place on reload. A token's cookie is `akit_media_token`, a 401's challenge `Bearer realm="akit"` (decision 037); the tokens akit signs are fit's format, taken by fit and akit alike (decision 040). |
| `media_library` | list of [object](#cfg-media-library) |  | Named libraries of media files: directories scanned into a catalog of items, each a title with its renditions, audio, subtitles and poster, probed off akio's I/O threads on a bounded file pool of the library's own, and read by the Admin API's /media/library. None when left out: no files are scanned or served. |
| `metrics` | object |  | Count and time requests by listener and route, for the Admin API's /metrics, which serves the rest of akit's metrics without it; off when left out, since it costs every request a little. Needs admin. |
| `pprof` | object |  | **Not supported yet**: refused by name. Serve Go's runtime profiles, as net/http/pprof does, at the Admin API's /debug/pprof/: CPU, heap, allocations, goroutines, blocking, mutexes and execution traces, for go tool pprof and go tool trace. Off when left out: the endpoints answer 404, and blocking and mutexes are not sampled. Follows every config applied, with no restart. Needs admin; served on the Admin API's own address, behind its token, and not through the console. |
| `providers` | list of [object](#cfg-providers) |  | Sources of routes, upstreams, services and listeners other than this file and the Admin API, merged into the config: what this config writes wins over every provider, and a provider over those listed after it; a provider's element named as one before it is left out. The Admin API's /config/effective shows the result and where each part came from. Read when akit starts: a change takes effect when akit restarts. |
| `routes` | list of [object](#cfg-routes) |  | How requests are matched, and what handles them. |
| `schema_version` | integer, 1 to 1 | `1` | The version of akit's config this one is written for, 1; akit refuses a config written for a version it does not read, rather than read it wrongly. Optional: a config that leaves it out is read as version 1. |
| `services` | list of [object](#cfg-services) |  | Layer 4 services: the upstreams the connections of tcp listeners are proxied to, byte for byte, and the datagrams of udp listeners, one for one. |
| `streaming` | [object](#cfg-streaming) |  | akit's streaming role, beside the gateway on its engine: one media hub where a stream is published once, over RTMP, RTSP, SRT or WHIP, and played over any of them, HTTP-FLV and HLS too, each listener and handler with its media_auth policy. None when left out. **akit:** Run by `akit run` (I122, I124) on akio-media's hub, its listeners on the listeners' engine, its `webrtc` port an ICE-lite akio-webrtc server carrying akio-media's WHIP and WHEP sessions. The metrics are `akit_streaming_*`. |
| `sync` | [object](#cfg-sync) |  | akit's sync role: pipelines that read records from a source (a database's changes, files, a queue) and write them to sinks, each with a checkpoint saved only once every sink has acknowledged the records it covers, kept in state_dir. None when left out: no connections out and no state on disk. |
| `telemetry` | [object](#cfg-telemetry) |  | OpenTelemetry: traces of requests, with W3C trace context sent on to upstreams, and metrics, exported over OTLP/HTTP to a collector. Neither when left out. Read when akit starts: a change takes effect when akit restarts. |
| `tunnel` | [object](#cfg-tunnel) |  | The tunnel's roles to run beside the gateway, on its engine: a hub, a node and a proxy, which reach services behind NAT through the hub. None when left out. What their web pages change is written back here. **akit:** Read and checked as fit's (I98); `akit run` runs the three roles (I101) on the listeners' engine, their links speaking fit's protocol byte for byte, so that akit's hub, nodes and proxies link with fit's (decision 038). Links go over `tcp`, `tls` (I102), `quic` (I102b), and `ws` and `wss` (I102c, on akio-ws). A hub's `console_socket` and a proxy's `web_proxies` speak fit's sealed WebSocket (I103b). |
| `upstreams` | list of [object](#cfg-upstreams) |  | The servers requests can be proxied to, by name. |
| `webrtc` | [object](#cfg-webrtc) |  | What akit runs for WebRTC beside the gateway, on its engine: a TURN server, the media port of the whip and whep handlers, and the relay of the webrtc_proxy handler. None when left out. **akit:** Read and checked as fit's (I110, decision 039); `akit run` runs `turn` (I111, I112), `media` (I113) and `proxy` (I114) on the listeners' engine. |
<!-- END GENERATED -->

## Listeners

A listener is an address and the protocols served there. Routes and services refer to listeners by
`name`; a route that names none serves every listener.

- **Protocols.** `http/1.1` and `h2c` (HTTP/2 in the clear) without TLS; with `tls`, `h2` (HTTP/2,
  chosen through ALPN) and `h3` (HTTP/3 over QUIC, on the same port in UDP, announced with
  `Alt-Svc`). `tcp` proxies raw connections to a [service](#services), `udp` datagrams, and
  `socks` is a SOCKS5 and SOCKS4 forward proxy. A listener that names none serves `http/1.1`, and
  `http/1.1` and `h2` with TLS. Several may share a port: akit tells them apart by what a client
  sends first.
- **TLS.** `tls` makes the listener's HTTP HTTPS, with certificates from files, names to obtain
  certificates for with [ACME](#acme), or certificates obtained during the handshake
  (`on_demand`). An empty `tls`, `{}`, gets certificates for the host names of the routes the
  listener serves. `client_auth` asks clients for certificates (mutual TLS). Certificate files are
  loaded again when they change (`akit run -watch-certs`, on by default), without closing the
  listener.
- **Behind a proxy.** `proxy_protocol` takes the PROXY protocol header from the proxies it trusts,
  and serves each connection as from the client the header names.
- **In the kernel.** `sockmap`, akit's own, splices a `tcp` listener's proxied connections in the
  kernel where akio's eBPF relay loads.

A reload keeps a listener whose address, protocols and TLS settings are unchanged, with its
connections; one that changes is bound anew and the old one drained.

```fit
listener web :8080 http/1.1 h2c

listener secure :8443 http/1.1 h2 h3 {
	tls certs/example.com.pem certs/example.com.key
}

listener internal 127.0.0.1:8081 { proxy_protocol { trusted 10.0.0.0/8 } }

route { listeners secure; handler respond { body secure } }
route { listeners web internal; handler respond { body plain } }
```

### `listeners[]`

<!-- BEGIN GENERATED: listeners[] -->
<a id="cfg-listeners"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `address` | string | required | The host and port to listen on, as in ":8080" or "127.0.0.1:8080". |
| `name` | string | required | A name unique among the listeners, by which routes refer to this one. |
| `access` | [object](#cfg-listeners-access) |  | The client addresses the listener serves, deciding before the global access: a connection it refuses is closed as soon as it is accepted, or, for HTTP/3 and udp, its datagrams dropped, unless a route or service of the listener sets an access of its own, which then decides first, for its requests or connections. With proxy_protocol the address is the one the header names. |
| `disabled` | boolean |  | Keep the listener, its routes and its services, but do not listen on its address: the port is closed until disabled is removed. The workbench's Listeners page turns it off and on. |
| `mptcp` | boolean |  | **Not supported yet**: refused by name. Listen the listener's TCP connections with Multipath TCP where the kernel offers it (Linux 5.6+, net.mptcp.enabled), falling back to plain TCP where it does not; a client without Multipath TCP falls back too. Off by default: a listener is plain TCP. udp listeners and HTTP/3 take none. |
| `protocols` | list of string: `http/1.1`, `h2c`, `h2`, `h3`, `tcp`, `udp`, `socks` |  | The protocols served: http/1.1, h2c (HTTP/2 in the clear) and, with tls, h2 (HTTP/2 over TLS, chosen through ALPN) and h3 (HTTP/3 over QUIC, on the same port in UDP, announced to HTTP/1 and HTTP/2 clients with Alt-Svc); tcp, raw TCP, whose connections the services that list the listener proxy to their upstreams; socks, a SOCKS5 and SOCKS4 forward proxy, as socks says; or udp alone, whose datagrams a service proxies. A listener that serves more than one of HTTP, tcp and socks tells them apart on its port by what a client sends first: a TLS ClientHello goes to the service whose server_names hold its name, or else, with tls, is served HTTPS, or else goes to the service without server_names; a SOCKS greeting to socks; an HTTP request, in the clear, to HTTP; and whatever else to the service without server_names, or it is closed. A client that waits for the server to speak first is closed after 10s: such a protocol needs a listener of its own. http/1.1 alone when left out, or http/1.1 and h2 with tls. **akit:** With `h2c` and no `http/1.1` the listener serves HTTP/2 with prior knowledge alone, as fit's (I79b): a client that sends anything else gets akio's `GOAWAY` (`PROTOCOL_ERROR`) before the connection closes, where fit closes it with nothing (akio's ADR-174). |
| `proxy_protocol` | [object](#cfg-listeners-proxy-protocol) |  | Take a PROXY protocol header, of version 1 or 2, at the start of each connection from a trusted address, and serve the connection as from the client it names. For listeners of tcp and of HTTP over TCP; with tls the header comes before TLS. HTTP/3 takes none. |
| `sockmap` | boolean | `false` | **akit's extension** ([decision 010](../decisions/010-sockmap-relay.md)). The connections of the `tcp` services this listener accepts are spliced in the kernel by akio's eBPF sockmap relay where it loads (Linux 6.15 or later, with `CAP_BPF` and `CAP_NET_ADMIN`), and relayed in userspace where it does not. Only for a listener whose protocols include `tcp`. A reload that changes it applies to the connections accepted after it. fit refuses it as an unknown field. |
| `socks` | [object](#cfg-listeners-socks) |  | Who may use the listener's socks, and where it connects them: needed with socks. It serves CONNECT, without authentication, and refuses BIND and UDP ASSOCIATE. |
| `tls` | [object](#cfg-listeners-tls) |  | Serve TLS, with these certificates: the listener's HTTP is HTTPS. |
<!-- END GENERATED -->

### `listeners[].tls`

<!-- BEGIN GENERATED: listeners[].tls -->
<a id="cfg-listeners-tls"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `acme` | list of string |  | Host names to obtain certificates for with ACME, as the top-level acme says, through its challenges: the CA must reach akit at each name on port 80, where any listener of akit's in the clear answers HTTP-01, or on port 443, where this listener answers TLS-ALPN-01. A client asking for one of these names is given its certificate once there is one; until then, and for other names, the certificates from files. |
| `certificates` | list of [object](#cfg-listeners-tls-certificates) |  | Certificates from files. A client is given the first whose names match the one it asks for, or the first of all when none does or it asks for none. |
| `client_auth` | [object](#cfg-listeners-tls-client-auth) |  | Ask clients for certificates and verify them (mutual TLS). |
| `kernel_tls_offload` | boolean |  | Hand the encryption of what this listener's connections send to the kernel's TLS right after their handshakes (true) or only when one sends a large file (false), whatever engine.kernel_tls_offload says; as engine.kernel_tls_offload when left out. For a machine whose network card encrypts TLS, where a listener of large files gains from it and one of small API responses may not. The card takes TLS 1.2 connections only (see max_version); the kernel encrypts TLS 1.3 ones itself. A reload that changes it binds the listener anew. **akit:** It comes with the `engine` settings. |
| `max_version` | string: `1.2`, `1.3` |  | The newest TLS version this listener's connections may use: 1.2 or 1.3; 1.3 when left out. Network cards that encrypt TLS (kernel_tls_offload) take TLS 1.2 connections only, Linux's offload having none for 1.3, so a listener meant for such a card sets 1.2; under 1.3 the kernel encrypts instead, at the CPU's cost. TLS 1.2 takes a round trip more to connect than 1.3. HTTP/3, which needs TLS 1.3, keeps it. A reload that changes it binds the listener anew. |
| `on_demand` | boolean |  | Obtain a certificate during the handshake for a name a client asks for that neither the files nor acme have, as the top-level acme.on_demand allows; needs it. |
<!-- END GENERATED -->

### `listeners[].tls.certificates[]`

<!-- BEGIN GENERATED: listeners[].tls.certificates[] -->
<a id="cfg-listeners-tls-certificates"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `cert_file` | string | required | A PEM file with the certificate, followed by any intermediates. |
| `key_file` | string | required | A PEM file with the certificate's private key. |
| `disabled` | boolean |  | Keep the certificate and its files in the config but do not serve it: a client is never given it, and the names it had are served by another certificate, ACME or on-demand TLS. The workbench's certificates page turns it off and on. A listener whose certificates are all disabled needs acme or on_demand. |
<!-- END GENERATED -->

### `certificates[]`

<!-- BEGIN GENERATED: certificates[] -->
<a id="cfg-certificates"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `cert_file` | string | required | A PEM file with the certificate, followed by any intermediates. |
| `key_file` | string | required | A PEM file with the certificate's private key. |
| `disabled` | boolean |  | Keep the certificate and its files in the config but do not serve it: a client is never given it, and the names it had are served by another certificate, ACME or on-demand TLS. The workbench's certificates page turns it off and on. A listener whose certificates are all disabled needs acme or on_demand. |
<!-- END GENERATED -->

### `hosts[]`

<!-- BEGIN GENERATED: hosts[] -->
<a id="cfg-hosts"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `name` | string | required | The host name, exact, or with a leading "*." wildcard, which stands for one label, or a leading "**." wildcard, which stands for one label or more, as a route's match.host is written. Names are compared ignoring case, so a name is listed once. |
| `listeners` | list of string |  | The names of the listeners the host belongs to: HTTPS by default obtains its certificate for those listeners, and a listener must exist, written or made by HTTPS by default. Every listener when left out. |
| `note` | string |  | What the host is for, in free text: shown in the console, and used for nothing else. |
<!-- END GENERATED -->

### `listeners[].tls.client_auth`

<!-- BEGIN GENERATED: listeners[].tls.client_auth -->
<a id="cfg-listeners-tls-client-auth"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `ca_files` | list of string | required | PEM files of the certificate authorities a client's certificate must chain to. They are watched as certificate files are: a change loads the config again. |
| `mode` | string: `require`, `verify_if_given` | `"require"` | require: a client without a valid certificate is refused in the handshake; verify_if_given: a client may send none, and a route that needs one says so with the client_cert middleware, but one it sends must be valid. require when left out. A listener that requires certificates cannot answer ACME's TLS-ALPN-01 challenge, whose CA sends none. |
<!-- END GENERATED -->

### `listeners[].socks`

The same object as the [`forward_proxy`](#forward_proxy) handler's params.

```fit
listener egress 127.0.0.1:1080 socks {
	socks { clients 127.0.0.1/32; allow *.example.com; ports 443 }
}
```

<!-- BEGIN GENERATED: listeners[].socks -->
<a id="cfg-listeners-socks"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `clients` | list of string | required | The addresses and CIDR ranges of the clients that may use the proxy, as "10.0.0.0/8"; others are refused. |
| `allow` | list of string |  | The destinations the proxy connects to: host names, "*.example.com" for every name below example.com, IP addresses and CIDR ranges, which also hold the address a host name resolves to. Every destination deny does not hold when left out, but for loopback, link-local (169.254.169.254, the metadata service of most clouds, among them), unspecified and multicast addresses and the host's own, which are refused unless a range here lies inside theirs, as "127.0.0.0/8" does and "0.0.0.0/0" does not, or, for the host's own, names that address alone. |
| `connect_timeout` | duration | `"10s"` | How long resolving and connecting to a destination may take. 10s when left out. |
| `deny` | list of string |  | Destinations refused, written as in allow, whatever allow holds: a host name that resolves to an address deny holds is refused once it is connected, before anything is sent. |
| `idle_timeout` | duration | `"5m"` | How long a proxied connection may carry nothing either way before both sides are closed. 5m when left out. |
| `ports` | list of integer |  | The destination ports allowed; any when left out. |
<!-- END GENERATED -->

### `listeners[].proxy_protocol`

<!-- BEGIN GENERATED: listeners[].proxy_protocol -->
<a id="cfg-listeners-proxy-protocol"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `trusted` | list of string | required | The addresses and CIDR ranges of the proxies that send the header, as "10.0.0.0/8": a connection from one of them must begin with a header, within 10s, or it is closed, and one from elsewhere is served as it is, with no header. |
<!-- END GENERATED -->

## Routes

A route says which requests it takes (`match`), the [middleware](#middleware) they pass through,
in order, and the [handler](#handlers) that answers. Each request goes to one route:

1. the routes of the listener it came on whose `match` it matches: every field of `match` must
   hold, and within a field, one of the values listed;
2. of those, the one with the highest `priority`;
3. among equal priorities, the most specific host (exact, then `*.`, then `**.`, then none), then
   the most specific path (exact, then the longest prefix), then the one with the most other
   matchers set, then the one written first.

A request no route takes is answered 404. A `match` field left out matches everything; `path`
takes exact paths and prefixes ending in `*`; `path_regexp` takes regular expressions in Go's
syntax, as fit's, which akit converts; `expr` combines matchers with `&&`, `||`, `!` and
parentheses, as in `Host("a.example") && (PathPrefix("/api/") || Method("POST"))`. The routes are
compiled into a matcher when the config is loaded, not looked through at each request.

The path is made canonical before any route sees it, and the route's middleware and handler get the
same one: its dot-segments are removed (`/a/./b/../c` is `/a/c`), repeated slashes are one, and a
path whose `..` climbs above `/`, or in which a decoded `%2F` or `%5C` makes an empty or
dot-segment, is answered 400.

In a `.conf` file, a `site` writes the routes of its host names together: each `route` in it takes
the site's hosts and its own paths, and the site's middleware before its own.

```fit
upstream api {
	addresses 127.0.0.1:9000
}

site example.com {
	route /api/* {
		name api-writes
		match { method POST PUT DELETE }
		middleware basic_auth {
			users {
				username admin
				password_hash $2a$14$Zkx19XLiW6VYouLHR5NmfOFU0z2GTNmpkT/5qqR7hx4IjWJPDhjvG
			}
		}
		handler proxy { upstream api }
	}
	route /api/* {
		name api
		handler proxy { upstream api }
	}
	route {
		name home
		handler respond { body home }
	}
}
```

### `routes[]`

<!-- BEGIN GENERATED: routes[] -->
<a id="cfg-routes"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `handler` | [object](#cfg-routes-handler) | required | What answers the request. |
| `access` | [object](#cfg-routes-access) |  | The client addresses the route serves, deciding before its listener's access and the global one: a request it refuses is answered 403. The address is the connection's, or the one its PROXY header names, not X-Forwarded-For's. |
| `listeners` | list of string |  | The names of the listeners the route serves; every listener when left out. |
| `match` | [object](#cfg-routes-match) |  | What a request must match; every request when left out. |
| `middleware` | list of [object](#cfg-routes-middleware) |  | Middleware a request passes through, in order, before the handler. |
| `name` | string |  | A name unique among the routes, for logs and metrics. |
| `priority` | integer |  | Routes with a higher priority are picked first; among equal ones, the most specific host, then path, then the one with the most other matchers set (method, header, query, remote_ip, path_regexp, expr), then the one written first. |
<!-- END GENERATED -->

### `routes[].match`

<!-- BEGIN GENERATED: routes[].match -->
<a id="cfg-routes-match"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `expr` | string |  | An expression the request must match, combining matchers with &&, \|\|, ! and parentheses, as in Host("a.example") && (PathPrefix("/api/") \|\| Method("POST")). Its matchers are Host, Path, PathPrefix, PathRegexp, Method, Header(name, value...), Query(key, value...) and RemoteIP, whose arguments are strings quoted as in Go. It counts as one matcher in the order of routes, and its hosts and paths do not make a route more specific: give it a priority. |
| `header` | map of list of string |  | Headers the request must have, each with one of the values listed as the value of one of its fields, or with any value when none are listed. Names ignore case; values do not. |
| `host` | list of string |  | Host names, exact, or with a leading "*." wildcard, which stands for one label, or a leading "**." wildcard, which stands for one label or more, as the Gateway API's wildcards do. |
| `method` | list of string |  | Methods, as in "GET"; compared as written, since methods are case-sensitive. |
| `path` | list of string |  | Paths, exact or ending in "*" to match a prefix. |
| `path_regexp` | list of string |  | Regular expressions in Go's syntax, matched against the path anywhere in it unless anchored with ^ and $. |
| `query` | map of list of string |  | Query parameters the request must have, each with one of the values listed, or with any value when none are listed; compared once unescaped. |
| `remote_ip` | list of string |  | IP addresses and CIDR prefixes, as in "10.0.0.0/8", the client's address must be in: the address of the connection, not of X-Forwarded-For. |
<!-- END GENERATED -->

### `routes[].handler`

A module: `module` names it and `params` are its own, in the [Handlers](#handlers) chapter.

<!-- BEGIN GENERATED: routes[].handler -->
<a id="cfg-routes-handler"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `module` | string: `bt_publish`, `bt_stream`, `bt_tracker`, `fastcgi`, `forward_proxy`, `hls`, `httpflv`, `media_pages`, `media_tokens`, `proxy`, `respond`, `static`, `stream_whep`, `stream_whip`, `sync_ingest`, `vod`, `webdav`, `webrtc_proxy`, `websockify`, `whep`, `whip` | required | The module's name within its namespace. |
| `params` | object |  |  |
<!-- END GENERATED -->

### `routes[].middleware[]`

A module: `module` names it and `params` are its own, in the [Middleware](#middleware) chapter.

<!-- BEGIN GENERATED: routes[].middleware[] -->
<a id="cfg-routes-middleware"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `module` | string: `basic_auth`, `body_limit`, `cache`, `circuit_breaker`, `client_cert`, `compress`, `concurrency_limit`, `forward_auth`, `headers`, `jwt`, `rate_limit`, `redirect`, `rewrite`, `wasm` | required | The module's name within its namespace. |
| `params` | object |  |  |
<!-- END GENERATED -->

## Upstreams

An upstream is a named set of servers, which the [proxy](#proxy) handler,
[`forward_auth`](#forward_auth) and [services](#services) send to.

- **Load balancing** (`load_balancing`): `round_robin` in turn; `weighted_round_robin` in turn by
  `weights`; `least_conn` to the address with the fewest requests under way; `random`; `p2c`, the
  better of two picked at random; `ip_hash`, `uri_hash`, `header_hash` and `cookie_hash`, the same
  address for the same client address, URI, header or cookie (`hash_key` names the last two).
  `sticky_cookie` keeps each client on one address with a cookie of akit's.
- **Connections**: at most `max_conns` to each address, `max_pending` requests waiting past them,
  `max_idle_conns` kept idle for `idle_timeout`.
- **Timeouts**: `connect_timeout`, `response_header_timeout` (until the response begins),
  `response_idle_timeout` (silence within a body) and `response_timeout` (the whole response).
- **Health**: passively, an address that fails `max_fails` requests within `fail_timeout` is out
  for `fail_timeout`; actively, `health_check` probes each address over HTTP or TCP.
- **Protocol**: `http/1.1`, `h2c`, or `h2` over TLS, with `tls_server_name`, `tls_ca_file` and a
  client certificate (`tls_cert_file`, `tls_key_file`).

Requests reach an upstream on akio's asynchronous HTTP clients: no I/O thread waits for an upstream.

```fit
listener web :8080

upstream app 10.0.0.1:8080 10.0.0.2:8080 {
	load_balancing least_conn
	connect_timeout 3s
	max_fails 3
	fail_timeout 30s
	health_check { path /healthz; interval 5s }
}

route { handler proxy { upstream app } }
```

### `upstreams[]`

<!-- BEGIN GENERATED: upstreams[] -->
<a id="cfg-upstreams"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `addresses` | list of string | required | The addresses of the upstream's servers, each a host and a port, as in "10.0.0.1:8080" or "backend:80". |
| `name` | string | required | A name unique among the upstreams, by which handlers refer to this one. |
| `connect_timeout` | duration | `"10s"` | How long opening a connection may take; 10s when left out. A request whose connect times out gets 504. |
| `deny_internal` | boolean |  | Refuse to connect where an address, or the address its host name resolves to, is loopback, link-local (169.254.169.254, the metadata service of most clouds, among them), unspecified, multicast or the host's own, decided once each connection is open and before anything is sent on it; a request refused so gets 502, as one whose connect fails. For addresses others choose: the Kubernetes provider sets it on the upstreams of ExternalName Services. Off when left out. **akit:** It comes with the Kubernetes provider's ExternalName Services (`allow_external_name_services`). |
| `fail_timeout` | duration | `"10s"` | The window max_fails are counted in, and how long an address that reached them stays out; 10s when left out. |
| `hash_key` | string |  | With header_hash, the header, and with cookie_hash, the cookie, whose value requests are hashed by. |
| `health_check` | [object](#cfg-upstreams-health-check) |  | Probe each address on a schedule, and take one that fails its probes out of rotation until it passes them again; no probes when left out. Probes and max_fails take an address out each on their own account. |
| `idle_timeout` | duration | `"60s"` | How long an idle connection is kept before it is closed; 60s when left out. |
| `load_balancing` | string: `round_robin`, `weighted_round_robin`, `least_conn`, `random`, `p2c`, `ip_hash`, `uri_hash`, `header_hash`, `cookie_hash` |  | How requests are spread over the addresses: round_robin, in turn; weighted_round_robin, in turn by weight (smoothly, as nginx does); least_conn, to the address with the fewest requests under way for its weight; random, at random by weight; p2c, to the less busy for its weight of two addresses chosen at random; ip_hash, uri_hash, header_hash and cookie_hash, by a consistent hash of the client's IP address, the request's path and query, the header hash_key names or the cookie it names, so that the same key goes to the same address while it is up, and adding or removing an address moves only the keys that went to it or will. A request without the header or cookie goes in turn. round_robin when left out, or weighted_round_robin when weights are given. |
| `max_conns` | integer, 0 or more | `10000` | The most connections open, or being opened, to one address; a request past it waits for one to be free. 10000 when left out or 0: large enough that high concurrency against a slow upstream does not reach it, and still a bound. |
| `max_fails` | integer, 0 or more | `1` | How many failed requests to an address within fail_timeout take it out of rotation for fail_timeout, as nginx's max_fails does: a connect that failed, an upstream that broke off or timed out. 1 when left out; 0 keeps every address in rotation. |
| `max_idle_conns` | integer, 0 or more | `32` | How many idle connections to one address are kept for later requests; 32 when left out, and 0 keeps none. |
| `max_pending` | integer, 0 or more | `50000` | How many requests may wait for a connection to one address once its max_conns are busy; one past it is answered 503 at once. 50000 when left out or 0. |
| `protocol` | string: `http/1.1`, `h2c`, `h2` | `"http/1.1"` | How requests reach the upstream: http/1.1 in the clear, h2c (HTTP/2 in the clear, which the servers must expect), or h2 (TLS, with HTTP/2 when the server chooses it through ALPN and HTTP/1.1 otherwise). http/1.1 when left out. |
| `response_header_timeout` | duration | `"60s"` | How long the upstream may take, once the request is sent, to begin its response; 60s when left out. A request past it gets 504. |
| `response_idle_timeout` | duration | `"60s"` | How long the upstream may go silent in the middle of a response body; 60s when left out. |
| `response_timeout` | duration | `"1h"` | How long a whole response may take, from sending the request to the end of its body; 1h when left out. A request past it before its response began gets 504, and one past it later is cut short. |
| `sticky_cookie` | [object](#cfg-upstreams-sticky-cookie) |  | Keep each client on one address with a cookie: a request whose cookie names an address that is up goes there, and any other gets the cookie for the address it went to. No cookie when left out. |
| `tls_ca_file` | string |  | With h2: a PEM file of the certificates the servers' are checked against, in place of the system's roots. It is watched, as a listener's certificate files are: a change loads the config again. |
| `tls_cert_file` | string |  | With h2: a PEM file of the client certificate, and the chain after it, that akit presents to servers that ask for one (mutual TLS); needs tls_key_file. It is watched, as tls_ca_file is: a change loads the config again. |
| `tls_key_file` | string |  | With h2: the PEM file of tls_cert_file's private key. |
| `tls_server_name` | string |  | With h2: the name the servers' certificates are checked against, and sent in SNI; each address's host when left out. |
| `weights` | list of integer, 1 to 1000 |  | Each address's weight, in the order of addresses: its share of requests under weighted_round_robin, and how many requests it takes to be as busy as an address of weight 1 under least_conn. 1 each when left out. |
<!-- END GENERATED -->

### `upstreams[].sticky_cookie`

<!-- BEGIN GENERATED: upstreams[].sticky_cookie -->
<a id="cfg-upstreams-sticky-cookie"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `max_age` | duration |  | How long the client keeps the cookie, as its Max-Age; until the browser closes when left out. |
| `name` | string | `"akit_sticky"` | The cookie's name; akit_sticky when left out. **akit:** fit's default is `fit_sticky`, renamed (decision 037). |
| `path` | string | `"/"` | The cookie's Path; / when left out. |
| `secure` | boolean |  | Mark the cookie Secure, so that it is sent only over HTTPS. It is always HttpOnly and SameSite=Lax. |
<!-- END GENERATED -->

### `upstreams[].health_check`

<!-- BEGIN GENERATED: upstreams[].health_check -->
<a id="cfg-upstreams-health-check"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `expect_status` | list of integer, 100 to 599 |  | With http: the statuses that pass; any from 200 to 399 when left out. |
| `fails` | integer, 0 or more | `2` | How many probes in a row must fail to take an address out of rotation; 2 when left out or 0. |
| `host` | string |  | With http: the Host field the probe sends; the address's host when left out. |
| `interval` | duration | `"5s"` | How long from the start of one probe of an address to the start of the next; 5s when left out. |
| `jitter` | duration |  | Up to how much longer than interval each wait between probes may be, chosen at random each time, so that probes from many upstreams spread out; a tenth of interval when left out. Less than interval. |
| `passes` | integer, 0 or more | `2` | How many probes in a row must pass to put an address that was out back in; 2 when left out or 0. |
| `path` | string | `"/"` | With http: the path, and query, the probe asks for; / when left out. |
| `port` | integer, 1 to 65535 |  | The port probes go to, in place of each address's own. |
| `timeout` | duration | `"2s"` | How long a probe may take, connecting included, before it fails; 2s when left out. No longer than interval. |
| `type` | string: `http`, `tcp` | `"http"` | http sends a GET request, over the upstream's protocol, and passes on an expected status; tcp passes once a connection opens. http when left out. |
<!-- END GENERATED -->

## Services

A service proxies at layer 4: the connections of `tcp` listeners, byte for byte, and the datagrams
of `udp` listeners, a session per client, to an upstream's addresses, picked by its load balancing
and health. TLS connections can be told apart by the name they ask for (`server_names`) and passed
through without being terminated; `proxy_protocol` tells the upstream who the client was.
Backpressure is linked both ways: a side that does not read holds the other's reads.

```fit
listener postgres :5432 tcp
listener dns :53 udp
listener tls :8443 tcp

upstream db 10.0.0.5:5432
upstream resolvers 10.0.0.53:53 10.0.0.54:53
upstream mail 10.0.0.25:8443

service postgres { listeners postgres; upstream db; idle_timeout 30m }
service dns { listeners dns; upstream resolvers }
service mail { listeners tls; upstream mail; server_names mail.example.com }
```

### `services[]`

<!-- BEGIN GENERATED: services[] -->
<a id="cfg-services"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `listeners` | list of string | required | The names of the listeners whose connections the service takes: those that serve tcp, alone or beside other protocols, and udp listeners, each one service's. A udp listener's session is a client's address: the datagrams it sends go to one upstream address, from a socket of the session's own, and what comes back to that socket goes to the client. |
| `name` | string | required | A name unique among the services. |
| `upstream` | string | required | The name of the upstream connections go to: one of its addresses, picked by its load_balancing (ip_hash by the client's address; header, cookie and URI hashes, which a connection has none of, in turn), out of rotation for its max_fails and health checks as for HTTP, dialed within its connect_timeout. A connect that fails is tried on the next address picked, up to three addresses. Its protocol and HTTP settings are not used. |
| `access` | [object](#cfg-services-access) |  | The client addresses the service takes, deciding before its listener's access and the global one: a connection it refuses is closed, once its PROXY header and ClientHello are read when the listener needs them, and the datagrams of a udp session it refuses are dropped. |
| `idle_timeout` | duration |  | How long a connection or a udp session may carry nothing either way before both sides are closed; 10m for a connection and 1m for a udp session when left out. |
| `max_conns` | integer, 0 or more | `10000` | The most connections and udp sessions the service proxies at once; a connection past it is closed as soon as it is accepted, and the datagrams of a session past it are dropped. 10000 when left out or 0. |
| `proxy_protocol` | string: `v1`, `v2` |  | Send each upstream connection a PROXY protocol header of this version (v1, text, or v2, binary) first, naming the client's address and the one it connected to. For tcp listeners. |
| `server_names` | list of string |  | The server names (SNI) of the TLS connections the service takes from its tcp listeners, which it proxies as they are, without terminating their TLS; "*.example.com" takes the names one label below example.com. A tcp listener may then be listed by several services: a connection goes to the one whose names hold the name its ClientHello asks for, or else to the listener's service without server_names, if it has one, as one that is not TLS or asks for no name does; otherwise it is closed. The ClientHello must come within 10s. |
<!-- END GENERATED -->

## Access lists

Which client addresses akit serves, by allow lists (whitelists) and deny lists (blacklists) of IP
addresses and CIDR prefixes, written inline or in files, as the lists published for firewalls are.
The top-level `access` is global: every listener, route and service, and the Admin API, goes by
it. Each of them may set an `access` of its own, which decides first, so that the more specific
setting wins:

- a list's `deny` refuses an address, whatever its `allow` holds;
- else its `allow` serves an address it holds;
- else, when its `allow` has entries, it refuses the address, since an allow list serves only what
  it holds;
- else it has no say, and the next one out decides: a route's, then its listener's, then the global
  one; a service's, then its listener's, then the global one; the Admin API's, then the global one.
  An address none has a say on is served.

A route's `allow` therefore serves an address the global `deny` refuses, and a route's `deny`
refuses one the global `allow` serves; `allow 0.0.0.0/0 ::/0` opens a route or service to every
address whatever the global access says.

Where it can, akit decides when a connection is accepted: a refused TCP connection is closed before
anything is read from it, by akio's accept filter. So does a `tcp` listener of one service without
`server_names`, on a port of its own, by that service's access. A listener whose routes or services
set an access of their own, or that takes PROXY headers, decides later instead: a refused HTTP
request is answered `403`, a refused `tcp` connection closed once its service is known (after its
PROXY header and its ClientHello, as the listener needs them), and a client of the listener's
`socks` refused at its request. The address is the connection's, or the one its PROXY header names,
never `X-Forwarded-For`'s. A change applies to the connections that start after it: a reload changes
the lists without binding a listener again, and the connections already open, and the later requests
of an HTTP/2 connection a listener decided at accept, are not checked again.

The Admin API (`admin.access`, which serves the dashboard too) goes by the global access as well,
after its own, and decides at accept. Unlike the rest of `admin`, it follows every config applied,
without a restart. A global `allow` that leaves out `127.0.0.1` therefore shuts local clients out
of the Admin API too; to keep local access whatever the global access says, set the API's own
`allow 127.0.0.1 ::1`, which decides first. An Admin API on a Unix socket is never checked: its peers
have no address, and setting `admin.access` with one is an error. A config applied with an allow
list that leaves out the address the change came from does not close that connection, but the next
one is refused.

A list file has one entry on each line, each line told apart by its content, so that one file may
mix them: an address or prefix, with what follows `#` or `;` left out; a range, `first-last`; an
eMule `ipfilter.dat` line, `first - last , level , name`, where a line of a level above 127 is not
listed (qBittorrent's reading, and eMule's at its default filter level); or a PeerGuardian `.p2p`
line, `name:first-last`. IPv4 addresses in ranges may have leading zeros, as `ipfilter.dat` writes
them. Blank lines and lines that begin with `#`, `;` or `//` are left out; any other line is an
error naming the file and the line, and the config is not applied. A file is read when the config
is applied, and the config applied again when it changes, as certificate files are (`akit run
-watch-certs`); each file is at most 64 MiB.

An allow list on a listener that obtains certificates with ACME's HTTP-01 or TLS-ALPN-01 challenges
must serve the CA's validation servers, or the certificates cannot be obtained.

```fit
access { deny 203.0.113.0/24; deny_files lists/deny.txt }

listener web :8080
listener internal :8081 { access { allow 10.0.0.0/8 192.168.0.0/16 } }

route partners {
	listeners web
	match { path /partner/* }
	access { allow 203.0.113.7 198.51.100.0/24 }
	handler respond { body partners }
}

route { handler respond { body hello } }

listener postgres :5432 tcp
upstream db 10.0.0.5:5432
service postgres { listeners postgres; upstream db; access { allow 10.0.0.0/8 } }

admin { address 127.0.0.1:2019; access { allow 127.0.0.1 ::1 } }
```

### `access`

<!-- BEGIN GENERATED: access -->
<a id="cfg-access"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `allow` | list of string |  | IP addresses and CIDR prefixes served, as "10.0.0.0/8" or "2001:db8::/32": with any entry here or in allow_files, every address neither holds is refused, unless deny refuses it first. |
| `allow_files` | list of string |  | Files of more allow entries, one on each line, each line told apart by its content: an address or prefix, with what follows # or ; left out, as the lists published for firewalls are written; a range, first-last; an eMule ipfilter.dat line, first - last , level , name, where a level above 127 is not listed; or a PeerGuardian .p2p line, name:first-last. IPv4 addresses of ranges may have leading zeros. Blank lines and lines that begin with #, ; or // are left out; any other line is an error. Read when the config is applied, and applied again when one changes; each at most 64 MiB. |
| `deny` | list of string |  | IP addresses and CIDR prefixes refused, whatever allow holds. |
| `deny_files` | list of string |  | Files of more deny entries, written as allow_files. |
<!-- END GENERATED -->

### `listeners[].access`

<!-- BEGIN GENERATED: listeners[].access -->
<a id="cfg-listeners-access"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `allow` | list of string |  | IP addresses and CIDR prefixes served, as "10.0.0.0/8" or "2001:db8::/32": with any entry here or in allow_files, every address neither holds is refused, unless deny refuses it first. |
| `allow_files` | list of string |  | Files of more allow entries, one on each line, each line told apart by its content: an address or prefix, with what follows # or ; left out, as the lists published for firewalls are written; a range, first-last; an eMule ipfilter.dat line, first - last , level , name, where a level above 127 is not listed; or a PeerGuardian .p2p line, name:first-last. IPv4 addresses of ranges may have leading zeros. Blank lines and lines that begin with #, ; or // are left out; any other line is an error. Read when the config is applied, and applied again when one changes; each at most 64 MiB. |
| `deny` | list of string |  | IP addresses and CIDR prefixes refused, whatever allow holds. |
| `deny_files` | list of string |  | Files of more deny entries, written as allow_files. |
<!-- END GENERATED -->

### `admin.access`

<!-- BEGIN GENERATED: admin.access -->
<a id="cfg-admin-access"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `allow` | list of string |  | IP addresses and CIDR prefixes served, as "10.0.0.0/8" or "2001:db8::/32": with any entry here or in allow_files, every address neither holds is refused, unless deny refuses it first. |
| `allow_files` | list of string |  | Files of more allow entries, one on each line, each line told apart by its content: an address or prefix, with what follows # or ; left out, as the lists published for firewalls are written; a range, first-last; an eMule ipfilter.dat line, first - last , level , name, where a level above 127 is not listed; or a PeerGuardian .p2p line, name:first-last. IPv4 addresses of ranges may have leading zeros. Blank lines and lines that begin with #, ; or // are left out; any other line is an error. Read when the config is applied, and applied again when one changes; each at most 64 MiB. |
| `deny` | list of string |  | IP addresses and CIDR prefixes refused, whatever allow holds. |
| `deny_files` | list of string |  | Files of more deny entries, written as allow_files. |
<!-- END GENERATED -->

### `services[].access`

<!-- BEGIN GENERATED: services[].access -->
<a id="cfg-services-access"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `allow` | list of string |  | IP addresses and CIDR prefixes served, as "10.0.0.0/8" or "2001:db8::/32": with any entry here or in allow_files, every address neither holds is refused, unless deny refuses it first. |
| `allow_files` | list of string |  | Files of more allow entries, one on each line, each line told apart by its content: an address or prefix, with what follows # or ; left out, as the lists published for firewalls are written; a range, first-last; an eMule ipfilter.dat line, first - last , level , name, where a level above 127 is not listed; or a PeerGuardian .p2p line, name:first-last. IPv4 addresses of ranges may have leading zeros. Blank lines and lines that begin with #, ; or // are left out; any other line is an error. Read when the config is applied, and applied again when one changes; each at most 64 MiB. |
| `deny` | list of string |  | IP addresses and CIDR prefixes refused, whatever allow holds. |
| `deny_files` | list of string |  | Files of more deny entries, written as allow_files. |
<!-- END GENERATED -->

### `routes[].access`

<!-- BEGIN GENERATED: routes[].access -->
<a id="cfg-routes-access"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `allow` | list of string |  | IP addresses and CIDR prefixes served, as "10.0.0.0/8" or "2001:db8::/32": with any entry here or in allow_files, every address neither holds is refused, unless deny refuses it first. |
| `allow_files` | list of string |  | Files of more allow entries, one on each line, each line told apart by its content: an address or prefix, with what follows # or ; left out, as the lists published for firewalls are written; a range, first-last; an eMule ipfilter.dat line, first - last , level , name, where a level above 127 is not listed; or a PeerGuardian .p2p line, name:first-last. IPv4 addresses of ranges may have leading zeros. Blank lines and lines that begin with #, ; or // are left out; any other line is an error. Read when the config is applied, and applied again when one changes; each at most 64 MiB. |
| `deny` | list of string |  | IP addresses and CIDR prefixes refused, whatever allow holds. |
| `deny_files` | list of string |  | Files of more deny entries, written as allow_files. |
<!-- END GENERATED -->

## Access log

A line for each request, written to standard output, standard error or a file, through a bounded
buffer: when the output cannot keep up, lines past the buffer are dropped and counted rather than
holding requests up. A file is written by a thread of akit's own, never by an I/O thread. `format`
is how a line is written: `json`, the default, an object a line; `text`, every part as `key=value`
(logfmt); or `line`, the time and level, then the fields as `key=value`. A request's level is its
response's status: info below 400, warn for 4xx and error for 5xx; `level` writes the requests at
that level and above.

A file output is written through a sink of its own (decision 033), shared with akit's own log when
both name the same path: a queue of 1 MiB and a thread that writes, so a slow disk drops lines and
counts them rather than holding anything up. `rotate` rotates the file before a write that would
take it past `max_bytes`, and at the first write in a later period of `interval`, counted from
midnight in `time_zone` (so `24h` turns at local midnight by default, and `1h` on the hour),
whichever comes first. A rotated file is named `<output>.<yyyy-mm-ddThh-mm-ss.mmm>`, the rotation's
time in UTC, with `-1`, `-2` when the name is taken and `.gz` once compressed. Rotated files older
than `max_age`, then past `max_files`, then the oldest until they total at most `max_total_bytes`
are removed when the file opens, after each rotation and every ten minutes; only names a rotation
made from that path are ever removed, never the open file. `"rotate": {}` is a bounded policy of
fit's defaults; without `rotate` the file grows without bound, and `akit run` says so when it
starts. A reload changes `time_zone` and every `rotate` field in place; `output` and `format` take
a restart.

```fit
listener web :8080

access_log {
	output stdout
	flush_interval 1s
	level warn
	format line
	time_zone UTC
}

route { handler respond { body hello } }
```

A file rotated every day at local midnight or at 100 MiB, kept for two weeks and at most 2 GiB:

```fit
listener web :8080

access_log {
	output /var/log/akit/access.log
	rotate {
		interval 24h
		max_bytes 100MiB
		max_age 336h
		max_total_bytes 2GiB
	}
}

route { handler respond { body hello } }
```

### `access_log`

<!-- BEGIN GENERATED: access_log -->
<a id="cfg-access-log"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `buffer_bytes` | integer, 0 or more | `4194304` | How many bytes of lines may wait to be written; lines past it are dropped. 4 MiB when left out. |
| `flush_interval` | duration | `"1s"` | How long a line may wait in the buffer before it is written; 1s when left out. |
| `format` | string: `json`, `text`, `line` | `"json"` | How a request's line is written, with the same fields whichever: json, a JSON object; text, time, level, msg and the fields as key=value (logfmt); or line, the time and level, then the fields as key=value, as akit's own log writes lines. A request's level is its status's, as level says. json when left out. A change takes a restart. |
| `level` | string: `info`, `warn`, `error` | `"info"` | The least level of the requests written: a response with a status below 400 is info, a 4xx warn and a 5xx error, so warn writes the requests answered with 4xx and 5xx, and error those answered with 5xx. Every request when left out. A change takes effect on reload. |
| `output` | string | `"stdout"` | "stdout", "stderr", or the path of a file lines are appended to; "stdout" when left out. |
| `rotate` | [object](#cfg-access-log-rotate) |  | Rotate the file output names, and remove old rotated files: the size and interval a file is rotated at, and the age, count and total size past which rotated files are removed. None when left out: the file grows without bound, as before. |
| `time_zone` | string |  | The zone a line's time is written in, and the zone a file's interval is rotated at: local (the default), utc, or an IANA zone name such as Asia/Shanghai. json and text wrote UTC and line local before this setting; now every format writes this zone, local when left out, and 24h turns at local midnight. A change takes effect on reload. |
<!-- END GENERATED -->

### `access_log.rotate`

<!-- BEGIN GENERATED: access_log.rotate -->
<a id="cfg-access-log-rotate"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `compress` | boolean | `true` | Gzip a file when it is rotated. On when left out. |
| `interval` | duration |  | How long a file is written before it is rotated, at the next period boundary of the log's time_zone: 24h turns at midnight, 1h on the hour; a fraction of a second, or a period over 24h that is not a whole number of days, is refused. Off when left out. |
| `max_age` | duration | `"720h"` | How long a rotated file is kept after it was last written: 720h (30 days) when left out; 0 keeps it until a count or size limit removes it. |
| `max_bytes` | integer, 0 or more | `1073741824` | How large a file may grow before it is rotated: a write that would take it past this starts a new file. 1 GiB when left out; 0 does not rotate by size. |
| `max_files` | integer, 0 or more |  | The most rotated files kept, newest first; 0 or left out has no count limit. |
| `max_total_bytes` | integer, 0 or more | `1073741824` | The most the rotated files may total, the oldest removed until they fit. 1 GiB when left out; 0 does not limit the total. |
<!-- END GENERATED -->

## Log

akit's own log: what akit says about itself (certificates, providers, telemetry, FastCGI
applications' standard error, its files, akio's engine), as opposed to the access log's line for
each request. Each message comes from one of fit's loggers: `server`, `admin`, `tls`, `provider`,
`telemetry`, `access_log`, `plugin`, `fastcgi` and `engine` (akio's warnings and errors; its info
and debug records are the engine's debug, as fib's engine lines are off unless asked); fit's
`llm`, `tunnel`, `webrtc`, `sync` and `bittorrent` are taken too, for the tracks that bring them. A
message below its logger's level is not formatted. Lines are written as fit's (fib's): `line`, the
time, level and message, then `logger=` and any attributes; `text` (logfmt) and `json`, as Go's
log/slog writes them; every format in `time_zone`, local by default. With no `output`, debug and
info go to standard output and warn and error to standard error; a file is written through the same
sink as the access log's (decision 033), shared when both name one path, which then needs one
`rotate` and one `time_zone`. Until `akit run` has read the config, and in `akit validate`, a
message is written to standard error as `akit: <message>`. akit's command lines (`akit: listener …`,
`akit: reloaded …`) are printed as they are, not through the log.

```fit
listener web :8080

log {
	level info
	levels { tls debug }
	format json
	time_zone utc
	loggers {
		engine { output /var/log/akit/engine.log; format line; rotate { interval 24h } }
	}
}

route { handler respond { body hello } }
```

### `log`

<!-- BEGIN GENERATED: log -->
<a id="cfg-log"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `format` | string: `line`, `text`, `json` | `"line"` | How messages are written, those of every logger loggers does not set one for, as fib writes its own, which akit writes as fit does: line, the time, level and message, then the attributes as key=value; text, every part as key=value (logfmt); or json, a JSON object a line. Each carries the logger's name as logger. line when left out. A change takes a restart. **akit:** The formats are fit's, as fib writes them (akio's own log formats are not used): `line` as fib's, `text` and `json` as Go's log/slog. |
| `level` | string: `debug`, `info`, `warn`, `error` | `"info"` | The least level written, of every logger levels and loggers do not set one for: debug, info, warn or error. info when left out. A change takes effect on reload. |
| `levels` | map of string |  | The least level of some loggers, by name, over level: server (listeners, loading and reloading configs, shutting down), admin (the Admin API), tls (certificates: ACME, OCSP, certificate files), provider (providers), telemetry (exporting over OTLP), access_log (the access log's dropped lines), plugin (wasm plugins), fastcgi (what FastCGI applications write to their stderr), llm and tunnel (their roles), webrtc (the TURN server), sync (its pipelines), bittorrent (its roles) and engine (akio, the network engine, and whatever else writes to Go's log and log/slog). The same as loggers' level, which a logger may not have both of. A change takes effect on reload. **akit:** `engine` takes akio's records: its warnings and errors at their levels, its info and debug records at debug (fib's engine lines are off unless asked). akit's crates whose messages carry no level (ACME, OCSP, providers, telemetry, FastCGI's stderr) write them at warn. `plugin` has no messages yet. |
| `loggers` | map of [object](#cfg-log-loggers) |  | Settings of some loggers of their own, by name (those levels lists), over level, output, format and rotate: engine's to a file of its own, say, or access_log's as json. |
| `output` | string |  | "stdout", "stderr", or the path of a file messages are appended to, of every logger loggers does not set one for. When left out, debug and info messages go to stdout and warn and error ones to stderr. A change takes a restart. |
| `rotate` | [object](#cfg-log-rotate) |  | Rotate the file log.output names, and remove old rotated files: the size and interval a file is rotated at, and the age, count and total size past which rotated files are removed. None when left out: the file grows without bound, as before. |
| `time_zone` | string |  | The zone the time of every line is written in, and the zone a file's interval is rotated at: local (the default), utc, or an IANA zone name such as Asia/Shanghai. So 24h turns at local midnight by default, and at UTC midnight with utc. The zone database is embedded, so an IANA name works in a container without zoneinfo. A change takes effect on reload. **akit:** An IANA name is read from the system's zoneinfo files, as `access_log.time_zone`'s; fit embeds Go's zone database. |
<!-- END GENERATED -->

### `log.rotate`

<!-- BEGIN GENERATED: log.rotate -->
<a id="cfg-log-rotate"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `compress` | boolean | `true` | Gzip a file when it is rotated. On when left out. |
| `interval` | duration |  | How long a file is written before it is rotated, at the next period boundary of the log's time_zone: 24h turns at midnight, 1h on the hour; a fraction of a second, or a period over 24h that is not a whole number of days, is refused. Off when left out. |
| `max_age` | duration | `"720h"` | How long a rotated file is kept after it was last written: 720h (30 days) when left out; 0 keeps it until a count or size limit removes it. |
| `max_bytes` | integer, 0 or more | `1073741824` | How large a file may grow before it is rotated: a write that would take it past this starts a new file. 1 GiB when left out; 0 does not rotate by size. |
| `max_files` | integer, 0 or more |  | The most rotated files kept, newest first; 0 or left out has no count limit. |
| `max_total_bytes` | integer, 0 or more | `1073741824` | The most the rotated files may total, the oldest removed until they fit. 1 GiB when left out; 0 does not limit the total. |
<!-- END GENERATED -->

### `log.loggers`

A logger's own settings, by its name; what it leaves out is the log's.

<!-- BEGIN GENERATED: log.loggers.* -->
<a id="cfg-log-loggers"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `format` | string: `line`, `text`, `json` |  | How the logger's messages are written: line, text or json, as the log's format. A change takes a restart. |
| `level` | string: `debug`, `info`, `warn`, `error` |  | The least level the logger writes. A change takes effect on reload. |
| `output` | string |  | "stdout", "stderr", or the path of a file the logger's messages are appended to. A change takes a restart. |
| `rotate` | [object](#cfg-log-loggers-rotate) |  | Rotate this logger's file, when output names one of its own; the log's rotate is used when the logger writes to the log's output. The settings are the log's rotate's. |
<!-- END GENERATED -->

### `log.loggers.*.rotate`

<!-- BEGIN GENERATED: log.loggers.*.rotate -->
<a id="cfg-log-loggers-rotate"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `compress` | boolean | `true` | Gzip a file when it is rotated. On when left out. |
| `interval` | duration |  | How long a file is written before it is rotated, at the next period boundary of the log's time_zone: 24h turns at midnight, 1h on the hour; a fraction of a second, or a period over 24h that is not a whole number of days, is refused. Off when left out. |
| `max_age` | duration | `"720h"` | How long a rotated file is kept after it was last written: 720h (30 days) when left out; 0 keeps it until a count or size limit removes it. |
| `max_bytes` | integer, 0 or more | `1073741824` | How large a file may grow before it is rotated: a write that would take it past this starts a new file. 1 GiB when left out; 0 does not rotate by size. |
| `max_files` | integer, 0 or more |  | The most rotated files kept, newest first; 0 or left out has no count limit. |
| `max_total_bytes` | integer, 0 or more | `1073741824` | The most the rotated files may total, the oldest removed until they fit. 1 GiB when left out; 0 does not limit the total. |
<!-- END GENERATED -->

## Telemetry

OpenTelemetry over OTLP/HTTP: a span for each request sampled, with W3C trace context sent on to
upstreams, and akit's metrics exported on a schedule, to a collector. Read when akit starts.

```fit
listener web :8080
route { handler respond }

telemetry {
	endpoint http://otel-collector:4318
	service_name edge
	traces { sample_ratio 0.1 }
	metrics { interval 30s }
}
```

### `telemetry`

<!-- BEGIN GENERATED: telemetry -->
<a id="cfg-telemetry"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `ca_file` | string |  | A PEM file with the CAs the receiver's certificate is verified with, over https; the system's when left out. |
| `cert_file` | string |  | A PEM file with the client certificate sent over https; with key_file. |
| `endpoint` | string | `"http://127.0.0.1:4318"` | The OTLP/HTTP receiver: http:// or https:// and a host and port, as of an OpenTelemetry Collector; traces go to its /v1/traces and metrics to /v1/metrics, as JSON. http://127.0.0.1:4318 when left out. |
| `headers_file` | string |  | A file of header fields sent with each export, one "Name: value" a line, as an API key a receiver asks for; read when akit starts. None when left out. |
| `key_file` | string |  | A PEM file with cert_file's private key. |
| `metrics` | [object](#cfg-telemetry-metrics) |  | Export the metrics the Admin API's /metrics serves, requests counted included, every interval. No metrics over OTLP when left out. |
| `service_name` | string | `"akit"` | The service.name of the resource traces and metrics are about. akit when left out. **akit:** fit's default is `fit`, renamed (decision 037). |
| `timeout` | duration | `"10s"` | How long an export may take, connecting included; a batch not sent by then is dropped and counted. 10s when left out. |
| `traces` | [object](#cfg-telemetry-traces) |  | Trace requests: a server span for each one sampled, and its context sent on to upstreams in traceparent. No traces when left out. |
<!-- END GENERATED -->

### `telemetry.traces`

<!-- BEGIN GENERATED: telemetry.traces -->
<a id="cfg-telemetry-traces"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `interval` | duration | `"5s"` | How often spans are exported, and sooner when 256 KiB of them wait. 5s when left out. |
| `max_queue_bytes` | integer, 0 or more | `4194304` | The most bytes of spans waiting to be exported, besides the batch being sent; spans past it are dropped and counted. 4 MiB when left out or 0. |
| `sample_ratio` | number, 0 to 1 |  | The share of requests traced among those whose caller did not decide: from 0 to 1. A request whose traceparent says its caller sampled it is always traced, and one that says it did not is never. 0, only those a caller sampled, when left out. |
<!-- END GENERATED -->

### `telemetry.metrics`

<!-- BEGIN GENERATED: telemetry.metrics -->
<a id="cfg-telemetry-metrics"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `interval` | duration | `"30s"` | How often the metrics are exported. 30s when left out. |
<!-- END GENERATED -->

## Limits

Limits on what clients can make akit hold, on every listener: the largest request head
(`max_header_bytes`, answered 431) and body (`max_body_bytes`, answered 413), the client
connections open at once (`max_conns`; the connections akit dials to upstreams do not count), the
bytes one connection may have queued for its client (`max_write_queue_bytes`), the bytes waiting
for every client together (`max_pending_bytes`, half the memory by default: past it every
connection stops reading until some go) and how long a client may leave a response unread
(`write_stall_timeout`). `max_conns`, `max_pending_bytes` and `max_write_queue_bytes` take effect
at start; a reload that changes them is warned of. The [`body_limit`](#body_limit) middleware
limits a route's bodies further.

```fit
listener web :8080
route { handler respond }

limits {
	max_header_bytes 64KiB
	max_body_bytes 100MiB
	max_conns 50000
	write_stall_timeout 1m
}
```

### `limits`

<!-- BEGIN GENERATED: limits -->
<a id="cfg-limits"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `http2_stream_reset_burst` | integer |  | How many HTTP/2 streams a client may reset, or have the server reset for a stream error, in a burst before the connection ends with GOAWAY. 0 means akio's default of 1000; below zero, no limit. |
| `http2_stream_reset_rate` | integer |  | How many HTTP/2 resets the burst token bucket refills a second. 0 means akio's default of 100; below zero, no limit. |
| `max_body_bytes` | integer, 0 or more | `16777216` | The largest request body a listener holds whole before its handler runs, decoded; a larger one gets 413. A body past 64 KiB streams to its handler instead and is bounded by max_streamed_body_bytes. 16 MiB when left out or 0. |
| `max_chunks` | integer, 0 or more |  | The most chunks an HTTP/1 chunked request body may carry. A request with more is answered 413 when its body is held whole, and its streamed body ends with ErrBodyTooLarge. 0, no limit, when left out. |
| `max_conns` | integer, 0 or more | `100000` | The most client connections the listeners keep open at once, across all of them; one past it is closed as soon as it is accepted. Takes effect at start, not on a reload. 100000 when left out or 0. |
| `max_header_bytes` | integer, 0 or more | `1048576` | The largest request header a listener takes; a larger one gets 431. 1 MiB when left out or 0. |
| `max_http2_streams` | integer, 0 or more |  | The most HTTP/2 streams one connection may have open at once. 0 means 250, akio's default. HTTP/3 has its own limits. |
| `max_pending_bytes` | bytes or percent | `"50%"` | How many bytes of responses may wait, across every connection, for clients to take them, the backpressure on them all; past it, every connection stops reading until some go. A number of bytes, or a share of the memory akit may use, such as "25%": the machine's, or the container's memory limit where that is lower. Takes effect at start, not on a reload. "50%" when left out or 0; 256 MiB where the memory cannot be read. **akit:** akio's budget of the bytes queued across the listeners' engine (akio's ADR-172): past it every connection, upstream ones too, stops reading after its current read, and all resume once the bytes queued are back under three quarters of it. akio sums the I/O threads' queues every millisecond or so, so what is queued meanwhile can pass the budget by a little. A share of memory is read from `/proc/meminfo` and the cgroup's limit on Linux; elsewhere (macOS) akit reads no memory and a share is 256 MiB. |
| `max_streamed_body_bytes` | integer, 0 or more | `1073741824` | The largest request body a listener lets stream through to its handler, as a proxied upload does; one whose Content-Length is larger gets 413, and one without a length is ended, its connection or stream with it, once it grows past this. A route's body_limit bounds it further. When left out or 0: max_body_bytes, if that is written, else 1 GiB. |
| `max_write_queue_bytes` | integer, 0 or more | `33554432` | The bytes one connection may have queued for its client before akit closes it, the bound on a peer that stops reading. 32 MiB when left out or 0. Takes effect at start, not on a reload. **akit:** akio's `max_queued_bytes`: past it akio refuses the write (`Overloaded`) rather than queue it, where fit closes the connection. |
| `write_stall_timeout` | duration | `"30s"` | How long a response may wait for its client to take what it was sent, each time it waits, before the client loses it: its HTTP/1 connection closed, its HTTP/2 or HTTP/3 stream reset. A client that keeps reading, however slowly, is not cut off, and nor is a response that has nothing to send. 30s when left out. |
<!-- END GENERATED -->

### `cache`

<!-- BEGIN GENERATED: cache -->
<a id="cfg-cache"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `default_ttl` | duration |  | How long a response is fresh for when it gives no lifetime of its own (no s-maxage, max-age or Expires) and the cache middleware that keeps it names no default_ttl: in place of a tenth of the time since its Last-Modified, at most a day, when left out. |
| `lru` | boolean | `true` | When a zone is full, drop its least recently used responses to keep the newest. On when left out. Off, a full zone keeps what it holds, and responses that would not akit go to their clients without being kept, until what is kept expires or is purged. |
| `max_size` | integer, 0 or more | `134217728` | The most bytes a zone keeps in memory, bodies, fields and keys counted, when the cache middleware that takes it names no max_size: past it the least recently used responses go, unless lru is off. 128 MiB when left out or 0. |
<!-- END GENERATED -->

## Engine

How the engine that serves the listeners is set up, read onto akio's
([decision 028](../decisions/028-engine-on-akio.md)): `event_loops` is the number of I/O threads
each listener's connections are served on (one a core when left out), `workers`, `min_workers` and
`task_queue` size akio's logical pool, which runs the work that may block (files, plugins, the disk
cache), and `read_buffer_size`, `write_watermark` and `backlog` are akio's own settings of the same
meaning. `scheduling`, akit's own, picks akio's work stealing or event loops for the listeners
([decision 092](../decisions-pending.md)). What is left out, or 0, keeps akio's default. fib's `loop_wait` and `poll_batch`, which
have no akio setting, and `kernel_tls_offload` are not supported yet. The engine is set up when
akit starts: a reload that changes it is warned of, and the running one stays.

```fit
listener web :8080
route { handler respond }

engine {
	event_loops 4
	workers 64
	read_buffer_size 64KiB
}
```

### `engine`

<!-- BEGIN GENERATED: engine -->
<a id="cfg-engine"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `backlog` | integer, 0 or more |  | The length of each listening socket's queue of connections not yet accepted. The system's when left out or 0. **akit:** akio's 1024 when left out or 0, not the system's. |
| `event_loops` | integer, 0 to 1024 |  | How many event loops each engine waits for its connections' events on, which spread the waits, accepts and wake-ups over cores; the connections' work runs on the workers either way. akio's default when left out or 0: 1 on up to 4 CPUs, 2 on up to 16, and the CPUs divided by 8 on more. Windows has one loop whatever this says. **akit:** Each listener's akio I/O threads, which run its connections' callbacks too (fib's loops only wait), and those of the `webrtc` roles' UDP ports; one a core when left out or 0, where fib has 1 on up to 4 CPUs. |
| `kernel_tls_offload` | boolean |  | Hand the encryption of what each TLS listener's connection sends to the kernel's TLS (kTLS) right after its handshake, for a network card that encrypts TLS records itself, such as NVIDIA (Mellanox) ConnectX-6 Dx and later with tls-hw-tx-offload on (ethtool -K <nic> tls-hw-tx-offload on; TlsTxDevice in /proc/net/tls_stat counts what the card took). Without such a card the kernel encrypts small responses at more CPU than akit does, so it is off by default, and a connection then hands its encryption to the kernel only when it sends a large file, which goes by sendfile. Linux, AES-GCM suites of TLS 1.2 and 1.3, though the card takes TLS 1.2 connections only, Linux's offload having none for 1.3: the kernel encrypts TLS 1.3 ones itself (TlsTxSw), so a listener meant for the card sets tls.max_version 1.2. ChaCha20-Poly1305 and other systems keep the encryption in akit. Receiving stays in akit either way. A listener's tls.kernel_tls_offload, when set, decides for that listener instead. Listeners only: the console, the tunnel and the other TLS servers akit runs keep the default. |
| `loop_wait` | string: `park`, `block` | `"park"` | **Not supported yet**: refused by name. How each event loop waits while none of its connections has an event ready: park, in Go's network poller, which gives the loop's CPU to other work at once, but on a busy server looks for the loop's events only when a CPU runs out of work or every 10ms; or block, in epoll_wait, which wakes the loop as soon as one arrives. Choose block for a shorter latency tail near saturation over HTTP/1.1, at the cost of the median and a little h2 throughput: proxying an API at 200,000 requests a second on 6 CPUs, block took the HTTP/1.1 p99 from 4.3 to 2.9-3.9ms and the median from 0.95 to 1.57ms, left h2 and the maximum as they were, and served h2 0.9% less at saturation. Linux only. park when left out. |
| `min_workers` | integer, 0 or more |  | How many workers an idle pool keeps, rather than retiring every one and starting them again when work arrives. None when left out or 0. **akit:** The logical pool's threads kept when idle (akio's `min_threads`). |
| `poll_batch` | integer, 0 or more | `1024` | **Not supported yet**: refused by name. The most events one wait of an event loop collects; the rest wait for the next. 1024 when left out or 0. |
| `read_buffer_size` | integer, 0 to 67108864 | `65536` | The bytes a connection reads its socket into at a time, which is also the most a proxied body is passed on in one write. 64 KiB when left out or 0. |
| `scheduling` | string: `work_stealing`, `event_loops` |  | **akit's extension** ([decision 092](../decisions/../decisions-pending.md)). How the listeners' connections are scheduled on epoll and kqueue (akio's `Listener::scheduling`, ADR-104). `work_stealing`: a pool of workers runs each round of a connection (read, handler, write) on whichever worker is free, which cuts the latency tail; `event_loops`: each connection stays on one I/O thread, which serves more requests a second at less CPU. The benchmark host's A/B (decision 092) found work stealing's p99 half or less of event loops', for 6 % fewer static requests a second and 18 % more CPU a proxied request. When left out, akio's default: work stealing, unless the environment's `AKIO_DEFAULT_SCHEDULING=event-loops` says otherwise. io_uring listeners run on event loops whatever this says. Takes effect at start, not on a reload. fit refuses it as an unknown field. |
| `task_queue` | integer, 0 or more |  | How many tasks each engine's pool holds waiting for a worker. akio's default, which follows its workers, when left out or 0. **akit:** The jobs akio's logical pool holds waiting for a thread; akio's 65,536 when left out or 0. Past it, new work is refused rather than queued. |
| `workers` | integer, 0 or more |  | The most workers each engine's pool runs connections' reads and callbacks on at once. 100 for each CPU akit may use, and at least min_workers, when left out or 0. **akit:** The most threads of akio's logical pool, which runs only the work that may block (files, plugins, the disk cache), not connections' callbacks; akio's default (8 a core, at least 8) when left out or 0. |
| `write_watermark` | integer, 0 or more |  | The bytes a connection may have waiting to be written before it stops reading until they drain, the backpressure on one connection; limits.max_pending_bytes bounds them all together. When left out or 0, akio sizes it from read_buffer_size and the machine: four read buffers, at least 64 KiB and at most 256 KiB, so 256 KiB at the default 64 KiB read buffer on a machine with enough memory. **akit:** akio's `write_high_watermark`; akio's 256 KiB when left out or 0. Reads resume at a quarter of it. |
<!-- END GENERATED -->

## Admin API

The Admin API reads and replaces the running config: `GET`, `PUT`, `PATCH` and `DELETE` on
`/config/` and a JSON pointer into it, `POST /load` for a whole config, `POST /reload` to apply the
running config again, ETags against lost updates (`If-Match`), the configs applied (`/versions`)
and `POST /rollback/{n}` to one of them. A change sent with `?dry_run=1` is checked through the
whole path an apply takes, and answered as an apply would answer it, with nothing applied. It also
serves metrics at `/metrics`, the effective config with providers merged at `/config/effective`, the
status at `/status`, cache purges at `POST /cache/purge`, and a read-only dashboard at
`/dashboard/`. It is off when `admin` is left out, and listens on `127.0.0.1:2019` when its address
is. A change through the API is applied as a SIGHUP's reload is, and shares its history.

akit serves the API on a loopback address or a Unix socket, or, with TLS (`cert_file`,
`key_file`, and `client_ca_file` for client certificates) and a token, off loopback (I92);
`token_file` asks every request for a bearer token; `access` says which client addresses it
serves ([access lists](#access-lists)), and follows every config applied. The
[console](#the-console) is supported (I89); the store, the assistant and cluster management are not
supported yet. The [Admin API guide](../guides/admin-api.md) walks
through it.

```fit
admin {
	address 127.0.0.1:2019
	token_file admin.token
	history 20
}

route { match { host example.com }; handler respond { body hello } }
```

### `admin`

<!-- BEGIN GENERATED: admin -->
<a id="cfg-admin"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `access` | [object](#cfg-admin-access) |  | The client addresses the Admin API serves, deciding before the global access, which applies to the API too: a connection either refuses is closed as soon as it is accepted. Unlike the other admin settings it follows every config applied, without a restart. Set allow to "127.0.0.1" (and "::1") to keep local access whatever the global access says. A Unix socket's peers have no address and are never checked, and access is an error with one. Every address is served, unless the global access says otherwise, when left out. |
| `address` | string | `"127.0.0.1:2019"` | Where the Admin API listens: a host and port, or "unix/" and the path of a Unix socket, as in "unix//run/akit/admin.sock". A host that is not a loopback address or localhost needs token_file, cert_file and key_file, so that only holders of the token reach the API and the token never crosses a network in the clear. 127.0.0.1:2019 when left out. **akit:** A Unix socket is made 0600 (`unix/<path>`). |
| `assistant` | [object](#cfg-admin-assistant) |  | The workbench's assistant, a chat beside the console's pages that reads what akit does and drafts changes for a person to submit, calling the model APIs set here; off when left out, and then nothing is sent anywhere. Needs console. With a store, these settings are the first ones only: once the Settings page saves, the store's are used, keys included. **akit:** Read and checked as fit's (I160). The console serves the assistant as the module `ai`; the Settings page saves the settings whole, with the providers' keys, into the store's section `assistant`, fit's document, from which they are read from then on (decision 044). A key is never answered, logged or exported. Without `admin.store` the settings are this member's and cannot be saved from the page; keys then come from `api_key_env`. |
| `cert_file` | string |  | A PEM file with the Admin API's certificate, followed by any intermediates; with key_file, the API is served over TLS, 1.2 or later. The files are read again when they change, so that a renewed certificate is served without a restart. Not for a Unix socket. **akit:** The files are looked at on the control thread every `-watch-interval` with `-watch-certs` (on by default), not at a handshake as fit's, and loaded once they have stayed as they are for 500ms; SIGHUP reads them again too (I94). New connections get the new certificate; files that do not load are logged in the `admin` logger and the running certificate stays. |
| `client_ca_file` | string |  | A PEM file with the CAs that clients' certificates must chain to: with it, every client must present a valid certificate, besides the token, before it is heard. Needs cert_file and key_file; read again when it changes, as they are. **akit:** Read again with `cert_file` (I94): new connections are checked against the new CAs. |
| `cluster` | [object](#cfg-admin-cluster) |  | Manage other fits from this one, the manager: their addresses and credentials, added on the workbench's Cluster pages, are kept in the store, and each one's state is read every poll_interval. Off when left out, and then nothing is called. Needs store and console. See decision 033. **akit:** Read and checked as fit's (I130); the manager runs since I132, its link listener (`link_address`) since I139b. The manager keeps its members in the store's `cluster` section, fit's document (decision 041). |
| `cluster_member` | [object](#cfg-admin-cluster-member) |  | Link this akit out to a manager of many fits, which then manages it through the link as it manages others over HTTP: for a akit behind NAT, or with no port open to the manager. The manager's Add by enrollment gives the line to paste here. Off when left out, and then nothing is dialed. Read when akit starts. See decision 033. **akit:** Read and checked as fit's (I130); since I139b `akit run` links out to the manager, keeping the credential it enrolls for in the store's `cluster_member` section, or beside the config as `akit.cluster-member` (fit's `.cluster-member`). The Admin API must listen on TCP: it answers the manager's calls (decision row 93). |
| `console` | [object](#cfg-admin-console) |  | Serve the console, web pages behind a user name and password from which the whole config, admin aside, is read and changed; off when left out. |
| `disable_dashboard` | boolean |  | Do not serve the dashboard, the read-only web pages at /dashboard/ that show the routes, services, upstreams and their health, certificates and config versions from the Admin API's GET endpoints; served when left out or false. |
| `history` | integer, 0 or more | `10` | How many of the configs applied, the running one included, are kept to be read back. 10 when left out or 0. |
| `key_file` | string |  | A PEM file with the certificate's private key. |
| `max_config_bytes` | integer, 0 or more | `4194304` | The largest config the Admin API takes; a larger one gets 413. 4 MiB when left out or 0. |
| `max_conns` | integer, 0 or more | `16` | The most connections the Admin API keeps open at once, a quarter of them kept for those that have made a request with the token (any request, without a token at all). When they are taken, a new connection closes the oldest of those that have not, of the client holding the most, and is closed as it is accepted only when every one has; one past a client's share, a quarter of them, is closed too, but for loopback clients. A connection that has not is closed 5s after it is accepted, whatever it is doing. 16 when left out or 0. |
| `mptcp` | boolean |  | **Not supported yet**: refused by name. Listen the Admin API with Multipath TCP where the kernel offers it (Linux 5.6+, net.mptcp.enabled), falling back to plain TCP where it does not. Off by default; a Unix socket has no paths. |
| `node_id` | string |  | This akit's node ID, which the Admin API's GET /node answers and a manager of many fits knows it by: 1 to 64 letters, digits, '.', '_' and '-', starting with a letter or digit. Left out, akit makes one, a random UUID, once, and keeps it in the store, or without one in a file beside the config, as akit.node-id beside akit.json; set it where neither lasts, as in a container whose config is read-only. **akit:** Read from I130; `GET /node` answers it from I131. Without it, the file beside the config is `akit.node-id` (fit's `fit.node-id`). |
| `store` | [object](#cfg-admin-store) |  | Keep the config encrypted in a file of its own, the store, which is the base config akit runs from then on: every config applied is written to it, and what this file sets beside admin is only the store's first content, used when the store does not exist yet. Left out, the config lives in this file. **akit:** The file is fit's `fitstore` format, byte for byte (its magic stays `FITSTORE`): fit opens akit's stores and akit fit's, and they run in turn from one. `akit run` keeps the config in it (I93b), merged onto the config files at each start; `akit store export` and `import` read and write it. Without `admin.store`, `akit run -admin` keeps one beside the config file, as fit's (I93c). |
| `token_file` | string |  | A file holding a token that every request must carry, as "Authorization: Bearer <token>". The tokens issued on the console's Account pages are accepted beside it; while the API has one, every request must carry a token. No token is asked for when there is neither, on a loopback address. **akit:** Read when akit starts. |
| `tunnel` | [object](#cfg-admin-tunnel) |  | An encrypted tunnel to the Admin API: a TLS listener that forwards to admin.address, so that the API itself stays on loopback while programs reach it over an encrypted port. It takes the API's token, checked before a request is forwarded. The workbench's API tokens page enables it, changes its address and certificate, and applies them at once, keeping the settings in the store; this block is what akit starts with, and what the page goes back to. Off when left out. See decision 041. |
<!-- END GENERATED -->

### The console

`admin.console` serves the console: web pages behind a user name and password from which the
running config is read and changed, on an address of its own (`127.0.0.1:2020` by default), with
TLS from `cert_file` and `key_file`, which an address off loopback must have. A user is a name and
a bcrypt hash, as `akit hash-password` prints it; a password is never written in clear text. A
client address that fails 5 logins in 15 minutes is refused for 15 minutes; sessions end after
`session_timeout` without a request or `session_lifetime` in all. The console calls the Admin API in
process, so `admin` must be there; like the rest of `admin`, its settings are read when akit starts,
but for `access`, which follows every config applied. The [console guide](../guides/console.md)
walks through it.

```fit
admin {
	console {
		address 127.0.0.1:2020
		users { username admin; password_hash "$2b$10$BnL9RRJoyXb.4XE2fYkhbuZmsS45tlwTM/ip3LmJmAW7ybYRggFd." }
		access { allow 127.0.0.1 ::1 }
	}
}
```

### `admin.tunnel`

<!-- BEGIN GENERATED: admin.tunnel -->
<a id="cfg-admin-tunnel"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `address` | string |  | Where the tunnel listens, a host and port as ":8443"; it is needed when the tunnel is enabled. The API's own address is admin.address, which the tunnel forwards to. |
| `cert` | string | `"admin"` | Where the tunnel's certificate comes from: "admin", admin.cert_file and key_file; "own", the tunnel's cert_file and key_file; or "self", a self-signed certificate akit makes once and keeps in the store, which clients pin by the fingerprint the page shows. "admin" when left out. |
| `cert_file` | string |  | The tunnel's certificate, a PEM file with any intermediates, with cert "own"; with key_file, read again when it changes, as the Admin API's are. |
| `client_ca_file` | string |  | A PEM file with the CAs a client's certificate must chain to: with it, a client presents a valid certificate, besides the API token, before it is heard. Any certificate source may ask for one; read again when it changes. |
| `enabled` | boolean |  | Serve the encrypted tunnel: a TLS listener that forwards to the Admin API, so that the API itself can stay on loopback. Off when left out. |
| `key_file` | string |  | The tunnel's certificate's private key, with cert "own". |
| `max_conns` | integer, 0 or more | `16` | The most connections the tunnel keeps open at once, a quarter of them kept for those that have made a request with a token, as admin.max_conns keeps the API's; a connection that has not made one is closed 5s after it is accepted. 16 when left out or 0. |
<!-- END GENERATED -->

### `admin.console`

<!-- BEGIN GENERATED: admin.console -->
<a id="cfg-admin-console"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `users` | list of [object](#cfg-admin-console-users) | required | Who may log in: at least one user. |
| `access` | [object](#cfg-admin-console-access) |  | The client addresses the console serves, deciding before the global access, which applies to the console too: a connection either refuses is closed as soon as it is accepted. It follows every config applied, without a restart. Set allow to "127.0.0.1" (and "::1") to keep local access whatever the global access says. Every address is served, unless the global access says otherwise, when left out. |
| `address` | string | `"127.0.0.1:2020"` | The host and port the console listens on. A host that is not a loopback address needs cert_file and key_file, so that passwords never cross a network in the clear. 127.0.0.1:2020 when left out. |
| `cert_file` | string |  | A PEM file with the console's certificate, followed by any intermediates; with key_file, the console is served over TLS. **akit:** Read again when the files change, as `admin.cert_file` (I94): a renewed certificate is served to new connections without a restart; fit reads it when it starts. |
| `key_file` | string |  | A PEM file with the certificate's private key. |
| `max_conns` | integer, 0 or more | `32` | The most connections the console keeps open at once, a quarter of them kept for those with a login. When they are taken, a new connection closes the oldest of those without one, of the client holding the most, and is closed as it is accepted only when every one has a login; one past a client's share, a quarter of them, is closed too, but for loopback clients. 32 when left out or 0. |
| `max_sessions` | integer, 0 or more | `64` | The most logins kept at once; one more ends the oldest. 64 when left out or 0. |
| `mptcp` | boolean |  | **Not supported yet**: refused by name. Listen the console with Multipath TCP where the kernel offers it (Linux 5.6+, net.mptcp.enabled), falling back to plain TCP where it does not. Off by default. |
| `session_lifetime` | duration | `"12h"` | How long a login lasts at most, however busy. 12h when left out. |
| `session_timeout` | duration | `"30m"` | How long a login lasts without a request. 30m when left out. |
<!-- END GENERATED -->

### `admin.console.users[]`

<!-- BEGIN GENERATED: admin.console.users[] -->
<a id="cfg-admin-console-users"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `password_hash` | string | required | The bcrypt hash of the user's password, as akit hash-password makes it. **akit:** `akit hash-password` makes one; fit's hashes are taken as they are. |
| `username` | string | required | The user's name. |
<!-- END GENERATED -->

### `admin.console.access`

<!-- BEGIN GENERATED: admin.console.access -->
<a id="cfg-admin-console-access"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `allow` | list of string |  | IP addresses and CIDR prefixes served, as "10.0.0.0/8" or "2001:db8::/32": with any entry here or in allow_files, every address neither holds is refused, unless deny refuses it first. |
| `allow_files` | list of string |  | Files of more allow entries, one on each line, each line told apart by its content: an address or prefix, with what follows # or ; left out, as the lists published for firewalls are written; a range, first-last; an eMule ipfilter.dat line, first - last , level , name, where a level above 127 is not listed; or a PeerGuardian .p2p line, name:first-last. IPv4 addresses of ranges may have leading zeros. Blank lines and lines that begin with #, ; or // are left out; any other line is an error. Read when the config is applied, and applied again when one changes; each at most 64 MiB. |
| `deny` | list of string |  | IP addresses and CIDR prefixes refused, whatever allow holds. |
| `deny_files` | list of string |  | Files of more deny entries, written as allow_files. |
<!-- END GENERATED -->

### `admin.store`

The encrypted store (I93–I93c): fit's `fitstore` file, which `akit run` keeps the config in, which
`akit store export` prints and `akit store import` seals a config into. With a store, the config
akit runs is what it holds merged onto the config files at each start, its values winning (the
store is seeded from the files when it does not exist yet), and every config applied (the Admin
API's, the console's, a rollback, SIGHUP, which reads the store again) is written to it; `admin`
stays in this file, never in the store, and a config that sets it is refused; `-watch` is refused.
The console's password changes are kept in it beside the config. A store that does not open (a
wrong password, a changed byte) stops akit from starting.

Without `admin.store`, a `.store` file given with `-c` is the store, and so is the one beside the
config file (`site.json` gives `site.store`, no file `akit.store`) once it exists or `akit run
-admin` makes it; its password is `$AKIT_STORE_PASSWORD`, or else the key file beside it
(`site.store.key`), made 0600 with a random key when neither exists, as fit's.

```fit
admin { store { path /var/lib/akit/akit.store; password_env AKIT_STORE_PASSWORD } }
```

<!-- BEGIN GENERATED: admin.store -->
<a id="cfg-admin-store"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `path` | string | required | The store's file, made 0600 when it is written. akit stops at start if it exists and does not open with the password. |
| `password` | string |  | The password the store is encrypted with. Written here, it protects a store copied away from this file, not one read beside it; password_file or password_env keep it out of the file. |
| `password_env` | string |  | An environment variable holding the password. |
| `password_file` | string |  | A file holding the password, its surrounding spaces trimmed. |
<!-- END GENERATED -->

### `admin.cluster`

Cluster management (I130–I139c, [decision 041](../decisions/041-cluster-management.md)): this akit
manages others, its members, from the console's Cluster pages, keeping their URLs and credentials
in its store and reading each one's state every `poll_interval`. It needs `admin.console`, which
serves the pages, and a store (`admin.store`, or the one `akit run` keeps beside the config), which
`akit run` checks. A member's API is fit's, so akit and fit members share a manager of either
kind. `akit run` refuses it until I132 runs the manager.

```fit
admin {
	console { users { username ada; password_hash "$2b$10$..." } }
	cluster { poll_interval 10s; max_concurrency 8 }
}
```

<!-- BEGIN GENERATED: admin.cluster -->
<a id="cfg-admin-cluster"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `admins` | list of string |  | Console users (admin.console.users) who are the cluster's admins whatever roles the Users and audit page gives: the way back in when no admin is left. Once this or a role is set, a console user does on the cluster what its roles let it, and only a cluster-wide admin changes this manager's own config; until then, every console user is a cluster-wide admin. Changed at a restart, as all of admin is. |
| `link_address` | string |  | Where members that link out to the manager reach it, as ":7444" or "0.0.0.0:7444": a WebSocket listener over TLS, with a self-signed certificate the manager makes once and keeps in the store, which each member pins when it enrolls. Members behind NAT, or with no port open, link here with the config line Add by enrollment gives, and are managed through their link as the others are over HTTP. Off when left out: no member can enroll. |
| `link_url` | string |  | The URL members reach link_address at, as "wss://manager.example.com:7444/cluster/link", which the config line Add by enrollment gives names; when left out, the host the page was opened at and link_address's port. Only a wss URL. |
| `max_concurrency` | integer, 0 to 256 | `8` | The most members polled at once; the others wait for their turn. Tests from the pages run beside them, 4 at most. Each operation on many members (reload, rollback, check, purge, test) calls at most this many of them at once too. 8 when left out or 0. |
| `max_nodes` | integer, 0 to 10000 | `256` | The most members the manager keeps; one more is refused. 256 when left out or 0. |
| `max_response_bytes` | integer, 0 to 67108864 | `4194304` | The largest answer read from a member; a larger one fails its call, and is reported as too large. 4 MiB when left out or 0; 16 KiB at least. |
| `poll_interval` | duration | `"10s"` | How often each member's GET /node, /status and /config/check are read. 10s when left out; 1s at least. |
| `timeout` | duration | `"10s"` | The longest one call to a member may take, from its connect to the last byte of its answer; the connect and the wait for the answer's header are bounded by it too. 10s when left out; 1s at least. |
<!-- END GENERATED -->

### `admin.cluster_member`

This akit links out to a manager (fit's I149, akit's I139b), for a member behind NAT: the line the
manager's Add by enrollment gives, its token `akite1.<id>.<secret>` (fit's `fite1.` renamed: a
token fit's manager made is written with akit's prefix, its ID and secret unchanged). `akit run`
refuses it until I139b.

<!-- BEGIN GENERATED: admin.cluster_member -->
<a id="cfg-admin-cluster-member"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `fingerprint` | string | required | The SHA-256 of the manager's link certificate, 64 hex digits, with or without colons, as the page gives it: the only certificate this akit links to. |
| `manager` | string | required | The manager's link URL, as its Add by enrollment page gives it: wss://host:port/cluster/link. |
| `token` | string |  | The enrollment token the manager made for this akit, fite1.<ID>.<secret>, used once: this akit proves it to the manager, which answers a credential of this akit's own, kept in the store, or without one in a file beside the config (akit.cluster-member beside akit.json); the token is not used again. Left out once this akit has a credential; a new token enrolls this akit again. **akit:** akit's prefix is `akite1.`, fit's `fite1.` renamed (decision 037): a token fit's manager made is written `akite1.<id>.<secret>`. |
| `token_file` | string |  | A file holding the enrollment token, in place of token. |
<!-- END GENERATED -->

### `admin.assistant`

The console's assistant (I160–I169, [decision 044](../decisions/044-assistant.md)): a chat panel
beside every page of the console that reads what akit runs, explains it and drafts changes a
person applies. It is a client of the model APIs `providers` names, never a model of its own; it
needs `admin.console`, whose pages serve it as the module `ai`, and is off when left out. Its
keys are not written here: the Settings page keeps them in the store, or `api_key_env` names a
variable that holds one. Once the page saves, the settings are the store's (its section
`assistant`, fit's document), and this member is only the first ones.

```fit
admin {
	console { users { username ada; password_hash "$2b$10$..." } }
	assistant {
		providers { name local; kind openai_compatible; base_url "http://127.0.0.1:8000/v1"; models { name qwen } }
		users { username ada; level apply }
	}
}
```

<!-- BEGIN GENERATED: admin.assistant -->
<a id="cfg-admin-assistant"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `data` | [object](#cfg-admin-assistant-data) |  | What of akit's logs may be sent to a model, and more of what is redacted before anything is. |
| `default_level` | string: `off`, `read`, `edit`, `propose`, `apply`, `write` | `"edit"` | The level of a console user that users does not list: off, read (the read tools only), edit (also drafts changes on the open page, which the person saves: nothing is submitted by the assistant), propose (also proposals), apply (also applies them) or write (also saves changes: after the person confirms them, in the panel for config_write and proposal_apply and in the page's own review for page_save). edit when left out. |
| `default_model` | [object](#cfg-admin-assistant-default-model) |  | The provider and model the chat uses; the first model of the first provider when left out. |
| `enabled` | boolean |  | Whether the assistant answers: chats, tools, proposals and its MCP server; off it is a settings page only. On when admin.assistant is set and this is left out, and off when admin.assistant is left out. The workbench's Settings page turns it on and off at once, with admin.store to keep the choice. |
| `limits` | [object](#cfg-admin-assistant-limits) |  | Bounds on the assistant's conversations, tool calls and model answers; the defaults when left out. |
| `mcp` | [object](#cfg-admin-assistant-mcp) |  | An MCP server at /mcp on the console's address, for outside agents (Claude Code, Cursor, an SDK's client) to call the assistant's tools, read the config, the schema and the docs, and use the skills as prompts, with the MCP tokens users make on the workbench's MCP page. A token has its user's level, at most propose: what it proposes is applied only in the workbench. Off when left out. **akit:** As fit's (I166): Streamable HTTP at `/mcp` on the console's address, in the revision 2026-07-28 and in 2025-03-26 to 2025-11-25's sessions; the resources are `akit://`, and akit's tokens start `akitmcp_` (a token fit made, `fitmcp_`, is taken from a store moved over; fit refuses akit's). |
| `params` | [object](#cfg-admin-assistant-params) |  | What a model call asks for: its output, temperature and thinking. |
| `providers` | list of [object](#cfg-admin-assistant-providers) |  | The model APIs the assistant may call, each by name. Their keys are not written here: the Settings page keeps them in admin.store, or api_key_env names a variable that holds one. |
| `users` | list of [object](#cfg-admin-assistant-users) |  | What each console user may have the assistant do, by user name; a user not listed has default_level. |
<!-- END GENERATED -->

<!-- BEGIN GENERATED: admin.assistant.providers[] -->
<a id="cfg-admin-assistant-providers"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `kind` | string: `anthropic`, `openai`, `openai_responses`, `gemini`, `azure_openai`, `ollama`, `openai_compatible`, `llm_proxy` | required | The API it speaks: anthropic (Messages), openai (Chat Completions), openai_responses (Responses), gemini (generateContent), azure_openai (Chat Completions of a deployment), ollama (/api/chat), openai_compatible (Chat Completions at any base_url, as vLLM, llama.cpp, DeepSeek or a gateway), or llm_proxy, this akit's own llm.proxy, reached on its api address, so that the assistant uses the mesh's models. |
| `name` | string | required | The provider's name, which default_model and the Settings page name it by: letters, digits, '_', '.' and '-'. |
| `api_key_env` | string |  | An environment variable holding the API key, read when a call is made; a key the Settings page keeps in the store comes first. |
| `api_version` | string |  | The api-version of an azure_openai provider's calls, as 2024-10-21; needed for it, and for no other kind. |
| `base_url` | string |  | The API's base URL, as https://api.openai.com/v1; the vendor's when left out, and needed for openai_compatible and azure_openai. Not for llm_proxy. A key is sent only over https, or to a loopback host. |
| `connect_timeout` | duration | `"10s"` | How long a connect, TLS included, may take. 10s when left out. |
| `first_byte_timeout` | duration | `"2m"` | How long a call may wait for its answer to begin. 2m when left out. |
| `headers` | map of string |  | Headers sent with every call, as an organization or a gateway's own; not the key's headers, Host or the body's framing. |
| `idle_timeout` | duration | `"1m"` | How long a streamed answer may go silent. 1m when left out. |
| `models` | list of [object](#cfg-admin-assistant-providers-models) |  | The models offered from this provider; the Settings page reads the provider's own list to add them. |
| `retries` | integer, 0 to 5 | `2` | How often a call is tried again when it failed before any of its answer was taken: the connect failed, or the API answered 408, 429, 500, 502, 503, 504 or 529. 2 when left out; 0 tries once. |
| `timeout` | duration | `"10m"` | The most one call may take, to the end of its answer. 10m when left out. |
<!-- END GENERATED -->

<!-- BEGIN GENERATED: admin.assistant.providers[].models[] -->
<a id="cfg-admin-assistant-providers-models"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `name` | string | required | The model's ID, as the provider names it. |
| `context` | integer, 0 or more |  | The model's context window, in tokens; 0 or left out when not known. |
| `tools` | boolean | `true` | Whether the model calls tools. On when left out. |
<!-- END GENERATED -->

<!-- BEGIN GENERATED: admin.assistant.default_model -->
<a id="cfg-admin-assistant-default-model"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `model` | string | required | The model's ID. |
| `provider` | string | required | A provider's name. |
<!-- END GENERATED -->

<!-- BEGIN GENERATED: admin.assistant.params -->
<a id="cfg-admin-assistant-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `max_output_tokens` | integer, 0 or more | `4096` | The most tokens a model's answer may have. 4096 when left out or 0. |
| `temperature` | number, 0 to 2 |  | The sampling temperature; the model's own when left out. |
| `thinking` | string: `off`, `low`, `medium`, `high` | `"off"` | How much a model that thinks before it answers may: off, low, medium or high, as its API takes it (an effort, or a budget of tokens). off when left out. |
<!-- END GENERATED -->

<!-- BEGIN GENERATED: admin.assistant.limits -->
<a id="cfg-admin-assistant-limits"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `max_audit_entries` | integer, 0 or more | `1000` | The most entries the assistant's audit log keeps; one more removes the oldest. 1000 when left out or 0. |
| `max_concurrent_chats` | integer, 0 or more | `4` | The most answers being made at once, across users; one more is refused until one ends. 4 when left out or 0. |
| `max_conversations` | integer, 0 or more | `50` | The most conversations kept for each user; one more removes the oldest. 50 when left out or 0. |
| `max_stream_bytes` | integer, 0 or more | `8388608` | The most bytes of one model answer as it streams in; a larger one is cut and fails. 8 MiB when left out or 0. |
| `max_tokens_per_day` | integer, 0 or more | `1000000` | The most tokens, in and out, one user's calls may take in a day, as the APIs count them. 1000000 when left out or 0. |
| `max_tool_calls` | integer, 0 or more | `16` | The most tools an answer may call before the assistant stops it. 16 when left out or 0. |
| `max_tool_result_bytes` | integer, 0 or more | `32768` | The most bytes of a tool's result handed to the model; a longer one is cut, and says so. 32 KiB when left out or 0. |
| `max_turns` | integer, 0 or more | `40` | The most turns a conversation keeps, a user's message and the answer to it each. 40 when left out or 0. |
<!-- END GENERATED -->

<!-- BEGIN GENERATED: admin.assistant.data -->
<a id="cfg-admin-assistant-data"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `redact` | list of string |  | Regular expressions (Go's syntax) whose matches are replaced in everything the tools hand a model, beside the keys, hashes, tokens and private keys that always are. |
| `send_access_log` | boolean |  | Let the tools hand lines of the access log to the model, redacted. Off by default. |
| `send_logs` | boolean |  | Let the tools hand lines of akit's own log to the model, redacted. Off by default. |
| `send_records` | boolean |  | Let the sync tools hand the records of dry runs and dead letters to the model as they are. Off by default: each value of a record's key and rows is replaced by its kind, so that the model sees namespaces, operations, fields and errors, not what the fields hold. |
| `send_subjects` | boolean |  | Let the media tools hand playback sessions' subjects to the model as they are. Off by default: each subject is replaced by a hash of it, the same for one subject while akit runs, which the propose tools take back. |
<!-- END GENERATED -->

<!-- BEGIN GENERATED: admin.assistant.users[] -->
<a id="cfg-admin-assistant-users"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `level` | string: `off`, `read`, `edit`, `propose`, `apply`, `write` | required | What the user may have the assistant do: off, read, edit, propose, apply or write, each including the ones before it. |
| `username` | string | required | A console user's name. |
<!-- END GENERATED -->

<!-- BEGIN GENERATED: admin.assistant.mcp -->
<a id="cfg-admin-assistant-mcp"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `allow` | list of string |  | The addresses (as 127.0.0.1) and prefixes (as 10.0.0.0/8) MCP clients may call from; a token may narrow them further. Loopback only when left out. |
| `max_calls_per_minute` | integer, 0 to 6000 | `120` | The most requests of one token in a minute; past it they are answered 429 until the minute's share comes back. 120 when left out or 0. |
| `max_concurrent_calls` | integer, 0 to 64 | `4` | The most requests of one token served at once; one more is answered 429. 4 when left out or 0. |
| `max_request_bytes` | integer, 0 to 8388608 | `1048576` | The most bytes of a request's body, beside the console's own bound. 1 MiB when left out or 0. |
| `max_sessions` | integer, 0 or more | `4` | The most sessions a token keeps for clients of the protocol's versions before 2026-07-28, which open one with initialize; one more ends the one used least recently. 4 when left out or 0. |
| `max_token_days` | integer, 0 to 3650 | `90` | The longest a token may last, in days, from when it is made. 90 when left out or 0. |
| `max_tokens_per_user` | integer, 0 or more | `10` | The most MCP tokens a console user may hold. 10 when left out or 0. |
| `session_idle_timeout` | duration | `"1h"` | How long such a session is kept without a request. 1h when left out. |
<!-- END GENERATED -->

## HTTPS by default

A config that writes no listeners is served over HTTPS on 443, with certificates obtained with
[ACME](#acme) for the host names its routes match, and over HTTP on 80, which redirects to HTTPS
(308) and answers ACME's HTTP-01 challenge. A listener written with an empty `tls` gets the
certificates of the routes it serves. `auto_https` turns it off, turns the redirects off, or moves
the ports. Names that no public CA certifies (`localhost`, IP addresses, `*.internal`, wildcards)
get none. The [HTTPS guide](../guides/https.md) has more.

```fit
auto_https { disable_redirects true; https_port 8443 }
route { match { host example.com }; handler respond { body hello } }
```

### `auto_https`

<!-- BEGIN GENERATED: auto_https -->
<a id="cfg-auto-https"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `disable` | boolean |  | Turn HTTPS by default off: no listeners are made for a config that writes none, and an empty tls gets no certificates. |
| `disable_redirects` | boolean |  | Make no listener in the clear to redirect to HTTPS. ACME's HTTP-01 challenge is then answered by none, and certificates come through TLS-ALPN-01. |
| `http_port` | integer, 0 to 65535 | `80` | The port of the listener in the clear that redirects to HTTPS. 80 when left out or 0. |
| `https_port` | integer, 0 to 65535 | `443` | The port of the HTTPS listener, and the one redirects name when it is not 443. 443 when left out or 0. |
<!-- END GENERATED -->

## Metrics

Counts and times requests by listener and route, for the Admin API's `/metrics` in Prometheus's
text format, which serves the rest of akit's metrics without it (upstreams, certificates,
connections, reloads, akio's engine). It costs every request a little, so it is off unless written,
and needs `admin`. It has no fields: `{}` turns it on.

```fit
admin {}
metrics {}
listener web :8080
route { handler respond }
```

## ACME

How certificates are obtained and renewed with ACME, for HTTPS by default and for the names a
listener's `tls.acme` lists: the CA's directory (Let's Encrypt's by default), the account's email,
where accounts and certificates are kept (a directory, or Redis, etcd or Consul for instances on
several hosts, `shared_storage`), the challenges answered (HTTP-01 and TLS-ALPN-01), and
`on_demand`, which says whom to ask before a certificate is obtained during a handshake. A
certificate is renewed by its lifetime or by the CA's renewal information (ARI), and its OCSP
response stapled. Read when akit starts; obtaining, renewing and the handshakes that wait for a
certificate never hold an I/O thread.

```fit
acme {
	email ops@example.com
	directory https://acme-staging-v02.api.letsencrypt.org/directory
	storage acme
	on_demand { ask http://localhost:5555/allowed }
}

listener https :443 { tls { on_demand true } }

route { handler respond { body hello } }
```

### `acme`

<!-- BEGIN GENERATED: acme -->
<a id="cfg-acme"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `ca_file` | string |  | A PEM file of the certificates the directory's is checked against, in place of the system's roots, for a CA of one's own. |
| `challenges` | list of string: `http-01`, `tls-alpn-01` | `["http-01", "tls-alpn-01"]` | The challenges answered, in the order tried: http-01, which the CA checks on port 80 at the name, answered by any listener of akit's in the clear, and tls-alpn-01, which it checks on port 443, answered by the TLS listener that lists the name. A failed attempt is tried again with the next. Both, http-01 first, when left out. |
| `directory` | string | `"https://acme-v02.api.letsencrypt.org/directory"` | The URL of the CA's ACME directory: Let's Encrypt's when left out, or its staging CA, https://acme-staging-v02.api.letsencrypt.org/directory, for tests, or ZeroSSL's, https://acme.zerossl.com/v2/DV90, which needs external_account_binding. Another CA of one's own is any directory URL. |
| `email` | string |  | The address the CA may write to about the account's certificates; none when left out. |
| `external_account_binding` | [object](#cfg-acme-external-account-binding) |  | How the CA knows the account is the person's own, for a CA that asks for it at registration, as ZeroSSL does: the key identifier and HMAC key its account page gives. Both, or neither; Let's Encrypt needs none. |
| `max_concurrent` | integer, 0 or more | `2` | How many certificates are obtained at once; the rest wait their turn. 2 when left out or 0. |
| `on_demand` | [object](#cfg-acme-on-demand) |  | How certificates are obtained during handshakes, for listeners whose tls sets on_demand: whom to ask whether a name may have one, and how fast and how many. |
| `request_timeout` | duration | `"30s"` | How long each request to the CA may take. 30s when left out. |
| `shared_storage` | [object](#cfg-acme-shared-storage) |  | Keep accounts, keys and certificates in Redis, etcd or Consul instead of a directory, for instances of akit on several hosts: one instance obtains a certificate, holding a lock there, and the others take it from there; each challenge's answer is kept there too, so that whichever instance the CA reaches answers it. Not with storage. |
| `storage` | string |  | The directory accounts, keys and certificates are kept in, which instances of akit may share. $XDG_DATA_HOME/akit, or ~/.local/share/akit, when left out. **akit:** akit's own directory, not fit's: the two do not share accounts or certificates unless `storage` names one. |
| `timeout` | duration | `"10m"` | How long obtaining one certificate may take, challenges included, before it is given up and tried again later. 10m when left out. |
<!-- END GENERATED -->

### `acme.external_account_binding`

<!-- BEGIN GENERATED: acme.external_account_binding -->
<a id="cfg-acme-external-account-binding"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `hmac_key` | string | required | The HMAC key the CA gives for kid, as ZeroSSL's EAB HMAC key, base64url as it is written; a secret, which akit decodes and signs the account's registration with. |
| `kid` | string | required | The key identifier the CA gives, as ZeroSSL's EAB KID. |
<!-- END GENERATED -->

### `acme.on_demand`

<!-- BEGIN GENERATED: acme.on_demand -->
<a id="cfg-acme-on-demand"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `ask` | string | required | A URL akit asks, with the name in the query as domain=<name>, whether a name may have a certificate: an answer of 2xx allows it, and any other refuses it. Refusals are remembered for a minute. At most 8 asks are under way at once, and 5 a second on average, 20 at once, however they are answered; a handshake past them fails without asking. |
| `idle_timeout` | duration | `"168h"` | How long a name taken on demand is kept, and renewed, with no handshake asking for it; then it is dropped and no longer counts against max_names, and its certificate stays in the storage for the next handshake that asks for it, which the ask URL must allow again. 168h, a week, when left out. |
| `interval` | duration | `"1m"` | The interval rate counts over. 1m when left out. |
| `max_names` | integer, 0 or more | `1000` | How many names may have certificates obtained on demand, in all; past it, a handshake for another fails. 1000 when left out or 0. |
| `rate` | integer, 0 or more | `10` | How many certificates may be obtained every interval; a handshake past it fails. 10 when left out or 0. |
| `timeout` | duration | `"10s"` | How long a handshake waits for its name's certificate, as long as akio's handshake timeout by default. 10s when left out. |
<!-- END GENERATED -->

### `acme.shared_storage`

One of `redis`, `etcd` and `consul`. One instance obtains a certificate, holding a leased lock in
the store, and the others take it from there; each challenge's answer is kept there too, so that
whichever instance the CA reaches answers it.

```fit
acme {
	email ops@example.com
	shared_storage {
		redis { address redis:6379 }
	}
}

route { match { host example.com }; handler respond { body hello } }
```

<!-- BEGIN GENERATED: acme.shared_storage -->
<a id="cfg-acme-shared-storage"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `consul` | [object](#cfg-acme-shared-storage-consul) |  | Keep them in Consul's KV store, with locks held by sessions. |
| `etcd` | [object](#cfg-acme-shared-storage-etcd) |  | Keep them in etcd, through its v3 JSON gateway, with locks held by leases. |
| `lock_ttl` | duration | `"30s"` | How long a lock outlives an instance that stopped holding it without giving it back; its holder renews it every third of that. At least 10s; 30s when left out. |
| `prefix` | string | `"akit/"` | What the keys kept start with, as akit/certificates/<CA>/<name>.pem; instances that share certificates share it. akit/ when left out. **akit:** fit's default is `fit/`, renamed (decision 037). |
| `redis` | [object](#cfg-acme-shared-storage-redis) |  | Keep them in Redis, a standalone server or a primary (not Redis Cluster), with locks of SET NX and an expiry. |
| `request_timeout` | duration | `"10s"` | How long each request to the store may take, connecting included. 10s when left out. |
<!-- END GENERATED -->

### `acme.shared_storage.redis`

<!-- BEGIN GENERATED: acme.shared_storage.redis -->
<a id="cfg-acme-shared-storage-redis"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `address` | string | `"127.0.0.1:6379"` | The server's host and port. 127.0.0.1:6379 when left out. |
| `ca_file` | string |  | A PEM file with the CAs the server's certificate is verified with, over TLS; the system's when left out. |
| `cert_file` | string |  | A PEM file with the client certificate sent over TLS; with key_file. |
| `db` | integer, 0 or more |  | The database selected. 0 when left out. |
| `key_file` | string |  | A PEM file with cert_file's private key. |
| `password_file` | string |  | A file holding the password to authenticate with, read at each connection; none when left out. |
| `tls` | boolean |  | Connect over TLS. |
| `username` | string |  | The ACL user to authenticate as, with password_file; the default user when left out. |
<!-- END GENERATED -->

### `acme.shared_storage.etcd`

<!-- BEGIN GENERATED: acme.shared_storage.etcd -->
<a id="cfg-acme-shared-storage-etcd"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `ca_file` | string |  | A PEM file with the CAs etcd's certificate is verified with, over https; the system's when left out. |
| `cert_file` | string |  | A PEM file with the client certificate sent over https; with key_file. |
| `endpoints` | list of string | `["http://127.0.0.1:2379"]` | Where etcd's client API is: http:// or https:// and a host and port, for each member to try, in turn when one fails. http://127.0.0.1:2379 when left out. |
| `key_file` | string |  | A PEM file with cert_file's private key. |
| `password_file` | string |  | A file holding username's password, read each time akit authenticates. |
| `username` | string |  | The user to authenticate as, with password_file, when etcd's authentication is on; none when left out. |
<!-- END GENERATED -->

### `acme.shared_storage.consul`

<!-- BEGIN GENERATED: acme.shared_storage.consul -->
<a id="cfg-acme-shared-storage-consul"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `ca_file` | string |  | A PEM file with the CAs Consul's certificate is verified with, over https; the system's when left out. |
| `cert_file` | string |  | A PEM file with the client certificate sent over https; with key_file. |
| `datacenter` | string |  | The datacenter whose KV store is used; the agent's when left out. |
| `endpoint` | string | `"http://127.0.0.1:8500"` | Where Consul's HTTP API is, as of the local agent: http:// or https:// and a host and port. http://127.0.0.1:8500 when left out. |
| `key_file` | string |  | A PEM file with cert_file's private key. |
| `token_file` | string |  | A file holding the ACL token to send, read when akit starts; none when left out. The token needs to read and write the keys under prefix and to make sessions. |
<!-- END GENERATED -->

## Providers

Providers add listeners, routes, upstreams and services from outside the config, following them as
they change: Docker containers' labels, a Consul catalog's tags, keys in Consul's KV store or etcd,
and a Kubernetes cluster's Gateway API resources and Ingresses. What the config writes wins over
every provider, and a provider over those after it; the Admin API's `/config/effective` shows the
result and where each part came from. Each provider's part is applied as a version of its own. Read
when akit starts.

```fit
listener web :80

provider { docker { endpoint unix:///var/run/docker.sock } }
provider kv { etcd { endpoints http://etcd:2379; prefix akit/ } }
```

### `providers[]`

<!-- BEGIN GENERATED: providers[] -->
<a id="cfg-providers"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `consul` | [object](#cfg-providers-consul) |  | Routes, upstreams and services from the tags of the services in a Consul catalog, sending to their instances whose health checks pass. |
| `consul_kv` | [object](#cfg-providers-consul-kv) |  | Listeners, routes, upstreams and services from the keys under a prefix in Consul's KV store, each holding a JSON object of them. |
| `docker` | [object](#cfg-providers-docker) |  | Routes, upstreams and services from the labels of running Docker containers. |
| `etcd` | [object](#cfg-providers-etcd) |  | Listeners, routes, upstreams and services from the keys under a prefix in etcd, each holding a JSON object of them. |
| `kubernetes` | [object](#cfg-providers-kubernetes) |  | Listeners, routes, services and upstreams from a Kubernetes cluster's Gateway API resources: the Gateways of the GatewayClasses whose controllerName is akit's, and their HTTPRoutes, GRPCRoutes, TLSRoutes, TCPRoutes and UDPRoutes, whose status akit writes back. |
| `name` | string |  | The name the provider goes by in the Admin API's /config/effective and in logs: lower-case letters, digits, '_', '.' and '-', unique among the providers. Its kind, as docker, when left out. |
<!-- END GENERATED -->

### `providers[].docker`

<!-- BEGIN GENERATED: providers[].docker -->
<a id="cfg-providers-docker"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `endpoint` | string | `"unix:///var/run/docker.sock"` | Where the Docker daemon's API is: unix:// and a socket's path, or tcp:// and a host and port, as of a socket proxy, in plain HTTP. unix:///var/run/docker.sock when left out. |
| `expose_all` | boolean |  | Take every running container with routes or services in its labels; only those labelled <label_prefix>.enable=true when left out or false. A container labelled <label_prefix>.enable=false is never taken. |
| `label_prefix` | string | `"akit"` | What the labels read start with, as in akit.routes.web.host. akit when left out. **akit:** fit's default is `fit`, renamed (decision 037). |
| `max_containers` | integer, 0 or more | `1000` | The most containers taken; past it, the rest, by name, are left out and reported. 1000 when left out or 0. |
| `network` | string |  | The Docker network whose address of a container's is used, when the container is on several and has no <label_prefix>.network label; the first by name when left out. |
| `refresh_interval` | duration | `"30s"` | How often the containers are listed again whether or not an event came, in case one was missed. 30s when left out. |
| `request_timeout` | duration | `"10s"` | How long listing the containers may take, connecting included. 10s when left out. |
| `use_published_ports` | boolean |  | Send to the port a container's port is published on, on the host, rather than to the container's own address: for a akit outside Docker that cannot reach containers' addresses, as on Docker Desktop. |
<!-- END GENERATED -->

### `providers[].consul`

<!-- BEGIN GENERATED: providers[].consul -->
<a id="cfg-providers-consul"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `ca_file` | string |  | A PEM file with the CAs Consul's certificate is verified with, over https; the system's when left out. |
| `cert_file` | string |  | A PEM file with the client certificate sent over https, as Consul's verify_incoming asks for; with key_file. |
| `datacenter` | string |  | The datacenter whose catalog is read; the agent's when left out. |
| `endpoint` | string | `"http://127.0.0.1:8500"` | Where Consul's HTTP API is, as of the local agent: http:// or https:// and a host and port. http://127.0.0.1:8500 when left out. |
| `expose_all` | boolean |  | Take every service in the catalog; only those tagged <tag_prefix>.enable=true when left out or false. An instance tagged <tag_prefix>.enable=false is never taken. |
| `key_file` | string |  | A PEM file with cert_file's private key. |
| `max_services` | integer, 0 or more | `1000` | The most services taken; past it, the rest, by name, are left out and reported. 1000 when left out or 0. |
| `refresh_interval` | duration | `"30s"` | How often the catalog is read again whether or not it changed. 30s when left out. |
| `request_timeout` | duration | `"10s"` | How long each request to Consul may take, connecting included, beyond the five minutes a blocking query waits for a change. 10s when left out. |
| `tag_prefix` | string | `"akit"` | What the tags read start with, as in akit.routes.web.host=example.com; tags without '=' are passed over. Besides the routes, services and upstream settings a Docker container's labels may set, <tag_prefix>.name names the upstream, the service's name when left out. akit when left out. **akit:** fit's default is `fit`, renamed (decision 037). |
| `token_file` | string |  | A file holding the ACL token to send, read each time a watch starts; none when left out. The token needs to read the services and nodes served. |
<!-- END GENERATED -->

### `providers[].consul_kv`

<!-- BEGIN GENERATED: providers[].consul_kv -->
<a id="cfg-providers-consul-kv"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `ca_file` | string |  | A PEM file with the CAs Consul's certificate is verified with, over https; the system's when left out. |
| `cert_file` | string |  | A PEM file with the client certificate sent over https, as Consul's verify_incoming asks for; with key_file. |
| `datacenter` | string |  | The datacenter whose KV store is read; the agent's when left out. |
| `endpoint` | string | `"http://127.0.0.1:8500"` | Where Consul's HTTP API is, as of the local agent: http:// or https:// and a host and port. http://127.0.0.1:8500 when left out. |
| `key_file` | string |  | A PEM file with cert_file's private key. |
| `max_keys` | integer, 0 or more | `1000` | The most keys taken; past it, the rest, by key, are left out and reported. 1000 when left out or 0. |
| `prefix` | string | `"akit/"` | The keys read are those starting with it. Each holds a JSON object of listeners, routes, upstreams and services, as a config holds them; keys ending in '/' and empty ones are passed over, and a key whose value is not such an object is left out and reported. akit/ when left out. **akit:** fit's default is `fit/`, renamed (decision 037). |
| `refresh_interval` | duration | `"30s"` | How often what the keys provide is sent again whether or not it changed, so that a part refused because of the rest of the config is tried again. 30s when left out. |
| `request_timeout` | duration | `"10s"` | How long each request to Consul may take, connecting included, beyond the five minutes a blocking query waits for a change. 10s when left out. |
| `token_file` | string |  | A file holding the ACL token to send, read each time a watch starts; none when left out. The token needs to read the keys under prefix. |
<!-- END GENERATED -->

### `providers[].etcd`

<!-- BEGIN GENERATED: providers[].etcd -->
<a id="cfg-providers-etcd"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `ca_file` | string |  | A PEM file with the CAs etcd's certificate is verified with, over https; the system's when left out. |
| `cert_file` | string |  | A PEM file with the client certificate sent over https, as etcd's client-cert-auth asks for; with key_file. |
| `endpoints` | list of string | `["http://127.0.0.1:2379"]` | Where etcd's client API is: http:// or https:// and a host and port, for each member to try, in turn when one fails. http://127.0.0.1:2379 when left out. |
| `key_file` | string |  | A PEM file with cert_file's private key. |
| `max_keys` | integer, 0 or more | `1000` | The most keys taken; past it, the rest, by key, are left out and reported. 1000 when left out or 0. |
| `password_file` | string |  | A file holding username's password, read each time a watch starts. |
| `prefix` | string | `"akit/"` | The keys read are those starting with it. Each holds a JSON object of listeners, routes, upstreams and services, as a config holds them; keys ending in '/' and empty ones are passed over, and a key whose value is not such an object is left out and reported. akit/ when left out. **akit:** fit's default is `fit/`, renamed (decision 037). |
| `refresh_interval` | duration | `"30s"` | How often the keys are read again whether or not a watch event came. 30s when left out. |
| `request_timeout` | duration | `"10s"` | How long each request to etcd may take, connecting included, and a watch to start; a watch then lasts until it fails. 10s when left out. |
| `username` | string |  | The user to authenticate as, with password_file, when etcd's authentication is on; none when left out. |
<!-- END GENERATED -->

### `providers[].kubernetes`

The Gateway API's Gateways of akit's GatewayClasses, with their HTTPRoutes, GRPCRoutes, TLSRoutes,
TCPRoutes and UDPRoutes, and the Ingresses of akit's IngressClasses, listed and watched, and served
to their Services' ready endpoints; the Gateway API's statuses are written back.

```fit
provider k8s {
	kubernetes {
		namespaces default
		ingress { http_port 8080; https_port 8443 }
	}
}
```

<!-- BEGIN GENERATED: providers[].kubernetes -->
<a id="cfg-providers-kubernetes"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `addresses` | list of string |  | The addresses where clients reach akit's Gateways, IP addresses or host names, written into each one's status.addresses, as clients of the Gateway API and its conformance tests read them. None are written when left out, and those there are kept. |
| `allow_external_name_services` | boolean |  | Send requests to the backends of ExternalName Services, to the host name each names, refusing one that is loopback, link-local (169.254.169.254, the metadata service of most clouds, among them), unspecified or multicast, by address or by the address the name resolves to, or the host's own: whoever may create a Service could otherwise point a route at akit's Admin API or the cloud's metadata service. Off when left out: a backend that is an ExternalName Service is not resolved, and its route says so in its status. |
| `backends` | string: `endpoints`, `cluster_ip` | `"endpoints"` | Where requests to a Service go: endpoints, to its ready endpoints from its EndpointSlices, balanced by akit; or cluster_ip, to its cluster IP, balanced by the cluster. endpoints when left out. |
| `certificates_dir` | string |  | The directory the certificates of HTTPS listeners are written to, from the Secrets they name, for akit's TLS to load: each Secret's chain and key in one file only akit's user may read, named for the Secret and a hash of its contents. Files of that form that are no longer named are removed. A directory of akit's own in the system's temporary directory, removed when akit stops, when left out. |
| `context` | string |  | The kubeconfig's context to use; its current-context when left out. |
| `controller_name` | string | `"lesismal.github.io/akit"` | The controllerName of the GatewayClasses whose Gateways akit serves. lesismal.github.io/akit when left out. **akit:** fit's default is `lesismal.github.io/fit`, renamed (decision 037). |
| `ingress` | [object](#cfg-providers-kubernetes-ingress) |  | Serve Ingresses too: those whose ingressClassName, or kubernetes.io/ingress.class annotation, names an IngressClass whose controller is controller_name, and those naming none when such a class is the default. Their rules are served on http_port, and on https_port for the hosts of their tls, with the certificates of its Secrets. akit's account then needs to list and watch Ingresses and IngressClasses. No Ingresses when left out. |
| `kubeconfig` | string |  | A kubeconfig file to reach the cluster with: its server, CA, client certificate, token or token file. When left out, the pod's service account, inside the cluster, or else $KUBECONFIG or ~/.kube/config. Exec and auth-provider plugins are not supported. |
| `listen_host` | string |  | The IP address Gateway listeners are bound on, each on its port; every address when left out. |
| `max_objects` | integer, 0 or more | `10000` | The most objects of each kind kept: past it, the rest are left out and reported. 10000 when left out or 0. |
| `namespaces` | list of string |  | The namespaces whose Gateways and routes are served; every namespace when left out. Resources are watched across the cluster either way, so akit's account needs to list and watch them cluster-wide, Secrets of type kubernetes.io/tls among them, and to patch the status of GatewayClasses, Gateways and routes. |
| `request_timeout` | duration | `"10s"` | How long each request to the API server may take, but watches, which last five minutes each. 10s when left out. |
<!-- END GENERATED -->

### `providers[].kubernetes.ingress`

<!-- BEGIN GENERATED: providers[].kubernetes.ingress -->
<a id="cfg-providers-kubernetes-ingress"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `http_port` | integer | `80` | The port Ingresses' rules are served on over HTTP. 80 when left out or 0. |
| `https_port` | integer | `443` | The port the hosts of Ingresses' tls are served on over HTTPS. 443 when left out or 0. |
<!-- END GENERATED -->

## Tunnel

`tunnel` holds fit's tunnel roles ([fit's guide](https://github.com/lesismal/fit/blob/main/docs/tunnel.md)):
a hub (`tunnel.hub`) that nodes and proxies link out to, a node (`tunnel.node`) beside the TCP
services it reaches and the only addresses it connects to, and a proxy (`tunnel.proxy`) that
listens on a local address per forward and tunnels each connection through a hub to a node's
service. A process runs every role its config sets, with the gateway's routes or without any.
Links go over `tls://`, `wss://` or `quic://`, the hub's certificate checked by `pin` or
`ca_file`; `tcp://` and `ws://` only on loopback or with `body_password`. Nodes and proxies
register with a token the hub issued, `akitt1.<id>.<secret>` (I99), or, deprecated, the hub's
shared `password`. akit reads and checks the roles as fit does (I98); `akit run` runs them
(I100–I103b), a hub's `console_socket` and a proxy's `web_proxies` speaking fit's sealed WebSocket,
and refuses the roles' `console`, their pages, until I109 serves them (the hub's `console_socket`,
which carries them, with it).

```fit
tunnel {
	hub {
		name hub
		body_password a-body-password
		listeners { protocol tls; address :7000 }
	}
}
```

### `tunnel`

<!-- BEGIN GENERATED: tunnel -->
<a id="cfg-tunnel"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `hub` | [object](#cfg-tunnel-hub) |  | Run a hub: nodes and proxies link to it, and it joins a proxy's tunnels to a node's. |
| `node` | [object](#cfg-tunnel-node) |  | Run a node: it links to hubs and opens the tunnels they ask for to the services it exposes. |
| `proxy` | [object](#cfg-tunnel-proxy) |  | Run a proxy: local ports and web proxies forwarded through a hub to the services of a node. |
<!-- END GENERATED -->

### `tunnel.hub`

<!-- BEGIN GENERATED: tunnel.hub -->
<a id="cfg-tunnel-hub"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `access` | [object](#cfg-tunnel-hub-access) |  | The client addresses the hub's listeners and its console_socket take, deciding before the global access: a connection it refuses is closed as soon as it is accepted, and the datagrams a quic or kcp listener gets from an address it refuses are dropped. A change applies to the connections that open from then on, without listening anew; those already open stay. Its console's pages take console.access. |
| `allow_proxy_services` | boolean |  | Let registered proxies set nodes' services through the hub, as a proxy's pages do; a node takes them only with its allow_hub_services. Every proxy that has the password could then do it. Off when left out: only the hub's own pages ask nodes to change their services. |
| `body_password` | string |  | When set, the body of every frame on the links is encrypted with AES-256-GCM, and nodes and proxies need the same one: each frame is authenticated, so a tcp, ws, h2c or kcp listener on an address that is not a loopback one is allowed only with it. A link registered with a token derives its keys from the token and this, by HKDF; one with the password, from the password's PBKDF2. It applies to the links that open after it changes. |
| `call_timeout` | duration | `"15s"` | How long a node may take to answer the hub: to open a tunnel, or to list or set its services. 15s when left out. |
| `console` | [object](#cfg-tunnel-hub-console) |  | The hub's web pages; none when left out. **akit:** `akit run` refuses it until I109 serves the roles' pages; `akit validate` checks it. With it, the hub's `console_socket`, which carries the pages. |
| `console_socket` | [object](#cfg-tunnel-hub-console-socket) |  | An encrypted WebSocket that carries the hub's console pages to the web_proxies of proxies that cannot reach them otherwise. Needs console. None when left out. **akit:** fit's sealed WebSocket byte for byte (I103b): fit's proxies' web proxies reach akit's hub, and akit's fit's. It dials the hub's `console.address`, which `akit run` refuses until I109 serves the pages there. A WebSocket refused or failed gets a close frame where fit aborts it (akio API request A238). |
| `listeners` | list of [object](#cfg-tunnel-hub-listeners) |  | Where nodes and proxies link to the hub, each over its protocol. A tcp, ws, h2c or kcp listener on an address that is not a loopback one needs body_password: use tls, wss, h2 or quic there. None when left out: the console's pages add them. |
| `max_links` | integer, 0 or more | `1024` | The most links the hub keeps open at once, registered or not; one past it is closed as soon as it opens. 1024 when left out or 0. |
| `max_links_per_peer` | integer, 0 or more | `128` | The most links one node or proxy may register, from however many processes of the same name. 128 when left out or 0. |
| `max_peers` | integer, 0 or more | `1024` | The most nodes and proxies registered at once. 1024 when left out or 0. |
| `max_tunnels` | integer, 0 or more | `16384` | The most tunnels the hub passes at once; a proxy's request for one more is refused. 16384 when left out or 0. |
| `max_unregistered` | integer, 0 or more | `256` | The most links open at once that have not registered yet, which anyone who reaches a listener can open; one past it is closed as soon as it opens, so that they cannot take every link from the nodes and proxies that register. 256 when left out or 0. |
| `max_unregistered_per_ip` | integer, 0 or more | `32` | The most links from one IP address open at once that have not registered yet; one past it is closed as soon as it opens, and its node or proxy links again after its retry_interval. 32 when left out or 0. |
| `name` | string |  | The name the hub tells the nodes and proxies that register. The host's name when left out. |
| `password` | string |  | The password every node and proxy may register with, which they prove they know without sending it: deprecated for tokens, which give each member a credential of its own. Still taken in this release, with a warning on the pages while a member uses it; refused in the next. Without it, only tokens register. |
| `quic` | [object](#cfg-tunnel-hub-quic) |  | The hub's certificate, which its tls, wss, h2 and quic listeners present unless they have cert_file, and the connections of the quic listeners. The hub makes a self-signed certificate and writes it here when a listener needs one and none is set. |
| `register_timeout` | duration | `"10s"` | How long a link may take to register once it is open; it is closed past it. 10s when left out. |
| `tokens` | list of [object](#cfg-tunnel-hub-tokens) |  | The tokens the hub issued, which nodes and proxies register with in place of the password: each its own credential, kept as a hash, with an optional expiry. The hub's pages, its Admin API module and akit token make, list, change and revoke them; not written by hand. |
<!-- END GENERATED -->

### `tunnel.hub.listeners[]`

<!-- BEGIN GENERATED: tunnel.hub.listeners[] -->
<a id="cfg-tunnel-hub-listeners"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `address` | string | required | The host and port it listens on, as in ":7000"; an empty host is every address. |
| `protocol` | string: `tcp`, `tls`, `ws`, `wss`, `quic`, `kcp`, `h2`, `h2c` | required | The protocol: tls, TCP over TLS; wss, a WebSocket over TLS, for networks that let only HTTPS through; h2, an HTTP/2 connection over TLS, whose stream carries the link, for networks that let HTTP/2 through; quic, over UDP; kcp, KCP over UDP, wire compatible with kcp-go and kcptun, for networks that drop or delay TCP or that shape it badly; or tcp, ws, h2c (HTTP/2 in the clear, for a proxy in front of the hub that does not terminate TLS) and kcp in the clear, which only a loopback address, or a hub with body_password, may take. |
| `cert_file` | string |  | A tls, wss, quic or h2 listener's certificate: a PEM file with it, followed by any intermediates, for nodes and proxies that check it with ca_file or the system's roots; with key_file. Read when the hub's member is applied, and again when it changes on disk (akit run -watch-certs). The hub's own certificate, in quic and h2, when left out. |
| `key_file` | string |  | The PEM private key of cert_file. |
| `path` | string | `"/tunnel"` | A ws, wss, h2 or h2c listener's path. /tunnel when left out. |
<!-- END GENERATED -->

### `tunnel.hub.console_socket`

<!-- BEGIN GENERATED: tunnel.hub.console_socket -->
<a id="cfg-tunnel-hub-console-socket"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `address` | string | required | The host and port the WebSocket listens on; it answers on any path. |
| `max_conns` | integer, 0 or more | `32` | The most WebSockets open at once; one past it is closed as soon as it opens. A WebSocket that has not proven the password, with a message it seals, is closed after 10s, and one IP address may have a quarter of them open that have not. 32 when left out or 0. |
| `password` | string |  | The password the WebSocket's messages are encrypted with, which a proxy's web_proxy needs. The hub's password when left out. |
<!-- END GENERATED -->

### `tunnel.hub.quic`

<!-- BEGIN GENERATED: tunnel.hub.quic -->
<a id="cfg-tunnel-hub-quic"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `cert` | string |  | The PEM certificate the tls, wss, h2 and quic listeners without cert_file present, which nodes and proxies pin by its SHA-256 fingerprint; with key. When a listener needs one and none is set, the hub makes a self-signed one and keeps it: here, with admin.store, or else in a file beside the config, 0600, as akit.tunnel.hub.pem beside akit.json; so that it outlives a restart, and the pins of it stay good. |
| `handshake_timeout` | duration | `"10s"` | How long a QUIC handshake may take. 10s when left out. |
| `idle_timeout` | duration | `"30s"` | How long a QUIC connection may hear nothing from its peer before it is closed. 30s when left out. |
| `keep_alive` | duration | `"10s"` | How often a quiet QUIC connection is pinged, so that it neither idles out nor loses its NAT mapping. 10s when left out. |
| `key` | string |  | The PEM private key of cert. |
| `max_handshakes` | integer, 0 or more | `64` | The most QUIC handshakes under way at once; a new connection past it is dropped, and its proxy tries again. Past half of them, a client proves its address with a Retry first, so that Initials from forged addresses hold at most half. 64 when left out or 0. |
<!-- END GENERATED -->

### `tunnel.hub.tokens[]`

<!-- BEGIN GENERATED: tunnel.hub.tokens[] -->
<a id="cfg-tunnel-hub-tokens"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `hash` | string | required | The SHA-256 of the key the token's secret derives, in hex: what the listener checks a link's proof with, which cannot be used to link. The token itself is not kept. |
| `id` | string | required | The token's ID, 16 hex digits, the part of the token before its secret; unique among the listener's. |
| `name` | string | required | What the token is for, as the pages list it: 1 to 64 characters. |
| `created_at` | integer, 0 or more |  | When the token was made, in seconds since 1970. |
| `expires_at` | integer, 0 or more |  | When the token expires, in seconds since 1970: it is refused from then on, and the links it holds are closed. Never when left out or 0. |
| `members` | list of string |  | The members that first linked with the token, which no other token may link as: a tunnel's node/<name> or proxy/<name>, an LLM role's ID. Written by the listener; revoking the token frees them. |
| `note` | string |  | Anything else about the token, for the pages; up to 1024 bytes. |
<!-- END GENERATED -->

### `tunnel.hub.access`

<!-- BEGIN GENERATED: tunnel.hub.access -->
<a id="cfg-tunnel-hub-access"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `allow` | list of string |  | IP addresses and CIDR prefixes served, as "10.0.0.0/8" or "2001:db8::/32": with any entry here or in allow_files, every address neither holds is refused, unless deny refuses it first. |
| `allow_files` | list of string |  | Files of more allow entries, one on each line, each line told apart by its content: an address or prefix, with what follows # or ; left out, as the lists published for firewalls are written; a range, first-last; an eMule ipfilter.dat line, first - last , level , name, where a level above 127 is not listed; or a PeerGuardian .p2p line, name:first-last. IPv4 addresses of ranges may have leading zeros. Blank lines and lines that begin with #, ; or // are left out; any other line is an error. Read when the config is applied, and applied again when one changes; each at most 64 MiB. |
| `deny` | list of string |  | IP addresses and CIDR prefixes refused, whatever allow holds. |
| `deny_files` | list of string |  | Files of more deny entries, written as allow_files. |
<!-- END GENERATED -->

### `tunnel.hub.console`

<!-- BEGIN GENERATED: tunnel.hub.console -->
<a id="cfg-tunnel-hub-console"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `address` | string | required | The host and port the pages listen on. A host that is not a loopback address needs cert_file and key_file, so that passwords never cross a network in the clear. |
| `users` | list of [object](#cfg-tunnel-hub-console-users) | required | Who may log in: at least one user. |
| `access` | [object](#cfg-tunnel-hub-console-access) |  | The client addresses the pages serve, deciding before the global access, which applies to the pages too: a connection either refuses is closed as soon as it is accepted. It follows every config applied, without restarting the pages. Set allow to "127.0.0.1" (and "::1") to keep local access whatever the global access says. Every address is served, unless the global access says otherwise, when left out. |
| `cert_file` | string |  | A PEM file with the pages' certificate, followed by any intermediates; with key_file, the pages are served over TLS. |
| `key_file` | string |  | A PEM file with the certificate's private key. |
| `max_conns` | integer, 0 or more | `32` | The most connections the pages keep open at once, a quarter of them kept for those with a login. When they are taken, a new connection closes the oldest of those without one, of the client holding the most, and is closed as it is accepted only when every one has a login; one past a client's share, a quarter of them, is closed too, but for loopback clients. 32 when left out or 0. |
| `max_sessions` | integer, 0 or more | `64` | The most logins kept at once; one more ends the oldest. 64 when left out or 0. |
| `mptcp` | boolean |  | **Not supported yet**: refused by name. Listen the pages with Multipath TCP where the kernel offers it (Linux 5.6+, net.mptcp.enabled), falling back to plain TCP where it does not. Off by default. |
| `session_lifetime` | duration | `"12h"` | How long a login lasts at most, however busy. 12h when left out. |
| `session_timeout` | duration | `"30m"` | How long a login lasts without a request. 30m when left out. |
<!-- END GENERATED -->

### `tunnel.hub.console.users[]`

<!-- BEGIN GENERATED: tunnel.hub.console.users[] -->
<a id="cfg-tunnel-hub-console-users"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `password_hash` | string | required | The bcrypt hash of the user's password, as akit hash-password makes it. |
| `username` | string | required | The user's name. |
<!-- END GENERATED -->

### `tunnel.hub.console.access`

<!-- BEGIN GENERATED: tunnel.hub.console.access -->
<a id="cfg-tunnel-hub-console-access"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `allow` | list of string |  | IP addresses and CIDR prefixes served, as "10.0.0.0/8" or "2001:db8::/32": with any entry here or in allow_files, every address neither holds is refused, unless deny refuses it first. |
| `allow_files` | list of string |  | Files of more allow entries, one on each line, each line told apart by its content: an address or prefix, with what follows # or ; left out, as the lists published for firewalls are written; a range, first-last; an eMule ipfilter.dat line, first - last , level , name, where a level above 127 is not listed; or a PeerGuardian .p2p line, name:first-last. IPv4 addresses of ranges may have leading zeros. Blank lines and lines that begin with #, ; or // are left out; any other line is an error. Read when the config is applied, and applied again when one changes; each at most 64 MiB. |
| `deny` | list of string |  | IP addresses and CIDR prefixes refused, whatever allow holds. |
| `deny_files` | list of string |  | Files of more deny entries, written as allow_files. |
<!-- END GENERATED -->

### `tunnel.node`

<!-- BEGIN GENERATED: tunnel.node -->
<a id="cfg-tunnel-node"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `allow_hub_services` | boolean |  | Let the hubs the node registers with set its services, which are the addresses it opens tunnels to, and write them into this member. Off when left out: only this member and the node's own pages set them. |
| `console` | [object](#cfg-tunnel-node-console) |  | The node's web pages; none when left out. **akit:** `akit run` refuses it until I109 serves the roles' pages; `akit validate` checks it. |
| `dial_timeout` | duration | `"5s"` | How long a connect to a service may take; shorter than a hub's call_timeout, so that the hub hears either way. 5s when left out. |
| `hubs` | list of [object](#cfg-tunnel-node-hubs) |  | The hubs the node links to and registers with. None when left out: the console's pages add them. |
| `idle_timeout` | duration | `"2h"` | How long a tunnel may carry nothing either way before it is closed. 2h when left out. |
| `max_tunnels` | integer, 0 or more | `4096` | The most tunnels open at once, over every hub; a hub's request for one more is refused. 4096 when left out or 0. |
| `meta` | map of string |  | Anything else the node tells the hubs, which their pages show. |
| `name` | string |  | The node's name, which proxies name to reach its services. The host's name when left out. |
| `services` | list of [object](#cfg-tunnel-node-services) |  | The services the node reaches, and the only addresses it opens tunnels to. |
<!-- END GENERATED -->

### `tunnel.node.hubs[]`

<!-- BEGIN GENERATED: tunnel.node.hubs[] -->
<a id="cfg-tunnel-node-hubs"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `endpoints` | list of [object](#cfg-tunnel-node-hubs-endpoints) | required | The hub's addresses, in the order each link tries them: it dials the first one not disabled, and the next when that fails. Each endpoint may set links, how many of the uplink's links dial it, so that each protocol carries its own count. |
| `body_password` | string |  | The hub's body_password, when it has one. A tcp://, ws://, h2c:// or kcp:// endpoint whose host is not a loopback one needs it. |
| `ca_file` | string |  | A PEM file of the CAs that sign the hub's certificate, which tls://, wss://, h2:// and quic:// endpoints check it against, its name too, in place of the system's roots. Read at each dial. Not with pin. |
| `call_timeout` | duration | `"10s"` | How long the hub may take to answer a registration or a call. 10s when left out. |
| `dial_timeout` | duration | `"5s"` | How long a link's dial may take. 5s when left out. |
| `name` | string |  | The hub's name here, which forwards and the pages name it by. The first endpoint's address when left out. |
| `password` | string |  | The hub's shared password: deprecated for token, taken by hubs of this release with a warning, and refused by the next. |
| `pin` | string |  | The SHA-256 fingerprint of the hub's certificate, as its pages show it, which tls://, wss://, h2:// and quic:// endpoints check the certificate against, in place of the chain and name checks: for a hub with a self-signed certificate. Without it or ca_file, the certificate is checked against the system's roots. |
| `ping_interval` | duration | `"5s"` | How often the round trip to the hub is measured. 5s when left out. |
| `ping_timeout` | duration | `"5s"` | How long a ping may go unanswered before it counts as lost. 5s when left out. |
| `pool_size` | integer, 0 to 100 | `10` | How many links to the hub carry tunnels, when the endpoints leave their links out: each link dials the first endpoint not disabled and falls back to the next, and each tunnel goes over one link throughout. 10 when left out or 0. Set the endpoints' links instead to give each protocol its own count, not both. |
| `quic_insecure` | boolean |  | Take any QUIC certificate, which lets anyone on the path read and change what the quic links carry: for tests only. Refused for a quic:// endpoint whose host is not a loopback one, unless body_password is set; pin and ca_file override it. |
| `quic_pin` | string |  | Deprecated. Renamed pin; the old name goes in config version 2. |
| `retry_interval` | duration | `"3s"` | How long a link waits after a failed dial, or a lost hub, before it dials again. 3s when left out. |
| `token` | string |  | The token the hub issued for this node or proxy, as fitt1.<id>.<secret>, which its pages, its Admin API module or akit token show once when they make it. Set token or password, not both. **akit:** akit's tokens are `akitt1.<id>.<secret>` (decision 037); a token fit issued (`fitt1.`) is written with akit's prefix, its ID and secret unchanged (decision 038). |
<!-- END GENERATED -->

### `tunnel.node.hubs[].endpoints[]`

<!-- BEGIN GENERATED: tunnel.node.hubs[].endpoints[] -->
<a id="cfg-tunnel-node-hubs-endpoints"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `address` | string | required | The hub's address: tls://host:port for TCP over TLS, wss://host:port/path for a WebSocket over TLS, h2://host:port/path for HTTP/2 over TLS, quic://host:port for QUIC, kcp://host:port for KCP; or, only to a loopback host or with body_password, host:port or tcp://host:port for TCP, ws://host:port/path for a WebSocket, h2c://host:port/path for HTTP/2 and kcp://host:port in the clear. An address has no query, fragment or user ('?', '#', '@'): pin and ca_file say how the hub's certificate is checked. |
| `disabled` | boolean |  | Leave the endpoint out of the dials, keeping it for later. |
| `links` | integer, 0 to 100 |  | How many of the uplink's links dial this endpoint, and so carry its tunnels: the protocol's own count, as in 4 over wss and 2 over kcp. Each of them dials this endpoint first, and falls back to the other endpoints that carry links when it does not answer. When any endpoint sets it, the uplink makes their sum as its pool and does not set pool_size; an endpoint that leaves it out carries none, fallback included. At most 100 together. |
<!-- END GENERATED -->

### `tunnel.node.services[]`

<!-- BEGIN GENERATED: tunnel.node.services[] -->
<a id="cfg-tunnel-node-services"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `address` | string | required | The service's TCP address, host and port. |
| `name` | string | required | The service's name among the node's, which proxies' forwards name. |
| `description` | string |  | What the service is, for the pages. |
<!-- END GENERATED -->

### `tunnel.node.console`

<!-- BEGIN GENERATED: tunnel.node.console -->
<a id="cfg-tunnel-node-console"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `address` | string | required | The host and port the pages listen on. A host that is not a loopback address needs cert_file and key_file, so that passwords never cross a network in the clear. |
| `users` | list of [object](#cfg-tunnel-node-console-users) | required | Who may log in: at least one user. |
| `access` | [object](#cfg-tunnel-node-console-access) |  | The client addresses the pages serve, deciding before the global access, which applies to the pages too: a connection either refuses is closed as soon as it is accepted. It follows every config applied, without restarting the pages. Set allow to "127.0.0.1" (and "::1") to keep local access whatever the global access says. Every address is served, unless the global access says otherwise, when left out. |
| `cert_file` | string |  | A PEM file with the pages' certificate, followed by any intermediates; with key_file, the pages are served over TLS. |
| `key_file` | string |  | A PEM file with the certificate's private key. |
| `max_conns` | integer, 0 or more | `32` | The most connections the pages keep open at once, a quarter of them kept for those with a login. When they are taken, a new connection closes the oldest of those without one, of the client holding the most, and is closed as it is accepted only when every one has a login; one past a client's share, a quarter of them, is closed too, but for loopback clients. 32 when left out or 0. |
| `max_sessions` | integer, 0 or more | `64` | The most logins kept at once; one more ends the oldest. 64 when left out or 0. |
| `mptcp` | boolean |  | **Not supported yet**: refused by name. Listen the pages with Multipath TCP where the kernel offers it (Linux 5.6+, net.mptcp.enabled), falling back to plain TCP where it does not. Off by default. |
| `session_lifetime` | duration | `"12h"` | How long a login lasts at most, however busy. 12h when left out. |
| `session_timeout` | duration | `"30m"` | How long a login lasts without a request. 30m when left out. |
<!-- END GENERATED -->

### `tunnel.node.console.users[]`

<!-- BEGIN GENERATED: tunnel.node.console.users[] -->
<a id="cfg-tunnel-node-console-users"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `password_hash` | string | required | The bcrypt hash of the user's password, as akit hash-password makes it. |
| `username` | string | required | The user's name. |
<!-- END GENERATED -->

### `tunnel.node.console.access`

<!-- BEGIN GENERATED: tunnel.node.console.access -->
<a id="cfg-tunnel-node-console-access"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `allow` | list of string |  | IP addresses and CIDR prefixes served, as "10.0.0.0/8" or "2001:db8::/32": with any entry here or in allow_files, every address neither holds is refused, unless deny refuses it first. |
| `allow_files` | list of string |  | Files of more allow entries, one on each line, each line told apart by its content: an address or prefix, with what follows # or ; left out, as the lists published for firewalls are written; a range, first-last; an eMule ipfilter.dat line, first - last , level , name, where a level above 127 is not listed; or a PeerGuardian .p2p line, name:first-last. IPv4 addresses of ranges may have leading zeros. Blank lines and lines that begin with #, ; or // are left out; any other line is an error. Read when the config is applied, and applied again when one changes; each at most 64 MiB. |
| `deny` | list of string |  | IP addresses and CIDR prefixes refused, whatever allow holds. |
| `deny_files` | list of string |  | Files of more deny entries, written as allow_files. |
<!-- END GENERATED -->

### `tunnel.proxy`

<!-- BEGIN GENERATED: tunnel.proxy -->
<a id="cfg-tunnel-proxy"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `access` | [object](#cfg-tunnel-proxy-access) |  | The client addresses the proxy's forwards and web_proxies take, deciding before the global access: a connection it refuses is closed as soon as it is accepted. A change applies to the connections that open from then on, without listening anew; those already open stay. Its console's pages take console.access. |
| `console` | [object](#cfg-tunnel-proxy-console) |  | The proxy's web pages; none when left out. **akit:** `akit run` refuses it until I109 serves the roles' pages; `akit validate` checks it. |
| `forwards` | list of [object](#cfg-tunnel-proxy-forwards) |  | Local addresses whose connections are tunneled to a node's service. |
| `hubs` | list of [object](#cfg-tunnel-proxy-hubs) |  | The hubs the proxy links to and registers with. None when left out: the console's pages add them. |
| `idle_timeout` | duration | `"2h"` | How long a tunnel may carry nothing either way before it is closed. 2h when left out. |
| `max_tunnels` | integer, 0 or more | `4096` | The most tunnels open at once, over every forward; a connection past it is closed as soon as it is accepted. 4096 when left out or 0. |
| `meta` | map of string |  | Anything else the proxy tells the hubs, which their pages show. |
| `name` | string |  | The proxy's name, which the hubs and nodes show. The host's name when left out. |
| `open_timeout` | duration | `"20s"` | How long the opening of a tunnel may take, through the hub to the node and on to the service. 20s when left out. |
| `web_proxies` | list of [object](#cfg-tunnel-proxy-web-proxies) |  | Local addresses that serve a hub's console pages through its encrypted console_socket. **akit:** Run by `akit run` (I103b), sealed as fit's: they serve the consoles of fit's hubs as of akit's. Their WebSockets say `User-Agent: akit`. |
<!-- END GENERATED -->

### `tunnel.proxy.hubs[]`

<!-- BEGIN GENERATED: tunnel.proxy.hubs[] -->
<a id="cfg-tunnel-proxy-hubs"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `endpoints` | list of [object](#cfg-tunnel-proxy-hubs-endpoints) | required | The hub's addresses, in the order each link tries them: it dials the first one not disabled, and the next when that fails. Each endpoint may set links, how many of the uplink's links dial it, so that each protocol carries its own count. |
| `body_password` | string |  | The hub's body_password, when it has one. A tcp://, ws://, h2c:// or kcp:// endpoint whose host is not a loopback one needs it. |
| `ca_file` | string |  | A PEM file of the CAs that sign the hub's certificate, which tls://, wss://, h2:// and quic:// endpoints check it against, its name too, in place of the system's roots. Read at each dial. Not with pin. |
| `call_timeout` | duration | `"10s"` | How long the hub may take to answer a registration or a call. 10s when left out. |
| `dial_timeout` | duration | `"5s"` | How long a link's dial may take. 5s when left out. |
| `name` | string |  | The hub's name here, which forwards and the pages name it by. The first endpoint's address when left out. |
| `password` | string |  | The hub's shared password: deprecated for token, taken by hubs of this release with a warning, and refused by the next. |
| `pin` | string |  | The SHA-256 fingerprint of the hub's certificate, as its pages show it, which tls://, wss://, h2:// and quic:// endpoints check the certificate against, in place of the chain and name checks: for a hub with a self-signed certificate. Without it or ca_file, the certificate is checked against the system's roots. |
| `ping_interval` | duration | `"5s"` | How often the round trip to the hub is measured. 5s when left out. |
| `ping_timeout` | duration | `"5s"` | How long a ping may go unanswered before it counts as lost. 5s when left out. |
| `pool_size` | integer, 0 to 100 | `10` | How many links to the hub carry tunnels, when the endpoints leave their links out: each link dials the first endpoint not disabled and falls back to the next, and each tunnel goes over one link throughout. 10 when left out or 0. Set the endpoints' links instead to give each protocol its own count, not both. |
| `quic_insecure` | boolean |  | Take any QUIC certificate, which lets anyone on the path read and change what the quic links carry: for tests only. Refused for a quic:// endpoint whose host is not a loopback one, unless body_password is set; pin and ca_file override it. |
| `quic_pin` | string |  | Deprecated. Renamed pin; the old name goes in config version 2. |
| `retry_interval` | duration | `"3s"` | How long a link waits after a failed dial, or a lost hub, before it dials again. 3s when left out. |
| `token` | string |  | The token the hub issued for this node or proxy, as fitt1.<id>.<secret>, which its pages, its Admin API module or akit token show once when they make it. Set token or password, not both. **akit:** akit's tokens are `akitt1.<id>.<secret>` (decision 037); a token fit issued (`fitt1.`) is written with akit's prefix, its ID and secret unchanged (decision 038). |
<!-- END GENERATED -->

### `tunnel.proxy.hubs[].endpoints[]`

<!-- BEGIN GENERATED: tunnel.proxy.hubs[].endpoints[] -->
<a id="cfg-tunnel-proxy-hubs-endpoints"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `address` | string | required | The hub's address: tls://host:port for TCP over TLS, wss://host:port/path for a WebSocket over TLS, h2://host:port/path for HTTP/2 over TLS, quic://host:port for QUIC, kcp://host:port for KCP; or, only to a loopback host or with body_password, host:port or tcp://host:port for TCP, ws://host:port/path for a WebSocket, h2c://host:port/path for HTTP/2 and kcp://host:port in the clear. An address has no query, fragment or user ('?', '#', '@'): pin and ca_file say how the hub's certificate is checked. |
| `disabled` | boolean |  | Leave the endpoint out of the dials, keeping it for later. |
| `links` | integer, 0 to 100 |  | How many of the uplink's links dial this endpoint, and so carry its tunnels: the protocol's own count, as in 4 over wss and 2 over kcp. Each of them dials this endpoint first, and falls back to the other endpoints that carry links when it does not answer. When any endpoint sets it, the uplink makes their sum as its pool and does not set pool_size; an endpoint that leaves it out carries none, fallback included. At most 100 together. |
<!-- END GENERATED -->

### `tunnel.proxy.forwards[]`

<!-- BEGIN GENERATED: tunnel.proxy.forwards[] -->
<a id="cfg-tunnel-proxy-forwards"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `listen` | string | required | The local host and port the forward listens on. |
| `node` | string | required | The node whose service the tunnels go to. |
| `service` | string | required | The node's service the tunnels go to. |
| `hub` | string |  | The name of the hub the tunnels go through. When left out, they are spread over every hub that has the node, more of them through the faster ones. |
<!-- END GENERATED -->

### `tunnel.proxy.web_proxies[]`

<!-- BEGIN GENERATED: tunnel.proxy.web_proxies[] -->
<a id="cfg-tunnel-proxy-web-proxies"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `listen` | string | required | The local host and port the pages are served on. |
| `password` | string | required | The console_socket's password. |
| `url` | string | required | The hub's console_socket, as ws://host:port/. |
| `max_conns` | integer, 0 or more | `32` | The most connections open at once; one past it is closed as soon as it is accepted. 32 when left out or 0. |
| `name` | string |  | The hub's name, for the pages. |
<!-- END GENERATED -->

### `tunnel.proxy.access`

<!-- BEGIN GENERATED: tunnel.proxy.access -->
<a id="cfg-tunnel-proxy-access"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `allow` | list of string |  | IP addresses and CIDR prefixes served, as "10.0.0.0/8" or "2001:db8::/32": with any entry here or in allow_files, every address neither holds is refused, unless deny refuses it first. |
| `allow_files` | list of string |  | Files of more allow entries, one on each line, each line told apart by its content: an address or prefix, with what follows # or ; left out, as the lists published for firewalls are written; a range, first-last; an eMule ipfilter.dat line, first - last , level , name, where a level above 127 is not listed; or a PeerGuardian .p2p line, name:first-last. IPv4 addresses of ranges may have leading zeros. Blank lines and lines that begin with #, ; or // are left out; any other line is an error. Read when the config is applied, and applied again when one changes; each at most 64 MiB. |
| `deny` | list of string |  | IP addresses and CIDR prefixes refused, whatever allow holds. |
| `deny_files` | list of string |  | Files of more deny entries, written as allow_files. |
<!-- END GENERATED -->

### `tunnel.proxy.console`

<!-- BEGIN GENERATED: tunnel.proxy.console -->
<a id="cfg-tunnel-proxy-console"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `address` | string | required | The host and port the pages listen on. A host that is not a loopback address needs cert_file and key_file, so that passwords never cross a network in the clear. |
| `users` | list of [object](#cfg-tunnel-proxy-console-users) | required | Who may log in: at least one user. |
| `access` | [object](#cfg-tunnel-proxy-console-access) |  | The client addresses the pages serve, deciding before the global access, which applies to the pages too: a connection either refuses is closed as soon as it is accepted. It follows every config applied, without restarting the pages. Set allow to "127.0.0.1" (and "::1") to keep local access whatever the global access says. Every address is served, unless the global access says otherwise, when left out. |
| `cert_file` | string |  | A PEM file with the pages' certificate, followed by any intermediates; with key_file, the pages are served over TLS. |
| `key_file` | string |  | A PEM file with the certificate's private key. |
| `max_conns` | integer, 0 or more | `32` | The most connections the pages keep open at once, a quarter of them kept for those with a login. When they are taken, a new connection closes the oldest of those without one, of the client holding the most, and is closed as it is accepted only when every one has a login; one past a client's share, a quarter of them, is closed too, but for loopback clients. 32 when left out or 0. |
| `max_sessions` | integer, 0 or more | `64` | The most logins kept at once; one more ends the oldest. 64 when left out or 0. |
| `mptcp` | boolean |  | **Not supported yet**: refused by name. Listen the pages with Multipath TCP where the kernel offers it (Linux 5.6+, net.mptcp.enabled), falling back to plain TCP where it does not. Off by default. |
| `session_lifetime` | duration | `"12h"` | How long a login lasts at most, however busy. 12h when left out. |
| `session_timeout` | duration | `"30m"` | How long a login lasts without a request. 30m when left out. |
<!-- END GENERATED -->

### `tunnel.proxy.console.users[]`

<!-- BEGIN GENERATED: tunnel.proxy.console.users[] -->
<a id="cfg-tunnel-proxy-console-users"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `password_hash` | string | required | The bcrypt hash of the user's password, as akit hash-password makes it. |
| `username` | string | required | The user's name. |
<!-- END GENERATED -->

### `tunnel.proxy.console.access`

<!-- BEGIN GENERATED: tunnel.proxy.console.access -->
<a id="cfg-tunnel-proxy-console-access"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `allow` | list of string |  | IP addresses and CIDR prefixes served, as "10.0.0.0/8" or "2001:db8::/32": with any entry here or in allow_files, every address neither holds is refused, unless deny refuses it first. |
| `allow_files` | list of string |  | Files of more allow entries, one on each line, each line told apart by its content: an address or prefix, with what follows # or ; left out, as the lists published for firewalls are written; a range, first-last; an eMule ipfilter.dat line, first - last , level , name, where a level above 127 is not listed; or a PeerGuardian .p2p line, name:first-last. IPv4 addresses of ranges may have leading zeros. Blank lines and lines that begin with #, ; or // are left out; any other line is an error. Read when the config is applied, and applied again when one changes; each at most 64 MiB. |
| `deny` | list of string |  | IP addresses and CIDR prefixes refused, whatever allow holds. |
| `deny_files` | list of string |  | Files of more deny entries, written as allow_files. |
<!-- END GENERATED -->

## LLM

`llm` holds fit's LLM roles ([fit's guide](https://github.com/lesismal/fit/blob/main/docs/llm.md)),
which share AI models among machines: a node (`llm.node`) serves models of OpenAI's, Anthropic's,
Gemini's, Azure OpenAI's, Ollama's and Cohere's APIs from local or hosted upstreams; a hub
(`llm.hub`) is where nodes and proxies meet; a proxy (`llm.proxy`) serves the models' APIs to
agents on its machine or LAN. The roles link over a mesh of WebSockets, over TLS off loopback
(the listener's certificate pinned by `pin` or checked by `ca_file`), each link proven with a
token its listener issued (`akitt1.`, I99) or, deprecated, a role's password. akit reads and
checks the roles as fit does (I98); `akit run` runs them with I104–I109 and refuses a config that
sets one until then.

```fit
llm {
	hub {
		listen { address :9210; self_signed true }
	}
}
```

### `llm`

<!-- BEGIN GENERATED: llm -->
<a id="cfg-llm"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `hub` | [object](#cfg-llm-hub) |  | Run a hub: nodes and proxies link to it, and it passes calls between them. |
| `node` | [object](#cfg-llm-node) |  | Run a node: it serves models from local or remote upstreams to the hubs and proxies linked to it. |
| `proxy` | [object](#cfg-llm-proxy) |  | Run a proxy: an OpenAI- and Anthropic-compatible API, for agents, that calls the models of the nodes it reaches. |
<!-- END GENERATED -->

### `llm.hub`

<!-- BEGIN GENERATED: llm.hub -->
<a id="cfg-llm-hub"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `access` | [object](#cfg-llm-hub-access) |  | The client addresses the hub's listen takes links from, deciding before the global access: a connection it refuses is closed as soon as it is accepted. A change applies to the links that open from then on, without listening anew; those already open stay. Its console's pages take console.access. |
| `console` | [object](#cfg-llm-hub-console) |  | The hub's web pages; none when left out. |
| `id` | string |  | The hub's stable ID, which its peers know it by. Made when left out, and written back here. |
| `limits` | [object](#cfg-llm-hub-limits) |  | Bounds on the hub's links; the defaults when left out. |
| `listen` | [object](#cfg-llm-hub-listen) |  | Where the hub takes links from nodes and proxies; none when left out. Its pages change it. |
| `max_nodes` | integer, 0 or more | `1024` | The most nodes the hub keeps in its table, offline ones included; past it the offline node seen longest ago is forgotten; online nodes are bounded by limits.max_conns and the hub's peers. 1024 when left out or 0. |
| `name` | string |  | The name the hub shows its peers; the host's name when left out. Its pages change it. |
| `peers` | list of [object](#cfg-llm-hub-peers) |  | The nodes and proxies the hub dials. Its pages change them. |
| `tokens` | list of [object](#cfg-llm-hub-tokens) |  | The tokens the hub's listener issued, which nodes and proxies link with in place of a password: each its own credential, of no role, kept as a hash, with an optional expiry. The pages, the Admin API module and akit token make, list, change and revoke them; not written by hand. |
<!-- END GENERATED -->

### `llm.hub.listen`

<!-- BEGIN GENERATED: llm.hub.listen -->
<a id="cfg-llm-hub-listen"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `address` | string | required | The host and port the role takes links on, as a binding of its own on the listeners' engine; the WebSocket path is /ws. An empty host listens on every address. |
| `cert` | string |  | The PEM certificate self_signed made; with key. Written by the role; delete both for a new one, which every peer must pin again. |
| `cert_file` | string |  | A PEM file with the certificate the listener presents, followed by any intermediates; with key_file, links are taken over TLS (wss://), and peers check it with their ca_file or pin. A listener on an address other than a loopback one needs TLS: this, or self_signed. Read when the listener starts, and again when it changes on disk (akit run -watch-certs): links from then on are taken with the new certificate, and those open stay. |
| `hub_password` | string |  | The password hubs prove to link as a hub, on a node's or a proxy's listener; password when left out. |
| `key` | string |  | The PEM private key of cert. |
| `key_file` | string |  | A PEM file with the private key of cert_file. |
| `node_password` | string |  | The password nodes prove to link as a node, on a hub's or a proxy's listener; password when left out. |
| `password` | string |  | The password of every role the listener links with that has no password of its own: peers prove they know it when they link, and it never crosses the network. Whoever holds it may link as any of those roles, so give each role its own instead. None when left out. |
| `proxy_password` | string |  | The password proxies prove to link as a proxy, on a hub's or a node's listener; password when left out. |
| `self_signed` | boolean |  | Take links over TLS (wss://) with a self-signed certificate the role makes and keeps, so that it outlives a restart: in cert and key with admin.store, or else in a file beside the config, 0600, as akit.llm.hub.pem beside akit.json; its pages and its log show its SHA-256 fingerprint, which peers set as their pin. For a listener without cert_file. |
<!-- END GENERATED -->

### `llm.hub.peers[]`

<!-- BEGIN GENERATED: llm.hub.peers[] -->
<a id="cfg-llm-hub-peers"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `address` | string | required | The peer's host and port, as its listen.address says. |
| `role` | string: `hub`, `node`, `proxy` | required | The role the peer must announce; a link to a peer of another role is refused. Never the dialing role's own. |
| `ca_file` | string |  | A PEM file with the certificates of the authorities the peer listener's certificate must chain to: the link is made over TLS (wss://), and the certificate must name server_name, or the address's host. Or pin, one of the two. |
| `password` | string |  | The shared password of the dialing role on the peer's listener, deprecated for token: a node dials with the peer's listen.node_password, a proxy with its listen.proxy_password, a hub with its listen.hub_password, or with its listen.password when it has none for the role. Taken in this release, with a warning on the peer's pages; refused in the next. |
| `pin` | string |  | The SHA-256 fingerprint of the certificate the peer's listener presents, 64 hex digits (colons allowed), as its pages and its log show it: the link is made over TLS (wss://) and only to a listener with exactly that certificate. A peer at an address other than a loopback one needs pin or ca_file. |
| `server_name` | string |  | The name the peer listener's certificate must have with ca_file, and the TLS server name sent; the address's host when left out. |
| `token` | string |  | The token the peer's listener issued for this role, as fitt1.<id>.<secret>, which the peer's pages, its Admin API module or akit token show once when they make it. Set token or password, not both. **akit:** akit's tokens are `akitt1.<id>.<secret>` (decision 037); a token fit issued (`fitt1.`) is written with akit's prefix, its ID and secret unchanged (decision 038). |
<!-- END GENERATED -->

### `llm.hub.limits`

<!-- BEGIN GENERATED: llm.hub.limits -->
<a id="cfg-llm-hub-limits"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `max_conns` | integer, 0 or more | `1024` | The most links the role takes from its peers at once; one past it is refused, and its dialer backs off. 1024 when left out or 0. |
| `max_inflight` | integer, 0 or more | `1024` | The most calls and streams a peer may have running here on one link at once; one past it fails at once. 1024 when left out or 0. |
| `ping_interval` | duration | `"15s"` | How long a link may hear nothing before it is pinged; one that hears nothing for three of them is closed. 15s when left out. |
| `retry_interval` | duration | `"5s"` | The most a dialer waits between attempts at a peer it cannot reach; the waits grow to it, at random within each step. 5s when left out. |
| `slow_timeout` | duration | `"30s"` | How long a ping may wait for its pong, behind everything sent before it, before the link is taken for too slow and closed. 30s when left out. |
| `stream_idle` | duration | `"2m"` | How long a stream, as a model call relayed between roles, may carry nothing either way before it ends. 2m when left out. |
<!-- END GENERATED -->

### `llm.hub.tokens[]`

<!-- BEGIN GENERATED: llm.hub.tokens[] -->
<a id="cfg-llm-hub-tokens"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `hash` | string | required | The SHA-256 of the key the token's secret derives, in hex: what the listener checks a link's proof with, which cannot be used to link. The token itself is not kept. |
| `id` | string | required | The token's ID, 16 hex digits, the part of the token before its secret; unique among the listener's. |
| `name` | string | required | What the token is for, as the pages list it: 1 to 64 characters. |
| `created_at` | integer, 0 or more |  | When the token was made, in seconds since 1970. |
| `expires_at` | integer, 0 or more |  | When the token expires, in seconds since 1970: it is refused from then on, and the links it holds are closed. Never when left out or 0. |
| `members` | list of string |  | The members that first linked with the token, which no other token may link as: a tunnel's node/<name> or proxy/<name>, an LLM role's ID. Written by the listener; revoking the token frees them. |
| `note` | string |  | Anything else about the token, for the pages; up to 1024 bytes. |
<!-- END GENERATED -->

### `llm.hub.access`

<!-- BEGIN GENERATED: llm.hub.access -->
<a id="cfg-llm-hub-access"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `allow` | list of string |  | IP addresses and CIDR prefixes served, as "10.0.0.0/8" or "2001:db8::/32": with any entry here or in allow_files, every address neither holds is refused, unless deny refuses it first. |
| `allow_files` | list of string |  | Files of more allow entries, one on each line, each line told apart by its content: an address or prefix, with what follows # or ; left out, as the lists published for firewalls are written; a range, first-last; an eMule ipfilter.dat line, first - last , level , name, where a level above 127 is not listed; or a PeerGuardian .p2p line, name:first-last. IPv4 addresses of ranges may have leading zeros. Blank lines and lines that begin with #, ; or // are left out; any other line is an error. Read when the config is applied, and applied again when one changes; each at most 64 MiB. |
| `deny` | list of string |  | IP addresses and CIDR prefixes refused, whatever allow holds. |
| `deny_files` | list of string |  | Files of more deny entries, written as allow_files. |
<!-- END GENERATED -->

### `llm.hub.console`

<!-- BEGIN GENERATED: llm.hub.console -->
<a id="cfg-llm-hub-console"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `address` | string | required | The host and port the pages listen on. A host that is not a loopback address needs cert_file and key_file, so that passwords never cross a network in the clear. |
| `users` | list of [object](#cfg-llm-hub-console-users) | required | Who may log in: at least one user. |
| `access` | [object](#cfg-llm-hub-console-access) |  | The client addresses the pages serve, deciding before the global access, which applies to the pages too: a connection either refuses is closed as soon as it is accepted. It follows every config applied, without restarting the pages. Set allow to "127.0.0.1" (and "::1") to keep local access whatever the global access says. Every address is served, unless the global access says otherwise, when left out. |
| `cert_file` | string |  | A PEM file with the pages' certificate, followed by any intermediates; with key_file, the pages are served over TLS. |
| `key_file` | string |  | A PEM file with the certificate's private key. |
| `max_conns` | integer, 0 or more | `32` | The most connections the pages keep open at once, a quarter of them kept for those with a login. When they are taken, a new connection closes the oldest of those without one, of the client holding the most, and is closed as it is accepted only when every one has a login; one past a client's share, a quarter of them, is closed too, but for loopback clients. 32 when left out or 0. |
| `max_sessions` | integer, 0 or more | `64` | The most logins kept at once; one more ends the oldest. 64 when left out or 0. |
| `mptcp` | boolean |  | **Not supported yet**: refused by name. Listen the pages with Multipath TCP where the kernel offers it (Linux 5.6+, net.mptcp.enabled), falling back to plain TCP where it does not. Off by default. |
| `session_lifetime` | duration | `"12h"` | How long a login lasts at most, however busy. 12h when left out. |
| `session_timeout` | duration | `"30m"` | How long a login lasts without a request. 30m when left out. |
<!-- END GENERATED -->

### `llm.hub.console.users[]`

<!-- BEGIN GENERATED: llm.hub.console.users[] -->
<a id="cfg-llm-hub-console-users"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `password_hash` | string | required | The bcrypt hash of the user's password, as akit hash-password makes it. |
| `username` | string | required | The user's name. |
<!-- END GENERATED -->

### `llm.hub.console.access`

<!-- BEGIN GENERATED: llm.hub.console.access -->
<a id="cfg-llm-hub-console-access"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `allow` | list of string |  | IP addresses and CIDR prefixes served, as "10.0.0.0/8" or "2001:db8::/32": with any entry here or in allow_files, every address neither holds is refused, unless deny refuses it first. |
| `allow_files` | list of string |  | Files of more allow entries, one on each line, each line told apart by its content: an address or prefix, with what follows # or ; left out, as the lists published for firewalls are written; a range, first-last; an eMule ipfilter.dat line, first - last , level , name, where a level above 127 is not listed; or a PeerGuardian .p2p line, name:first-last. IPv4 addresses of ranges may have leading zeros. Blank lines and lines that begin with #, ; or // are left out; any other line is an error. Read when the config is applied, and applied again when one changes; each at most 64 MiB. |
| `deny` | list of string |  | IP addresses and CIDR prefixes refused, whatever allow holds. |
| `deny_files` | list of string |  | Files of more deny entries, written as allow_files. |
<!-- END GENERATED -->

### `llm.node`

<!-- BEGIN GENERATED: llm.node -->
<a id="cfg-llm-node"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `access` | [object](#cfg-llm-node-access) |  | The client addresses the node's listen takes links from, deciding before the global access: a connection it refuses is closed as soon as it is accepted. A change applies to the links that open from then on, without listening anew; those already open stay. Its console's pages take console.access. |
| `console` | [object](#cfg-llm-node-console) |  | The node's web pages; none when left out. |
| `description` | string |  | A note about the node its peers show. Its pages, and a hub that settings.allow_hub_manage lets, change it. |
| `id` | string |  | The node's stable ID, which its peers know it by. Made when left out, and written back here. |
| `limits` | [object](#cfg-llm-node-limits) |  | Bounds on the node's links; the defaults when left out. |
| `listen` | [object](#cfg-llm-node-listen) |  | Where the node takes links from hubs and proxies; none when left out. Its pages change it. |
| `models` | list of [object](#cfg-llm-node-models) |  | The models the node serves: each an upstream API endpoint. Its pages, and a hub that settings.allow_hub_manage lets, change them. |
| `name` | string |  | The name the node shows its peers; the host's name when left out. Its pages, and a hub that settings.allow_hub_manage lets, change it. |
| `peers` | list of [object](#cfg-llm-node-peers) |  | The hubs and proxies the node dials. Its pages change them. |
| `proxy` | [object](#cfg-llm-node-proxy) |  | Bounds on the calls the node forwards to its models' upstreams; the defaults when left out. |
| `settings` | [object](#cfg-llm-node-settings) |  | The node's own settings; the defaults when left out. Only its own pages change them. |
| `tokens` | list of [object](#cfg-llm-node-tokens) |  | The tokens the node's listener issued, which hubs and proxies link with in place of a password: each its own credential, of no role, kept as a hash, with an optional expiry. The pages, the Admin API module and akit token make, list, change and revoke them; not written by hand. |
<!-- END GENERATED -->

### `llm.node.listen`

<!-- BEGIN GENERATED: llm.node.listen -->
<a id="cfg-llm-node-listen"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `address` | string | required | The host and port the role takes links on, as a binding of its own on the listeners' engine; the WebSocket path is /ws. An empty host listens on every address. |
| `cert` | string |  | The PEM certificate self_signed made; with key. Written by the role; delete both for a new one, which every peer must pin again. |
| `cert_file` | string |  | A PEM file with the certificate the listener presents, followed by any intermediates; with key_file, links are taken over TLS (wss://), and peers check it with their ca_file or pin. A listener on an address other than a loopback one needs TLS: this, or self_signed. Read when the listener starts, and again when it changes on disk (akit run -watch-certs): links from then on are taken with the new certificate, and those open stay. |
| `hub_password` | string |  | The password hubs prove to link as a hub, on a node's or a proxy's listener; password when left out. |
| `key` | string |  | The PEM private key of cert. |
| `key_file` | string |  | A PEM file with the private key of cert_file. |
| `node_password` | string |  | The password nodes prove to link as a node, on a hub's or a proxy's listener; password when left out. |
| `password` | string |  | The password of every role the listener links with that has no password of its own: peers prove they know it when they link, and it never crosses the network. Whoever holds it may link as any of those roles, so give each role its own instead. None when left out. |
| `proxy_password` | string |  | The password proxies prove to link as a proxy, on a hub's or a node's listener; password when left out. |
| `self_signed` | boolean |  | Take links over TLS (wss://) with a self-signed certificate the role makes and keeps, so that it outlives a restart: in cert and key with admin.store, or else in a file beside the config, 0600, as akit.llm.hub.pem beside akit.json; its pages and its log show its SHA-256 fingerprint, which peers set as their pin. For a listener without cert_file. |
<!-- END GENERATED -->

### `llm.node.peers[]`

<!-- BEGIN GENERATED: llm.node.peers[] -->
<a id="cfg-llm-node-peers"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `address` | string | required | The peer's host and port, as its listen.address says. |
| `role` | string: `hub`, `node`, `proxy` | required | The role the peer must announce; a link to a peer of another role is refused. Never the dialing role's own. |
| `ca_file` | string |  | A PEM file with the certificates of the authorities the peer listener's certificate must chain to: the link is made over TLS (wss://), and the certificate must name server_name, or the address's host. Or pin, one of the two. |
| `password` | string |  | The shared password of the dialing role on the peer's listener, deprecated for token: a node dials with the peer's listen.node_password, a proxy with its listen.proxy_password, a hub with its listen.hub_password, or with its listen.password when it has none for the role. Taken in this release, with a warning on the peer's pages; refused in the next. |
| `pin` | string |  | The SHA-256 fingerprint of the certificate the peer's listener presents, 64 hex digits (colons allowed), as its pages and its log show it: the link is made over TLS (wss://) and only to a listener with exactly that certificate. A peer at an address other than a loopback one needs pin or ca_file. |
| `server_name` | string |  | The name the peer listener's certificate must have with ca_file, and the TLS server name sent; the address's host when left out. |
| `token` | string |  | The token the peer's listener issued for this role, as fitt1.<id>.<secret>, which the peer's pages, its Admin API module or akit token show once when they make it. Set token or password, not both. **akit:** akit's tokens are `akitt1.<id>.<secret>` (decision 037); a token fit issued (`fitt1.`) is written with akit's prefix, its ID and secret unchanged (decision 038). |
<!-- END GENERATED -->

### `llm.node.limits`

<!-- BEGIN GENERATED: llm.node.limits -->
<a id="cfg-llm-node-limits"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `max_conns` | integer, 0 or more | `1024` | The most links the role takes from its peers at once; one past it is refused, and its dialer backs off. 1024 when left out or 0. |
| `max_inflight` | integer, 0 or more | `1024` | The most calls and streams a peer may have running here on one link at once; one past it fails at once. 1024 when left out or 0. |
| `ping_interval` | duration | `"15s"` | How long a link may hear nothing before it is pinged; one that hears nothing for three of them is closed. 15s when left out. |
| `retry_interval` | duration | `"5s"` | The most a dialer waits between attempts at a peer it cannot reach; the waits grow to it, at random within each step. 5s when left out. |
| `slow_timeout` | duration | `"30s"` | How long a ping may wait for its pong, behind everything sent before it, before the link is taken for too slow and closed. 30s when left out. |
| `stream_idle` | duration | `"2m"` | How long a stream, as a model call relayed between roles, may carry nothing either way before it ends. 2m when left out. |
<!-- END GENERATED -->

### `llm.node.tokens[]`

<!-- BEGIN GENERATED: llm.node.tokens[] -->
<a id="cfg-llm-node-tokens"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `hash` | string | required | The SHA-256 of the key the token's secret derives, in hex: what the listener checks a link's proof with, which cannot be used to link. The token itself is not kept. |
| `id` | string | required | The token's ID, 16 hex digits, the part of the token before its secret; unique among the listener's. |
| `name` | string | required | What the token is for, as the pages list it: 1 to 64 characters. |
| `created_at` | integer, 0 or more |  | When the token was made, in seconds since 1970. |
| `expires_at` | integer, 0 or more |  | When the token expires, in seconds since 1970: it is refused from then on, and the links it holds are closed. Never when left out or 0. |
| `members` | list of string |  | The members that first linked with the token, which no other token may link as: a tunnel's node/<name> or proxy/<name>, an LLM role's ID. Written by the listener; revoking the token frees them. |
| `note` | string |  | Anything else about the token, for the pages; up to 1024 bytes. |
<!-- END GENERATED -->

### `llm.node.access`

<!-- BEGIN GENERATED: llm.node.access -->
<a id="cfg-llm-node-access"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `allow` | list of string |  | IP addresses and CIDR prefixes served, as "10.0.0.0/8" or "2001:db8::/32": with any entry here or in allow_files, every address neither holds is refused, unless deny refuses it first. |
| `allow_files` | list of string |  | Files of more allow entries, one on each line, each line told apart by its content: an address or prefix, with what follows # or ; left out, as the lists published for firewalls are written; a range, first-last; an eMule ipfilter.dat line, first - last , level , name, where a level above 127 is not listed; or a PeerGuardian .p2p line, name:first-last. IPv4 addresses of ranges may have leading zeros. Blank lines and lines that begin with #, ; or // are left out; any other line is an error. Read when the config is applied, and applied again when one changes; each at most 64 MiB. |
| `deny` | list of string |  | IP addresses and CIDR prefixes refused, whatever allow holds. |
| `deny_files` | list of string |  | Files of more deny entries, written as allow_files. |
<!-- END GENERATED -->

### `llm.node.console`

<!-- BEGIN GENERATED: llm.node.console -->
<a id="cfg-llm-node-console"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `address` | string | required | The host and port the pages listen on. A host that is not a loopback address needs cert_file and key_file, so that passwords never cross a network in the clear. |
| `users` | list of [object](#cfg-llm-node-console-users) | required | Who may log in: at least one user. |
| `access` | [object](#cfg-llm-node-console-access) |  | The client addresses the pages serve, deciding before the global access, which applies to the pages too: a connection either refuses is closed as soon as it is accepted. It follows every config applied, without restarting the pages. Set allow to "127.0.0.1" (and "::1") to keep local access whatever the global access says. Every address is served, unless the global access says otherwise, when left out. |
| `cert_file` | string |  | A PEM file with the pages' certificate, followed by any intermediates; with key_file, the pages are served over TLS. |
| `key_file` | string |  | A PEM file with the certificate's private key. |
| `max_conns` | integer, 0 or more | `32` | The most connections the pages keep open at once, a quarter of them kept for those with a login. When they are taken, a new connection closes the oldest of those without one, of the client holding the most, and is closed as it is accepted only when every one has a login; one past a client's share, a quarter of them, is closed too, but for loopback clients. 32 when left out or 0. |
| `max_sessions` | integer, 0 or more | `64` | The most logins kept at once; one more ends the oldest. 64 when left out or 0. |
| `mptcp` | boolean |  | **Not supported yet**: refused by name. Listen the pages with Multipath TCP where the kernel offers it (Linux 5.6+, net.mptcp.enabled), falling back to plain TCP where it does not. Off by default. |
| `session_lifetime` | duration | `"12h"` | How long a login lasts at most, however busy. 12h when left out. |
| `session_timeout` | duration | `"30m"` | How long a login lasts without a request. 30m when left out. |
<!-- END GENERATED -->

### `llm.node.console.users[]`

<!-- BEGIN GENERATED: llm.node.console.users[] -->
<a id="cfg-llm-node-console-users"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `password_hash` | string | required | The bcrypt hash of the user's password, as akit hash-password makes it. |
| `username` | string | required | The user's name. |
<!-- END GENERATED -->

### `llm.node.console.access`

<!-- BEGIN GENERATED: llm.node.console.access -->
<a id="cfg-llm-node-console-access"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `allow` | list of string |  | IP addresses and CIDR prefixes served, as "10.0.0.0/8" or "2001:db8::/32": with any entry here or in allow_files, every address neither holds is refused, unless deny refuses it first. |
| `allow_files` | list of string |  | Files of more allow entries, one on each line, each line told apart by its content: an address or prefix, with what follows # or ; left out, as the lists published for firewalls are written; a range, first-last; an eMule ipfilter.dat line, first - last , level , name, where a level above 127 is not listed; or a PeerGuardian .p2p line, name:first-last. IPv4 addresses of ranges may have leading zeros. Blank lines and lines that begin with #, ; or // are left out; any other line is an error. Read when the config is applied, and applied again when one changes; each at most 64 MiB. |
| `deny` | list of string |  | IP addresses and CIDR prefixes refused, whatever allow holds. |
| `deny_files` | list of string |  | Files of more deny entries, written as allow_files. |
<!-- END GENERATED -->

### `llm.node.models[]`

<!-- BEGIN GENERATED: llm.node.models[] -->
<a id="cfg-llm-node-models"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `api` | string: `openai`, `anthropic`, `gemini`, `azure_openai`, `ollama`, `cohere` | required | The API the upstream speaks: openai (OpenAI and every OpenAI-compatible server, as DeepSeek, Qwen, Mistral, Groq, xAI, OpenRouter, vLLM, llama.cpp), anthropic, gemini (Google's Gemini API), azure_openai (Azure OpenAI deployments, which agents call as openai), ollama (Ollama's own API) or cohere (Cohere's v2 API). It sets the agent endpoints the model is reached through, the upstream URL and the auth header. |
| `base_url` | string | required | The upstream's base URL, http or https, without a query or a trailing slash. openai, anthropic and cohere calls go to it with their path appended, as base_url/chat/completions with http://127.0.0.1:8000/v1; gemini's to base_url/models/{upstream}:{method}, with https://generativelanguage.googleapis.com/v1beta; azure_openai's to base_url/openai/deployments/{upstream}/{path}, with https://{resource}.openai.azure.com; ollama's to base_url/api/chat, with http://127.0.0.1:11434. |
| `name` | string | required | The name agents ask for the model by: 1 to 128 characters, no spaces. A name is unique among a node's models of one agent API: an azure_openai model shares openai's. |
| `api_key` | string |  | The key sent upstream: as Authorization: Bearer for openai, ollama and cohere, as x-api-key for anthropic, x-goog-api-key for gemini, api-key for azure_openai. None when left out. The pages never show it whole. |
| `api_version` | string |  | The api-version query every call of an azure_openai model carries, as 2024-10-21: required for azure_openai, and only taken there. |
| `description` | string |  | A note about the model its peers show. |
| `disabled` | boolean |  | Keep the model without serving it. |
| `max_inflight` | integer, 0 to 100000 |  | The most calls to the model the node forwards at once; a call past it goes to another node. No bound but proxy.max_inflight's when left out or 0. |
| `upstream` | string |  | The model ID sent upstream in place of name: in the body's model, a form's model field, Gemini's path, or as an azure_openai model's deployment. name when left out. |
<!-- END GENERATED -->

### `llm.node.settings`

<!-- BEGIN GENERATED: llm.node.settings -->
<a id="cfg-llm-node-settings"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `allow_hub_manage` | boolean |  | Let linked hubs manage the node: edit its models, change GPU settings, run its fixed actions and follow their jobs. Never its own settings, and never a command of their own. Off when left out. |
| `gpu_data_dir` | string |  | A directory the install scripts of vendors whose drivers are downloaded by hand look for the packages in, under the vendor's name; the working directory when left out. |
| `gpu_sudo` | boolean | `true` | Run GPU settings, tool installs and actions that need root with sudo -n when akit does not run as root; sudo must not ask for a password. On when left out. |
| `job_timeout` | duration | `"1h"` | How long a job, an action or an install, may run before it is killed, 10s to 168h. 1h when left out. |
| `refresh_interval` | duration | `"30s"` | How often the node reads its hardware again, 5s to 1h. 30s when left out. |
<!-- END GENERATED -->

### `llm.node.proxy`

<!-- BEGIN GENERATED: llm.node.proxy -->
<a id="cfg-llm-node-proxy"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `connect_timeout` | duration | `"10s"` | How long a connection to an upstream may take. 10s when left out. |
| `first_byte_timeout` | duration | `"5m"` | How long an upstream may take to begin its response, from when the call starts, its connect included, as a model reading a long prompt does. 5m when left out. |
| `idle_timeout` | duration | `"5m"` | How long an upstream may go silent in the middle of its response before the call is cut short. 5m when left out. |
| `max_body_bytes` | integer, 0 or more | `33554432` | The largest request body a call may carry; one past it fails. A body is held whole only when the model's upstream differs from the name the call gives and the model is named in the body (its JSON model, or a form's model field), to set it. 32 MiB when left out or 0. |
| `max_inflight` | integer, 0 or more | `256` | The most calls the node forwards at once, across its models; a call past it goes to another node. 256 when left out or 0. |
| `timeout` | duration | `"30m"` | The most one call may take, from its start to the end of its response. 30m when left out. |
<!-- END GENERATED -->

### `llm.proxy`

<!-- BEGIN GENERATED: llm.proxy -->
<a id="cfg-llm-proxy"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `access` | [object](#cfg-llm-proxy-access) |  | The client addresses the proxy's listen takes links from and its api serves, deciding before the global access: a connection it refuses is closed as soon as it is accepted. A change applies to the connections that open from then on, without listening anew; those already open stay. Its console's pages take console.access. |
| `api` | [object](#cfg-llm-proxy-api) |  | The API agents on this machine or the LAN call, /v1/chat/completions, /v1/messages, /v1beta/models/{model}:generateContent, /api/chat, /v2/chat and the rest; none when left out. |
| `api_keys` | list of [object](#cfg-llm-proxy-api-keys) |  | The keys agents call the API with, each kept as its SHA-256 alone. Its pages make and delete them. |
| `console` | [object](#cfg-llm-proxy-console) |  | The proxy's web pages; none when left out. |
| `id` | string |  | The proxy's stable ID, which its peers know it by. Made when left out, and written back here. |
| `limits` | [object](#cfg-llm-proxy-limits) |  | Bounds on the proxy's links; the defaults when left out. |
| `listen` | [object](#cfg-llm-proxy-listen) |  | Where the proxy takes links from hubs and nodes; none when left out. Its pages change it. |
| `name` | string |  | The name the proxy shows its peers; the host's name when left out. Its pages change it. |
| `peers` | list of [object](#cfg-llm-proxy-peers) |  | The hubs and nodes the proxy dials. Its pages change them. |
| `tokens` | list of [object](#cfg-llm-proxy-tokens) |  | The tokens the proxy's listener issued, which hubs and nodes link with in place of a password: each its own credential, of no role, kept as a hash, with an optional expiry. The pages, the Admin API module and akit token make, list, change and revoke them; not written by hand. |
<!-- END GENERATED -->

### `llm.proxy.listen`

<!-- BEGIN GENERATED: llm.proxy.listen -->
<a id="cfg-llm-proxy-listen"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `address` | string | required | The host and port the role takes links on, as a binding of its own on the listeners' engine; the WebSocket path is /ws. An empty host listens on every address. |
| `cert` | string |  | The PEM certificate self_signed made; with key. Written by the role; delete both for a new one, which every peer must pin again. |
| `cert_file` | string |  | A PEM file with the certificate the listener presents, followed by any intermediates; with key_file, links are taken over TLS (wss://), and peers check it with their ca_file or pin. A listener on an address other than a loopback one needs TLS: this, or self_signed. Read when the listener starts, and again when it changes on disk (akit run -watch-certs): links from then on are taken with the new certificate, and those open stay. |
| `hub_password` | string |  | The password hubs prove to link as a hub, on a node's or a proxy's listener; password when left out. |
| `key` | string |  | The PEM private key of cert. |
| `key_file` | string |  | A PEM file with the private key of cert_file. |
| `node_password` | string |  | The password nodes prove to link as a node, on a hub's or a proxy's listener; password when left out. |
| `password` | string |  | The password of every role the listener links with that has no password of its own: peers prove they know it when they link, and it never crosses the network. Whoever holds it may link as any of those roles, so give each role its own instead. None when left out. |
| `proxy_password` | string |  | The password proxies prove to link as a proxy, on a hub's or a node's listener; password when left out. |
| `self_signed` | boolean |  | Take links over TLS (wss://) with a self-signed certificate the role makes and keeps, so that it outlives a restart: in cert and key with admin.store, or else in a file beside the config, 0600, as akit.llm.hub.pem beside akit.json; its pages and its log show its SHA-256 fingerprint, which peers set as their pin. For a listener without cert_file. |
<!-- END GENERATED -->

### `llm.proxy.peers[]`

<!-- BEGIN GENERATED: llm.proxy.peers[] -->
<a id="cfg-llm-proxy-peers"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `address` | string | required | The peer's host and port, as its listen.address says. |
| `role` | string: `hub`, `node`, `proxy` | required | The role the peer must announce; a link to a peer of another role is refused. Never the dialing role's own. |
| `ca_file` | string |  | A PEM file with the certificates of the authorities the peer listener's certificate must chain to: the link is made over TLS (wss://), and the certificate must name server_name, or the address's host. Or pin, one of the two. |
| `password` | string |  | The shared password of the dialing role on the peer's listener, deprecated for token: a node dials with the peer's listen.node_password, a proxy with its listen.proxy_password, a hub with its listen.hub_password, or with its listen.password when it has none for the role. Taken in this release, with a warning on the peer's pages; refused in the next. |
| `pin` | string |  | The SHA-256 fingerprint of the certificate the peer's listener presents, 64 hex digits (colons allowed), as its pages and its log show it: the link is made over TLS (wss://) and only to a listener with exactly that certificate. A peer at an address other than a loopback one needs pin or ca_file. |
| `server_name` | string |  | The name the peer listener's certificate must have with ca_file, and the TLS server name sent; the address's host when left out. |
| `token` | string |  | The token the peer's listener issued for this role, as fitt1.<id>.<secret>, which the peer's pages, its Admin API module or akit token show once when they make it. Set token or password, not both. **akit:** akit's tokens are `akitt1.<id>.<secret>` (decision 037); a token fit issued (`fitt1.`) is written with akit's prefix, its ID and secret unchanged (decision 038). |
<!-- END GENERATED -->

### `llm.proxy.limits`

<!-- BEGIN GENERATED: llm.proxy.limits -->
<a id="cfg-llm-proxy-limits"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `max_conns` | integer, 0 or more | `1024` | The most links the role takes from its peers at once; one past it is refused, and its dialer backs off. 1024 when left out or 0. |
| `max_inflight` | integer, 0 or more | `1024` | The most calls and streams a peer may have running here on one link at once; one past it fails at once. 1024 when left out or 0. |
| `ping_interval` | duration | `"15s"` | How long a link may hear nothing before it is pinged; one that hears nothing for three of them is closed. 15s when left out. |
| `retry_interval` | duration | `"5s"` | The most a dialer waits between attempts at a peer it cannot reach; the waits grow to it, at random within each step. 5s when left out. |
| `slow_timeout` | duration | `"30s"` | How long a ping may wait for its pong, behind everything sent before it, before the link is taken for too slow and closed. 30s when left out. |
| `stream_idle` | duration | `"2m"` | How long a stream, as a model call relayed between roles, may carry nothing either way before it ends. 2m when left out. |
<!-- END GENERATED -->

### `llm.proxy.tokens[]`

<!-- BEGIN GENERATED: llm.proxy.tokens[] -->
<a id="cfg-llm-proxy-tokens"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `hash` | string | required | The SHA-256 of the key the token's secret derives, in hex: what the listener checks a link's proof with, which cannot be used to link. The token itself is not kept. |
| `id` | string | required | The token's ID, 16 hex digits, the part of the token before its secret; unique among the listener's. |
| `name` | string | required | What the token is for, as the pages list it: 1 to 64 characters. |
| `created_at` | integer, 0 or more |  | When the token was made, in seconds since 1970. |
| `expires_at` | integer, 0 or more |  | When the token expires, in seconds since 1970: it is refused from then on, and the links it holds are closed. Never when left out or 0. |
| `members` | list of string |  | The members that first linked with the token, which no other token may link as: a tunnel's node/<name> or proxy/<name>, an LLM role's ID. Written by the listener; revoking the token frees them. |
| `note` | string |  | Anything else about the token, for the pages; up to 1024 bytes. |
<!-- END GENERATED -->

### `llm.proxy.access`

<!-- BEGIN GENERATED: llm.proxy.access -->
<a id="cfg-llm-proxy-access"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `allow` | list of string |  | IP addresses and CIDR prefixes served, as "10.0.0.0/8" or "2001:db8::/32": with any entry here or in allow_files, every address neither holds is refused, unless deny refuses it first. |
| `allow_files` | list of string |  | Files of more allow entries, one on each line, each line told apart by its content: an address or prefix, with what follows # or ; left out, as the lists published for firewalls are written; a range, first-last; an eMule ipfilter.dat line, first - last , level , name, where a level above 127 is not listed; or a PeerGuardian .p2p line, name:first-last. IPv4 addresses of ranges may have leading zeros. Blank lines and lines that begin with #, ; or // are left out; any other line is an error. Read when the config is applied, and applied again when one changes; each at most 64 MiB. |
| `deny` | list of string |  | IP addresses and CIDR prefixes refused, whatever allow holds. |
| `deny_files` | list of string |  | Files of more deny entries, written as allow_files. |
<!-- END GENERATED -->

### `llm.proxy.console`

<!-- BEGIN GENERATED: llm.proxy.console -->
<a id="cfg-llm-proxy-console"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `address` | string | required | The host and port the pages listen on. A host that is not a loopback address needs cert_file and key_file, so that passwords never cross a network in the clear. |
| `users` | list of [object](#cfg-llm-proxy-console-users) | required | Who may log in: at least one user. |
| `access` | [object](#cfg-llm-proxy-console-access) |  | The client addresses the pages serve, deciding before the global access, which applies to the pages too: a connection either refuses is closed as soon as it is accepted. It follows every config applied, without restarting the pages. Set allow to "127.0.0.1" (and "::1") to keep local access whatever the global access says. Every address is served, unless the global access says otherwise, when left out. |
| `cert_file` | string |  | A PEM file with the pages' certificate, followed by any intermediates; with key_file, the pages are served over TLS. |
| `key_file` | string |  | A PEM file with the certificate's private key. |
| `max_conns` | integer, 0 or more | `32` | The most connections the pages keep open at once, a quarter of them kept for those with a login. When they are taken, a new connection closes the oldest of those without one, of the client holding the most, and is closed as it is accepted only when every one has a login; one past a client's share, a quarter of them, is closed too, but for loopback clients. 32 when left out or 0. |
| `max_sessions` | integer, 0 or more | `64` | The most logins kept at once; one more ends the oldest. 64 when left out or 0. |
| `mptcp` | boolean |  | **Not supported yet**: refused by name. Listen the pages with Multipath TCP where the kernel offers it (Linux 5.6+, net.mptcp.enabled), falling back to plain TCP where it does not. Off by default. |
| `session_lifetime` | duration | `"12h"` | How long a login lasts at most, however busy. 12h when left out. |
| `session_timeout` | duration | `"30m"` | How long a login lasts without a request. 30m when left out. |
<!-- END GENERATED -->

### `llm.proxy.console.users[]`

<!-- BEGIN GENERATED: llm.proxy.console.users[] -->
<a id="cfg-llm-proxy-console-users"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `password_hash` | string | required | The bcrypt hash of the user's password, as akit hash-password makes it. |
| `username` | string | required | The user's name. |
<!-- END GENERATED -->

### `llm.proxy.console.access`

<!-- BEGIN GENERATED: llm.proxy.console.access -->
<a id="cfg-llm-proxy-console-access"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `allow` | list of string |  | IP addresses and CIDR prefixes served, as "10.0.0.0/8" or "2001:db8::/32": with any entry here or in allow_files, every address neither holds is refused, unless deny refuses it first. |
| `allow_files` | list of string |  | Files of more allow entries, one on each line, each line told apart by its content: an address or prefix, with what follows # or ; left out, as the lists published for firewalls are written; a range, first-last; an eMule ipfilter.dat line, first - last , level , name, where a level above 127 is not listed; or a PeerGuardian .p2p line, name:first-last. IPv4 addresses of ranges may have leading zeros. Blank lines and lines that begin with #, ; or // are left out; any other line is an error. Read when the config is applied, and applied again when one changes; each at most 64 MiB. |
| `deny` | list of string |  | IP addresses and CIDR prefixes refused, whatever allow holds. |
| `deny_files` | list of string |  | Files of more deny entries, written as allow_files. |
<!-- END GENERATED -->

### `llm.proxy.api`

<!-- BEGIN GENERATED: llm.proxy.api -->
<a id="cfg-llm-proxy-api"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `address` | string | required | The host and port the API listens on: a loopback address serves agents on this machine; a LAN address, or an empty host, serves agents on other machines too, and needs cert_file and key_file, so that keys never cross a network in the clear. |
| `cert_file` | string |  | A PEM file with the API's certificate, followed by any intermediates; with key_file, the API is served over TLS. |
| `first_byte_timeout` | duration | `"5m"` | How long a call may wait for its response to begin. 5m when left out. |
| `key_file` | string |  | A PEM file with the certificate's private key. |
| `max_body_bytes` | integer, 0 or more | `33554432` | The largest request body a call may carry; one past it gets 413. It is held whole, to read the model it names and to send it again when a route cannot serve it. 32 MiB when left out or 0. |
| `max_conns` | integer, 0 or more | `256` | The most connections the API keeps open at once; one past it is closed as soon as it is accepted. 256 when left out or 0. |
| `max_inflight` | integer, 0 or more | `256` | The most calls the API forwards at once; one past it gets 429. 256 when left out or 0. |
| `timeout` | duration | `"30m"` | The most one call may take, to the end of its response. 30m when left out. |
<!-- END GENERATED -->

### `llm.proxy.api_keys[]`

<!-- BEGIN GENERATED: llm.proxy.api_keys[] -->
<a id="cfg-llm-proxy-api-keys"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `hash` | string | required | The SHA-256 of the key, in hex. |
| `id` | string | required | The key's ID, 16 hex digits. |
| `name` | string | required | What the key is for: 1 to 64 characters. |
| `created_at` | integer, 0 or more |  | When the key was made, in seconds since 1970. |
| `prefix` | string |  | The key's first characters, to tell it by on the pages. |
<!-- END GENERATED -->

## WebRTC

`webrtc` holds fit's WebRTC roles ([fit's guide](https://github.com/lesismal/fit/blob/main/docs/webrtc.md)):
a TURN server (`webrtc.turn`, RFC 8656) for peers that cannot reach each other directly; the media
server of the [`whip`](#whip) and [`whep`](#whep) handlers (`webrtc.media`), one UDP port that every
PeerConnection shares; and the relay of the [`webrtc_proxy`](#webrtc_proxy) handler (`webrtc.proxy`),
one UDP port through which the peers of the media servers behind akit reach them. akit reads and
checks them as fit's (I110, [decision 039](../decisions/039-webrtc.md)); `akit run` runs the TURN
server (I111, I112) on akio-turn, the media server of `whip` and `whep` (I113) on akio-webrtc, and
the relay of `webrtc_proxy` (I114). The handlers' `auth`, a `media_auth` policy, is checked by
akit-media's guard (I126).

```fit
webrtc {
	turn {
		listen :3478
		realm example.com
		users alice { password a-password }
		relay_ip 10.0.0.5
	}
}
```

### `webrtc`

<!-- BEGIN GENERATED: webrtc -->
<a id="cfg-webrtc"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `media` | [object](#cfg-webrtc-media) |  | Run akit as a WebRTC media server: the UDP port the PeerConnections of the whip and whep handlers share, the ICE servers told to their peers, and their limits. Routes with whip or whep handlers answer 503 without it. None when left out. **akit:** akio-webrtc's ICE lite `RtcServer` (I113): a publisher answered with the first of its codecs of each kind `codecs` lists, its RTP forwarded to each viewer as it arrives (`Peer::write_rtp`), `max_bitrate` told as REMB and enforced with two seconds' burst, `ice_timeout` as the peers' consent timeouts. With port 0 in `listen`, a free port is found when the server starts, as the answers name it. `/metrics` has fit's media families named `akit_webrtc_media_*`. |
| `proxy` | [object](#cfg-webrtc-proxy) |  | Put media servers behind akit: the UDP port the webrtc_proxy handler's answers name, which relays each peer to the media server that answered it, found by the ICE ufrag of the peer's first STUN request. Routes with webrtc_proxy handlers answer 503 without it. None when left out. **akit:** A UDP listener of the engine (I114): a new peer address's first datagram must be a STUN Binding request of an answered session's ufrag, signed with its pwd; its relay is a UDP socket of its own on the engine (`relay_ip`, a port of the range, one in use skipped), closed after `idle_timeout` without a datagram from the peer (akio's idle timeout of its connection). `/metrics` has fit's proxy families named `akit_webrtc_proxy_*`. |
| `turn` | [object](#cfg-webrtc-turn) |  | Run a TURN server (RFC 8656), which relays UDP for WebRTC peers and other ICE agents that cannot reach each other directly. None when left out. **akit:** akio-turn's server (I111, I112): `SOFTWARE` is `akit`; TCP allocations (RFC 6062) are refused with 442, as fit's. The users, secret, peer rules, access, certificates, bandwidth, quotas, caps and lifetimes change in place; a change of the addresses, realm, relay addresses, port range, nonce secret, stream bounds or `mptcp` starts a new server, the one it replaced drained (new allocations refused with 508) for `-shutdown-timeout`. `/metrics` has fit's TURN families named `akit_turn_*`. |
<!-- END GENERATED -->

### `webrtc.turn`

<!-- BEGIN GENERATED: webrtc.turn -->
<a id="cfg-webrtc-turn"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `listen` | list of string | required | The UDP addresses clients reach the server at, as in ":3478", the port TURN's turn: URIs default to. A change of listen, listen_tcp or listen_tls starts a new server and drains the old one. |
| `realm` | string | required | The realm of the credentials, sent in every challenge: clients derive their key from their name, the realm and their password. A change starts a new server, ending the allocations of the old one when they share an address and draining it otherwise. |
| `relay_ip` | string | required | The address the relayed sockets bind to, one of the host's, not a wildcard; clients are told it, unless public_ip is set. Its family is every allocation's. Peers on it, and on public_ip, are relayed to on the ports of the server's own relayed addresses alone, and on those allowed_peers lists with their port. A change starts a new server. |
| `access` | [object](#cfg-webrtc-turn-access) |  | The client addresses the server serves on listen, listen_tcp and listen_tls, deciding before the global access: a connection it refuses is closed as soon as it is accepted, and the datagrams of a UDP client it refuses are dropped. Peers are not clients: allowed_peers and denied_peers decide those. A change applies to the next client, without starting a new server; the allocations held are kept. |
| `allowed_peers` | list of string |  | The addresses and prefixes, as in "10.1.0.0/16", peers may be at even when denied_peers or the default denial cover them: loopback, private, link-local and other internal ranges are denied unless listed here, so that the relay cannot reach into the network it runs in. An address with a port, as in "10.0.0.5:8189", allows that port alone, which is how a peer on relay_ip itself, such as webrtc.media, is reached. |
| `default_lifetime` | duration | `"10m"` | The lifetime of an allocation whose client asks for less, or for none; clients refresh it before it ends. 10m when left out. Applies to the next allocation or refresh. |
| `denied_peers` | list of string |  | Addresses and prefixes peers may not be at, beyond the internal ranges denied by default; an address with a port denies that port alone. |
| `listen_tcp` | list of string |  | TCP addresses clients reach the server at, as in ":3478", for clients on networks that block UDP: turn:host:3478?transport=tcp. Their allocations relay UDP, and end when their connection closes. |
| `listen_tls` | list of string |  | TLS addresses clients reach the server at, as in ":5349" or ":443", with tls's certificates, for clients that only TLS gets through for: turns:host:5349?transport=tcp. As listen_tcp otherwise. |
| `max_allocations` | integer, 0 or more | `1024` | The most allocations held at once; one more is refused with 508. Each holds a relayed socket on every event loop. 1024 when left out or 0. A change applies to the next allocation; those held past a lowered one are kept until they end. |
| `max_allocations_per_user` | integer, 0 or more | `16` | The most allocations of one username; one more is refused with 486. 16 when left out or 0. Applies to the next allocation. |
| `max_channels` | integer, 0 or more | `64` | The most channels one allocation binds; one more is refused with 508. 64 when left out or 0. Applies to the next request. |
| `max_lifetime` | duration | `"1h"` | The longest lifetime a client may ask for. 1h when left out. Applies to the next allocation or refresh. |
| `max_permissions` | integer, 0 or more | `64` | The most permissions, peer addresses, one allocation holds; one more is refused with 508. A channel's peer counts. 64 when left out or 0. Applies to the next request. |
| `max_stream_message` | integer, 0 or more | `8192` | The largest message a TCP or TLS client may send, and so what its connection buffers of one not yet whole; a connection whose next message claims more is closed. At least 2048. 8 KiB when left out or 0. A change starts a new server. |
| `mptcp` | boolean |  | Listen listen_tcp and listen_tls with Multipath TCP where the kernel offers it (Linux 5.6+, net.mptcp.enabled), falling back to plain TCP where it does not. Off by default; listen's UDP sockets have none. A change of it starts a new server and drains the old one. **akit:** `listen_tcp` and `listen_tls` take plain TCP, as fit on a kernel without Multipath TCP; said when the server starts. |
| `nonce_lifetime` | duration | `"10m"` | How long a nonce is good for; a request with an older one is answered 438 with a fresh one. 10m when left out. Applies to the next nonce. |
| `nonce_secret` | string |  | The key nonces are made with; a random one when left out. Servers behind one load balancer, which may each see a client's requests, share one. A change starts a new server. |
| `port_max` | integer, 0 to 65535 |  | The highest port of the relayed sockets; with port_min. |
| `port_min` | integer, 0 to 65535 |  | The lowest port of the relayed sockets, as a firewall that opens a range expects; with port_max. Ports the kernel picks when both are left out. A change starts a new server. |
| `public_ip` | string |  | The address clients are told for their relayed sockets instead of relay_ip, for a server behind a 1:1 NAT that maps it to relay_ip. Of relay_ip's family. A change starts a new server. |
| `secret` | string |  | The shared secret of time-limited credentials, as coturn's static-auth-secret (use-auth-secret) has it: a username "<expiry in Unix seconds>:<anything>" whose password is the base64 of HMAC-SHA1(secret, username), valid until the expiry. A web service that knows the secret hands them out. |
| `stream_idle_timeout` | duration | `"30s"` | How long a TCP or TLS client's connection may stay open without an allocation, before its first Allocate or after its allocation ended, before it is closed. 30s when left out. A change starts a new server. |
| `tls` | [object](#cfg-webrtc-turn-tls) |  | The certificates of listen_tls, from files, as a listener's tls.certificates has them, and watched as theirs are: a change applies to the next handshake. |
| `user_bandwidth` | integer, 0 or more | `2097152` | The most bytes a second relayed for one username each way, to peers and from them, with a second's worth of burst; datagrams past it are dropped. 2 MiB when left out or 0. |
| `users` | list of [object](#cfg-webrtc-turn-users) |  | The users with fixed credentials. With secret, or alone; at least one of the two. |
<!-- END GENERATED -->

### `webrtc.turn.tls`

<!-- BEGIN GENERATED: webrtc.turn.tls -->
<a id="cfg-webrtc-turn-tls"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `certificates` | list of [object](#cfg-webrtc-turn-tls-certificates) | required | Certificates from files. A client is given the first whose names match the one it asks for, or the first of all when none does or it asks for none. |
<!-- END GENERATED -->

### `webrtc.turn.tls.certificates[]`

<!-- BEGIN GENERATED: webrtc.turn.tls.certificates[] -->
<a id="cfg-webrtc-turn-tls-certificates"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `cert_file` | string | required | A PEM file with the certificate, followed by any intermediates. |
| `key_file` | string | required | A PEM file with the certificate's private key. |
| `disabled` | boolean |  | Keep the certificate and its files in the config but do not serve it: a client is never given it, and the names it had are served by another certificate, ACME or on-demand TLS. The workbench's certificates page turns it off and on. A listener whose certificates are all disabled needs acme or on_demand. |
<!-- END GENERATED -->

### `webrtc.turn.users[]`

<!-- BEGIN GENERATED: webrtc.turn.users[] -->
<a id="cfg-webrtc-turn-users"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `name` | string | required | The username. |
| `key` | string |  | Instead of the password, the long-term key it derives, as coturn's turnadmin -k prints it: MD5(name ":" realm ":" password) in hex, optionally after 0x, so that the password is not kept. |
| `password` | string |  | The password; or key. |
<!-- END GENERATED -->

### `webrtc.turn.access`

<!-- BEGIN GENERATED: webrtc.turn.access -->
<a id="cfg-webrtc-turn-access"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `allow` | list of string |  | IP addresses and CIDR prefixes served, as "10.0.0.0/8" or "2001:db8::/32": with any entry here or in allow_files, every address neither holds is refused, unless deny refuses it first. |
| `allow_files` | list of string |  | Files of more allow entries, one on each line, each line told apart by its content: an address or prefix, with what follows # or ; left out, as the lists published for firewalls are written; a range, first-last; an eMule ipfilter.dat line, first - last , level , name, where a level above 127 is not listed; or a PeerGuardian .p2p line, name:first-last. IPv4 addresses of ranges may have leading zeros. Blank lines and lines that begin with #, ; or // are left out; any other line is an error. Read when the config is applied, and applied again when one changes; each at most 64 MiB. |
| `deny` | list of string |  | IP addresses and CIDR prefixes refused, whatever allow holds. |
| `deny_files` | list of string |  | Files of more deny entries, written as allow_files. |
<!-- END GENERATED -->

### `webrtc.media`

<!-- BEGIN GENERATED: webrtc.media -->
<a id="cfg-webrtc-media"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `listen` | string | required | The UDP address every peer's media reaches akit at, one port all PeerConnections share, as in ":8189". A wildcard host advertises the address of every interface that is up, unless public_ips is set. A change starts the media server again, ending its sessions. |
| `access` | [object](#cfg-webrtc-media-access) |  | The peer addresses the port serves, deciding before the global access: the datagrams of an address it refuses are dropped, so its ICE checks go unanswered. A change applies to the next new address, without starting the media server again; the sessions and addresses served are kept. |
| `codecs` | list of string | `["opus", "VP8", "VP9", "H264", "AV1"]` | The codecs publishers may send, by encoding name: opus, VP8, VP9, H264 and AV1, every one when left out. Each publisher's offer is answered with the first of its codecs of each kind that is listed here, which its viewers must accept. |
| `connect_timeout` | duration | `"30s"` | How long a session may take from its answer to a connected PeerConnection before it is ended. 30s when left out. |
| `ice_servers` | list of [object](#cfg-webrtc-media-ice-servers) |  | STUN and TURN servers the peers are told of in Link headers (RFC 9725), for their side of ICE; akit's side needs none, as it is an ICE lite agent on its own address. |
| `ice_timeout` | duration | `"30s"` | How long a connected peer may be silent, its media and ICE consent checks alike, before its session is ended: a publisher's ends its stream and its viewers. 30s when left out. |
| `key_frame_interval` | duration | `"500ms"` | The least time between two key frame requests (PLI) passed to a publisher, for the viewers that join or lose packets: the rest are dropped. 500ms when left out. |
| `max_bitrate` | integer, 0 or more | `8000000` | The most bits a second a publisher may send: told to it as REMB feedback, which browsers keep under, and enforced with two seconds of burst, past which its packets are dropped. 8000000 when left out or 0. |
| `max_peer_connections` | integer, 0 or more | `1024` | The most PeerConnections at once, publishers' and viewers'; one more offer is answered 503. 1024 when left out or 0. |
| `max_sdp_bytes` | integer, 0 or more | `32768` | The largest offer taken; a larger one is answered 413. 32 KiB when left out or 0. |
| `max_streams` | integer, 0 or more | `64` | The most streams published at once; one more publisher is answered 503. 64 when left out or 0. |
| `max_viewers` | integer, 0 or more | `256` | The most viewers of one stream; one more is answered 503. Each packet a publisher sends is sent again to every viewer, on the worker that received it. 256 when left out or 0. |
| `public_ips` | list of string |  | The addresses peers are told to reach the port at, with its port, instead of the interfaces' own: a server behind a 1:1 NAT, or a load balancer that forwards the port unchanged. A change starts the media server again. |
| `turn_credential_ttl` | duration | `"1h"` | How long the TURN credentials an answer carries are good for. 1h when left out. |
| `turn_urls` | list of string |  | URLs of akit's own TURN server, webrtc.turn, as peers reach it, as in "turn:turn.example.com:3478": each answer's Link headers carry them with time-limited credentials made from webrtc.turn's secret, which must be set. |
<!-- END GENERATED -->

### `webrtc.media.access`

<!-- BEGIN GENERATED: webrtc.media.access -->
<a id="cfg-webrtc-media-access"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `allow` | list of string |  | IP addresses and CIDR prefixes served, as "10.0.0.0/8" or "2001:db8::/32": with any entry here or in allow_files, every address neither holds is refused, unless deny refuses it first. |
| `allow_files` | list of string |  | Files of more allow entries, one on each line, each line told apart by its content: an address or prefix, with what follows # or ; left out, as the lists published for firewalls are written; a range, first-last; an eMule ipfilter.dat line, first - last , level , name, where a level above 127 is not listed; or a PeerGuardian .p2p line, name:first-last. IPv4 addresses of ranges may have leading zeros. Blank lines and lines that begin with #, ; or // are left out; any other line is an error. Read when the config is applied, and applied again when one changes; each at most 64 MiB. |
| `deny` | list of string |  | IP addresses and CIDR prefixes refused, whatever allow holds. |
| `deny_files` | list of string |  | Files of more deny entries, written as allow_files. |
<!-- END GENERATED -->

### `webrtc.media.ice_servers[]`

<!-- BEGIN GENERATED: webrtc.media.ice_servers[] -->
<a id="cfg-webrtc-media-ice-servers"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `urls` | list of string | required | The server's stun:, stuns:, turn: or turns: URLs. |
| `credential` | string |  | A TURN server's password. |
| `username` | string |  | A TURN server's username. |
<!-- END GENERATED -->

### `webrtc.proxy`

<!-- BEGIN GENERATED: webrtc.proxy -->
<a id="cfg-webrtc-proxy"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `listen` | string | required | The UDP address peers reach the media servers behind akit at, one port for them all, as in ":8190": the proxied answers name it as their only candidate. A wildcard host advertises the address of every interface that is up, unless public_ips is set. A change ends every relay and session. |
| `access` | [object](#cfg-webrtc-proxy-access) |  | The peer addresses the port relays, deciding before the global access: the datagrams of an address it refuses are dropped. A change applies to the next new address, without ending a session or relay; the addresses relayed are kept. |
| `idle_timeout` | duration | `"30s"` | How long a relayed peer address may send nothing before its relay is closed, whatever its media server sends it; ICE's consent checks, every 5 seconds or so, keep a live one open. 30s when left out. |
| `max_relays` | integer, 0 or more | `4096` | The most peer addresses relayed at once, each with a UDP socket of its own toward its media server; past it, a new address's STUN request is dropped. A session relays at most 8 of its peer's addresses. 4096 when left out or 0. |
| `max_sessions` | integer, 0 or more | `4096` | The most sessions proxied at once; one more offer is answered 503 before it reaches a media server. 4096 when left out or 0. |
| `port_max` | integer, 0 to 65535 |  | The highest local port of the sockets toward the media servers; with port_min. The range bounds the relays at once, beside max_relays. |
| `port_min` | integer, 0 to 65535 |  | The lowest local port of the sockets toward the media servers, for a firewall in front of them that admits a range; with port_max. A port in use is skipped, and a peer address that finds the range full is dropped. Ports the kernel picks when both are left out. Applies to the next relay. |
| `public_ips` | list of string |  | The addresses peers are told to reach the port at, with its port, instead of the interfaces' own: a server behind a 1:1 NAT. Applies to the next answer. |
| `relay_ip` | string |  | The address the sockets toward the media servers leave from, one of the host's, for a firewall in front of them that admits one source address, or a host with several interfaces. Of the media servers' family: a media address of the other family is not relayed. The route's pick when left out. Applies to the next relay. |
| `session_timeout` | duration | `"30s"` | How long a session is kept with nothing relayed for it: from its answer until its peer's first request, and after its last relay ends. Its ufrags are forgotten then, and its URL answers 404. 30s when left out. |
<!-- END GENERATED -->

### `webrtc.proxy.access`

<!-- BEGIN GENERATED: webrtc.proxy.access -->
<a id="cfg-webrtc-proxy-access"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `allow` | list of string |  | IP addresses and CIDR prefixes served, as "10.0.0.0/8" or "2001:db8::/32": with any entry here or in allow_files, every address neither holds is refused, unless deny refuses it first. |
| `allow_files` | list of string |  | Files of more allow entries, one on each line, each line told apart by its content: an address or prefix, with what follows # or ; left out, as the lists published for firewalls are written; a range, first-last; an eMule ipfilter.dat line, first - last , level , name, where a level above 127 is not listed; or a PeerGuardian .p2p line, name:first-last. IPv4 addresses of ranges may have leading zeros. Blank lines and lines that begin with #, ; or // are left out; any other line is an error. Read when the config is applied, and applied again when one changes; each at most 64 MiB. |
| `deny` | list of string |  | IP addresses and CIDR prefixes refused, whatever allow holds. |
| `deny_files` | list of string |  | Files of more deny entries, written as allow_files. |
<!-- END GENERATED -->

## Media auth

`media_auth` lists fit's named policies of who may publish and play which streams
([fit's guide](https://github.com/lesismal/fit/blob/main/docs/streaming.md#auth)): static tokens
(or their SHA-256), users with a password or a bcrypt hash, a secret that signs the tokens
`akit media-token` issues, and the actions anyone may take. The streaming role's listeners and the
media handlers name a policy with `auth`, checked by the stream's path. akit reads and checks the
policies as fit does (I120), and `akit run` applies them (I121). A policy's `keys` are read since I143,
when `media_tokens` came, and its `url_signing` since I144.

```fit
media_auth live {
	public play
	tokens studio {
		token_sha256 9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08
		publish live/*
	}
}
```

### `media_auth[]`

<!-- BEGIN GENERATED: media_auth[] -->
<a id="cfg-media-auth"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `name` | string | required | The policy's name, which the auth param of whip, whep and webrtc_proxy, and the media roles, refer to it by. Letters, digits, '_', '.' and '-'. |
| `keys` | list of [object](#cfg-media-auth-keys) |  | A keyring of signing keys, each a name and its secret or secret_file, in place of secret or secret_file: a token is signed with one key and checked against every key, so rotating one key, as the handler media_tokens does, refuses only the tokens that key signed and the others stay good. One of the two: keys, or secret/secret_file. None when left out. |
| `public` | list of string: `publish`, `play` |  | The actions anyone may take without credentials, as ["play"] for streams anyone may watch and only some may publish. None when left out: every request needs credentials. |
| `secret` | string |  | The key, at least 16 bytes, that tokens akit issues are signed with (HMAC-SHA256): akit media-token's and the media pages' logins. Tokens are good for this policy alone, until their expiry. When left out, a random key of the process's signs the pages' logins, which a restart forgets; akit media-token needs it. Or secret_file, one of the two, or keys. |
| `secret_file` | string |  | A file holding the secret tokens are signed with, read each time the config is applied: the handler media_tokens rotates it, and every token signed before is refused. At least 16 bytes, its line breaks at the end aside. Or secret, one of the two, or keys. None when left out: a random key of the process's signs, which a restart forgets. |
| `token_ttl` | duration | `"12h"` | How long a token akit issues is good for, unless akit media-token's -ttl says otherwise. 12h when left out. |
| `tokens` | list of [object](#cfg-media-auth-tokens) |  | Static bearer tokens, each with the streams it may publish and play: sent as Authorization: Bearer, a token query parameter or the fit_media_token cookie. |
| `url_signing` | [object](#cfg-media-auth-url-signing) |  | Turns on playback URLs that expire: URLs signed for one viewer and one resource (an item of vod, a stream of hls or httpflv) with the policy's secret or a key of its keys, as media_tokens' /urls issues them, and checked by those handlers on every playlist, segment and subtitle, at once and without a callback. Needs secret, secret_file or keys. Off when left out. **akit:** Checked on the I/O thread with no callback (I144): the MAC, the expiry, the address, `Referer` and `Origin`, then the session's entry in a table of the policy's own, kept across reloads. A URL fit signs plays on akit, and one akit signs on fit, given the same secret, keys and policy name (decision 043). A refusal is 403 `the playback URL is refused: <reason>`, a new session past `max_tracked_sessions` 503. |
| `users` | list of [object](#cfg-media-auth-users) |  | Users with a password, each with the streams they may publish and play: sent as Authorization: Basic, as user and pass query parameters where a protocol has no header (RTMP, SRT), or RTSP's Digest. They also log in to akit's media pages, which hand out tokens signed with secret. |
<!-- END GENERATED -->

### `media_auth[].tokens[]`

<!-- BEGIN GENERATED: media_auth[].tokens[] -->
<a id="cfg-media-auth-tokens"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `name` | string |  | What the token is called in logs, which never show the token itself: token:<name>, or token when left out. |
| `play` | list of string |  | The streams the token may play, as publish lists them. None when left out. |
| `publish` | list of string |  | The streams the token may publish, by name or path, with * matching any run of characters, '/' among them, as live/* or room1-*. None when left out. |
| `token` | string |  | The token, at least 16 characters. Or token_sha256, one of the two. |
| `token_sha256` | string |  | Instead of the token, its SHA-256 in hex, so that the config does not hold it, as sha256sum prints it for the token alone, without a newline: printf %s "$TOKEN" \| sha256sum. |
<!-- END GENERATED -->

### `media_auth[].users[]`

<!-- BEGIN GENERATED: media_auth[].users[] -->
<a id="cfg-media-auth-users"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `name` | string | required | The user's name; it may not contain a colon or a control character. |
| `password` | string |  | The user's password. A user with one can also log in with RTSP's Digest, which needs the password itself. Or password_hash, one of the two. |
| `password_hash` | string |  | Instead of the password, its bcrypt hash, as akit hash-password makes it: Basic and the query's user and pass only, checked off akio's I/O threads. A password once found right is remembered, as a keyed SHA-256, so that the next check is at once. |
| `play` | list of string |  | The streams the user may play. None when left out. |
| `publish` | list of string |  | The streams the user may publish, as a token's publish lists them. None when left out. |
<!-- END GENERATED -->

### `media_auth[].keys[]`

<!-- BEGIN GENERATED: media_auth[].keys[] -->
<a id="cfg-media-auth-keys"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `key` | string | required | The key's name: 1 to 64 letters, digits, '_', '.', '~' and '-', which a media_tokens request names to sign with it, and a revoke to rotate it. |
| `secret` | string |  | The key's secret, at least 16 bytes. Or secret_file, one of the two. |
| `secret_file` | string |  | A file holding the key's secret, read each time the config is applied; the handler media_tokens rotates this file to refuse just the tokens this key signed. At least 16 bytes, its line breaks at the end aside. Or secret, one of the two. |
<!-- END GENERATED -->

### `media_auth[].url_signing`

Playback URLs that expire (I144): the site's backend, or `media_tokens`' `POST <prefix>/urls`, signs
a URL for one viewer and one resource, the path prefix of an item of `vod` or of a stream of `hls` or
`httpflv`; a playlist fetched with it hands what it names a grant of its own, in the query of every
URI or as the cookie `akit_media_grant`. The URLs are fit's byte for byte (decision 043): one fit
signs plays on akit given the same secret and policy name, and the other way round.

<!-- BEGIN GENERATED: media_auth[].url_signing -->
<a id="cfg-media-auth-url-signing"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `bind_address` | string: `ip`, `subnet` | `"ip"` | How a URL issued for a viewer's address is bound to it: ip, to that address alone, or subnet, to its /24 for IPv4 and its /64 for IPv6, for viewers whose address changes within their network. A URL issued without an address is good from anywhere. ip when left out. |
| `cookie` | boolean |  | Hands the grant on as the cookie fit_media_grant, on the resource's path and HttpOnly, rather than in the query of every URI a playlist names, for players that drop a playlist's query parameters. The URL the player starts from keeps its query. Off when left out. **akit:** The cookie is `akit_media_grant` (fit's `fit_media_grant`, decision 037); the URLs and grants themselves are fit's, byte for byte (decision 043). |
| `max_sessions` | integer, 0 or more |  | The most playback sessions one subject may have at once, a session being a URL's sid, playing while it fetches within session_idle; past it, on_limit says what happens. No cap when left out or 0. |
| `max_tracked_sessions` | integer, 0 or more | `100000` | The most sessions the policy keeps track of, of all its subjects; a new session past it is answered 503. 100000 when left out or 0. |
| `on_limit` | string: `refuse`, `end_oldest` | `"refuse"` | What a new session past max_sessions does: refuse, answered 403, or end_oldest, which ends the subject's session that started first, whose next request is answered 403. refuse when left out. |
| `origins` | list of string |  | The origins whose scripts may fetch the URLs, as referers lists them, matched against a request's Origin: a request with another Origin is answered 403, one without any let through. Any when left out. |
| `play_grace` | duration | `"30m"` | How long the grant a playlist hands its segments, init segments, keys and subtitles lives past the later of the URL's expiry and the item's end, played from when the playlist is fetched: so that a film does not stop halfway, nor after a pause, while the URL itself dies soon. A live stream's grant lives this long past the URL's expiry. 30m when left out. |
| `referers` | list of string |  | The origins of the pages that may play the URLs, as https://www.example.com or https://*.example.com, * matching any run of characters, matched against the origin of a request's Referer: a request with another Referer is answered 403, one without any let through. Any when left out. |
| `session_idle` | duration | `"2m"` | How long a session may go without a request and still count as playing. 2m when left out. |
| `trusted_proxies` | list of string |  | The addresses ("10.0.0.1") and networks ("10.0.0.0/8") of proxies in front of akit, whose X-Forwarded-For is believed when a URL bound to an address is checked: the viewer is the last address in it that is not one of them. None when left out: the viewer is the connection's peer. |
| `ttl` | duration | `"10m"` | How long a URL media_tokens' /urls issues is good for when the request names no ttl, and at most the route's max_ttl. 10m when left out. |
<!-- END GENERATED -->

## Streaming

`streaming` is fit's streaming role ([fit's guide](https://github.com/lesismal/fit/blob/main/docs/streaming.md)):
one media hub, on akio-media, where a stream is published once by its path, over RTMP, RTSP, SRT
or WHIP, and played over any of them and over HTTP-FLV, HLS and WHEP. akit reads and checks the
role as fit does (I120), and `akit run` runs it (I122; its `webrtc` port from I124; its `channels`
from I145, its `push` from I146). Not read yet: Multipath TCP.

```fit
media_auth live { public play; tokens studio { token 0123456789abcdef-studio; publish live/* } }

streaming {
	rtmp { listen :1935; auth live }
	srt { listen :8890; auth live }
}
```

### `streaming`

<!-- BEGIN GENERATED: streaming -->
<a id="cfg-streaming"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `access` | [object](#cfg-streaming-access) |  | The client addresses the rtmp, rtsp, srt and webrtc listeners serve, deciding before the global access: a connection it refuses is closed as soon as it is accepted, and the datagrams of an srt caller or webrtc peer it refuses are dropped. A change applies to the next connection and peer, without starting a listener again; those connected are kept. |
| `channels` | list of [object](#cfg-streaming-channels) |  | Channels: items of a media_library played into the hub as live streams, in order, shuffled, looped or on a schedule, paced by their timestamps, which run on from one item to the next; every egress plays them under its auth. A reload changes a channel in place, from its next item. At most 256. None when left out. |
| `gop_cache_bytes` | integer, 0 or more | `8388608` | The bytes each stream keeps of its latest group of pictures, from its last key frame on, so that a new player starts at once with a picture; a group that outgrows it is dropped and caching starts again at the next key frame. 8 MiB when left out or 0. |
| `max_players` | integer, 0 or more | `256` | The most players of one stream at once, over every protocol, HLS counting once a stream and format; one more is refused. Each packet a publisher sends is handed to every player on the worker that received it. 256 when left out or 0. |
| `max_streams` | integer, 0 or more | `64` | The most streams at once, each a path with a publisher or players waiting for one; one more publisher is refused. 64 when left out or 0. A change of max_streams, max_players or gop_cache_bytes starts the hub again, ending every stream and connection. |
| `push` | list of [object](#cfg-streaming-push) |  | Outside RTMP or SRT servers, as a CDN's ingest, that streams of the hub are relayed to, each reconnected with backoff when it drops; a channel's own push lists its own. A reload keeps a target whose stream, url and connect_timeout are unchanged connected. At most 256 in all. None when left out. |
| `rtmp` | [object](#cfg-streaming-rtmp) |  | Take and play streams over RTMP, as rtmp://host/app/stream: OBS and ffmpeg publish, players play. None when left out. |
| `rtsp` | [object](#cfg-streaming-rtsp) |  | Take and play streams over RTSP 1.0 with interleaved RTP (RTP/AVP/TCP), as rtsp://host/app/stream. None when left out. |
| `srt` | [object](#cfg-streaming-srt) |  | Take and play streams over SRT, MPEG-TS on UDP, the stream named by the caller's stream ID. None when left out. |
| `webrtc` | [object](#cfg-streaming-webrtc) |  | The UDP port the PeerConnections of the stream_whip and stream_whep handlers share, which publish into the hub with WHIP and play from it with WHEP. Routes with those handlers answer 503 without it. None when left out. |
<!-- END GENERATED -->

### `streaming.rtmp`

<!-- BEGIN GENERATED: streaming.rtmp -->
<a id="cfg-streaming-rtmp"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `listen` | string | required | The TCP address RTMP clients connect to, as in ":1935". A change of any field but auth starts the listener again, closing its connections. |
| `auth` | string |  | The media_auth policy a publish and a play must satisfy, by the stream's path, app/stream: credentials go in the query of the stream name or the app, as rtmp://host/live/cam?token=T or ?user=U&pass=P. A refusal is answered with NetStream.Publish.Unauthorized or NetStream.Play.Failed and the connection closed. Everyone may publish and play when left out. A change applies to the next publish and play. **akit:** A refusal is answered with fit's statuses, `NetStream.Publish.Unauthorized` for a publish (its description says when the password is still being checked: try again) and `NetStream.Play.Failed` for a play, with no `Play.Start` (akio A263). |
| `handshake_timeout` | duration | `"10s"` | How long a client may take from connecting to publishing or playing. 10s when left out. **akit:** Bounds both the RTMP handshake (C0 to C2) and the time to a first accepted publish or play (akio-media's `start_timeout`, akio A263). |
| `idle_timeout` | duration | `"30s"` | How long a publisher may send nothing, and a player's output not move, before its connection is closed. 30s when left out. |
| `max_conns` | integer, 0 or more | `1024` | The most connections at once; one more is closed as it opens. 1024 when left out or 0. |
| `max_message_bytes` | integer, 0 or more | `8388608` | The largest RTMP message a client may send, a video frame among them; a larger one closes its connection. 8 MiB when left out or 0. |
| `mptcp` | boolean |  | **Not supported yet**: refused by name. Listen the RTMP connections with Multipath TCP where the kernel offers it (Linux 5.6+, net.mptcp.enabled), falling back to plain TCP where it does not. Off by default. |
| `play_wait` | duration |  | How long a player may wait for a stream with no publisher yet, or for the next one after its publisher leaves. A play of a stream without a publisher fails at once when left out. |
<!-- END GENERATED -->

### `streaming.rtsp`

<!-- BEGIN GENERATED: streaming.rtsp -->
<a id="cfg-streaming-rtsp"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `listen` | string | required | The TCP address RTSP clients connect to, as in ":8554". RTP goes interleaved on the same connection (RTP/AVP/TCP); a SETUP asking for UDP is answered 461, which ffmpeg and most players then retry over TCP. A change of any field but auth starts the listener again, closing its connections. |
| `auth` | string |  | The media_auth policy RTSP requests must satisfy, by the stream's path: ANNOUNCE publish and DESCRIBE play on the stream their URL names, RECORD publish and PLAY play on the stream of the connection's session (one whose URL names another stream is refused with 455), and a SETUP play on its stream, or once a session is set up, play or publish on the session's. Credentials are a user with a plaintext password by Digest, a user by Basic when auth_methods offers it, or a token in the URL's query, as rtsp://host/live/cam?token=T. A refusal is 401 with the challenges, or 403. Everyone may publish and play when left out. A change applies to the next request. **akit:** Each request is checked in akio-media's request hook, as fit's (akio A264): credentials are Digest or Basic, as `auth_methods` offers, or the URL's query, a track's control after it as ffmpeg writes it; a refusal is 401 with the challenges, 403, or 503 while a password's hash is checked. |
| `auth_methods` | list of string: `digest`, `basic` |  | The schemes a 401 offers for users: digest, which needs a user's plaintext password, and basic, which sends the password in the clear and is the only one a password_hash user can use. ["digest"] when left out. |
| `idle_timeout` | duration | `"60s"` | How long a connection without a session may go without a request before it is closed. 60s when left out. |
| `max_conns` | integer, 0 or more | `1024` | The most connections at once; one more is closed as it opens. 1024 when left out or 0. |
| `mptcp` | boolean |  | **Not supported yet**: refused by name. Listen the RTSP connections with Multipath TCP where the kernel offers it (Linux 5.6+, net.mptcp.enabled), falling back to plain TCP where it does not. Off by default. |
| `play_wait` | duration |  | How long a player may outlive its stream's publisher, waiting for the next one. A player ends with its publisher when left out. |
| `realm` | string | `"fit"` | The realm of the challenges, which Digest's response is computed with. fit when left out. |
| `session_timeout` | duration | `"60s"` | How long a session may go without a request, RTCP or, while recording, RTP before it and its connection end; clients are told so in the Session header and send keep-alives. 60s when left out. |
<!-- END GENERATED -->

### `streaming.srt`

<!-- BEGIN GENERATED: streaming.srt -->
<a id="cfg-streaming-srt"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `listen` | string | required | The UDP address SRT callers reach, as in ":8890". A change of any field but auth starts the listener again, ending its sessions. |
| `auth` | string |  | The media_auth policy a caller must satisfy, publish for m=publish and play otherwise, by the stream ID's resource: a token as s= (#!::r=live/cam,m=publish,s=T), a user and password as u= and s=, or token, or user and pass, in the resource's query (live/cam?token=T). A refusal rejects the handshake with 1401 (unauthorized) or 1403 (forbidden). Everyone may publish and play when left out. A change applies to the next caller. **akit:** A token in the access control syntax's resource (`#!::r=live/cam?token=T,m=publish`) is refused with 1400 until akio A265: give it as `s=`, or in a plain stream ID's query (`live/cam?token=T`). |
| `latency` | duration | `"120ms"` | The receive latency asked for, the time a packet may take to be sent again when lost; the caller's wins when larger. 120ms when left out. |
| `max_conns` | integer, 0 or more | `1024` | The most sessions at once; one more caller is rejected with 1402. 1024 when left out or 0. |
| `passphrase` | string |  | Encrypt every session with this passphrase, 10 to 79 characters, which callers must have too (pbkeylen 16). Unencrypted when left out. |
| `peer_idle_timeout` | duration | `"5s"` | How long a peer may send nothing, keep-alives included, before its session ends. 5s when left out. |
| `play_wait` | duration |  | How long a player may wait for a stream with no publisher yet, or for the next one after its publisher leaves. A caller playing a stream without a publisher is rejected with 1404 when left out. |
<!-- END GENERATED -->

### `streaming.webrtc`

<!-- BEGIN GENERATED: streaming.webrtc -->
<a id="cfg-streaming-webrtc"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `listen` | string | required | The UDP address every peer's media reaches akit at, one port all the role's PeerConnections share, as in ":8188"; not webrtc.media's. A wildcard host advertises every interface's address that is up, unless public_ips is set. A change of any field starts it again, ending its sessions. **akit:** A port of 0 is chosen before the listener binds it, the answers having to name it (akio A268). |
| `connect_timeout` | duration | `"15s"` | How long a session may take from its answer to a connected PeerConnection before it is ended; once connected, ICE consent bounds it. 15s when left out. |
| `ice_servers` | list of [object](#cfg-streaming-webrtc-ice-servers) |  | STUN and TURN servers the peers are told of in Link headers (RFC 9725), for their side of ICE; akit's is an ICE lite agent on its own address. |
| `max_offer_bytes` | integer, 0 to 65536 | `32768` | The largest offer taken; a larger one is answered 400. At most 64 KiB. 32 KiB when left out or 0. |
| `max_sessions` | integer, 0 or more | `256` | The most WHIP and WHEP sessions at once; one more offer is answered 503. 256 when left out or 0. |
| `play_wait` | duration |  | How long a WHEP offer may wait for a stream with no publisher yet, its request held, before it is answered 404. Answered 404 at once when left out. **akit:** Not acted on until akio A267: a WHEP offer for a stream with no publisher is answered 404 at once, and `akit run` logs a warning when it is set. A WHEP viewer whose publisher leaves is ended at once, where fit's waits 10 seconds for the next one. |
| `public_ips` | list of string |  | The addresses peers are told to reach the port at instead of the interfaces' own, as behind a 1:1 NAT. |
<!-- END GENERATED -->

### `streaming.webrtc.ice_servers[]`

<!-- BEGIN GENERATED: streaming.webrtc.ice_servers[] -->
<a id="cfg-streaming-webrtc-ice-servers"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `urls` | list of string | required | The server's stun:, stuns:, turn: or turns: URLs. |
| `credential` | string |  | A TURN server's password. |
| `username` | string |  | A TURN server's username. |
<!-- END GENERATED -->

### `streaming.access`

<!-- BEGIN GENERATED: streaming.access -->
<a id="cfg-streaming-access"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `allow` | list of string |  | IP addresses and CIDR prefixes served, as "10.0.0.0/8" or "2001:db8::/32": with any entry here or in allow_files, every address neither holds is refused, unless deny refuses it first. |
| `allow_files` | list of string |  | Files of more allow entries, one on each line, each line told apart by its content: an address or prefix, with what follows # or ; left out, as the lists published for firewalls are written; a range, first-last; an eMule ipfilter.dat line, first - last , level , name, where a level above 127 is not listed; or a PeerGuardian .p2p line, name:first-last. IPv4 addresses of ranges may have leading zeros. Blank lines and lines that begin with #, ; or // are left out; any other line is an error. Read when the config is applied, and applied again when one changes; each at most 64 MiB. |
| `deny` | list of string |  | IP addresses and CIDR prefixes refused, whatever allow holds. |
| `deny_files` | list of string |  | Files of more deny entries, written as allow_files. |
<!-- END GENERATED -->

## Media 
### `streaming.channels[]`

Channels (I145): items of a media library played into the hub as live streams, in order, shuffled,
looped or on a schedule in a time zone, paced by their timestamps, which run on from one item to the
next; every egress plays them under its auth. A reload changes a channel in place from its next
item; the Admin API lists them and starts, stops and skips them at `/streaming/channels`. A
channel with `encrypt` (I147) plays over HLS under keys of its library's secret, as fit derives
them, which an `hls` handler with `auth` alone serves; a reload that changes its encryption starts
its HLS again under the new one.

```fit
media_library films { roots /srv/films }

streaming {
	rtmp { listen :1935 }
	channels tv/films {
		library films
		items films/bbb sintel
		schedule { at "mon-fri 20:00"; item sintel }
		time_zone Asia/Shanghai
	}
}
```

<!-- BEGIN GENERATED: streaming.channels[] -->
<a id="cfg-streaming-channels"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `library` | string | required | The media_library the channel's items are of. |
| `name` | string | required | The stream the channel publishes into the hub, as tv/films: every egress of the streaming role plays it by that path, under its auth, as rtmp://host/tv/films or /hls/tv/films/index.m3u8. Parts of letters, digits, '.', '_', '~' and '-', split at '/'. A channel renamed is another channel: the old one ends. **akit:** Run by `akit run` (I145): each channel paced on akio's timer thread (`akio::timer::after_send`, A296), its samples read on its library's file pool. `/metrics` has fit's channel families named `akit_streaming_channel*`; the Admin API serves `/streaming/channels`. |
| `encrypt` | boolean |  | Encrypts the channel's HLS segments with AES-128 (METHOD=AES-128), fMP4 and MPEG-TS alike, under a key derived from the library's secret, which the hls handler serves only to a request its auth lets play the channel; so that segments copied, as a CDN keeps them, do not play without it. Needs the library's secret or secret_file. Low-Latency HLS parts are encrypted too, each on its own. The other egresses play the channel as before, under their auth. Off when left out. **akit:** Run by `akit run` (I147): akio-media's HLS muxer encrypts the channel's segments and parts, a key every `key_rotation` segments, each derived from the library's secret as fit derives it, of `<stream>/<session>` and its number, a muxer started again having a session of its own. Its keys are named `key-<n>.key` beside the segments (`key-<n>.key?format=ts` for MPEG-TS), where fit names them `key-<session>-<n>.key`: a player follows the playlist either way (decision 043). |
| `items` | list of string |  | The IDs of the library's items the channel plays, in this order unless order is shuffle, and again from the first when loop is on; between the schedule's slots too. An item the library does not hold, or cannot serve, is skipped. At most 10000. |
| `key_rotation` | integer, 0 to 100000 | `10` | With encrypt, how many segments one key encrypts before the next takes over, so that a key handed out opens a few segments only. 10 when left out or 0. |
| `loop` | boolean | `true` | Play items again from the first once the last has played. With loop off, the channel goes quiet after the last, staying published, until its next slot, or until the Admin API stops and starts it, which plays the list again from the first. On when left out. |
| `max_buffer_bytes` | integer, 0 or more | `16777216` | The most bytes read ahead and not yet sent, whatever read_ahead says, at least 1 MiB; a sample larger than it ends its item. 16 MiB when left out or 0. |
| `order` | string: `sequence`, `shuffle` | `"sequence"` | The order items are played in: sequence, as listed, or shuffle, every item once in a random order each time round. sequence when left out. |
| `push` | list of [object](#cfg-streaming-channels-push) |  | Outside servers the channel is relayed to, as streaming's push names them, their stream being the channel's. |
| `read_ahead` | duration | `"3s"` | How much of the items is read ahead of what is sent, on the library's file pool, so that a slow disk does not stall the channel and the next item follows the last without a gap. 500ms to 1m. 3s when left out. |
| `rendition` | string |  | The rendition played of each item, by its name, as 720p; one an item lacks plays its best instead. The rendition with the most pixels, the highest bit rate among equals, when left out. |
| `schedule` | list of [object](#cfg-streaming-channels-schedule) |  | Items started at set times, in time_zone, cutting what plays: daily, on days of the week, or once. A slot whose time has passed while its item would still be playing, when the channel starts, is joined where it would be. Between slots the channel plays items, or goes quiet without them. At most 1000. |
| `time_zone` | string | `"UTC"` | The IANA time zone the schedule's times are in, as Asia/Shanghai or Local for the host's. UTC when left out. **akit:** Its form is checked when the config is read; the zone itself is loaded from the system's zoneinfo files when the role applies the config, which reports a zone it does not know (decision 043). |
<!-- END GENERATED -->

### `streaming.channels[].schedule[]`

<!-- BEGIN GENERATED: streaming.channels[].schedule[] -->
<a id="cfg-streaming-channels-schedule"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `at` | string | required | When the slot starts, in the channel's time_zone: HH:MM or HH:MM:SS every day; days of the week before it, as mon,wed,fri 20:00 or sat-sun 09:30; or a date, as 2026-12-31 23:00, once. |
| `item` | string | required | The ID of the library's item the slot plays, from its start. |
<!-- END GENERATED -->
library

`m
### `streaming.channels[].push[]`

A channel's push targets (I146), as `streaming.push`'s, their stream the channel's.

<!-- BEGIN GENERATED: streaming.channels[].push[] -->
<a id="cfg-streaming-channels-push"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `url` | string | required | Where the stream is sent: rtmp://host[:port]/app/stream, or rtmps://, publishing to an RTMP server as a CDN's ingest takes it; or srt://host:port?streamid=...&passphrase=...&latency=ms, calling an SRT listener with MPEG-TS. The URL is a secret, its stream key with it: the Admin API and the logs show its scheme, host and app alone. **akit:** `rtmps://` runs over TLS, on port 443 when the URL names none, the server's certificate checked against the system's roots (akio A297). An RTMP push is tried again on its own backoff, `retry_min` doubling up to `retry_max`, whenever its client ends, a refusal for credentials included, as fit's; its client tells it each state and its bytes (A298). |
| `connect_timeout` | duration | `"10s"` | How long connecting may take, the RTMP handshake and publish or the SRT handshake. 10s when left out. |
| `name` | string |  | The target's name in the Admin API and the metrics, unique among the push targets. The stream's name and the target's place among the stream's when left out, as tv/films#1. |
| `retry_max` | duration | `"30s"` | The longest a retry waits. 30s when left out. |
| `retry_min` | duration | `"1s"` | How long the first retry waits, after a target refuses, drops or cannot be reached, or the stream is not published; each retry waits twice the last, up to retry_max, and a push that has stayed up retry_max starts again from retry_min. 1s when left out. |
| `stream` | string |  | The stream of the hub relayed, as live/cam or a channel's name. Required in streaming's push; a channel's push targets relay the channel. |
<!-- END GENERATED -->

### `streaming.push[]`

Push targets (I146): streams of the hub relayed to outside RTMP or SRT servers, as a CDN's ingest,
each connected again with backoff when it drops; their state at the Admin API's
`/streaming/push`. An SRT target is dialed on the role's engine and its stream muxed into MPEG-TS;
an RTMP target is akio-media's RTMP push, which tells the push each state it enters and its bytes,
the push trying it again on its own backoff (akio API request A298). `rtmps://` runs over TLS, on 443 when the URL names no
port (A297).

```fit
streaming {
	rtmp { listen :1935 }
	push { stream live/cam; url rtmp://ingest.example.com/live/stream-key; retry_max 1m }
}
```

<!-- BEGIN GENERATED: streaming.push[] -->
<a id="cfg-streaming-push"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `url` | string | required | Where the stream is sent: rtmp://host[:port]/app/stream, or rtmps://, publishing to an RTMP server as a CDN's ingest takes it; or srt://host:port?streamid=...&passphrase=...&latency=ms, calling an SRT listener with MPEG-TS. The URL is a secret, its stream key with it: the Admin API and the logs show its scheme, host and app alone. **akit:** `rtmps://` runs over TLS, on port 443 when the URL names none, the server's certificate checked against the system's roots (akio A297). An RTMP push is tried again on its own backoff, `retry_min` doubling up to `retry_max`, whenever its client ends, a refusal for credentials included, as fit's; its client tells it each state and its bytes (A298). |
| `connect_timeout` | duration | `"10s"` | How long connecting may take, the RTMP handshake and publish or the SRT handshake. 10s when left out. |
| `name` | string |  | The target's name in the Admin API and the metrics, unique among the push targets. The stream's name and the target's place among the stream's when left out, as tv/films#1. |
| `retry_max` | duration | `"30s"` | The longest a retry waits. 30s when left out. |
| `retry_min` | duration | `"1s"` | How long the first retry waits, after a target refuses, drops or cannot be reached, or the stream is not published; each retry waits twice the last, up to retry_max, and a push that has stayed up retry_max starts again from retry_min. 1s when left out. |
| `stream` | string |  | The stream of the hub relayed, as live/cam or a channel's name. Required in streaming's push; a channel's push targets relay the channel. |
<!-- END GENERATED -->
edia_library` lists fit's named media libraries
([fit's guide](https://github.com/lesismal/fit/blob/main/docs/media-library.md)): directories of
MP4 files (`.mp4`, `.m4v`, `.m4a`, `.mov`) scanned into a catalog of items, each a title with its
renditions, audio, subtitles and poster, which `vod` serves on demand and channels play live. akit
reads and checks the libraries as fit does (I140) and reads the files with akio-media's MP4 reader;
`akit run` scans them (I141), and the Admin API lists them at `/media/library`; with `upload_dir`,
files are uploaded into the library from the console or the Admin API, resumable, as fit's (I149).

```fit
media_library films {
	roots /srv/media/films /srv/media/shows
	exclude **/extras/**
	scan_interval 30m
}
```

### `media_library[]`

<!-- BEGIN GENERATED: media_library[] -->
<a id="cfg-media-library"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `name` | string | required | The library's name, which handlers and the Admin API's /media/library/<name> refer to it by. Letters, digits, '_', '.' and '-'. |
| `roots` | list of string | required | The directories whose files the library holds, scanned with their subdirectories; an item's id is its path under its root. A root may not lie inside another. A root missing when scanned is reported, and the others are scanned. |
| `exclude` | list of string |  | Files and directories left out, by pattern, as files writes them, as trailers or **/extras/**; a directory left out is not walked. None when left out. |
| `file_queue` | integer, 0 or more | `4096` | The most jobs that wait for the file pool; one more is refused, as a request answered 503. 4096 when left out or 0. |
| `file_timeout` | duration | `"10s"` | How long a job may wait for the file pool before it is given up, as a request answered 503. 10s when left out. |
| `file_workers` | integer, 0 or more |  | The threads of the library's file pool, which probe, read sample tables and read the files' bytes, so that no akio worker waits on the disk: all the disk is asked to do at once. 4 a CPU, and at least 16, when left out or 0. **akit:** The pool's threads are started as work comes, up to this bound, and stay while the library runs. |
| `files` | list of string |  | The files looked at, by pattern: a pattern without '/' matches a file's name, as *.mp4, and one with '/' its path under the root, as films/**/*.mp4, where * matches within a name and ** any run of directories. Every file when left out; names starting with '.' are never looked at. |
| `follow_symlinks` | boolean |  | Follow symbolic links that lead out of the library's roots. A link that stays within its root is followed either way; one that leads out is refused, and reported, when left out or false. |
| `max_catalog_bytes` | integer, 0 or more | `67108864` | The most memory the catalog takes, as reckoned from its items' paths, titles, tracks and codec configurations; past it the rest of the items are left out, and the scan says so. 64 MiB when left out or 0. |
| `max_files` | integer, 0 or more | `200000` | The most files and directories a scan looks at, across the roots; past it the scan stops there, and says so. 200000 when left out or 0. |
| `max_items` | integer, 0 or more | `20000` | The most items the catalog holds; past it the rest are left out, and the scan says so. 20000 when left out or 0. |
| `max_probes` | integer, 0 or more | `4` | The most files probed at once on the library's file pool, so that a scan leaves the pool's other workers to the files being served. 4 when left out or 0. **akit:** akit probes on threads of the scan's own, at most this many at once, rather than on the file pool, which is left to the files served (decision 043); a probe reads the `moov`'s boxes but the sample tables, kilobytes a file (akio A295). |
| `max_sidecar_bytes` | integer, 0 to 1048576 | `65536` | The largest sidecar, <name>.json, read; a larger one is reported and left out. At most 1 MiB. 64 KiB when left out or 0. |
| `max_subtitle_bytes` | integer, 0 or more | `2097152` | The largest subtitle file served, .vtt or .srt turned into WebVTT; a larger one is listed with its error and not served. 2 MiB when left out or 0. |
| `max_table_bytes` | integer, 0 or more | `134217728` | The most memory the sample tables read from the files take, kept for the files being served; past it the least recently used are dropped, and a table larger than all of it is refused. 128 MiB when left out or 0. **akit:** akit keeps a file's parsed `moov` whole (akio-media's `Movie`, every track's sample index) rather than a table a track, under the same bound (decision 043). |
| `max_upload_bytes` | integer, 0 or more | `34359738368` | The largest file uploaded; a larger one is refused 413 before any of it is written. 32 GiB when left out or 0. |
| `max_uploads` | integer, 0 to 1024 | `4` | The most uploads under way at once, begun and not yet whole; one more is refused 429 until one ends, or is cancelled, or expires. 4 when left out or 0. |
| `min_free_bytes` | integer, 0 or more | `1073741824` | The disk space left free beside the uploads under way: an upload whose bytes, with those of the others still to come, would leave less free on upload_dir's disk is refused 507 before any of it is written. 1 GiB when left out or 0. |
| `scan_interval` | duration | `"10m"` | How often the roots are scanned again, at least 10s; a scan also runs when the library is made, when the config changes its roots, patterns or bounds, and on the Admin API's POST /media/library/<name>/rescan. A file whose size and time are unchanged is not probed again. 10m when left out. |
| `secret` | string |  | The secret, at least 16 bytes, the AES-128 keys of encrypted HLS are derived from: a key for each item of vod with encrypt, and for each channel with encrypt, rotated every key_rotation segments. Changing it changes every key, so that segments encrypted before, kept by a CDN, no longer play: purge them. Or secret_file, one of the two. None when left out: nothing of the library can be encrypted. |
| `secret_file` | string |  | A file holding the secret the AES-128 keys of encrypted HLS are derived from, read each time the config is applied. At least 16 bytes, its line breaks at the end aside. Or secret, one of the two. None when left out. |
| `upload_dir` | string |  | A directory inside one of the roots, or a root itself, that files uploaded from the workbench, or the Admin API's /media/library/<name>/uploads, are written into: in pieces, resumable after a cut connection, to a temporary file named .fit-upload-*, renamed into place once whole and probed by the scan that follows. Made when missing. None when left out: no uploads; the files of the library are still renamed, moved and deleted from the workbench. **akit:** Read from I149: the temporary files are akit's, `.akit-upload-<id>.part` and `.json` (decision 037); fit's `.fit-upload-*` files are left alone, not taken up. |
| `upload_expiry` | duration | `"24h"` | How long an upload not written to is kept before it is given up and its temporary file removed, at the next scan; at least 1m. An upload is kept across restarts until then. 24h when left out. |
<!-- END GENERATED -->

## BitTorrent

`bittorrent` holds fit's BitTorrent roles ([fit's guide](https://github.com/lesismal/fit/blob/main/docs/bittorrent.md)):
a client (`bittorrent.client`) that downloads and seeds torrents on one port for TCP and UDP
(uTP, the DHT and UDP trackers), its torrents kept in `data_dir` across restarts, and a tracker
(`bittorrent.tracker`) that answers announces and scrapes over HTTP, through routes whose handler
is `bt_tracker`, and over UDP on its own `listen`. akit reads and checks the roles as fit does
(I150); `akit run` runs the tracker from I151 and the client from I152, with categories,
`watch_dir`, .torrent URLs, the queue and the disk check from I153. What later iterations run is
refused as not supported yet: a category's `media_library`. The client's
RSS auto-download (`rss`) runs from I159: its feeds are read by a bounded XML reader of akit's own,
and its rules' `re:` patterns by akio's regular expressions, Go's syntax, Unicode and POSIX
classes included (akio's A326). The client's `access`, its connection limits and `disk_queue_bytes` and a torrent's or
category's `max_conns` and `upload_slots` run from I154b, set in place by a reload. A
private tracker (`auth`, I159) takes the passkeys of a `media_auth` policy: its users' passkeys
are fit's, and a passkey over UDP rides in BEP 41's URL data. With a `store` (I159), the
trackers of several instances share their swarms through Redis, with fit's keys and scripts, and
answer as one; each still answers at once from its own memory, a thread of the store's own making
every round trip, and goes on from memory while Redis cannot be reached.

```fit
bittorrent {
	client {
		listen :6881
		data_dir /var/lib/akit/bt
		limits { upload_rate 1048576; seed_ratio 2 }
	}
	tracker { listen :6969 }
}
```

### `bittorrent`

<!-- BEGIN GENERATED: bittorrent -->
<a id="cfg-bittorrent"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `client` | [object](#cfg-bittorrent-client) |  | Run a BitTorrent client, on akit's engine: one port for TCP and UDP (uTP, the DHT and UDP trackers), downloading and seeding torrents kept in data_dir across restarts. None when left out. |
| `tracker` | [object](#cfg-bittorrent-tracker) |  | Run a BitTorrent tracker, on akit's engine: HTTP announces and scrapes through routes whose handler is bt_tracker, UDP ones on its own listen, public or private (passkeys of a media_auth policy), with an allow-list of info hashes. Its swarms are kept in memory, bounded. None when left out. |
<!-- END GENERATED -->

### `bittorrent.client`

<!-- BEGIN GENERATED: bittorrent.client -->
<a id="cfg-bittorrent-client"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `data_dir` | string | required | The directory the client's state is kept in: torrents.json, the list of torrents with their sources, directories, file priorities and whether they are paused; torrents/, their .torrent files; and resume/, their resume data, so that a restart resumes without hashing what is on disk again. Each file is written to a temporary file, synced and renamed into place. Made when missing. A state file that does not read, or is larger than its bound, keeps the role from starting, rather than being overwritten. A change makes a new client, which starts from the state in the new directory, as a restart would; the old directory is left as it was saved. |
| `listen` | string | required | The host and port peers reach the client at, the same port for TCP and UDP (uTP, the DHT and UDP trackers share it), as in ":6881". Port 0 picks one free for both. A change makes a new client: the torrents are saved, the client closed, and the torrents added to the new one, resuming without a check. |
| `access` | [object](#cfg-bittorrent-client-access) |  | The peer addresses the client deals with, deciding before the global access: a peer it refuses is closed as soon as it connects over TCP, has its uTP connection ignored, is never dialed, and as a DHT node gets no answers. Trackers and web seeds are URLs, not peers, and are not asked about. A change applies at once, closing the connected peers it now refuses. Every address when left out, unless the global access says otherwise. |
| `alt_speed` | [object](#cfg-bittorrent-client-alt-speed) |  | Alternative rates, in place of limits' upload_rate and download_rate while one of their schedules holds, or while the API turns them on. None when left out. |
| `categories` | list of [object](#cfg-bittorrent-client-categories) |  | The categories a torrent may be added in: each downloads into a directory of its own, gives its torrents its own limits, and may name a media_library that is scanned again when a torrent of it completes. A torrent added with no category downloads into download_dir. A change applies in place: limits to the torrents of the category at once, a new directory to the torrents added from then on. A torrent whose category is removed keeps its directory and loses the category's limits. At most 1000. |
| `console` | [object](#cfg-bittorrent-client-console) |  | The client's web pages; none when left out. |
| `dht` | boolean | `true` | Find peers through the mainline DHT (BEP 5), bootstrapping from the public routers. On when left out. A change makes a new client. |
| `disk_queue_bytes` | integer, 0 or more | `67108864` | The most bytes of received blocks waiting to be written: past it the client stops reading from the peers that sent them until half has been written, so that a slow disk slows the peers rather than growing memory. 64 MiB when left out or 0. A change makes a new client. |
| `disk_workers` | integer, 0 to 64 |  | How many threads read and write the torrents' files and hash their pieces, which never happens on a akio worker. The number of CPUs, at most 8, when left out or 0. A change makes a new client. |
| `download_dir` | string |  | The directory torrents added from now on download into, each torrent's files below it, their names made safe for the system; no path of a torrent leads out of it. A torrent keeps the directory it was added with when this changes. <data_dir>/downloads when left out. |
| `encryption` | string: `allow`, `prefer`, `require` | `"prefer"` | How peer connections use Message Stream Encryption: prefer dials with it and again in plaintext when a peer refuses, accepting both; allow dials in plaintext first, accepting both; require dials and accepts only encrypted connections. prefer when left out. A change makes a new client. |
| `limits` | [object](#cfg-bittorrent-client-limits) |  | The client's rates and connection, seeding, queueing, disk and torrent limits. A change applies in place, keeping the peers connected, but those over a lowered connection limit. The defaults when left out. |
| `lsd` | boolean |  | Find peers on the local network by local service discovery (BEP 14, IPv4 multicast). Off by default. A change makes a new client. |
| `pex` | boolean | `true` | Exchange peers with connected peers (BEP 11). On when left out. A change makes a new client. |
| `publish` | list of [object](#cfg-bittorrent-client-publish) |  | Directories the client publishes: each built into hybrid torrents, a torrent of each file or one of the whole directory, on threads of its own, and seeded where the files are, the .torrent files and magnet links served by the bt_publish handler. Each follows the disk: a file added gets a torrent, and one changed or removed stops its torrent, a changed one getting a new torrent. The torrents are kept in data_dir/publish/<name>/, so that a restart neither builds nor checks a file that did not change. None when left out. |
| `rss` | [object](#cfg-bittorrent-client-rss) |  | RSS auto-download: feeds polled on their intervals, and rules adding the torrents of the items they pick (magnet links, .torrent enclosures or links) in a category, with size bounds and each episode once. What was seen is kept in data_dir/rss.json. A change applies in place. None when left out. |
| `save_interval` | duration | `"5s"` | How often, at most, the state is saved when something changed: a piece verified, a torrent added, removed, paused or its metadata received. It is saved when the role stops too, and changes to the list of torrents are saved at once. 5s when left out. |
| `url_timeout` | duration | `"30s"` | How long the download of a .torrent file by its URL may take in all, connecting, redirects (at most 5) and the body (at most 32 MiB) included; at most 4 run at once. 30s when left out. |
| `utp` | boolean | `true` | Speak uTP (BEP 29) beside TCP: peers are dialed over uTP first, then TCP. On when left out. A change makes a new client. |
| `watch_dir` | string |  | A directory looked at every watch_interval for .torrent files and .magnet files (a magnet link on the first line that is not blank), each added once it has kept its size and modification time across two looks, so that one being written is not taken half way: those directly in it with no category, those in a subdirectory named after a category in that category. A file added, or whose torrent is already held, is moved into its .done subdirectory; one that cannot be added, being too large, not a torrent or not a link, into .failed, beside a .error file saying why; one that may be added later (max_torrents reached, the state not written) is left to be tried again. None when left out. |
| `watch_interval` | duration | `"10s"` | How often watch_dir is looked at. 10s when left out. |
| `watch_max_files` | integer, 0 to 10000 | `100` | The most files of watch_dir and its category subdirectories taken in one look, the rest left for the next. 100 when left out or 0. |
<!-- END GENERATED -->

### `bittorrent.client.categories[]`

<!-- BEGIN GENERATED: bittorrent.client.categories[] -->
<a id="cfg-bittorrent-client-categories"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `name` | string | required | The category's name, which the API and watch_dir's subdirectories name it by. Letters, digits, '_', '.' and '-'. |
| `dir` | string |  | The directory the category's torrents download into: a relative path is below download_dir, and may not lead out of it. A torrent keeps the directory it was added with when this changes. <download_dir>/<name> when left out. |
| `limits` | [object](#cfg-bittorrent-client-categories-limits) |  | The limits of each torrent of the category, under the client's; a torrent's own limits take the place of those they set. The client's alone when left out. |
| `media_library` | string |  | A media_library to scan again when a torrent of the category completes, so that what it downloaded into the library's roots appears in its catalog. None when left out. |
<!-- END GENERATED -->

### `bittorrent.client.categories[].limits`

<!-- BEGIN GENERATED: bittorrent.client.categories[].limits -->
<a id="cfg-bittorrent-client-categories-limits"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `download_rate` | integer |  | The most bytes per second the torrent downloads, under the client's rate. The client's rate alone when left out, 0 or negative. |
| `max_conns` | integer |  | The most peer connections of the torrent, in place of max_conns_per_torrent, above or below it; negative is the client's max_conns alone. max_conns_per_torrent when left out or 0. |
| `seed_ratio` | number |  | Pause the torrent once it has uploaded this many times its size, in place of the client's; negative seeds for ever. The client's when left out or 0. |
| `seed_time` | duration |  | Pause the torrent once it has seeded this long, in place of the client's; negative seeds for ever. The client's when left out or 0. |
| `upload_rate` | integer |  | The most bytes per second the torrent uploads, under the client's rate. The client's rate alone when left out, 0 or negative. |
| `upload_slots` | integer |  | How many peers the torrent uploads to at once, beside one optimistic unchoke, in place of the client's; negative unchokes every interested peer. The client's when left out or 0. |
<!-- END GENERATED -->

### `bittorrent.client.alt_speed`

<!-- BEGIN GENERATED: bittorrent.client.alt_speed -->
<a id="cfg-bittorrent-client-alt-speed"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `download_rate` | integer, 0 or more |  | The most bytes per second downloaded while the alternative rates hold, all torrents together. Unlimited when left out or 0. |
| `schedules` | list of [object](#cfg-bittorrent-client-alt-speed-schedules) |  | When the alternative rates hold: while any of these does. Only while the API turns them on when left out. At most 100. |
| `time_zone` | string |  | The zone the schedules' times are in: local (the default), utc, or an IANA zone name such as Asia/Shanghai. |
| `upload_rate` | integer, 0 or more |  | The most bytes per second uploaded while the alternative rates hold, all torrents together. Unlimited when left out or 0. |
<!-- END GENERATED -->

### `bittorrent.client.alt_speed.schedules[]`

<!-- BEGIN GENERATED: bittorrent.client.alt_speed.schedules[] -->
<a id="cfg-bittorrent-client-alt-speed-schedules"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `from` | string | required | The time the range begins at, HH:MM, 00:00 to 23:59. |
| `to` | string | required | The time the range ends at, HH:MM, 00:01 to 24:00, not included: one earlier than from runs past midnight, as 22:00 to 06:00. It may not equal from. |
| `days` | list of string |  | The days the range begins on: mon, tue, wed, thu, fri, sat, sun, weekdays (mon to fri) and weekend (sat and sun). A range that runs past midnight holds into the next day. Every day when left out. |
<!-- END GENERATED -->

### `bittorrent.client.publish[]`

<!-- BEGIN GENERATED: bittorrent.client.publish[] -->
<a id="cfg-bittorrent-client-publish"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `dir` | string | required | The directory published. Its files are seeded where they are, never written to, moved or deleted: a torrent whose file changes is replaced by a new one. Files and directories whose names start with '.' and symbolic links are left out. |
| `name` | string | required | The entry's name, which the bt_publish handler and the state in data_dir know it by. Letters, digits, '_', '.' and '-'. |
| `announce` | list of string |  | Tracker URLs, http, https or udp, put in every torrent, each a tier of its own, tried in order: as akit's own bt_tracker route. None when left out: peers find the torrents by the DHT, unless private. |
| `check_interval` | duration | `"10s"` | How often dir is walked again for files added, changed or removed, as static files follow the disk. A file is told by its size, modification and status change times and inode; one new or changed is built into a torrent once it has not changed for a check_interval, so that a file still being copied is not hashed; a file removed or changed stops its torrent at once. 10s when left out or 0. |
| `exclude` | list of string |  | Files and directories left out, by pattern, as files writes them, as *.part or **/tmp/**; a directory left out is not walked. None when left out. |
| `files` | list of string |  | The files published, by pattern: a pattern without '/' matches a file's name, as *.iso, and one with '/' its path under dir, as releases/**/*.tar.gz, where * matches within a name and ** any run of directories. Every file when left out. |
| `max_files` | integer, 0 to 100000 | `1000` | The most files published: in mode per_file the first by path are, the rest are left out and reported; in mode whole_dir a directory with more is not published, and is reported. 1000 when left out or 0. |
| `max_hashing` | integer, 0 to 16 | `1` | How many torrents are built at once, each reading and hashing its files on a thread of the entry's own, never on a akio worker. 1 when left out or 0. |
| `max_total_bytes` | integer, 0 or more | `1099511627776` | The most bytes published, the files' sizes together: past it, in mode per_file, the files after are left out, and in mode whole_dir the directory is not published; either is reported. 1 TiB when left out or 0. |
| `mode` | string: `per_file`, `whole_dir` | `"per_file"` | per_file makes a single-file torrent of each file below dir; whole_dir makes one torrent of the whole directory, named as its last element, which any change of a file below it replaces. per_file when left out. |
| `piece_length` | integer, 0 to 67108864 |  | The torrents' piece length, a power of two from 16 KiB to 64 MiB. Picked for each torrent's size when left out or 0: the smallest of at least 16 KiB that makes fewer than 2048 pieces, up to 16 MiB. A change makes new torrents. |
| `private` | boolean |  | Mark the torrents private (BEP 27): clients find peers only through the trackers of announce, not the DHT or peer exchange. A change makes new torrents, of other info hashes. |
| `web_seed` | string |  | The http or https URL at which dir is served, as by a static route whose root is dir, put in every torrent as its web seed (BEP 19): a file's own URL in mode per_file, and in mode whole_dir the URL's parent, so the URL's last element must be dir's last element then. None when left out. |
<!-- END GENERATED -->

### `bittorrent.client.rss`

<!-- BEGIN GENERATED: bittorrent.client.rss -->
<a id="cfg-bittorrent-client-rss"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `feeds` | list of [object](#cfg-bittorrent-client-rss-feeds) |  | The feeds polled, RSS 2.0 (or 1.0) and Atom, each on its own interval. Their URLs come from the config alone. At most 100. |
| `history_size` | integer, 0 to 10000 | `1000` | How many items of each feed are remembered as seen, in data_dir/rss.json, so that an item is handled once, across restarts; the oldest are forgotten first. At least each feed's max_items. 1000 when left out or 0. |
| `max_feed_bytes` | integer, 0 to 33554432 | `4194304` | The most bytes of a feed downloaded: a larger one fails its poll. 4 MiB when left out or 0, at most 32 MiB. |
| `rules` | list of [object](#cfg-bittorrent-client-rss-rules) |  | The rules that pick the items whose torrents are added, tried in order: an item is added by the first rule whose feeds, patterns and size bounds it meets; an item no rule picks is only remembered as seen. At most 200. |
| `timeout` | duration | `"30s"` | How long a feed's download may take in all: connecting, redirects (at most 5) and the body. 30s when left out. |
<!-- END GENERATED -->

### `bittorrent.client.rss.feeds[]`

<!-- BEGIN GENERATED: bittorrent.client.rss.feeds[] -->
<a id="cfg-bittorrent-client-rss-feeds"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `name` | string | required | The feed's name, which the rules, the Admin API and data_dir/rss.json know it by. Letters, digits, '_', '.' and '-'. |
| `url` | string | required | The feed's http or https URL. Redirects are followed, at most 5. A private tracker's passkey may be in it: the Admin API and the pages show it without its user and query. |
| `enabled` | boolean | `true` | Poll the feed. On when left out. The Admin API may turn it off or on, which data_dir keeps until it is turned back. |
| `headers` | map of string |  | Headers sent with the feed's requests, as a cookie a site wants. Not Host or the body's framing. A secret is better named by headers_env. |
| `headers_env` | map of string |  | Headers sent with the feed's requests whose values are read from environment variables at each poll, by the header's name: {"Authorization": "FEED_AUTH"}. A variable not set sends no header. |
| `interval` | duration | `"15m"` | How often the feed is polled, at least 1m; the server's ETag and Last-Modified are sent back, so that an unchanged feed answers 304 and costs nothing more. 15m when left out. |
| `max_items` | integer, 0 to 1000 | `200` | The most items of the feed read at a poll, the first in the document; the rest are left out. 200 when left out or 0. |
<!-- END GENERATED -->

### `bittorrent.client.rss.rules[]`

<!-- BEGIN GENERATED: bittorrent.client.rss.rules[] -->
<a id="cfg-bittorrent-client-rss-rules"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `name` | string | required | The rule's name, which the Admin API and data_dir/rss.json know it by. Letters, digits, '_', '.' and '-'. |
| `category` | string |  | The category the torrents are added in, one of categories. None, download_dir, when left out. |
| `enabled` | boolean | `true` | Use the rule. On when left out. The Admin API may turn it off or on, which data_dir keeps until it is turned back. |
| `episodes` | boolean |  | Add each episode once: an item whose title names an episode (S01E02, 1x02, or a date, as 2026-11-09) the rule has added already, of a show of the same name (the title before the episode), is left out, as another quality or a repack of it. Without an episode in the title, an item is told only by its own ID. |
| `exclude` | list of string |  | Patterns, as patterns writes them, of titles the rule leaves out, as *720p* or re:(?:cam\|ts)\b. None when left out. At most 32. **akit:** As `patterns`: `re:` takes akio's regular expressions, Go's syntax (akio's A326). |
| `feeds` | list of string |  | The feeds whose items the rule looks at, by name. Every feed when left out. |
| `max_per_poll` | integer, 0 to 100 | `5` | The most torrents the rule adds at one poll of a feed; the items past it are left for the next poll. 5 when left out or 0. |
| `max_size` | integer, 0 or more |  | The most size of an item's content, in bytes, as min_size reads it. No bound when left out or 0. |
| `min_size` | integer, 0 or more |  | The least size of an item's content, in bytes, from its torrent:contentLength, or its enclosure's length. An item whose size the feed does not give passes. No bound when left out or 0. |
| `patterns` | list of string |  | Patterns an item's title must match one of, in any case: a glob matching the whole title, where * matches any run of characters and ? one, as *Show Name*1080p*; or, after re:, a regular expression (Go's syntax) found anywhere in it, as re:S0[1-3]E\d+. Every title when left out. At most 32. **akit:** A pattern after `re:` is compiled by akio's regular expressions (`akio-regex`, linear in the title), Go's syntax with Go's ASCII `\d`, `\w` and `\b`, Unicode classes (`\p{Han}`), POSIX classes (`[[:alpha:]]`) and `\Q...\E` (akio's A326); the Unicode data is 16.0, where Go 1.27 has 17.0. |
| `paused` | boolean |  | Add the torrents paused. |
<!-- END GENERATED -->

### `bittorrent.client.limits`

<!-- BEGIN GENERATED: bittorrent.client.limits -->
<a id="cfg-bittorrent-client-limits"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `download_rate` | integer, 0 or more |  | The most bytes per second downloaded, payload of all torrents together. Unlimited when left out or 0. |
| `max_active_downloads` | integer, 0 or more |  | The most torrents downloading at once: past it, torrents queue, paused by the client, in the order of the list (which the API's queue position changes), and the first of them starts when one finishes, is paused or removed. A torrent fetching a magnet link's metadata counts as downloading. No queue when left out or 0. |
| `max_active_seeds` | integer, 0 or more |  | The most torrents seeding at once, queued as max_active_downloads queues downloads. No queue when left out or 0. |
| `max_conns` | integer, 0 or more | `200` | The most peer connections of the client at once. 200 when left out or 0. |
| `max_conns_per_torrent` | integer, 0 or more | `50` | The most peer connections of one torrent at once. 50 when left out or 0. |
| `max_half_open` | integer, 0 or more | `32` | The most dials to peers in flight at once. 32 when left out or 0. |
| `max_torrents` | integer, 0 to 100000 | `1000` | The most torrents the client holds, running or paused; one more is refused. Lowering it removes none. 1000 when left out or 0. |
| `min_free_bytes` | integer, 0 or more | `1073741824` | The disk space a download leaves free: a torrent starts downloading only when its directory's disk has what it still has to download and this much more free, and one downloading pauses, with an error saying so, when less than this is left; it starts again by itself once the space is there. Where the free space cannot be told, it is not checked. 1 GiB when left out or 0. |
| `seed_ratio` | number, 0 or more |  | Pause a torrent once it has uploaded this many times its size since it was added or akit started. Seeds for ever when left out or 0. |
| `seed_time` | duration |  | Pause a torrent once it has seeded this long since it was added or akit started. Seeds for ever when left out. |
| `upload_rate` | integer, 0 or more |  | The most bytes per second uploaded, payload of all torrents together. Unlimited when left out or 0. |
| `upload_slots` | integer, 0 or more | `4` | How many peers a torrent uploads to at once, beside one optimistic unchoke. 4 when left out or 0. |
<!-- END GENERATED -->

### `bittorrent.client.access`

<!-- BEGIN GENERATED: bittorrent.client.access -->
<a id="cfg-bittorrent-client-access"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `allow` | list of string |  | IP addresses and CIDR prefixes served, as "10.0.0.0/8" or "2001:db8::/32": with any entry here or in allow_files, every address neither holds is refused, unless deny refuses it first. |
| `allow_files` | list of string |  | Files of more allow entries, one on each line, each line told apart by its content: an address or prefix, with what follows # or ; left out, as the lists published for firewalls are written; a range, first-last; an eMule ipfilter.dat line, first - last , level , name, where a level above 127 is not listed; or a PeerGuardian .p2p line, name:first-last. IPv4 addresses of ranges may have leading zeros. Blank lines and lines that begin with #, ; or // are left out; any other line is an error. Read when the config is applied, and applied again when one changes; each at most 64 MiB. |
| `deny` | list of string |  | IP addresses and CIDR prefixes refused, whatever allow holds. |
| `deny_files` | list of string |  | Files of more deny entries, written as allow_files. |
<!-- END GENERATED -->

### `bittorrent.client.console`

<!-- BEGIN GENERATED: bittorrent.client.console -->
<a id="cfg-bittorrent-client-console"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `address` | string | required | The host and port the pages listen on. A host that is not a loopback address needs cert_file and key_file, so that passwords never cross a network in the clear. |
| `users` | list of [object](#cfg-bittorrent-client-console-users) | required | Who may log in: at least one user. |
| `access` | [object](#cfg-bittorrent-client-console-access) |  | The client addresses the pages serve, deciding before the global access, which applies to the pages too: a connection either refuses is closed as soon as it is accepted. It follows every config applied, without restarting the pages. Set allow to "127.0.0.1" (and "::1") to keep local access whatever the global access says. Every address is served, unless the global access says otherwise, when left out. |
| `cert_file` | string |  | A PEM file with the pages' certificate, followed by any intermediates; with key_file, the pages are served over TLS. |
| `key_file` | string |  | A PEM file with the certificate's private key. |
| `max_conns` | integer, 0 or more | `32` | The most connections the pages keep open at once, a quarter of them kept for those with a login. When they are taken, a new connection closes the oldest of those without one, of the client holding the most, and is closed as it is accepted only when every one has a login; one past a client's share, a quarter of them, is closed too, but for loopback clients. 32 when left out or 0. |
| `max_sessions` | integer, 0 or more | `64` | The most logins kept at once; one more ends the oldest. 64 when left out or 0. |
| `mptcp` | boolean |  | **Not supported yet**: refused by name. Listen the pages with Multipath TCP where the kernel offers it (Linux 5.6+, net.mptcp.enabled), falling back to plain TCP where it does not. Off by default. |
| `session_lifetime` | duration | `"12h"` | How long a login lasts at most, however busy. 12h when left out. |
| `session_timeout` | duration | `"30m"` | How long a login lasts without a request. 30m when left out. |
<!-- END GENERATED -->

### `bittorrent.client.console.users[]`

<!-- BEGIN GENERATED: bittorrent.client.console.users[] -->
<a id="cfg-bittorrent-client-console-users"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `password_hash` | string | required | The bcrypt hash of the user's password, as akit hash-password makes it. |
| `username` | string | required | The user's name. |
<!-- END GENERATED -->

### `bittorrent.client.console.access`

<!-- BEGIN GENERATED: bittorrent.client.console.access -->
<a id="cfg-bittorrent-client-console-access"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `allow` | list of string |  | IP addresses and CIDR prefixes served, as "10.0.0.0/8" or "2001:db8::/32": with any entry here or in allow_files, every address neither holds is refused, unless deny refuses it first. |
| `allow_files` | list of string |  | Files of more allow entries, one on each line, each line told apart by its content: an address or prefix, with what follows # or ; left out, as the lists published for firewalls are written; a range, first-last; an eMule ipfilter.dat line, first - last , level , name, where a level above 127 is not listed; or a PeerGuardian .p2p line, name:first-last. IPv4 addresses of ranges may have leading zeros. Blank lines and lines that begin with #, ; or // are left out; any other line is an error. Read when the config is applied, and applied again when one changes; each at most 64 MiB. |
| `deny` | list of string |  | IP addresses and CIDR prefixes refused, whatever allow holds. |
| `deny_files` | list of string |  | Files of more deny entries, written as allow_files. |
<!-- END GENERATED -->

### `bittorrent.tracker`

<!-- BEGIN GENERATED: bittorrent.tracker -->
<a id="cfg-bittorrent-tracker"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `access` | [object](#cfg-bittorrent-tracker-access) |  | The client addresses the tracker serves, deciding before the global access: a UDP datagram from an address it refuses is dropped before a connection is made, and an HTTP announce or scrape through bt_tracker from one is answered with a failure reason. A change applies at once. Every address when left out, unless the global access says otherwise. |
| `allow` | list of string |  | The info hashes the tracker tracks, in hex: 40 digits for a v1 hash, or 64 for a v2 one, tracked by its first 20 bytes as v2 clients announce it. With any here or in allow_files, announces of other torrents are refused with "unregistered torrent", and scrapes of them get nothing. Every torrent when both are left out. |
| `allow_files` | list of string |  | Files of more allowed info hashes: one on each line, as allow has them, with blank lines and what follows # left out. Read when the config is applied, and read again when one changes; each at most 64 MiB, and at most 1048576 info hashes in all. |
| `auth` | string |  | The media_auth policy whose passkeys the tracker takes, which makes it private: an announce or scrape must carry a passkey, in its path as /<passkey>/announce or as ?passkey=, that is one of the policy's tokens (static, or signed by akit) or a user's passkey, derived from the policy's secret and the user's name, and whose grant plays bittorrent/<info hash in hex> (play ["bittorrent/*"] for every torrent). Others are refused with a failure reason. Public when left out: anyone may announce. |
| `console` | [object](#cfg-bittorrent-tracker-console) |  | The tracker's web pages: its statistics, read-only. None when left out. |
| `interval` | duration | `"30m"` | How often clients are told to announce. 30m when left out. A change applies at once, keeping the swarms. |
| `listen` | string |  | The host and port the tracker answers UDP announces and scrapes on (BEP 15), as ":6969". Announces over HTTP and HTTPS come through a route whose handler is bt_tracker, on akit's listeners. No UDP when left out. A change moves the UDP port, keeping the swarms. |
| `max_numwant` | integer, 0 to 1000 | `200` | The most peers an announce gets, whatever its numwant asks; 50 when it asks for none. A UDP answer is also kept within 1400 bytes. 200 when left out or 0. |
| `max_peers` | integer, 0 to 4194304 | `500000` | The most peers kept of all torrents together, each about 150 bytes; a peer past it still gets peers but is not handed out. 500000 when left out or 0. A change applies in place, keeping the swarms; lowered, it drops no peer. |
| `max_peers_per_torrent` | integer, 0 to 65536 | `10000` | The most peers kept of one torrent; a peer past it still gets peers but is not handed out. 10000 when left out or 0. A change applies in place, keeping the swarms; lowered, it drops no peer. |
| `max_scrape` | integer, 0 to 1000 | `64` | The most torrents one HTTP scrape may name; a UDP scrape is bounded to 74 by its packet. A scrape naming none, a full scrape, gets nothing. 64 when left out or 0. |
| `max_torrents` | integer, 0 to 1048576 | `100000` | The most torrents tracked at once; an announce of one more is refused with "tracker is full". 100000 when left out or 0. A change applies in place, keeping the swarms; lowered, it drops none and refuses new torrents until the store is back under it. |
| `min_interval` | duration |  | The "min interval" of HTTP answers: how soon a client may announce again of its own accord. None when left out. At most interval. A change applies at once, keeping the swarms. |
| `peer_ttl` | duration | `"1h"` | How long a peer is kept after its last announce, longer than interval so that a peer announcing a little late is not forgotten; a torrent left without peers is forgotten, its completed count with it. 1h when left out. A change applies in place, keeping the swarms; a shorter one expires the peers kept past it. |
| `store` | [object](#cfg-bittorrent-tracker-store) |  | A store of the swarms that the trackers of several akit instances share, so that they answer as one tracker: each keeps its own peers in memory, as without it, and shares them through the store, answering an announce with peers of every instance and a scrape with the counts of all. Each instance's swarms alone, in its memory, when left out. A change of it, or adding or removing it, makes a new store: this instance's swarms start anew in memory (clients announce again within their interval), the shared ones staying in the store. The bounds max_torrents, max_peers_per_torrent and max_peers apply to the shared store too, to all instances' peers together. |
<!-- END GENERATED -->

### `bittorrent.tracker.access`

<!-- BEGIN GENERATED: bittorrent.tracker.access -->
<a id="cfg-bittorrent-tracker-access"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `allow` | list of string |  | IP addresses and CIDR prefixes served, as "10.0.0.0/8" or "2001:db8::/32": with any entry here or in allow_files, every address neither holds is refused, unless deny refuses it first. |
| `allow_files` | list of string |  | Files of more allow entries, one on each line, each line told apart by its content: an address or prefix, with what follows # or ; left out, as the lists published for firewalls are written; a range, first-last; an eMule ipfilter.dat line, first - last , level , name, where a level above 127 is not listed; or a PeerGuardian .p2p line, name:first-last. IPv4 addresses of ranges may have leading zeros. Blank lines and lines that begin with #, ; or // are left out; any other line is an error. Read when the config is applied, and applied again when one changes; each at most 64 MiB. |
| `deny` | list of string |  | IP addresses and CIDR prefixes refused, whatever allow holds. |
| `deny_files` | list of string |  | Files of more deny entries, written as allow_files. |
<!-- END GENERATED -->

### `bittorrent.tracker.console`

<!-- BEGIN GENERATED: bittorrent.tracker.console -->
<a id="cfg-bittorrent-tracker-console"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `address` | string | required | The host and port the pages listen on. A host that is not a loopback address needs cert_file and key_file, so that passwords never cross a network in the clear. |
| `users` | list of [object](#cfg-bittorrent-tracker-console-users) | required | Who may log in: at least one user. |
| `access` | [object](#cfg-bittorrent-tracker-console-access) |  | The client addresses the pages serve, deciding before the global access, which applies to the pages too: a connection either refuses is closed as soon as it is accepted. It follows every config applied, without restarting the pages. Set allow to "127.0.0.1" (and "::1") to keep local access whatever the global access says. Every address is served, unless the global access says otherwise, when left out. |
| `cert_file` | string |  | A PEM file with the pages' certificate, followed by any intermediates; with key_file, the pages are served over TLS. |
| `key_file` | string |  | A PEM file with the certificate's private key. |
| `max_conns` | integer, 0 or more | `32` | The most connections the pages keep open at once, a quarter of them kept for those with a login. When they are taken, a new connection closes the oldest of those without one, of the client holding the most, and is closed as it is accepted only when every one has a login; one past a client's share, a quarter of them, is closed too, but for loopback clients. 32 when left out or 0. |
| `max_sessions` | integer, 0 or more | `64` | The most logins kept at once; one more ends the oldest. 64 when left out or 0. |
| `mptcp` | boolean |  | **Not supported yet**: refused by name. Listen the pages with Multipath TCP where the kernel offers it (Linux 5.6+, net.mptcp.enabled), falling back to plain TCP where it does not. Off by default. |
| `session_lifetime` | duration | `"12h"` | How long a login lasts at most, however busy. 12h when left out. |
| `session_timeout` | duration | `"30m"` | How long a login lasts without a request. 30m when left out. |
<!-- END GENERATED -->

### `bittorrent.tracker.console.users[]`

<!-- BEGIN GENERATED: bittorrent.tracker.console.users[] -->
<a id="cfg-bittorrent-tracker-console-users"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `password_hash` | string | required | The bcrypt hash of the user's password, as akit hash-password makes it. |
| `username` | string | required | The user's name. |
<!-- END GENERATED -->

### `bittorrent.tracker.console.access`

<!-- BEGIN GENERATED: bittorrent.tracker.console.access -->
<a id="cfg-bittorrent-tracker-console-access"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `allow` | list of string |  | IP addresses and CIDR prefixes served, as "10.0.0.0/8" or "2001:db8::/32": with any entry here or in allow_files, every address neither holds is refused, unless deny refuses it first. |
| `allow_files` | list of string |  | Files of more allow entries, one on each line, each line told apart by its content: an address or prefix, with what follows # or ; left out, as the lists published for firewalls are written; a range, first-last; an eMule ipfilter.dat line, first - last , level , name, where a level above 127 is not listed; or a PeerGuardian .p2p line, name:first-last. IPv4 addresses of ranges may have leading zeros. Blank lines and lines that begin with #, ; or // are left out; any other line is an error. Read when the config is applied, and applied again when one changes; each at most 64 MiB. |
| `deny` | list of string |  | IP addresses and CIDR prefixes refused, whatever allow holds. |
| `deny_files` | list of string |  | Files of more deny entries, written as allow_files. |
<!-- END GENERATED -->

### `bittorrent.tracker.store`

<!-- BEGIN GENERATED: bittorrent.tracker.store -->
<a id="cfg-bittorrent-tracker-store"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `cache_peers` | integer, 0 to 1000 | `100` | How many seeders and how many leechers of a torrent's shared peers, picked at random, each sample keeps, about 60 bytes each; announces get peers from it. 100 when left out or 0. |
| `cache_torrents` | integer, 0 to 1048576 | `4096` | The most torrents whose shared peers this instance keeps a sample of; a torrent past it is answered with this instance's own peers. A torrent leaves when nobody has announced or scraped it here for peer_ttl; scrapes alone may fill three quarters. 4096 when left out or 0. |
| `prefix` | string | `"fit/bittorrent/tracker/"` | What the store's keys start with, as fit/bittorrent/tracker/t/<info hash>/s; the trackers that answer as one share it. fit/bittorrent/tracker/ when left out. |
| `queue` | integer, 0 to 1048576 | `65536` | The most announces waiting to be written to the store, one per peer and torrent, a later announce of a peer taking its earlier one's place; past it announces are still answered but not shared, and counted as dropped. 65536 when left out or 0. |
| `redis` | [object](#cfg-bittorrent-tracker-store-redis) |  | Share the swarms through Redis 6.2 or later (or Valkey), a standalone server or a primary (not Redis Cluster), with Lua scripts, each announce one script run, on Redis's clock. Its maxmemory-policy must not evict keys (noeviction): the store bounds them instead. |
| `refresh` | duration | `"5s"` | How often the peers of the torrents this instance serves are read from the store again, and so how late an instance learns of another's peers. Read peers are used for three times this, then only the instance's own. 5s when left out; at least 100ms, and shorter than interval. |
| `request_timeout` | duration | `"2s"` | How long each round trip to the store may take, connecting included; past it the store counts as unreachable, and is tried again after a back-off. 2s when left out. |
<!-- END GENERATED -->

### `bittorrent.tracker.store.redis`

<!-- BEGIN GENERATED: bittorrent.tracker.store.redis -->
<a id="cfg-bittorrent-tracker-store-redis"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `address` | string | `"127.0.0.1:6379"` | The server's host and port. 127.0.0.1:6379 when left out. |
| `ca_file` | string |  | A PEM file with the CAs the server's certificate is verified with, over TLS; the system's when left out. |
| `cert_file` | string |  | A PEM file with the client certificate sent over TLS; with key_file. |
| `db` | integer, 0 or more |  | The database selected. 0 when left out. |
| `key_file` | string |  | A PEM file with cert_file's private key. |
| `password_file` | string |  | A file holding the password to authenticate with, read at each connection; none when left out. |
| `tls` | boolean |  | Connect over TLS. |
| `username` | string |  | The ACL user to authenticate as, with password_file; the default user when left out. |
<!-- END GENERATED -->

## Sync

`sync` holds fit's sync role ([fit's decision 036](https://github.com/lesismal/fit/blob/main/docs/decisions/036-sync.md)):
pipelines that read records from a source, put them through transforms and write them to sinks,
with a checkpoint, `<state_dir>/<pipeline>.json`, saved only once every sink has acknowledged
what it covers, never inside a source transaction; a restart, a crash or `kill -9` resumes from
it, and sinks write idempotently, so what came after it is written again and converges. A bounded
queue between the source and the sinks holds the source when a sink is slow; each sink writes in
batches bounded in records, bytes and time. A failed write is tried again with a doubling backoff,
then `on_error` takes the record: `stop` the pipeline, `skip` it, or write it to the
`dead_letter` sink. The records and their canonical JSON, the checkpoint file and the dead letters
are fit's, so a pipeline moves between fit and akit with its file. Each pipeline runs on threads of
its own (`akit-sync`), never on akio's I/O threads. A reload starts the pipelines added, stops
those removed and restarts only those whose settings changed.

akit has the source `generate` and the sinks `memory` and `stdout` (I170), for trials and tests,
and fit's built-in transforms (I171): `filter`, `route`, `fields`, `key`, `cast`, `mask` and
`envelope`, chained in order, a record copied once however many of them change it; a `key` built
from a field a transform before it removes (`fields` dropping, renaming, nesting or unnesting it,
`mask` with `null`, `envelope` `pair` or `debezium`) is refused, so that deletes keep their keys.
`mask`'s HMAC key is read from its `key_env` variable when the pipeline loads: `akit validate`
needs the variable too.

WebAssembly plugins (I172, fit's I165) are the transform, the source and the sink `wasm`, on
akio-wasm's pool of instances, never an I/O thread: a transform plugin exports
`akit_sync_transform` and takes the records a batch at a time, `batch_records` a call, the calls
on `instances` at once, emitting zero or more records for each, so it drops, changes, splits and
routes them; a source exports `akit_sync_poll`, given its checkpoint, and returns records and the
next one; a sink exports `akit_sync_write`. Their ABI is fit's, its names renamed as the request
ABI's (the host module `akit_sync`, the exports `akit_sync_*`, [decision
037](../decisions/037-akit-names.md)); records cross in fit's binary form, or as canonical JSON to
a plugin that does not ask for it. A connector reaches only the hosts `allow_hosts` names, over
akit's HTTP client, with no sockets of its own; a transform's plugin reaches none. Every call is
bounded by `timeout` and `max_memory_bytes`: one that runs past either, traps or misuses the ABI
fails its records, which `on_error` takes, and leaves the checkpoint where it was. The codec
`wasm` (`akit_sync_decode`, `akit_sync_encode`) serves every connector that takes a codec.

Every connector of fit's is supported, and the transform `embed`, batch jobs (`job`) and
`checkpoint: sink` too: the [Sync guide](../guides/sync.md) covers each, with a config to start
from, and what each source needs on its server.

```fit
sync {
	state_dir /var/lib/akit/sync
	pipelines {
		name trial
		mode once
		source generate { records 1000; tx_size 10 }
		sinks { name out; sink stdout }
	}
}
```

### `sync`

<!-- BEGIN GENERATED: sync -->
<a id="cfg-sync"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `state_dir` | string | required | The directory each pipeline's checkpoint is kept in, as <state_dir>/<pipeline>.json, written to a temporary file, synced and renamed into place. Made when missing. A pipeline starts from its checkpoint there; moving a pipeline to another akit means moving its file. |
| `pipelines` | list of [object](#cfg-sync-pipelines) |  | The pipelines, each a source, its transforms in order and its sinks, with one checkpoint. A reload starts the pipelines added, stops those removed and restarts only those whose settings changed. |
<!-- END GENERATED -->

### `sync.pipelines[]`

<!-- BEGIN GENERATED: sync.pipelines[] -->
<a id="cfg-sync-pipelines"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `name` | string | required | The pipeline's name, unique, which names its checkpoint file. Letters, digits, '_', '.' and '-'. |
| `sinks` | list of [object](#cfg-sync-pipelines-sinks) | required | Where every record is written, at least one: each sink takes every record, in order, in batches of its own, and the checkpoint is the position all of them have acknowledged. |
| `source` | [object](#cfg-sync-pipelines-source) | required | Where the records come from, and its params. |
| `checkpoint_interval` | duration | `"5s"` | How often, at most, the checkpoint is written when it has moved; it is also written when the pipeline stops. Records after the last checkpoint written are written again after a crash, so sinks write idempotently. 5s when left out. |
| `dead_letter` | [object](#cfg-sync-pipelines-dead-letter) |  | The sink records go to when on_error is dead_letter, each a message record holding the record's canonical JSON, the error, where it failed and the attempts made. Needed with dead_letter, and only with it. A dead letter it cannot write either, after its attempts, stops the pipeline. |
| `job` | [object](#cfg-sync-pipelines-job) |  | How a pipeline of mode once runs as a batch job: its source's snapshot read in chunks, max_parallel at a time, where the source can split it, its progress kept in the checkpoint so that a job interrupted goes on from its finished chunks, and a schedule starting it again. Only with mode once; the defaults when left out. |
| `mode` | string: `stream`, `once` | `"stream"` | stream follows the source for good; once stops at the source's end, as a batch job, with the checkpoint written. A pipeline also stops when its source has an end and reaches it. stream when left out. |
| `on_error` | string: `stop`, `skip`, `dead_letter` | `"stop"` | What happens to a record a sink still fails to write, or a transform fails on, once its attempts are spent: stop stops the pipeline, its checkpoint before the record, until the config changes or akit restarts; skip leaves the record out of that sink, and logs it; dead_letter writes it, with its error, to the dead_letter sink before going on. stop when left out. |
| `queue` | [object](#cfg-sync-pipelines-queue) |  | The bound on records read and not yet acknowledged by every sink: past it the source waits, so a slow sink slows the source rather than growing memory. The defaults when left out. |
| `retry` | [object](#cfg-sync-pipelines-retry) |  | How a failed write is tried again, with a backoff doubling up to max_backoff, before on_error applies. A source that fails restarts the pipeline from its checkpoint after the same backoff, for as long as it fails. The defaults when left out. |
| `transforms` | list of [object](#cfg-sync-pipelines-transforms) |  | What each record goes through, in order, before the sinks: a transform may change, drop or split a record. None when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source`

<!-- BEGIN GENERATED: sync.pipelines[].source -->
<a id="cfg-sync-pipelines-source"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `module` | string: `clickhouse`, `doris`, `elasticsearch`, `file`, `generate`, `http`, `kafka`, `mongo`, `mqtt`, `mssql`, `mysql`, `nats`, `postgres`, `pulsar`, `rabbitmq`, `redis`, `s3`, `tidb`, `wasm` | required | The module's name within its namespace. |
| `params` | object |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<generate>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<generate>.params -->
<a id="cfg-sync-pipelines-source-generate-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `chunk_records` | integer, 0 or more |  | In a job (mode once), split the records into chunks of this many, by ranges of their ids, read job.max_parallel at a time, each record a transaction of its own: for trying out jobs. Needs records; at most 100000 chunks. Not split when left out. |
| `interval` | duration |  | How long to wait after each transaction; none when left out. |
| `namespace` | string | `"generate.records"` | The records' namespace. generate.records when left out. |
| `records` | integer, 0 or more |  | How many records to make, after which the source ends and the pipeline stops; 0, or left out, makes them without end. |
| `tx_size` | integer, 0 to 100000 | `1` | How many records a transaction holds; 1, or left out, makes each record a transaction of its own, without a transaction ID. |
<!-- END GENERATED -->

### `sync.pipelines[].source<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<wasm>.params -->
<a id="cfg-sync-pipelines-source-wasm-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `path` | string | required | The plugin: a WebAssembly module, a WASI reactor, that exports akit_sync_poll; fit's package plugin/wasm/guest, its names renamed, builds one from Go with GOOS=wasip1 GOARCH=wasm go build -buildmode=c-shared. |
| `allow_hosts` | list of string |  | The hosts the plugin's HTTP requests may go to: a host name or address, any port; host:port; or *.example.com for its subdomains. A request to any other fails the poll. None when left out. **akit:** akit's client follows no redirect, which could lead past these hosts, and refuses a URL with user information; a request's JSON, its body included, is at most 16 MiB. |
| `config` | string |  | A string the plugin reads, for settings of its own. |
| `max_memory_bytes` | integer, 0 or more | `134217728` | The most memory the plugin's instance may have. 128 MiB when left out or 0. |
| `max_output_bytes` | integer, 0 or more | `16777216` | The most bytes of records a poll may hand back. 16 MiB when left out or 0. |
| `max_response_bytes` | integer, 0 or more | `4194304` | The largest HTTP response body the plugin may be given; a larger one fails its request. 4 MiB when left out or 0. |
| `poll_interval` | duration | `"1s"` | How long to wait before polling again once the plugin has caught up, or returned nothing. 1s when left out. |
| `timeout` | duration | `"30s"` | How long a poll may run, its HTTP requests and sleeps included; past it the poll fails, and the pipeline starts again from its checkpoint. 30s when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<file>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<file>.params -->
<a id="cfg-sync-pipelines-source-file-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `paths` | list of string | required | The files to read: paths or globs (*, ? and [...] within one path element), matched again each scan_interval, so new files are found. **akit:** A scan looks at most at 2 × max_files + 1024 names a path or glob matches, and a warning says when it stops there; a name that is not UTF-8 is never matched. |
| `close_after` | duration | `"1m"` | How long a file may go without growing before its partial last line (or multiline event) is taken as it is, and the file closed; a closed file is opened again when a scan finds it grown. 1m when left out. |
| `codec` | [object](#cfg-sync-pipelines-source-file-params-codec) |  | What makes records of a line or an event: line when left out, a message record holding it as after's line. **akit:** A line that is not UTF-8 is read by line and csv with its bad bytes replaced by U+FFFD, and refused by json (it becomes a record holding the line and the error). |
| `fingerprint_bytes` | integer, 0 to 65536 | `1024` | How many bytes of a file's head its fingerprint covers: a file whose device and inode are known but whose head differs is a new one, and a new file whose head matches a file just truncated is its copy, read on from where the original was. 1024 when left out or 0. |
| `max_files` | integer, 0 to 10000000 | `100000` | The most files known at once, each in the checkpoint; files found past it are not read, and a warning says so. 100000 when left out or 0. |
| `max_line_bytes` | integer, 0 to 67108864 | `1048576` | The longest line, or multiline event, in bytes: a longer one is cut there, its rest skipped, and counted. 1 MiB when left out or 0. |
| `max_open_files` | integer, 0 to 65536 | `256` | The most files open at once: past it, a file read to its end is closed to open another. 256 when left out or 0. |
| `multiline` | [object](#cfg-sync-pipelines-source-file-params-multiline) |  | Joins lines into events: a line matching start begins an event, and the lines after it, up to the next, belong to it, as a stack trace does. Each line is a record of its own when left out. |
| `poll_interval` | duration | `"250ms"` | How long the source waits, once every open file is read to its end, before reading them again. 250ms when left out. |
| `scan_interval` | duration | `"10s"` | How often the globs are matched again, to find new, renamed, truncated and deleted files. 10s when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<file>.params.multiline`

<!-- BEGIN GENERATED: sync.pipelines[].source<file>.params.multiline -->
<a id="cfg-sync-pipelines-source-file-params-multiline"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `start` | string | required | A regular expression (RE2) a line beginning an event matches. |
| `max_lines` | integer, 0 to 100000 | `500` | The most lines of an event: the line past it begins another. 500 when left out or 0. |
<!-- END GENERATED -->

### `sync.pipelines[].source<file>.params.codec`

<!-- BEGIN GENERATED: sync.pipelines[].source<file>.params.codec -->
<a id="cfg-sync-pipelines-source-file-params-codec"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `module` | string: `canal_json`, `csv`, `debezium`, `json`, `line`, `raw`, `ticdc_simple`, `wasm` | required | The module's name within its namespace. |
| `params` | object |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<file>.params.codec<line>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<file>.params.codec<line>.params -->
<a id="cfg-sync-pipelines-source-file-params-codec-line-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `field` | string | `"line"` | The field of after that holds the line. line when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<file>.params.codec<json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<file>.params.codec<json>.params -->
<a id="cfg-sync-pipelines-source-file-params-codec-json-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `form` | string: `plain`, `record` | `"plain"` | plain reads and writes a row as a plain JSON object; record reads and writes whole records in their canonical JSON, which keeps every type, the operation, key and namespace. plain when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<file>.params.codec<csv>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<file>.params.codec<csv>.params -->
<a id="cfg-sync-pipelines-source-file-params-codec-csv-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `columns` | list of string |  | The columns' names, in order. Read, a row's values are named by them, and those past them c<n>, counting from 1; written, a record's fields of these names are written, a missing one empty. Left out, they are c1, c2 and so on read, and every field of the row written. |
| `comma` | string | `","` | The separator, one character other than a quote or a line break. A comma when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<file>.params.codec<raw>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<file>.params.codec<raw>.params -->
<a id="cfg-sync-pipelines-source-file-params-codec-raw-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `field` | string | `"value"` | The field of after that holds the value. value when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<file>.params.codec<canal_json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<file>.params.codec<canal_json>.params -->
<a id="cfg-sync-pipelines-source-file-params-codec-canal-json-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `time_zone` | string | `"UTC"` | The zone DATETIME and TIMESTAMP values are written in: TiCDC's changefeed's time-zone, the server's for Canal. UTC when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<file>.params.codec<ticdc_simple>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<file>.params.codec<ticdc_simple>.params -->
<a id="cfg-sync-pipelines-source-file-params-codec-ticdc-simple-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `time_zone` | string | `"UTC"` | The zone DATETIME values are written in, the changefeed's time-zone; TIMESTAMP values carry their own. UTC when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<file>.params.codec<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<file>.params.codec<wasm>.params -->
<a id="cfg-sync-pipelines-source-file-params-codec-wasm-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `path` | string | required | The plugin: a WebAssembly module, a WASI reactor, that exports akit_sync_decode, akit_sync_encode, or both; fit's package plugin/wasm/guest, its names renamed, builds one from Go with GOOS=wasip1 GOARCH=wasm go build -buildmode=c-shared. |
| `config` | string |  | A string the plugin reads, for settings of its own. |
| `max_memory_bytes` | integer, 0 or more | `134217728` | The most memory the plugin's instance may have. 128 MiB when left out or 0. |
| `max_output_bytes` | integer, 0 or more | `16777216` | The most bytes, of records or of encoded data, a call may hand back. 16 MiB when left out or 0. |
| `timeout` | duration | `"1s"` | How long a call may run; past it the call is stopped and fails. 1s when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<mongo>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<mongo>.params -->
<a id="cfg-sync-pipelines-source-mongo-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `auth_source` | string |  | The database the user is defined in. admin when left out. |
| `batch_size` | integer, 0 to 100000 | `1000` | The most documents, or changes, one batch of a cursor holds. 1000 when left out or 0. |
| `ca_file` | string |  | A PEM file of the certificates the servers' are checked against, in place of the system's roots, for a CA of its own; needs tls. |
| `cert_file` | string |  | A PEM file of a client certificate, presented to servers that ask for one; with its key in it too, as MongoDB's tlsCertificateKeyFile, unless key_file is set. Needs tls. |
| `chunk_documents` | integer, 0 or more | `100000` | In a job (mode once), the documents a chunk of the snapshot is reckoned to hold: each collection is split into as many ranges of _id as its count needs, from a sample of _ids, read job.max_parallel at a time. 100000 when left out or 0. |
| `collections` | list of string |  | The collections of database read. Every collection of it (not views, time series or system collections) when left out; needs database. |
| `connect_timeout` | duration | `"10s"` | How long connecting to a server may take, its TLS, hello and authentication. 10s when left out or 0. |
| `database` | string |  | The database read. Every database but admin, config and local when left out. |
| `full_document` | string: `updateLookup`, `whenAvailable`, `required` | `"updateLookup"` | What an update's after is: updateLookup, the document as it is when the change is read (an update of a document deleted since is passed over: its delete follows); whenAvailable or required, its post-image, which the collection must record (changeStreamPreAndPostImages), passed over or an error when there is none. updateLookup when left out. |
| `full_document_before_change` | string: `off`, `whenAvailable`, `required` | `"off"` | Whether updates and deletes carry the document as it was, their before: off, no; whenAvailable or required, its pre-image, which the collection must record (changeStreamPreAndPostImages), left out or an error when there is none. off when left out. |
| `hosts` | list of string |  | The servers to find the primary from, host or host:port (27017 when left out), in place of uri: a replica set's members (the others are learned from them), a standalone server, or mongos routers. The primary is found again after a failover. |
| `key_file` | string |  | The PEM file of cert_file's private key, when cert_file does not hold it. |
| `max_await` | duration | `"1s"` | How long the server holds a request for changes while there are none, below timeout; also how long the last record of a transaction may wait to be known as its last. 1s when left out or 0. |
| `max_conns` | integer, 0 to 1000 | `4` | The most connections open to the primary, the open cursors' among them, shared by a job's parallel readers or writers. 4 when left out or 0. |
| `password_env` | string |  | The environment variable holding the user's password, read when the pipeline loads; needs a user, in username or uri. |
| `replica_set` | string |  | The replica set's name: a server of another set is not taken. Any set when left out. |
| `server_name` | string |  | The name the servers' certificates must have, and the TLS server name sent; each server's host when left out. |
| `snapshot` | string: `initial`, `never` | `"initial"` | Where a pipeline without a checkpoint starts: initial, every document there is, then the changes from just before it read them; never, the changes from now. initial when left out. |
| `timeout` | duration | `"60s"` | How long one command may take, from sending it to the end of its answer: a batch of a cursor, a bulk write of up to the sink's max_request_bytes. 60s when left out or 0. |
| `tls` | boolean |  | Connect over TLS, the servers' certificates checked against the system's roots or ca_file's; the check cannot be turned off. These TLS params replace the connection string's TLS options. |
| `uri` | string |  | The servers as a connection string, mongodb://[user@]host1[:port1][,host2...][/authdb][?options], as the MongoDB drivers take it, with the options replicaSet, authSource, authMechanism (SCRAM-SHA-256), tls, tlsCAFile, tlsCertificateKeyFile, connectTimeoutMS, socketTimeoutMS, serverSelectionTimeoutMS, maxPoolSize and appName; any other is refused, and so is a password in it: password_env holds it. mongodb+srv is not read. uri or hosts; the params below replace what it sets. |
| `username` | string |  | The user to authenticate as, with SCRAM-SHA-256 and password_env, in place of a user in uri; no authentication when neither names one. |
<!-- END GENERATED -->

### `sync.pipelines[].source<mssql>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<mssql>.params -->
<a id="cfg-sync-pipelines-source-mssql-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `database` | string | required | The database whose tables are read. |
| `address` | string | `"127.0.0.1:1433"` | The server's host and port: SQL Server 2016 or later. 127.0.0.1:1433 when left out. |
| `auth` | [object](#cfg-sync-pipelines-source-mssql-params-auth) |  | A login other than SQL authentication's username and password: Microsoft Entra ID (Azure SQL), or Windows authentication by Kerberos or NTLM. SQL authentication when left out. **akit:** Windows logins by Kerberos (in SPNEGO, the server's AP-REP checked; AES only, TCP to the KDC) or NTLMv2 (weaker: the server is not authenticated, and the exchange can be guessed at offline), and Entra ID by an access token (a service principal's secret or certificate, a managed identity, or a token from a variable or a file) (I206b). Kerberos was tested against an MIT KDC and SQL Server 2022 on Linux, which takes the ticket and then refuses the login without Active Directory; NTLM against MS-NLMP's vectors and a stand-in server; Entra ID against stand-in token endpoints, not Azure. |
| `batch_size` | integer, 0 to 100000 | `1000` | The rows a snapshot's query reads, by key, each in a transaction of its own. 1000 when left out or 0. |
| `ca_file` | string |  | A PEM file of the certificates the server's is checked against, in place of the system's roots. |
| `encrypt` | string: `on`, `strict`, `off` | `"on"` | How the connection is encrypted: on, TLS negotiated in TDS's pre-login, refused by a server that cannot; strict, TDS 8's TLS first (SQL Server 2022 and later; on Linux, 2025 and later); off, none, the password and rows in clear. The server's certificate is checked against the system's roots or ca_file's; the check cannot be turned off. on when left out. |
| `exclude` | list of string |  | Tables left out of those tables names, as schema.table globs. |
| `keys` | map of list of string |  | The key's columns of tables, by schema.table, in place of the primary key (or the unique index CDC was enabled with): for a table without one. A table with neither has records without a key, and its snapshot is read in one query. |
| `mode` | string: `cdc`, `change_tracking` | `"cdc"` | Where changes come from: cdc, the change tables, with whole rows before and after each change, every change in order; change_tracking, the keys changed since the last version, each row read back as it is then, an absent row a delete (lighter on the server, but changes between two polls are merged and rows have no before). cdc when left out. |
| `password_env` | string |  | The environment variable holding username's password, read when the pipeline loads; none when left out. |
| `poll_interval` | duration | `"500ms"` | How long the source waits, once it has read every change, before it looks again. 500ms when left out or 0. |
| `server_name` | string |  | The name the server's certificate must have; address's host when left out. |
| `snapshot` | string: `initial`, `always`, `never` | `"initial"` | Whether the tables' rows are read before the changes: initial, when the pipeline has no checkpoint; always, at every start of the source, unless its checkpoint is inside a snapshot, which it goes on with; never, the changes alone, from the checkpoint or from now. The position is read first and the changes start there, so what changes during the snapshot comes again. initial when left out. |
| `tables` | list of string |  | The tables read, as schema.table globs (* and ? within a name, [ranges]): dbo.orders, sales.*. A table named whole must have CDC (or change tracking) on, or the pipeline fails saying how to turn it on; a glob matches the tables that have it, and picks up a table CDC begins to capture later. Every table CDC (or change tracking) follows when left out. |
| `timeout` | duration | `"60s"` | How long connecting, and each wait for the server, may take. 60s when left out or 0. |
| `username` | string |  | The SQL login, which needs SELECT on the tables, and on the cdc schema (db_owner, or the role CDC was enabled with) or VIEW CHANGE TRACKING on them; with auth, the Windows account (kerberos, ntlm). Needed but with auth's entra. |
| `window_rows` | integer, 0 to 1000000 | `10000` | With cdc, the most changed rows held at once to put the change tables' rows in order: a window of transactions with more is read again smaller, and a single transaction with more is read in pages of this many. 10000 when left out or 0. |
| `window_transactions` | integer, 0 to 100000 | `1000` | With cdc, the most transactions read from the change tables at once. 1000 when left out or 0. |
<!-- END GENERATED -->

### `sync.pipelines[].source<mssql>.params.auth`

<!-- BEGIN GENERATED: sync.pipelines[].source<mssql>.params.auth -->
<a id="cfg-sync-pipelines-source-mssql-params-auth"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `method` | string: `entra`, `kerberos`, `ntlm` | required | How the login is made: entra, Microsoft Entra ID (Azure SQL Database and Managed Instance), an access token (a service principal's, a managed identity's, or one given) sent in TDS's FEDAUTH, username and password_env unused; kerberos, Windows authentication with a Kerberos ticket, username the principal (user, or user@REALM), its key from password_env or keytab_file; ntlm, Windows authentication with NTLMv2, username DOMAIN\user and password_env its password, for a server outside a domain (weaker than Kerberos: the server is not authenticated). |
| `authority` | string | `"https://login.microsoftonline.com"` | With entra and a service principal, the token endpoint's origin: another cloud's (https://login.microsoftonline.us, https://login.chinacloudapi.cn). https://login.microsoftonline.com when left out. |
| `client_certificate_file` | string |  | With entra, a PEM file of the service principal's certificate and its RSA private key, which signs the client assertion in place of a secret. |
| `client_id` | string |  | With entra, the service principal's application (client) ID; with managed_identity, a user-assigned identity's client ID (the system-assigned identity when left out). |
| `client_secret_env` | string |  | With entra, the environment variable holding the service principal's client secret, read when the pipeline loads. |
| `kdc` | list of string |  | With kerberos, the realm's KDCs, as host or host:port (88), tried in turn over TCP; krb5_conf's when left out. |
| `keytab_file` | string |  | With kerberos, a keytab file holding the principal's keys (AES), in place of password_env. |
| `krb5_conf` | string | `"/etc/krb5.conf"` | With kerberos, the krb5.conf whose default_realm and realms' kdc lines are read when realm or kdc is left out. /etc/krb5.conf when left out. |
| `managed_identity` | boolean |  | With entra, the token is the host's managed identity's, from Azure's instance metadata service (or App Service's identity endpoint, when IDENTITY_ENDPOINT is set). false when left out. |
| `realm` | string |  | With kerberos, the principal's realm; username's @REALM, or krb5_conf's default_realm, when left out. |
| `spn` | string |  | With kerberos, the server's service principal name, as MSSQLSvc/host.example.com:1433; MSSQLSvc/ with address's host and port when left out (the host must then be the name the SPN was registered with, not an IP address). |
| `tenant_id` | string |  | With entra, the service principal's directory (tenant) ID or domain. |
| `token_env` | string |  | With entra, the environment variable holding an access token for https://database.windows.net/, read at each connection, for a token got elsewhere. |
| `token_file` | string |  | With entra, a file holding an access token for https://database.windows.net/, read at each connection, so that whatever renews it may replace it. |
<!-- END GENERATED -->

### `sync.pipelines[].source<mysql>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<mysql>.params -->
<a id="cfg-sync-pipelines-source-mysql-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `server_id` | integer, 0 or more | required | The replica's server ID, unique among the server's replicas and the servers of its topology: a second replica connecting with the same ID cuts the first one off. Not 0. |
| `username` | string | required | The user to log in as, which needs REPLICATION SLAVE, REPLICATION CLIENT and SELECT on the tables read (information_schema tells the source the columns' names and keys). |
| `address` | string | `"127.0.0.1:3306"` | The server's host and port: MySQL 5.7 or later, or MariaDB 10.11 or later, with the binlog on (log_bin), binlog_format ROW and binlog_row_image FULL. 127.0.0.1:3306 when left out. |
| `batch_size` | integer, 0 to 100000 | `1000` | The rows a snapshot's query reads, by key, each in a transaction of its own with a consistent snapshot. 1000 when left out or 0. |
| `ca_file` | string |  | A PEM file of the certificates the server's is checked against, in place of the system's roots, for a CA of its own; needs tls. |
| `cert_file` | string |  | A PEM file of a client certificate, and the chain after it, presented to a server that asks for one; needs tls and key_file. |
| `chunk_rows` | integer, 0 or more | `100000` | In a job (mode once), the rows of a chunk of the snapshot: each table is split into ranges of its key this many rows each, read job.max_parallel at a time. 100000 when left out or 0. |
| `exclude` | list of string |  | Tables left out of those tables names, as db.table globs. |
| `heartbeat` | duration | `"10s"` | How long the server waits, when it has nothing to send, before it sends a heartbeat, which tells the source that it is caught up and the connection alive; below timeout. 10s when left out or 0. |
| `key_file` | string |  | The PEM file of cert_file's private key. |
| `keys` | map of list of string |  | The key's columns of tables, by db.table, in place of the primary key: for a table without one, or to key by a unique key. A table with neither key nor primary key has records without a key. |
| `password_env` | string |  | The environment variable holding username's password, read when the pipeline loads; none when left out. |
| `server_name` | string |  | The name the server's certificate must have, and the TLS server name sent; address's host when left out. |
| `server_public_key_file` | string |  | A PEM file of the server's RSA public key, with which caching_sha2_password and sha256_password send the password without TLS. Without it and without TLS, a user of those plugins logs in only through the server's cache. |
| `snapshot` | string: `initial`, `always`, `never` | `"initial"` | Whether the tables' rows are read before the binlog: initial, when the pipeline has no checkpoint; always, at every start of the source, unless its checkpoint is inside a snapshot, which it goes on with; never, the binlog alone, from the checkpoint or from now. The binlog's position is read first and the stream starts there, so what changes during the snapshot comes again. initial when left out. **akit:** A pipeline without a checkpoint saves the stream's start before its first record, with never too (fit saves one only around a snapshot): the binlog's position, the snapshot not begun, so that a run stopped before its first record is acknowledged reads the snapshot again and streams from there, not from a later position that misses what changed between (I182). |
| `tables` | list of string |  | The tables read, as db.table globs (* and ? within a name, [ranges]): shop.orders, shop.*. Every table of every database but mysql, sys, information_schema and performance_schema when left out. |
| `timeout` | duration | `"60s"` | How long connecting, and each wait for the server, may take; above heartbeat. 60s when left out or 0. |
| `tls` | boolean |  | Connect over TLS, required: a server that does not offer it is refused, never spoken to in plain text. The server's certificate is checked against the system's roots or ca_file's; the check cannot be turned off. |
| `tls_rsa` | boolean |  | Offer TLS's RSA key exchange besides the default suites, for MySQL 5.7's image, which offers no other that Go has; needs tls. false when left out. **akit:** true is refused: akio-tls has no RSA key exchange, the only one MySQL 5.7's image offers beside DHE. Connect to 5.7 without tls, the password sent with server_public_key_file's key (I181). |
<!-- END GENERATED -->

### `sync.pipelines[].source<redis>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<redis>.params -->
<a id="cfg-sync-pipelines-source-redis-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `streams` | list of string | required | The streams read, by their keys, together, in one XREAD. |
| `address` | string | `"127.0.0.1:6379"` | The server's host and port, a standalone server or a primary (not Redis Cluster). 127.0.0.1:6379 when left out. |
| `block` | duration | `"5s"` | How long one XREAD waits for new entries before asking again. 5s when left out or 0. |
| `ca_file` | string |  | A PEM file of the certificates the server's is checked against, in place of the system's roots, for a CA of its own; needs tls. |
| `cert_file` | string |  | A PEM file of a client certificate, and the chain after it, presented to a server that asks for one (tls-auth-clients); needs tls and key_file. |
| `count` | integer, 0 to 100000 | `1000` | The most entries one XREAD reads of each stream. 1000 when left out or 0. |
| `db` | integer, 0 or more |  | The database selected. 0 when left out. |
| `form` | string: `fields`, `record` | `"fields"` | What an entry is: fields, a message record whose row is the entry's fields, its key the entry's ID; record, the record held in its record field in canonical JSON, as the sink redis writes with form record, with its operation, key, namespace and rows (an entry without one is read as fields). fields when left out. |
| `key_file` | string |  | The PEM file of cert_file's private key. |
| `namespace` | string |  | The records' namespace. The stream's key when left out, or, for form record, the record's own. |
| `password_env` | string |  | The environment variable holding the password, read when the pipeline loads; no authentication when left out. |
| `protocol` | integer, 0 to 3 |  | The RESP version spoken, 2 or 3. When left out, 3 if the server knows HELLO (Redis 6 and later, Valkey), 2 otherwise. |
| `server_name` | string |  | The name the server's certificate must have, and the TLS server name sent; address's host when left out. |
| `snapshot` | string: `initial`, `never` | `"initial"` | Where a pipeline without a checkpoint starts: initial, at each stream's first entry; never, after its last entry now, reading only what comes after. initial when left out. |
| `timeout` | duration | `"10s"` | How long connecting, and each command but XREAD's wait, may take. 10s when left out or 0. |
| `tls` | boolean |  | Connect over TLS, the server's certificate checked against the system's roots or ca_file's; the check cannot be turned off. |
| `username` | string |  | The ACL user to authenticate as, with password_env; the default user when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<tidb>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<tidb>.params -->
<a id="cfg-sync-pipelines-source-tidb-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `kafka` | [object](#cfg-sync-pipelines-source-tidb-params-kafka) | required | Where the changefeed writes: the kafka source's params (brokers, topics, TLS, SASL, start), without codec, which protocol picks. |
| `address` | string | `"127.0.0.1:4000"` | TiDB's MySQL host and port, for the snapshot and the tables' schemas. 127.0.0.1:4000 when left out. |
| `ca_file` | string |  | A PEM file of the certificates TiDB's is checked against, in place of the system's roots; needs tls. |
| `cert_file` | string |  | A PEM file of a client certificate, and the chain after it; needs tls and key_file. |
| `key_file` | string |  | The PEM file of cert_file's private key. |
| `page_rows` | integer, 0 to 100000 | `1000` | The rows one SELECT of the snapshot reads. 1000 when left out or 0. |
| `password_env` | string |  | The environment variable holding the password, read when the pipeline loads; none when left out. |
| `protocol` | string: `canal-json`, `simple` | `"canal-json"` | The changefeed's protocol: canal-json (with enable-tidb-extension=true, for the commit TS) or simple. canal-json when left out. |
| `server_name` | string |  | The name TiDB's certificate must have; address's host when left out. |
| `snapshot` | string: `initial`, `never` | `"initial"` | What a pipeline without a checkpoint does first: initial, read tables at a timestamp, then the changes after it; never, only the changes, from the kafka source's start. initial when left out; it needs tables. |
| `tables` | list of string |  | The tables, as db.table, the snapshot reads and the changes are kept of; each needs a primary key. Every table the changefeed writes, with no snapshot, when left out. |
| `time_zone` | string | `"UTC"` | The changefeed's time-zone, in which it writes DATETIME values (and canal-json TIMESTAMP ones). UTC when left out. |
| `timeout` | duration | `"60s"` | How long connecting and each statement of the snapshot may take. 60s when left out or 0. |
| `tls` | boolean |  | Connect over TLS, required and verified against the system's roots or ca_file's. |
| `username` | string |  | The user to log in as; it needs SELECT on the tables. root when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<tidb>.params.kafka`

<!-- BEGIN GENERATED: sync.pipelines[].source<tidb>.params.kafka -->
<a id="cfg-sync-pipelines-source-tidb-params-kafka"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `brokers` | list of string | required | The bootstrap brokers, host:port each; the others are found from them. |
| `topics` | list of string | required | The topics read, every partition of each; partitions added to them are found within a minute and read from their start. |
| `ca_file` | string |  | A PEM file of the certificates the brokers' are checked against, in place of the system's roots; needs tls. |
| `cert_file` | string |  | A PEM file of a client certificate, and the chain after it, for brokers that ask for one; needs tls and key_file. |
| `client_id` | string | `"fit-sync"` | The client ID the brokers see, in their logs and quotas. fit-sync when left out. |
| `codec` | [object](#cfg-sync-pipelines-source-tidb-params-kafka-codec) |  | What makes records of a message's value: raw when left out, a message record holding it as after's value. |
| `key_file` | string |  | The PEM file of cert_file's private key. |
| `max_wait` | duration | `"500ms"` | How long a broker holds a fetch waiting for messages. 500ms when left out or 0. |
| `namespace` | string |  | The records' namespace. The codec's (canal_json's db.table, say), or the topic, when left out. |
| `offset_reset` | string: `error`, `earliest`, `latest` | `"error"` | What happens when the checkpoint's offset of a partition is no longer in its log, its messages deleted by retention before they were read: error, the pipeline fails and says so, for a person to decide; earliest or latest, it goes on from there, the messages between lost. error when left out. |
| `partition_max_bytes` | integer, 0 or more | `1048576` | The most bytes a fetch reads of a partition, though a partition's first batch comes whole. 1048576 when left out or 0. |
| `password_env` | string |  | The environment variable holding the SASL password, read when the pipeline loads. |
| `read_uncommitted` | boolean |  | Read transactional producers' messages before they commit, and those of aborted transactions; otherwise only committed ones, up to the last stable offset. |
| `sasl` | string: `PLAIN`, `SCRAM-SHA-256`, `SCRAM-SHA-512` |  | The SASL mechanism to authenticate with, with username and password_env: PLAIN (over TLS, or the password goes in clear), SCRAM-SHA-256 or SCRAM-SHA-512. None when left out. |
| `server_name` | string |  | The name the brokers' certificates must have; each broker's host when left out. |
| `start` | string: `earliest`, `latest` | `"earliest"` | Where a partition the checkpoint does not hold starts, when the pipeline has no checkpoint: earliest, the oldest message kept; latest, after the newest, reading only what comes after. A partition found later, or missing from a checkpoint, starts at its earliest. earliest when left out. |
| `timeout` | duration | `"30s"` | How long connecting, each answer beyond the fetch's wait, and the retries of a leader that moved may take. 30s when left out or 0. |
| `tls` | boolean |  | Connect over TLS, the brokers' certificates checked against the system's roots or ca_file's; the check cannot be turned off. |
| `tombstones` | string: `delete`, `skip` | `"delete"` | What a message with a null value is: delete, a delete record of the message's key, as a compacted topic means it; skip, nothing, as after a Debezium delete event. delete when left out. |
| `username` | string |  | The SASL user. |
<!-- END GENERATED -->

### `sync.pipelines[].source<tidb>.params.kafka.codec`

<!-- BEGIN GENERATED: sync.pipelines[].source<tidb>.params.kafka.codec -->
<a id="cfg-sync-pipelines-source-tidb-params-kafka-codec"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `module` | string: `canal_json`, `csv`, `debezium`, `json`, `line`, `raw`, `ticdc_simple`, `wasm` | required | **Not supported yet**: refused by name. The module's name within its namespace. |
| `params` | object |  | **Not supported yet**: refused by name. |
<!-- END GENERATED -->

### `sync.pipelines[].source<kafka>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<kafka>.params -->
<a id="cfg-sync-pipelines-source-kafka-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `brokers` | list of string | required | The bootstrap brokers, host:port each; the others are found from them. |
| `topics` | list of string | required | The topics read, every partition of each; partitions added to them are found within a minute and read from their start. |
| `ca_file` | string |  | A PEM file of the certificates the brokers' are checked against, in place of the system's roots; needs tls. |
| `cert_file` | string |  | A PEM file of a client certificate, and the chain after it, for brokers that ask for one; needs tls and key_file. |
| `client_id` | string | `"fit-sync"` | The client ID the brokers see, in their logs and quotas. fit-sync when left out. |
| `codec` | [object](#cfg-sync-pipelines-source-kafka-params-codec) |  | What makes records of a message's value: raw when left out, a message record holding it as after's value. |
| `key_file` | string |  | The PEM file of cert_file's private key. |
| `max_wait` | duration | `"500ms"` | How long a broker holds a fetch waiting for messages. 500ms when left out or 0. |
| `namespace` | string |  | The records' namespace. The codec's (canal_json's db.table, say), or the topic, when left out. |
| `offset_reset` | string: `error`, `earliest`, `latest` | `"error"` | What happens when the checkpoint's offset of a partition is no longer in its log, its messages deleted by retention before they were read: error, the pipeline fails and says so, for a person to decide; earliest or latest, it goes on from there, the messages between lost. error when left out. |
| `partition_max_bytes` | integer, 0 or more | `1048576` | The most bytes a fetch reads of a partition, though a partition's first batch comes whole. 1048576 when left out or 0. |
| `password_env` | string |  | The environment variable holding the SASL password, read when the pipeline loads. |
| `read_uncommitted` | boolean |  | Read transactional producers' messages before they commit, and those of aborted transactions; otherwise only committed ones, up to the last stable offset. |
| `sasl` | string: `PLAIN`, `SCRAM-SHA-256`, `SCRAM-SHA-512` |  | The SASL mechanism to authenticate with, with username and password_env: PLAIN (over TLS, or the password goes in clear), SCRAM-SHA-256 or SCRAM-SHA-512. None when left out. |
| `server_name` | string |  | The name the brokers' certificates must have; each broker's host when left out. |
| `start` | string: `earliest`, `latest` | `"earliest"` | Where a partition the checkpoint does not hold starts, when the pipeline has no checkpoint: earliest, the oldest message kept; latest, after the newest, reading only what comes after. A partition found later, or missing from a checkpoint, starts at its earliest. earliest when left out. |
| `timeout` | duration | `"30s"` | How long connecting, each answer beyond the fetch's wait, and the retries of a leader that moved may take. 30s when left out or 0. |
| `tls` | boolean |  | Connect over TLS, the brokers' certificates checked against the system's roots or ca_file's; the check cannot be turned off. |
| `tombstones` | string: `delete`, `skip` | `"delete"` | What a message with a null value is: delete, a delete record of the message's key, as a compacted topic means it; skip, nothing, as after a Debezium delete event. delete when left out. |
| `username` | string |  | The SASL user. |
<!-- END GENERATED -->

### `sync.pipelines[].source<kafka>.params.codec`

<!-- BEGIN GENERATED: sync.pipelines[].source<kafka>.params.codec -->
<a id="cfg-sync-pipelines-source-kafka-params-codec"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `module` | string: `canal_json`, `csv`, `debezium`, `json`, `line`, `raw`, `ticdc_simple`, `wasm` | required | The module's name within its namespace. |
| `params` | object |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<kafka>.params.codec<line>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<kafka>.params.codec<line>.params -->
<a id="cfg-sync-pipelines-source-kafka-params-codec-line-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `field` | string | `"line"` | The field of after that holds the line. line when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<kafka>.params.codec<json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<kafka>.params.codec<json>.params -->
<a id="cfg-sync-pipelines-source-kafka-params-codec-json-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `form` | string: `plain`, `record` | `"plain"` | plain reads and writes a row as a plain JSON object; record reads and writes whole records in their canonical JSON, which keeps every type, the operation, key and namespace. plain when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<kafka>.params.codec<csv>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<kafka>.params.codec<csv>.params -->
<a id="cfg-sync-pipelines-source-kafka-params-codec-csv-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `columns` | list of string |  | The columns' names, in order. Read, a row's values are named by them, and those past them c<n>, counting from 1; written, a record's fields of these names are written, a missing one empty. Left out, they are c1, c2 and so on read, and every field of the row written. |
| `comma` | string | `","` | The separator, one character other than a quote or a line break. A comma when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<kafka>.params.codec<raw>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<kafka>.params.codec<raw>.params -->
<a id="cfg-sync-pipelines-source-kafka-params-codec-raw-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `field` | string | `"value"` | The field of after that holds the value. value when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<kafka>.params.codec<canal_json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<kafka>.params.codec<canal_json>.params -->
<a id="cfg-sync-pipelines-source-kafka-params-codec-canal-json-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `time_zone` | string | `"UTC"` | The zone DATETIME and TIMESTAMP values are written in: TiCDC's changefeed's time-zone, the server's for Canal. UTC when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<kafka>.params.codec<ticdc_simple>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<kafka>.params.codec<ticdc_simple>.params -->
<a id="cfg-sync-pipelines-source-kafka-params-codec-ticdc-simple-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `time_zone` | string | `"UTC"` | The zone DATETIME values are written in, the changefeed's time-zone; TIMESTAMP values carry their own. UTC when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<rabbitmq>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<rabbitmq>.params -->
<a id="cfg-sync-pipelines-source-rabbitmq-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `addresses` | list of string | required | The nodes, host:port each (5672, or 5671 for TLS), tried in order until one answers. |
| `auth` | string: `PLAIN`, `EXTERNAL` | `"PLAIN"` | How to authenticate: PLAIN, with username and password_env (over TLS, or the password goes in clear); EXTERNAL, with the TLS client certificate of cert_file, as the rabbitmq_auth_mechanism_ssl plugin takes it. PLAIN when left out. |
| `ca_file` | string |  | A PEM file of the certificates the nodes' are checked against, in place of the system's roots; needs tls. |
| `cert_file` | string |  | A PEM file of a client certificate, and the chain after it, for nodes that ask for one or for EXTERNAL; needs tls and key_file. |
| `codec` | [object](#cfg-sync-pipelines-source-rabbitmq-params-codec) |  | What makes records of a message's body: raw when left out, a message record holding it as after's value. |
| `frame_max` | integer, 0 or more | `131072` | The largest frame asked for, the broker's when lower; larger messages come in several frames. 131072 when left out or 0. |
| `heartbeat` | duration | `"30s"` | The heartbeat interval asked for, the broker's when lower: a connection silent for two of them is lost. 30s when left out or 0. |
| `idle_end` | duration | `"2s"` | In a job (mode once), the source ends once no message has come for this long, every record acknowledged. 2s when left out or 0. |
| `key_file` | string |  | The PEM file of cert_file's private key. |
| `max_message_bytes` | integer, 0 or more | `16777216` | The largest message body taken: a larger one ends the connection, as a broken one would. 16 MiB when left out or 0. |
| `metadata_field` | string |  | A field of after to put the message's metadata in (exchange, routing_key, queue, redelivered, headers and the properties set), on the records a codec makes rows of; a message record has them as fields of its own. None when left out. |
| `namespace` | string |  | The records' namespace. The codec's, or the queue's name, when left out. |
| `password_env` | string |  | The environment variable holding the password, read when the pipeline loads. |
| `prefetch` | integer, 0 to 65535 | `1000` | How many deliveries of each queue may be unacknowledged at once (basic.qos): bounds what the broker sends ahead of the sinks. 1000 when left out or 0. |
| `queues` | list of string |  | The classic and quorum queues consumed, by name; they are not declared, and must exist. Their messages are acknowledged once every sink has them, so a restart delivers again what was not. |
| `server_name` | string |  | The name the nodes' certificates must have; each node's host when left out. |
| `stream_start` | string: `first`, `last`, `next` | `"first"` | Where a stream the checkpoint has no offset of starts: first, its oldest message kept; last, its last chunk; next, after its end, reading only what comes after. first when left out. |
| `streams` | list of string |  | The stream queues consumed, by name, each from the offset after the last one in the checkpoint, or from stream_start without one. At least one of queues and streams. |
| `timeout` | duration | `"30s"` | How long connecting, each answer of the broker, each write and closing may take. 30s when left out or 0. |
| `tls` | boolean |  | Connect over TLS, the nodes' certificates checked against the system's roots or ca_file's; the check cannot be turned off. |
| `username` | string |  | The user, for PLAIN. |
| `vhost` | string | `"/"` | The virtual host. / when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<rabbitmq>.params.codec`

<!-- BEGIN GENERATED: sync.pipelines[].source<rabbitmq>.params.codec -->
<a id="cfg-sync-pipelines-source-rabbitmq-params-codec"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `module` | string: `canal_json`, `csv`, `debezium`, `json`, `line`, `raw`, `ticdc_simple`, `wasm` | required | The module's name within its namespace. |
| `params` | object |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<rabbitmq>.params.codec<line>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<rabbitmq>.params.codec<line>.params -->
<a id="cfg-sync-pipelines-source-rabbitmq-params-codec-line-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `field` | string | `"line"` | The field of after that holds the line. line when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<rabbitmq>.params.codec<json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<rabbitmq>.params.codec<json>.params -->
<a id="cfg-sync-pipelines-source-rabbitmq-params-codec-json-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `form` | string: `plain`, `record` | `"plain"` | plain reads and writes a row as a plain JSON object; record reads and writes whole records in their canonical JSON, which keeps every type, the operation, key and namespace. plain when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<rabbitmq>.params.codec<csv>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<rabbitmq>.params.codec<csv>.params -->
<a id="cfg-sync-pipelines-source-rabbitmq-params-codec-csv-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `columns` | list of string |  | The columns' names, in order. Read, a row's values are named by them, and those past them c<n>, counting from 1; written, a record's fields of these names are written, a missing one empty. Left out, they are c1, c2 and so on read, and every field of the row written. |
| `comma` | string | `","` | The separator, one character other than a quote or a line break. A comma when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<rabbitmq>.params.codec<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<rabbitmq>.params.codec<wasm>.params -->
<a id="cfg-sync-pipelines-source-rabbitmq-params-codec-wasm-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `path` | string | required | The plugin: a WebAssembly module, a WASI reactor, that exports akit_sync_decode, akit_sync_encode, or both; fit's package plugin/wasm/guest, its names renamed, builds one from Go with GOOS=wasip1 GOARCH=wasm go build -buildmode=c-shared. |
| `config` | string |  | A string the plugin reads, for settings of its own. |
| `max_memory_bytes` | integer, 0 or more | `134217728` | The most memory the plugin's instance may have. 128 MiB when left out or 0. |
| `max_output_bytes` | integer, 0 or more | `16777216` | The most bytes, of records or of encoded data, a call may hand back. 16 MiB when left out or 0. |
| `timeout` | duration | `"1s"` | How long a call may run; past it the call is stopped and fails. 1s when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<rabbitmq>.params.codec<raw>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<rabbitmq>.params.codec<raw>.params -->
<a id="cfg-sync-pipelines-source-rabbitmq-params-codec-raw-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `field` | string | `"value"` | The field of after that holds the value. value when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<rabbitmq>.params.codec<canal_json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<rabbitmq>.params.codec<canal_json>.params -->
<a id="cfg-sync-pipelines-source-rabbitmq-params-codec-canal-json-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `time_zone` | string | `"UTC"` | The zone DATETIME and TIMESTAMP values are written in: TiCDC's changefeed's time-zone, the server's for Canal. UTC when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<rabbitmq>.params.codec<ticdc_simple>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<rabbitmq>.params.codec<ticdc_simple>.params -->
<a id="cfg-sync-pipelines-source-rabbitmq-params-codec-ticdc-simple-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `time_zone` | string | `"UTC"` | The zone DATETIME values are written in, the changefeed's time-zone; TIMESTAMP values carry their own. UTC when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<kafka>.params.codec<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<kafka>.params.codec<wasm>.params -->
<a id="cfg-sync-pipelines-source-kafka-params-codec-wasm-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `path` | string | required | The plugin: a WebAssembly module, a WASI reactor, that exports akit_sync_decode, akit_sync_encode, or both; fit's package plugin/wasm/guest, its names renamed, builds one from Go with GOOS=wasip1 GOARCH=wasm go build -buildmode=c-shared. |
| `config` | string |  | A string the plugin reads, for settings of its own. |
| `max_memory_bytes` | integer, 0 or more | `134217728` | The most memory the plugin's instance may have. 128 MiB when left out or 0. |
| `max_output_bytes` | integer, 0 or more | `16777216` | The most bytes, of records or of encoded data, a call may hand back. 16 MiB when left out or 0. |
| `timeout` | duration | `"1s"` | How long a call may run; past it the call is stopped and fails. 1s when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<mqtt>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<mqtt>.params -->
<a id="cfg-sync-pipelines-source-mqtt-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `client_id` | string | required | The client ID, which names the session the broker keeps: one pipeline's, and no other client's, since a second connection of it takes the session over. |
| `servers` | list of string | required | The brokers, host:port each (1883, or 8883 with tls), tried in turn until one takes the connection: the nodes of one cluster, which share the session. |
| `topics` | list of string | required | The topic filters subscribed to, + standing for a level and # for the levels under one, as sensors/+/temperature or devices/#; a shared subscription, $share/group/filter, splits the messages among the clients of the group. |
| `auth_method` | string: `SCRAM-SHA-1`, `SCRAM-SHA-256`, `SCRAM-SHA-512` |  | In version 5, authenticate by enhanced authentication (AUTH) with this SCRAM method, of username and password_env's password, rather than with the password in CONNECT: the password does not cross the wire, and akit checks the broker knows it. EMQX 5's SCRAM authenticator takes SCRAM-SHA-256 and SCRAM-SHA-512. The password in CONNECT when left out. |
| `ca_file` | string |  | A PEM file of the certificates the brokers' are checked against, in place of the system's roots; needs tls. |
| `cert_file` | string |  | A PEM file of a client certificate, and the chain after it, for brokers that ask for one; needs tls and key_file. |
| `codec` | [object](#cfg-sync-pipelines-source-mqtt-params-codec) |  | What makes records of a message's payload, as json for a JSON object. When left out, a message record whose after holds topic, payload (bytes), qos, retain, and those of the MQTT 5 properties the message has: content_type, response_topic, correlation_data and user_properties (a map, a name sent more than once an array of its values). |
| `idle` | duration | `"5s"` | In a job (mode once), how long without a message ends the reading: the source ends once the sinks have every message it read. 5s when left out or 0. |
| `keep_alive` | duration | `"60s"` | The keep-alive told to the broker: akit pings it every half of it, and takes a ping not answered within it as the connection lost. At most 65535s; a broker of version 5 may set its own. 60s when left out or 0. |
| `key_file` | string |  | The PEM file of cert_file's private key. |
| `max_packet_size` | integer, 0 to 268435455 | `1048576` | The most bytes of a packet akit takes, told to a broker of version 5, which then drops a message larger for akit; a larger packet ends the connection. 1048576 when left out or 0. |
| `namespace` | string |  | The records' namespace. The codec's, or the topic, when left out. |
| `password_env` | string |  | The environment variable holding the password sent in CONNECT, read when the pipeline loads. |
| `qos` | integer, 0 to 2 | `1` | The most QoS the broker sends the topics' messages at: 0, at most once, lost when akit is away; 1, at least once, kept in the session and sent again until acknowledged; 2, as 1, and taken once in a connection. 1 when left out. |
| `receive_maximum` | integer, 0 to 65535 | `128` | The most messages of QoS 1 and 2 a broker of version 5 sends before akit acknowledges them, and the most messages read and not yet handed to the pipeline. Since a message is acknowledged once the sinks have it, keep it above the sinks' batch.max_records; brokers bound it too (EMQX's max_inflight, Mosquitto's max_inflight_messages). 128 when left out or 0. |
| `server_name` | string |  | The name the brokers' certificates must have; each broker's host when left out. |
| `session_expiry` | duration | `"24h"` | How long a broker of version 5 keeps the session, and the messages for it, while akit is not connected; a broker may hold it shorter (EMQX's session_expiry_interval). In 3.1.1 the broker's own setting (Mosquitto's persistent_client_expiration). 24h when left out or 0. |
| `timeout` | duration | `"30s"` | How long connecting, the broker's answers to CONNECT and SUBSCRIBE, and each write may take. 30s when left out or 0. |
| `tls` | boolean |  | Connect over TLS, the brokers' certificates checked against the system's roots or ca_file's; the check cannot be turned off. |
| `username` | string |  | The user name sent in CONNECT. |
| `version` | string: `3.1.1`, `5` | `"5"` | The MQTT version spoken: 3.1.1 or 5. 5 when left out. |
| `will` | [object](#cfg-sync-pipelines-source-mqtt-params-will) |  | A will message the broker publishes once the source's connection ends other than by akit closing it: lost, or kept alive in vain. None when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<mqtt>.params.will`

<!-- BEGIN GENERATED: sync.pipelines[].source<mqtt>.params.will -->
<a id="cfg-sync-pipelines-source-mqtt-params-will"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `topic` | string | required | The will's topic: a topic name, without + or #. |
| `content_type` | string |  | In version 5, the will's content type, as text/plain. |
| `delay` | duration |  | In version 5, how long the broker waits, once the connection is lost, before it publishes the will, rounded up to seconds: nothing is published if akit is back within it. The broker publishes it sooner when the session ends first: at once for the sink, whose session ends with its connection. At once when left out. |
| `message_expiry` | duration |  | In version 5, how long the broker keeps the will for a subscriber not connected, rounded up to seconds. None when left out. |
| `payload` | string |  | The will's payload, as text. Empty when left out. |
| `qos` | integer, 0 to 2 |  | The will's QoS: 0, 1 or 2. 0 when left out. |
| `retain` | boolean |  | Publish the will retained: the broker keeps it for clients that subscribe later, until a message to the topic replaces it. |
| `user_properties` | map of string |  | In version 5, user properties the will carries, in the order of their names. |
<!-- END GENERATED -->

### `sync.pipelines[].source<mqtt>.params.codec`

<!-- BEGIN GENERATED: sync.pipelines[].source<mqtt>.params.codec -->
<a id="cfg-sync-pipelines-source-mqtt-params-codec"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `module` | string: `canal_json`, `csv`, `debezium`, `json`, `line`, `raw`, `ticdc_simple`, `wasm` | required | The module's name within its namespace. |
| `params` | object |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<mqtt>.params.codec<line>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<mqtt>.params.codec<line>.params -->
<a id="cfg-sync-pipelines-source-mqtt-params-codec-line-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `field` | string | `"line"` | The field of after that holds the line. line when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<mqtt>.params.codec<json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<mqtt>.params.codec<json>.params -->
<a id="cfg-sync-pipelines-source-mqtt-params-codec-json-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `form` | string: `plain`, `record` | `"plain"` | plain reads and writes a row as a plain JSON object; record reads and writes whole records in their canonical JSON, which keeps every type, the operation, key and namespace. plain when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<mqtt>.params.codec<csv>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<mqtt>.params.codec<csv>.params -->
<a id="cfg-sync-pipelines-source-mqtt-params-codec-csv-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `columns` | list of string |  | The columns' names, in order. Read, a row's values are named by them, and those past them c<n>, counting from 1; written, a record's fields of these names are written, a missing one empty. Left out, they are c1, c2 and so on read, and every field of the row written. |
| `comma` | string | `","` | The separator, one character other than a quote or a line break. A comma when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<mqtt>.params.codec<raw>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<mqtt>.params.codec<raw>.params -->
<a id="cfg-sync-pipelines-source-mqtt-params-codec-raw-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `field` | string | `"value"` | The field of after that holds the value. value when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<mqtt>.params.codec<canal_json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<mqtt>.params.codec<canal_json>.params -->
<a id="cfg-sync-pipelines-source-mqtt-params-codec-canal-json-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `time_zone` | string | `"UTC"` | The zone DATETIME and TIMESTAMP values are written in: TiCDC's changefeed's time-zone, the server's for Canal. UTC when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<mqtt>.params.codec<ticdc_simple>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<mqtt>.params.codec<ticdc_simple>.params -->
<a id="cfg-sync-pipelines-source-mqtt-params-codec-ticdc-simple-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `time_zone` | string | `"UTC"` | The zone DATETIME values are written in, the changefeed's time-zone; TIMESTAMP values carry their own. UTC when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<mqtt>.params.codec<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<mqtt>.params.codec<wasm>.params -->
<a id="cfg-sync-pipelines-source-mqtt-params-codec-wasm-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `path` | string | required | The plugin: a WebAssembly module, a WASI reactor, that exports akit_sync_decode, akit_sync_encode, or both; fit's package plugin/wasm/guest, its names renamed, builds one from Go with GOOS=wasip1 GOARCH=wasm go build -buildmode=c-shared. |
| `config` | string |  | A string the plugin reads, for settings of its own. |
| `max_memory_bytes` | integer, 0 or more | `134217728` | The most memory the plugin's instance may have. 128 MiB when left out or 0. |
| `max_output_bytes` | integer, 0 or more | `16777216` | The most bytes, of records or of encoded data, a call may hand back. 16 MiB when left out or 0. |
| `timeout` | duration | `"1s"` | How long a call may run; past it the call is stopped and fails. 1s when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<pulsar>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<pulsar>.params -->
<a id="cfg-sync-pipelines-source-pulsar-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `topics` | list of string | required | The topics read: a name (public/default's), tenant/namespace/name or persistent://tenant/namespace/name; every partition of a partitioned topic, partitions added found within a minute and read from their start. |
| `url` | string | required | The service URL: pulsar://host:6650, or pulsar+ssl://host:6651 for TLS, the broker's certificate checked against the system's roots or ca_file's (the check cannot be turned off); several hosts separated by commas are tried in order. Topics are looked up from it, and their brokers connected to, or a proxy, as the lookup says. |
| `ca_file` | string |  | A PEM file of the certificates the brokers' are checked against, in place of the system's roots; needs a pulsar+ssl:// url. |
| `cert_file` | string |  | A PEM file of a client certificate, and the chain after it, for brokers that ask for one; needs key_file. |
| `codec` | [object](#cfg-sync-pipelines-source-pulsar-params-codec) |  | What makes records of a message's value: raw when left out, a message record holding it as after's value. |
| `key_file` | string |  | The PEM file of cert_file's private key. |
| `metadata_field` | string |  | The field of after that holds the message's metadata (topic, message_id, properties, producer, publish_time, event_time) in the records a codec makes of rows. A message record has them as fields of its own, beside value; a row has them only when this is set. |
| `mode` | string: `reader`, `subscription` | `"reader"` | How the topics are read: reader, a non-durable reader of each partition from the checkpoint's message IDs, which needs nothing kept on the broker (messages the topic's retention removed before they are read are lost); subscription, the durable subscription named by subscription, which keeps the messages until it acknowledges them, cumulatively, once every sink has them. reader when left out. |
| `namespace` | string |  | The records' namespace. The codec's (canal_json's db.table, say), or the topic as written in topics, when left out. |
| `receiver_queue` | integer, 0 to 100000 | `1000` | How many messages of each partition the broker may send ahead of what the source has taken. 1000 when left out or 0. |
| `server_name` | string |  | The name the brokers' certificates must have; each broker's host when left out. |
| `start` | string: `earliest`, `latest` | `"earliest"` | Where a partition starts when the pipeline has no checkpoint (and, in mode subscription, the subscription is new): earliest, the oldest message kept; latest, after the newest. A partition found later starts at its earliest. earliest when left out. |
| `subscription` | string |  | The durable subscription's name, for mode subscription. |
| `subscription_type` | string: `exclusive`, `failover` | `"exclusive"` | The subscription's type: exclusive, one consumer, a second pipeline refused; failover, one active consumer of each partition and others standing by. exclusive when left out. |
| `timeout` | duration | `"30s"` | How long connecting and each answer may take. 30s when left out or 0. |
| `token_env` | string |  | The environment variable holding a token (a JWT) to authenticate with, read when the pipeline loads; no authentication when left out. |
| `tombstones` | string: `delete`, `skip` | `"delete"` | What a message with a null value is: delete, a delete record of the message's key, as a compacted topic means it; skip, nothing. delete when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<pulsar>.params.codec`

<!-- BEGIN GENERATED: sync.pipelines[].source<pulsar>.params.codec -->
<a id="cfg-sync-pipelines-source-pulsar-params-codec"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `module` | string: `canal_json`, `csv`, `debezium`, `json`, `line`, `raw`, `ticdc_simple`, `wasm` | required | The module's name within its namespace. |
| `params` | object |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<pulsar>.params.codec<line>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<pulsar>.params.codec<line>.params -->
<a id="cfg-sync-pipelines-source-pulsar-params-codec-line-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `field` | string | `"line"` | The field of after that holds the line. line when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<pulsar>.params.codec<json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<pulsar>.params.codec<json>.params -->
<a id="cfg-sync-pipelines-source-pulsar-params-codec-json-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `form` | string: `plain`, `record` | `"plain"` | plain reads and writes a row as a plain JSON object; record reads and writes whole records in their canonical JSON, which keeps every type, the operation, key and namespace. plain when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<pulsar>.params.codec<csv>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<pulsar>.params.codec<csv>.params -->
<a id="cfg-sync-pipelines-source-pulsar-params-codec-csv-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `columns` | list of string |  | The columns' names, in order. Read, a row's values are named by them, and those past them c<n>, counting from 1; written, a record's fields of these names are written, a missing one empty. Left out, they are c1, c2 and so on read, and every field of the row written. |
| `comma` | string | `","` | The separator, one character other than a quote or a line break. A comma when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<pulsar>.params.codec<raw>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<pulsar>.params.codec<raw>.params -->
<a id="cfg-sync-pipelines-source-pulsar-params-codec-raw-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `field` | string | `"value"` | The field of after that holds the value. value when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<pulsar>.params.codec<canal_json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<pulsar>.params.codec<canal_json>.params -->
<a id="cfg-sync-pipelines-source-pulsar-params-codec-canal-json-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `time_zone` | string | `"UTC"` | The zone DATETIME and TIMESTAMP values are written in: TiCDC's changefeed's time-zone, the server's for Canal. UTC when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<pulsar>.params.codec<ticdc_simple>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<pulsar>.params.codec<ticdc_simple>.params -->
<a id="cfg-sync-pipelines-source-pulsar-params-codec-ticdc-simple-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `time_zone` | string | `"UTC"` | The zone DATETIME values are written in, the changefeed's time-zone; TIMESTAMP values carry their own. UTC when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<pulsar>.params.codec<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<pulsar>.params.codec<wasm>.params -->
<a id="cfg-sync-pipelines-source-pulsar-params-codec-wasm-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `path` | string | required | The plugin: a WebAssembly module, a WASI reactor, that exports akit_sync_decode, akit_sync_encode, or both; fit's package plugin/wasm/guest, its names renamed, builds one from Go with GOOS=wasip1 GOARCH=wasm go build -buildmode=c-shared. |
| `config` | string |  | A string the plugin reads, for settings of its own. |
| `max_memory_bytes` | integer, 0 or more | `134217728` | The most memory the plugin's instance may have. 128 MiB when left out or 0. |
| `max_output_bytes` | integer, 0 or more | `16777216` | The most bytes, of records or of encoded data, a call may hand back. 16 MiB when left out or 0. |
| `timeout` | duration | `"1s"` | How long a call may run; past it the call is stopped and fails. 1s when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<elasticsearch>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<elasticsearch>.params -->
<a id="cfg-sync-pipelines-source-elasticsearch-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `index` | string | required | The indices read: a name, an alias, a pattern such as logs-*, or several joined by commas; a record's namespace is the index its document is in. |
| `urls` | list of string | required | The cluster's HTTP endpoints, as https://es1:9200, each a node or a load balancer: the one that answered last is used, and the next in turn when it fails to (a connection's error, a timeout, a 502, 503 or 504). |
| `api_key_env` | string |  | The environment variable holding an Elasticsearch API key as its create API key call returns it encoded (base64 of id:key), sent as Authorization: ApiKey, read when the pipeline loads. Not with username. OpenSearch has no API keys. |
| `ca_file` | string |  | A PEM file of the certificates the cluster's is checked against, in place of the system's roots. The check cannot be turned off. |
| `cert_file` | string |  | A PEM file of a client certificate, and the chain after it, presented to a cluster that asks for one; needs key_file. |
| `chunk_documents` | integer, 0 or more | `100000` | In a job (mode once) without a cursor, the documents a chunk is reckoned to hold: the snapshot is split into as many slices of the _id as the count of documents needs, at most 1024, read job.max_parallel at a time, each through a scroll of its own. 100000 when left out or 0. |
| `cursor` | string |  | A field every document written or changed gets a later value of (an update time, a sequence number), of type date, date_nanos, a number or keyword: after the snapshot, documents whose cursor reaches past the last value read are polled for, ordered by it. Documents without the field are read by the snapshot only. None when left out: the snapshot is read and the source ends. |
| `delay` | duration | `"2s"` | For a date or date_nanos cursor, how far behind the cluster's clock polls stay: documents whose cursor is later than now less delay are read only once it has passed, so that a document written with a time but searchable only after the index refreshes (1s by default) is not passed over. Date math counts whole seconds: a fraction is rounded up. 0 reads up to now. 2s when left out. |
| `deleted_field` | string |  | A top-level field marking a document deleted: a document with it set, to anything but null or false, is read as a delete of its _id, with the document as before. Deletes themselves are not seen by the source. None when left out. |
| `keep_alive` | duration | `"5m"` | How long the cluster keeps a point in time, or a job's scroll, between two searches of it. A snapshot stalled longer than this (its sinks held by the queue) finds it gone and starts again. 5m when left out or 0. |
| `key_file` | string |  | The PEM file of cert_file's private key. |
| `max_page_bytes` | integer, 0 or more | `8388608` | The most bytes a search's answer should hold: past them, the next searches ask for half as many documents, and twice as many again, up to page_size, once answers are under a quarter of it. An answer past 64 MiB is refused and asked again for half. 8 MiB when left out or 0. |
| `page_size` | integer, 0 to 10000 | `1000` | The most documents one search returns. 1000 when left out or 0. |
| `password_env` | string |  | The environment variable holding username's password, read when the pipeline loads. |
| `poll_interval` | duration | `"5s"` | How long to wait to poll again once a poll has read everything there was. 5s when left out or 0. |
| `server_name` | string |  | The name the cluster's certificate must have, and the TLS server name sent; each URL's host when left out. |
| `snapshot` | string: `pit`, `cursor`, `none` | `"pit"` | How the documents there are at the start are read: pit, every document, through a point in time, then the cursor from its value then; cursor, only those with the cursor, in its order, from its lowest value, resumed where a restart left off; none, no snapshot, the cursor from its value now. cursor and none need cursor. pit when left out. |
| `timeout` | duration | `"60s"` | How long one request may take, from connecting to the end of its answer. 60s when left out or 0. |
| `username` | string |  | The user for basic authentication, with password_env. |
<!-- END GENERATED -->

### `sync.pipelines[].source<clickhouse>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<clickhouse>.params -->
<a id="cfg-sync-pipelines-source-clickhouse-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `key` | list of string | required | The columns that identify a row, in order, not Nullable: the records' key, and what rows are ordered by after the cursor, so that rows with the same cursor value are read once each. |
| `urls` | list of string | required | The server's HTTP interface, as http://ch1:8123 or https://ch1:8443, each a server of the cluster or a load balancer: the one that answered last is used, and the next in turn when it fails to (a connection's error, a timeout, a 502, 503 or 504). |
| `ca_file` | string |  | A PEM file of the certificates the server's is checked against, in place of the system's roots, for a CA of its own. The check cannot be turned off. |
| `cert_file` | string |  | A PEM file of a client certificate, and the chain after it, presented to a server that asks for one; needs key_file. |
| `chunk_rows` | integer, 0 or more |  | In a job (mode once), split the snapshot into ranges of the key of about this many rows, read job.max_parallel at a time and resumed by chunk; the next job starts from the beginning. Not split when left out, and the job reads by the cursor, the next job going on after it. |
| `cursor` | string |  | A column whose value grows as rows are written or changed (an update time, a version), not Nullable, polled by: rows past the position's are read every poll_interval. A row written later with a value at or below one already read is not seen. Without it the source reads the rows once by the key and ends. |
| `database` | string |  | The database of a table named without one, and the query's; the user's default when left out. |
| `deleted_column` | string |  | A column (a Bool or a number) whose true or non-zero value makes the row a delete rather than an insert, as the sink's _deleted. None when left out. |
| `key_file` | string |  | The PEM file of cert_file's private key. |
| `namespace` | string |  | The records' namespace. table when left out, or clickhouse for a query. |
| `page_rows` | integer, 0 to 1000000 | `10000` | How many rows one query reads. 10000 when left out or 0. |
| `password_env` | string |  | The environment variable holding username's password, read when the pipeline loads; none when left out. |
| `poll_interval` | duration | `"5s"` | How long to wait, once the rows past the cursor are read, before asking again. 5s when left out or 0. |
| `query` | string |  | A SELECT whose rows are read, as SELECT * FROM shop.orders FINAL WHERE region = 'eu': the source reads from it as a subquery, adding its own WHERE, ORDER BY and LIMIT, so it has the key's and the cursor's columns and no ORDER BY, LIMIT, FORMAT or SETTINGS of its own. Either table or query. |
| `server_name` | string |  | The name the server's certificate must have, and the TLS server name sent; each URL's host when left out. |
| `settings` | map of string |  | ClickHouse settings sent with every query, the name to the value, as {"max_threads": "4"}; they cannot be query, database, insert_deduplication_token, insert_deduplicate or a param_. |
| `snapshot` | string: `initial`, `never` | `"initial"` | Where a pipeline without a checkpoint starts: initial, at the first row, reading what is there; never, after the greatest cursor value now there, reading only what comes after (needs cursor). initial when left out. |
| `table` | string |  | The table read, as db.table or a table of database. Either table or query. |
| `timeout` | duration | `"60s"` | How long one request may take, from connecting to the end of its answer. 60s when left out or 0. |
| `username` | string |  | The user, sent with basic authentication; the server's default user when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<s3>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<s3>.params -->
<a id="cfg-sync-pipelines-source-s3-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `bucket` | string | required | The bucket. It is not made: it is the user's. |
| `access_key_id` | string |  | The access key's ID, sent in each request's signature; with secret_access_key_env. Requests are not signed when both are left out, for a public bucket. |
| `addressing` | string: `path`, `virtual` |  | How the bucket is named in a request: path, as https://endpoint/bucket/key, which every compatible takes; virtual, as https://bucket.endpoint/key, as AWS prefers. virtual when endpoint is left out (AWS), path otherwise. |
| `ca_file` | string |  | A PEM file of the certificates the server's is checked against, in place of the system's roots, for a CA of its own. The check cannot be turned off. |
| `codec` | [object](#cfg-sync-pipelines-source-s3-params-codec) |  | What makes records of a line: line when left out, a message record holding it as after's line; json reads it as JSON, csv as comma-separated values. A line the codec fails on is a message record of the line and the error. |
| `decompress` | string: `auto`, `gzip`, `none` | `"auto"` | Which objects are gunzipped: auto, those whose keys end in .gz; gzip, every one; none, none. A gzipped object resumed after a restart is read again from its start, its lines up to the offset skipped. auto when left out. |
| `endpoint` | string |  | The server, as https://minio.internal:9000 or https://s3.eu-west-1.amazonaws.com, with no path: an S3 compatible's address, or AWS's endpoint of region. https://s3.<region>.amazonaws.com when left out. |
| `max_line_bytes` | integer, 0 to 67108864 | `1048576` | The longest line, in bytes: a longer one is cut there, its rest skipped, and counted. 1 MiB when left out or 0. |
| `namespace` | string |  | The records' namespace. The object's key when left out. |
| `poll_interval` | duration | `"30s"` | How long to wait, once every object listed is read, before listing again for keys past the last. 30s when left out or 0. |
| `prefix` | string |  | The objects read are those whose keys begin with it, as logs/2026/; every object of the bucket when left out. Keys ending in / (folders' markers) are skipped. |
| `range_bytes` | integer, 0 to 67108864 | `8388608` | How many bytes of an object one request reads; an object is read in such ranges, so it never needs to be held whole. 8 MiB when left out or 0. |
| `region` | string | `"us-east-1"` | The region requests are signed for: the bucket's on AWS, and what the server is set to elsewhere (MinIO's and most compatibles' us-east-1, R2's auto). us-east-1 when left out. |
| `secret_access_key_env` | string |  | The environment variable holding access_key_id's secret, read when the pipeline loads. |
| `server_name` | string |  | The name the server's certificate must have, and the TLS server name sent; the endpoint's host when left out. |
| `session_token_env` | string |  | The environment variable holding a session token, for temporary credentials, sent as x-amz-security-token; none when left out. Temporary credentials are read once: they are not renewed while the pipeline runs. |
| `start_after` | string |  | Where a pipeline without a checkpoint starts: the objects whose keys come after it. The first object under prefix when left out. |
| `timeout` | duration | `"60s"` | How long one request may take, from connecting to the end of its answer. 60s when left out or 0. |
<!-- END GENERATED -->

### `sync.pipelines[].source<s3>.params.codec`

<!-- BEGIN GENERATED: sync.pipelines[].source<s3>.params.codec -->
<a id="cfg-sync-pipelines-source-s3-params-codec"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `module` | string: `canal_json`, `csv`, `debezium`, `json`, `line`, `raw`, `ticdc_simple`, `wasm` | required | The module's name within its namespace. |
| `params` | object |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<s3>.params.codec<line>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<s3>.params.codec<line>.params -->
<a id="cfg-sync-pipelines-source-s3-params-codec-line-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `field` | string | `"line"` | The field of after that holds the line. line when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<s3>.params.codec<json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<s3>.params.codec<json>.params -->
<a id="cfg-sync-pipelines-source-s3-params-codec-json-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `form` | string: `plain`, `record` | `"plain"` | plain reads and writes a row as a plain JSON object; record reads and writes whole records in their canonical JSON, which keeps every type, the operation, key and namespace. plain when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<s3>.params.codec<csv>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<s3>.params.codec<csv>.params -->
<a id="cfg-sync-pipelines-source-s3-params-codec-csv-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `columns` | list of string |  | The columns' names, in order. Read, a row's values are named by them, and those past them c<n>, counting from 1; written, a record's fields of these names are written, a missing one empty. Left out, they are c1, c2 and so on read, and every field of the row written. |
| `comma` | string | `","` | The separator, one character other than a quote or a line break. A comma when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<s3>.params.codec<raw>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<s3>.params.codec<raw>.params -->
<a id="cfg-sync-pipelines-source-s3-params-codec-raw-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `field` | string | `"value"` | The field of after that holds the value. value when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<s3>.params.codec<canal_json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<s3>.params.codec<canal_json>.params -->
<a id="cfg-sync-pipelines-source-s3-params-codec-canal-json-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `time_zone` | string | `"UTC"` | The zone DATETIME and TIMESTAMP values are written in: TiCDC's changefeed's time-zone, the server's for Canal. UTC when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<s3>.params.codec<ticdc_simple>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<s3>.params.codec<ticdc_simple>.params -->
<a id="cfg-sync-pipelines-source-s3-params-codec-ticdc-simple-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `time_zone` | string | `"UTC"` | The zone DATETIME values are written in, the changefeed's time-zone; TIMESTAMP values carry their own. UTC when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<s3>.params.codec<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<s3>.params.codec<wasm>.params -->
<a id="cfg-sync-pipelines-source-s3-params-codec-wasm-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `path` | string | required | The plugin: a WebAssembly module, a WASI reactor, that exports akit_sync_decode, akit_sync_encode, or both; fit's package plugin/wasm/guest, its names renamed, builds one from Go with GOOS=wasip1 GOARCH=wasm go build -buildmode=c-shared. |
| `config` | string |  | A string the plugin reads, for settings of its own. |
| `max_memory_bytes` | integer, 0 or more | `134217728` | The most memory the plugin's instance may have. 128 MiB when left out or 0. |
| `max_output_bytes` | integer, 0 or more | `16777216` | The most bytes, of records or of encoded data, a call may hand back. 16 MiB when left out or 0. |
| `timeout` | duration | `"1s"` | How long a call may run; past it the call is stopped and fails. 1s when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<doris>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<doris>.params -->
<a id="cfg-sync-pipelines-source-doris-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `key` | list of string | required | The columns that identify a row, in order, never null: the records' key, and what rows are ordered by after the cursor, so that rows with the same cursor value are read once each. |
| `username` | string | required | The user to read as, which needs SELECT on the table, or on what the query reads. |
| `address` | string | `"127.0.0.1:9030"` | A frontend's MySQL query port, host and port: Doris's and StarRocks's query_port. 127.0.0.1:9030 when left out. |
| `ca_file` | string |  | A PEM file of the certificates the server's is checked against, in place of the system's roots, for a CA of its own; needs tls. |
| `cert_file` | string |  | A PEM file of a client certificate, and the chain after it, presented to a server that asks for one; needs tls and key_file. |
| `cursor` | string |  | A column whose value grows as rows are written or changed (an update time, a version), never null, polled by: rows past the position's are read every poll_interval. A row written later with a value at or below one already read is not seen. Without it the source reads the rows once by the key and ends. |
| `database` | string |  | The connection's default database, of a table named without one and of the query's. None when left out. |
| `deleted_column` | string |  | A column (a boolean or a number) whose true or non-zero value makes the row a delete rather than an insert. None when left out. |
| `key_file` | string |  | The PEM file of cert_file's private key. |
| `namespace` | string |  | The records' namespace. table when left out, or doris for a query. |
| `page_rows` | integer, 0 to 1000000 | `10000` | How many rows one query reads. 10000 when left out or 0. |
| `password_env` | string |  | The environment variable holding username's password, read when the pipeline loads; none when left out. |
| `poll_interval` | duration | `"5s"` | How long to wait, once the rows past the cursor are read, before asking again. 5s when left out or 0. |
| `query` | string |  | A SELECT whose rows are read, as SELECT * FROM shop.orders WHERE region = 'eu': the source reads from it as a subquery, adding its own WHERE, ORDER BY and LIMIT, so it has the key's and the cursor's columns and no ORDER BY or LIMIT of its own. Either table or query. |
| `server_name` | string |  | The name the server's certificate must have, and the TLS server name sent; address's host when left out. |
| `snapshot` | string: `initial`, `never` | `"initial"` | Where a pipeline without a checkpoint starts: initial, at the first row, reading what is there; never, after the greatest cursor value now there, reading only what comes after (needs cursor). initial when left out. |
| `table` | string |  | The table read, as db.table or a table of database. Either table or query. |
| `timeout` | duration | `"60s"` | How long connecting, and each query, may take. 60s when left out or 0. |
| `tls` | boolean |  | Connect over TLS, required: a server that does not offer it is refused. The server's certificate is checked against the system's roots or ca_file's; the check cannot be turned off. |
<!-- END GENERATED -->

### `sync.pipelines[].source<postgres>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<postgres>.params -->
<a id="cfg-sync-pipelines-source-postgres-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `database` | string | required | The database whose changes are read: a slot belongs to one database. |
| `publication` | string | required | The publication read: the tables whose changes come, and which operations. With create, made FOR TABLE tables when it does not exist; it is never changed. |
| `slot` | string | required | The logical replication slot read, of plugin pgoutput: lowercase letters, digits and underscores. With create, made when it does not exist; it is never dropped: drop it (pg_drop_replication_slot) when the pipeline is gone, or the server keeps its WAL for good. |
| `user` | string | required | The user to connect as: one with the REPLICATION attribute (or a superuser), allowed to read the published tables, and, with create, to create the publication. |
| `address` | string | `"127.0.0.1:5432"` | The server's host and port, the port 5432 when only a host is given. 127.0.0.1:5432 when left out. |
| `ca_file` | string |  | A PEM file of the certificates the server's is checked against, in place of the system's roots. |
| `cert_file` | string |  | A PEM file of a client certificate, presented to a server that asks for one; needs key_file. |
| `channel_binding` | string: `prefer`, `require`, `disable` | `"prefer"` | SCRAM-SHA-256's channel binding to the TLS connection: prefer, when TLS is used and the server offers it; require, fail without it; disable. prefer when left out. |
| `chunk_rows` | integer, 0 or more | `100000` | The rows of a chunk of the snapshot: a table with a primary key, or a replica identity index, is split into ranges of that key of this many rows, each read in a transaction of its own and resumed after its last row; a table without one is read whole. 100000 when left out or 0. |
| `connect_timeout` | duration | `"10s"` | How long connecting, TLS and authentication may take. 10s when left out or 0. |
| `create` | boolean |  | Create the publication and the slot when they do not exist, rather than fail. With snapshot initial, the slot made exports the snapshot the tables are read from; with never, changes come from its creation on. |
| `key_file` | string |  | The PEM file of cert_file's private key. |
| `lag_warning` | integer, 0 or more | `1073741824` | The slot's lag, in bytes of WAL between the server's end and the position confirmed, past which a warning is logged: the WAL the server keeps for the pipeline. 1 GiB when left out or 0. |
| `password_env` | string |  | The environment variable holding the password, read when the pipeline loads; none when left out. |
| `server_name` | string |  | The name the server's certificate must have, and the TLS server name sent; address's host when left out. |
| `snapshot` | string: `initial`, `never` | `"initial"` | Where a pipeline without a checkpoint starts: initial, every row of the tables, read from a snapshot exported at the point the stream then starts from (the slot's own when create makes it, a temporary slot's otherwise), then the changes after it; never, the changes from the slot's position on. A job (mode once) reads the snapshot and stops, or, with never, the changes up to the server's end. initial when left out. |
| `snapshot_parallel` | integer, 0 to 64 | `4` | How many chunks of the snapshot are read at once, each on a connection of its own, before the stream; a job reads job.max_parallel at a time instead. 4 when left out or 0. |
| `spool_dir` | string |  | The directory streamed transactions are kept in until they commit or abort, a file each, removed then. The system's temporary directory when left out. |
| `sslmode` | string: `disable`, `require`, `verify-ca`, `verify-full` | `"verify-full"` | TLS to the server: verify-full, the certificate and the host name checked against the system's roots or ca_file's; verify-ca, the certificate alone; require, TLS unchecked; disable, none. There is no prefer: a silent fall back to plain text is not offered. verify-full when left out. |
| `status_interval` | duration | `"10s"` | How often the source tells the server the position the sinks have, also when it has not moved, which keeps the connection alive (below the server's wal_sender_timeout). 10s when left out or 0. **akit:** The status is also sent at once when the pipeline saves a checkpoint and when the server asks, and goes on while the records wait for room in the pipeline's queue; a status after a quiet stretch asks the server for a reply, so a server silent for `status_interval` plus a minute fails the run, which starts again. |
| `streaming` | string: `auto`, `off` | `"auto"` | Large transactions streamed by the server while they run (PostgreSQL 14 and later), kept in files under spool_dir until they commit, rather than spilled by the server and sent at their commit: auto, on servers that have it; off. auto when left out. |
| `tables` | list of string |  | The tables, schema.table or table (in public), the publication is made for with create; with a publication that exists, each must be in it. Required with create. |
<!-- END GENERATED -->

### `sync.pipelines[].source<nats>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<nats>.params -->
<a id="cfg-sync-pipelines-source-nats-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `servers` | list of string | required | The servers, host:port each; the others of the cluster are learnt from them, and the client connects to another when one fails. |
| `ack_wait` | duration | `"1m"` | A consumer made's ack_wait: how long the server waits for a message's acknowledgement before it delivers it again. Keep it above the time the sinks take. 1m when left out or 0. |
| `batch` | integer, 0 to 10000 | `256` | The most messages one pull asks for. 256 when left out or 0. |
| `buffer` | integer, 0 to 1000000 | `10000` | With mode core, the most messages held between the connection and the pipeline; more are dropped. 10000 when left out or 0. **akit:** With mode core, messages are read as the pipeline takes them: while its queue is full the connection's reads are held, and nats-server's slow-consumer limit, not akit, drops what does not fit; `buffer` bounds the messages held while the source waits for an answer of its own. |
| `ca_file` | string |  | A PEM file of the certificates the servers' are checked against, in place of the system's roots; needs tls. |
| `cert_file` | string |  | A PEM file of a client certificate, and the chain after it, for servers that verify clients; needs tls and key_file. |
| `codec` | [object](#cfg-sync-pipelines-source-nats-params-codec) |  | What makes records of a message's data: raw when left out, a message record holding it as after's value. |
| `consumer` | string |  | The durable pull consumer the stream is read through; needed with mode jetstream. One pipeline a consumer. A consumer akit does not make is read from its acknowledgement floor, and needs ack policy explicit (none reads at most once). |
| `create_consumer` | boolean |  | Make the consumer when it does not exist, and make it again when it is lost or a run finds it holding messages delivered and not acknowledged: from after the checkpoint's sequence (or its acknowledgement floor, when later), its ack policy all, its filter subjects, start, ack_wait and max_ack_pending these params'. A consumer that does not exist is an error when left out. |
| `creds_file` | string |  | A creds file, as nsc writes it, holding a user's JWT and NKey seed, for servers in operator mode. |
| `key_file` | string |  | The PEM file of cert_file's private key. |
| `max_ack_pending` | integer, 0 or more | `10000` | A consumer made's max_ack_pending: the most messages delivered and not acknowledged. 10000 when left out or 0. |
| `max_wait` | duration | `"5s"` | How long a pull waits for messages. 5s when left out or 0. |
| `metadata_field` | string |  | A field of after that the message's subject, headers, stream, sequence and time go in, as a map, in records a codec makes rows of; a message record holds them beside its value without it. |
| `mode` | string: `jetstream`, `core` | `"jetstream"` | jetstream, a stream read through a durable consumer, at least once; core, subjects subscribed to, at most once. jetstream when left out. |
| `name` | string | `"fit-sync"` | The connection's name, in the servers' monitoring. fit-sync when left out. **akit:** akit's connections are named `akit-sync` when it is left out, fit's `fit-sync` renamed (decision 037). |
| `namespace` | string |  | The records' namespace. The codec's, or the message's subject, when left out. |
| `nkey_file` | string |  | A file holding a user's NKey seed (SU...), whose key signs the server's nonce. |
| `password_env` | string |  | The environment variable holding username's password, read when the pipeline loads. |
| `queue` | string |  | With mode core, the queue group the subscriptions join, so that several fits share the messages. |
| `server_name` | string |  | The name the servers' certificates must have; each server's host when left out. |
| `start` | string: `all`, `new` | `"all"` | Where a consumer made without a checkpoint starts: all, the stream's first message; new, after its last, reading only what comes after. all when left out. |
| `stream` | string |  | The stream read; needed with mode jetstream. |
| `subjects` | list of string |  | With mode jetstream, the filter subjects of a consumer made (the whole stream when left out); with mode core, the subjects subscribed to, which are needed; * and > are wildcards. |
| `timeout` | duration | `"10s"` | How long connecting, and each answer of JetStream's API beyond a pull's wait, may take. 10s when left out or 0. |
| `tls` | boolean |  | Connect over TLS, the servers' certificates checked against the system's roots or ca_file's; the check cannot be turned off. |
| `token_env` | string |  | The environment variable holding a token to authenticate with, read when the pipeline loads. |
| `username` | string |  | The user to authenticate as, with password_env. |
<!-- END GENERATED -->

### `sync.pipelines[].source<nats>.params.codec`

<!-- BEGIN GENERATED: sync.pipelines[].source<nats>.params.codec -->
<a id="cfg-sync-pipelines-source-nats-params-codec"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `module` | string: `canal_json`, `csv`, `debezium`, `json`, `line`, `raw`, `ticdc_simple`, `wasm` | required | The module's name within its namespace. |
| `params` | object |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<nats>.params.codec<line>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<nats>.params.codec<line>.params -->
<a id="cfg-sync-pipelines-source-nats-params-codec-line-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `field` | string | `"line"` | The field of after that holds the line. line when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<nats>.params.codec<json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<nats>.params.codec<json>.params -->
<a id="cfg-sync-pipelines-source-nats-params-codec-json-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `form` | string: `plain`, `record` | `"plain"` | plain reads and writes a row as a plain JSON object; record reads and writes whole records in their canonical JSON, which keeps every type, the operation, key and namespace. plain when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<nats>.params.codec<csv>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<nats>.params.codec<csv>.params -->
<a id="cfg-sync-pipelines-source-nats-params-codec-csv-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `columns` | list of string |  | The columns' names, in order. Read, a row's values are named by them, and those past them c<n>, counting from 1; written, a record's fields of these names are written, a missing one empty. Left out, they are c1, c2 and so on read, and every field of the row written. |
| `comma` | string | `","` | The separator, one character other than a quote or a line break. A comma when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<nats>.params.codec<raw>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<nats>.params.codec<raw>.params -->
<a id="cfg-sync-pipelines-source-nats-params-codec-raw-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `field` | string | `"value"` | The field of after that holds the value. value when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<nats>.params.codec<canal_json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<nats>.params.codec<canal_json>.params -->
<a id="cfg-sync-pipelines-source-nats-params-codec-canal-json-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `time_zone` | string | `"UTC"` | The zone DATETIME and TIMESTAMP values are written in: TiCDC's changefeed's time-zone, the server's for Canal. UTC when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<nats>.params.codec<ticdc_simple>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<nats>.params.codec<ticdc_simple>.params -->
<a id="cfg-sync-pipelines-source-nats-params-codec-ticdc-simple-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `time_zone` | string | `"UTC"` | The zone DATETIME values are written in, the changefeed's time-zone; TIMESTAMP values carry their own. UTC when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<nats>.params.codec<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<nats>.params.codec<wasm>.params -->
<a id="cfg-sync-pipelines-source-nats-params-codec-wasm-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `path` | string | required | The plugin: a WebAssembly module, a WASI reactor, that exports akit_sync_decode, akit_sync_encode, or both; fit's package plugin/wasm/guest, its names renamed, builds one from Go with GOOS=wasip1 GOARCH=wasm go build -buildmode=c-shared. |
| `config` | string |  | A string the plugin reads, for settings of its own. |
| `max_memory_bytes` | integer, 0 or more | `134217728` | The most memory the plugin's instance may have. 128 MiB when left out or 0. |
| `max_output_bytes` | integer, 0 or more | `16777216` | The most bytes, of records or of encoded data, a call may hand back. 16 MiB when left out or 0. |
| `timeout` | duration | `"1s"` | How long a call may run; past it the call is stopped and fails. 1s when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<http>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<http>.params -->
<a id="cfg-sync-pipelines-source-http-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `codec` | [object](#cfg-sync-pipelines-source-http-params-codec) |  | What makes records of a body, in place of JSON: each line of it, or the whole body (framing), goes to the codec, whatever the request's Content-Type. JSON when left out: the body is JSON or NDJSON, its Content-Type application/json, application/x-ndjson, application/jsonl, a +json type, text/plain or none. |
| `form` | string: `plain`, `record` | `"plain"` | Without codec, what each JSON object is: plain, a row, made a message record whose after holds its members; record, a whole record in its canonical JSON, with its operation, key and namespace. plain when left out. |
| `framing` | string: `lines`, `body` | `"lines"` | With codec, what the codec is handed: lines, each line of the body (empty lines skipped, a trailing \r dropped), or body, the whole body at once, for a format of several lines per record. lines when left out. |
| `max_pending_bytes` | integer, 0 or more | `67108864` | The most bytes of bodies taken and not yet read into records; a body past it is answered 503 at once. The records are bounded by the pipeline's queue. 64 MiB when left out or 0. |
| `max_pending_requests` | integer, 0 to 1000000 | `1024` | The most requests taken and not yet answered for good, waiting to be read or for their records' acknowledgement; one past it is answered 503 at once. 1024 when left out or 0. |
| `namespace` | string | `"http"` | The namespace of records that come without one. http when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<http>.params.codec`

<!-- BEGIN GENERATED: sync.pipelines[].source<http>.params.codec -->
<a id="cfg-sync-pipelines-source-http-params-codec"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `module` | string: `canal_json`, `csv`, `debezium`, `json`, `line`, `raw`, `ticdc_simple`, `wasm` | required | The module's name within its namespace. |
| `params` | object |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<http>.params.codec<line>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<http>.params.codec<line>.params -->
<a id="cfg-sync-pipelines-source-http-params-codec-line-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `field` | string | `"line"` | The field of after that holds the line. line when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<http>.params.codec<json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<http>.params.codec<json>.params -->
<a id="cfg-sync-pipelines-source-http-params-codec-json-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `form` | string: `plain`, `record` | `"plain"` | plain reads and writes a row as a plain JSON object; record reads and writes whole records in their canonical JSON, which keeps every type, the operation, key and namespace. plain when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<http>.params.codec<csv>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<http>.params.codec<csv>.params -->
<a id="cfg-sync-pipelines-source-http-params-codec-csv-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `columns` | list of string |  | The columns' names, in order. Read, a row's values are named by them, and those past them c<n>, counting from 1; written, a record's fields of these names are written, a missing one empty. Left out, they are c1, c2 and so on read, and every field of the row written. |
| `comma` | string | `","` | The separator, one character other than a quote or a line break. A comma when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<http>.params.codec<raw>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<http>.params.codec<raw>.params -->
<a id="cfg-sync-pipelines-source-http-params-codec-raw-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `field` | string | `"value"` | The field of after that holds the value. value when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<http>.params.codec<canal_json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<http>.params.codec<canal_json>.params -->
<a id="cfg-sync-pipelines-source-http-params-codec-canal-json-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `time_zone` | string | `"UTC"` | The zone DATETIME and TIMESTAMP values are written in: TiCDC's changefeed's time-zone, the server's for Canal. UTC when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<http>.params.codec<ticdc_simple>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<http>.params.codec<ticdc_simple>.params -->
<a id="cfg-sync-pipelines-source-http-params-codec-ticdc-simple-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `time_zone` | string | `"UTC"` | The zone DATETIME values are written in, the changefeed's time-zone; TIMESTAMP values carry their own. UTC when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].source<http>.params.codec<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<http>.params.codec<wasm>.params -->
<a id="cfg-sync-pipelines-source-http-params-codec-wasm-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `path` | string | required | The plugin: a WebAssembly module, a WASI reactor, that exports akit_sync_decode, akit_sync_encode, or both; fit's package plugin/wasm/guest, its names renamed, builds one from Go with GOOS=wasip1 GOARCH=wasm go build -buildmode=c-shared. |
| `config` | string |  | A string the plugin reads, for settings of its own. |
| `max_memory_bytes` | integer, 0 or more | `134217728` | The most memory the plugin's instance may have. 128 MiB when left out or 0. |
| `max_output_bytes` | integer, 0 or more | `16777216` | The most bytes, of records or of encoded data, a call may hand back. 16 MiB when left out or 0. |
| `timeout` | duration | `"1s"` | How long a call may run; past it the call is stopped and fails. 1s when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].transforms[]`

<!-- BEGIN GENERATED: sync.pipelines[].transforms[] -->
<a id="cfg-sync-pipelines-transforms"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `module` | string: `cast`, `embed`, `envelope`, `fields`, `filter`, `key`, `mask`, `route`, `wasm` | required | The module's name within its namespace. |
| `params` | object |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].transforms[]<filter>.params`

<!-- BEGIN GENERATED: sync.pipelines[].transforms[]<filter>.params -->
<a id="cfg-sync-pipelines-transforms-filter-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `action` | string: `keep`, `drop` | `"keep"` | keep keeps the records that match every condition and drops the others; drop drops those that match and keeps the others. keep when left out. |
| `exclude_namespaces` | list of string |  | Globs a record's namespace must match none of. |
| `namespaces` | list of string |  | Globs a record's namespace must match one of, as path.Match takes them: shop.* matches every table of shop. Any namespace when left out. |
| `ops` | list of string: `insert`, `update`, `delete`, `ddl`, `message` |  | The operations a record must be one of. Any operation when left out. |
| `where` | list of [object](#cfg-sync-pipelines-transforms-filter-params-where) |  | Conditions on the row's fields, all of which a record must meet. The row is after, or before when after is null, as for a delete. |
<!-- END GENERATED -->

### `sync.pipelines[].transforms[]<filter>.params.where[]`

<!-- BEGIN GENERATED: sync.pipelines[].transforms[]<filter>.params.where[] -->
<a id="cfg-sync-pipelines-transforms-filter-params-where"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `field` | string | required | The field's name, at the top level of the row. |
| `equals` | string |  | The text the field's value must have: a string as it is, a number in decimal ("42", "1.5"), a bool as "true" or "false", a time in RFC 3339, a date as 2006-01-02. A missing or null field never equals. |
| `in` | list of string |  | Texts, as equals takes them, the field's value must have one of. |
| `present` | boolean |  | true: the field must be there and not null; false: it must be missing or null. |
<!-- END GENERATED -->

### `sync.pipelines[].transforms[]<route>.params`

<!-- BEGIN GENERATED: sync.pipelines[].transforms[]<route>.params -->
<a id="cfg-sync-pipelines-transforms-route-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `map` | map of string |  | Namespaces renamed exactly, the old to the new: {"shop.orders": "orders"}. Tried before rules. |
| `rules` | list of [object](#cfg-sync-pipelines-transforms-route-params-rules) |  | Rules tried in order for a namespace map does not name; the first whose match it matches renames it. |
| `unmatched` | string: `keep`, `drop` | `"keep"` | What becomes of a record whose namespace neither map nor a rule names: keep passes it on as it is, drop drops it. keep when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].transforms[]<route>.params.rules[]`

<!-- BEGIN GENERATED: sync.pipelines[].transforms[]<route>.params.rules[] -->
<a id="cfg-sync-pipelines-transforms-route-params-rules"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `match` | string | required | A glob the namespace must match, as path.Match takes it: shop.*. |
| `to` | string | required | The new namespace, a template: {namespace} is the old one, {first} its part before the first '.', {rest} its part after the first '.', {last} its part after the last '.'. shop.orders to {first}-{rest} is shop-orders; to {last} it is orders. |
<!-- END GENERATED -->

### `sync.pipelines[].transforms[]<fields>.params`

<!-- BEGIN GENERATED: sync.pipelines[].transforms[]<fields>.params -->
<a id="cfg-sync-pipelines-transforms-fields-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `drop` | list of string |  | Fields removed, after rename, by their new names. Not with keep. |
| `keep` | list of string |  | The only fields kept, after rename, by their new names; the others are removed. Not with drop. |
| `nest` | list of [object](#cfg-sync-pipelines-transforms-fields-params-nest) |  | Fields moved into a nested map, after unnest. |
| `rename` | map of string |  | Fields renamed, the old name to the new, after nest; a new name the row already has fails the record. The key's fields are renamed too, so the key names the sink's columns. |
| `set` | map of any |  | Fields set to a constant, last, added at the end of the row when it has none of that name: a value in the canonical JSON form, "eu" for a string, {"int": 5} for an int, true, null. |
| `unnest` | list of string |  | Maps whose fields are lifted up to the row's top level, the map itself removed: unnest meta turns {"meta": {"a": 1}} into {"a": 1}. A lifted field whose name the row already has fails the record; a null or missing map is left out. |
<!-- END GENERATED -->

### `sync.pipelines[].transforms[]<fields>.params.nest[]`

<!-- BEGIN GENERATED: sync.pipelines[].transforms[]<fields>.params.nest[] -->
<a id="cfg-sync-pipelines-transforms-fields-params-nest"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `fields` | list of string | required | The fields moved, those the row has, in the row's order. |
| `into` | string | required | The nested map's name: made at the end of the row when the row has none, added to when it is a map. |
<!-- END GENERATED -->

### `sync.pipelines[].transforms[]<key>.params`

<!-- BEGIN GENERATED: sync.pipelines[].transforms[]<key>.params -->
<a id="cfg-sync-pipelines-transforms-key-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `fields` | list of string | required | The fields the key is built from, at the top level of the row: after, or before for a delete. A record whose row lacks one, or has it null, fails, except a delete, which keeps the key it has; a key transform after a transform that removes one of them is refused. |
| `format` | string: `map`, `value`, `join` | `"map"` | map makes the key a map of the fields, in the order given; value makes it the one field's value, with a single field; join makes it a string of the fields' texts joined by separator, as a document ID. map when left out. |
| `separator` | string | `":"` | What join puts between the fields' texts. : when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].transforms[]<cast>.params`

<!-- BEGIN GENERATED: sync.pipelines[].transforms[]<cast>.params -->
<a id="cfg-sync-pipelines-transforms-cast-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `fields` | map of string | required | The fields cast, each to a type: string, int, uint, float, decimal, bool, bytes, time, date or json. Null stays null, and a value of the type already stays as it is. Numbers convert among themselves when the value fits exactly (1.5 is no int); strings parse as the type writes them (an int in decimal, a bool as true or false, a time in RFC 3339, a date as 2006-01-02, json as a document); a time takes an int or uint as Unix seconds, and a date; a date takes a time, its day in the time's own offset; json takes any value, as plain JSON; bytes take a string, decimal or json's text, and give a string their text when it is UTF-8. Anything else fails the record. |
<!-- END GENERATED -->

### `sync.pipelines[].transforms[]<mask>.params`

<!-- BEGIN GENERATED: sync.pipelines[].transforms[]<mask>.params -->
<a id="cfg-sync-pipelines-transforms-mask-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `fields` | list of string | required | The fields masked, at the top level of the rows before and after, and of the key for a hash. |
| `key_env` | string |  | An environment variable holding the HMAC key, read when the pipeline starts: needed with hmac_sha256, and only with it. Changing the key changes every hash, so a sink keyed by them sees new rows. |
| `with` | string: `hmac_sha256`, `sha256`, `null` | `"hmac_sha256"` | hmac_sha256 replaces a value by the hex of its HMAC-SHA256 under the key key_env names, which cannot be reversed without the key; sha256 by the hex of its SHA-256, which anyone can reverse for a value from a small set (a phone number, an ID) by trying them all; null replaces it by null, which leaves the key as it is, since a key of nulls would no longer tell rows apart. A value is hashed as its text, so an int 5 and a string "5" hash the same; null stays null. The hashes keep the key unique and equal to the row's field. hmac_sha256 when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].transforms[]<envelope>.params`

<!-- BEGIN GENERATED: sync.pipelines[].transforms[]<envelope>.params -->
<a id="cfg-sync-pipelines-transforms-envelope-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `deletes` | string: `keep`, `drop`, `rewrite` | `"keep"` | What becomes of a delete: keep keeps it a delete, its document in after, so a sink still deletes by its key; drop drops it; rewrite makes it an update, so a sink upserts the document, which with flat needs meta's deleted to say it was removed. keep when left out. |
| `meta` | map of string |  | Metadata fields added to a flat or pair document, each named: the key one of op (insert, update or delete), namespace, source, commit_time (a time, null when unknown), tx_id (null when none) and deleted (true for a delete), the value the field's name: {"op": "__op", "deleted": "__deleted"}. None when left out; not with debezium. |
| `shape` | string: `flat`, `pair`, `debezium` | `"flat"` | flat makes the document the row (after, or before for a delete, or the key's fields when a delete has no before) with the meta fields added; pair makes it {"before": ..., "after": ...} with the meta fields; debezium makes it Debezium's envelope: before, after, source (name, namespace, db and table split at the namespace's first '.', ts_ms), op (c, u or d), ts_ms (the commit time in milliseconds, null when unknown) and transaction ({"id"}, or null). flat when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].transforms[]<embed>.params`

<!-- BEGIN GENERATED: sync.pipelines[].transforms[]<embed>.params -->
<a id="cfg-sync-pipelines-transforms-embed-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `fields` | list of string | required | The row's fields whose text is embedded, joined by separator in this order; a field missing or null is left out. A record with none of them passes without a vector. |
| `model` | string | required | The model the vectors are computed by, as text-embedding-3-small. |
| `api_key_env` | string |  | The environment variable holding the API's key, sent as Authorization: Bearer, read when the pipeline loads: one of llm.proxy's api_keys for it. None when left out. |
| `attempts` | integer, 0 to 10 | `3` | How many times a request is sent while it fails to be answered or is answered 408, 429 or 5xx, with a backoff between, before its records fail. 3 when left out or 0. |
| `batch_records` | integer, 0 to 2048 | `64` | The most texts one request carries. 64 when left out or 0. |
| `ca_file` | string |  | A PEM file of the certificates the API's is checked against, in place of the system's roots. The check cannot be turned off; llm.proxy's own certificate is pinned. |
| `cache_bytes` | integer, 0 or more | `33554432` | The most bytes of vectors kept, by a hash of the model, the dimensions and the text, the least used dropped first, so that a text seen again is not sent again: a replay, an update that leaves the text as it was. 32 MiB when left out or 0. |
| `dimensions` | integer, 0 or more |  | The vectors' size asked of a model that can shorten them (OpenAI's text-embedding-3 models); the model's own when left out or 0. **akit:** At most 65536, and an answer's vector of more numbers fails its records: akit's bound, fit has none. |
| `into` | string | `"embedding"` | The row's field the vector is set in, an array of floats, replacing what is there. embedding when left out. |
| `max_parallel` | integer, 0 to 16 | `4` | The most requests a batch sends at once. 4 when left out or 0. **akit:** The pipeline's dispatcher thread sends one request and waits for it; the others go from scoped threads of the batch's own, made for the batch and gone with it. |
| `max_text_bytes` | integer, 0 or more | `32768` | The longest text embedded; a record whose text is longer fails, which on_error takes, rather than be cut. Keep it within the model's input tokens. 32 KiB when left out or 0. |
| `separator` | string |  | What joins the fields' texts. A line break when left out. |
| `server_name` | string |  | The name the API's certificate must have, and the TLS server name sent; the URL's host when left out. |
| `timeout` | duration | `"30s"` | How long one request may take, from connecting to the end of its answer. 30s when left out or 0. |
| `url` | string |  | The API's base URL, to which /embeddings is added, as https://api.openai.com/v1 or http://ollama:11434/v1. This config's llm.proxy's api, on loopback, when left out; one or the other is needed. **akit:** Left out, the transform calls the address `llm.proxy.api.address` writes (a wildcard on loopback), as fit does; an address of port 0, which only the running proxy knows, is refused: give the api a port, or `url`. |
<!-- END GENERATED -->

### `sync.pipelines[].transforms[]<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].transforms[]<wasm>.params -->
<a id="cfg-sync-pipelines-transforms-wasm-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `path` | string | required | The plugin: a WebAssembly module, a WASI reactor, that exports akit_sync_transform; fit's package plugin/wasm/guest, its names renamed, builds one from Go with GOOS=wasip1 GOARCH=wasm go build -buildmode=c-shared. |
| `batch_records` | integer, 0 to 100000 | `256` | The most records one call takes; the records the pipeline holds are split into calls of this many, run on the instances at once. 256 when left out or 0. |
| `config` | string |  | A string the plugin reads, for settings of its own. |
| `instances` | integer, 0 to 16 |  | How many instances of the plugin may run a batch's parts at once, each with its own memory, made as they are needed: the CPUs akit has, at most 4, when left out or 0. **akit:** akit makes the instances when the transform loads, each initialized, rather than as they are needed (akio-wasm's pool), and again after a call that failed. |
| `max_memory_bytes` | integer, 0 or more | `134217728` | The most memory an instance may have; a call that asks for more fails its records. 128 MiB when left out or 0. |
| `max_output_bytes` | integer, 0 or more | `16777216` | The most bytes of records a call may hand back; past it the call fails. 16 MiB when left out or 0. |
| `timeout` | duration | `"1s"` | How long a call may run; past it the call is stopped, its instance made again, and its records fail, as on_error says. 1s when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[]`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[] -->
<a id="cfg-sync-pipelines-sinks"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `name` | string | required | The sink's name, unique in its pipeline, which logs and errors call it by. Letters, digits, '_', '.' and '-'. |
| `sink` | [object](#cfg-sync-pipelines-sinks-sink) | required | What the records are written to, and its params. |
| `batch` | [object](#cfg-sync-pipelines-sinks-batch) |  | How records are gathered into a write: a batch is written once it holds max_records records or max_bytes bytes, or max_wait after its first record arrived, whichever comes first, and at once when the source has ended. The defaults when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink -->
<a id="cfg-sync-pipelines-sinks-sink"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `module` | string: `clickhouse`, `dead_letters`, `doris`, `elasticsearch`, `file`, `http`, `influxdb`, `kafka`, `loki`, `memory`, `milvus`, `mongo`, `mqtt`, `mssql`, `mysql`, `nats`, `otlp_logs`, `postgres`, `pulsar`, `qdrant`, `rabbitmq`, `redis`, `s3`, `stdout`, `tdengine`, `wasm` | required | The module's name within its namespace. |
| `params` | object |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<dead_letters>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<dead_letters>.params -->
<a id="cfg-sync-pipelines-sinks-sink-dead-letters-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `max_bytes` | integer, 0 or more | `67108864` | The most bytes of dead letters kept, as their lines in the file. 64 MiB when left out or 0. |
| `max_records` | integer, 0 or more | `10000` | The most dead letters kept. 10000 when left out or 0. |
| `path` | string |  | The file the dead letters are kept in, a JSON line each, a relative path being under the sync's state_dir; <state_dir>/<pipeline>.dead_letters.jsonl when left out. Two pipelines may not share one. |
| `when_full` | string: `refuse`, `drop_oldest` | `"refuse"` | What a dead letter that does not fit does: refuse fails its write, so that after its attempts the pipeline stops, its checkpoint before the record, and nothing is lost; drop_oldest drops the oldest dead letters to make room, counting them. refuse when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<memory>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<memory>.params -->
<a id="cfg-sync-pipelines-sinks-sink-memory-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `max_records` | integer, 0 or more | `100000` | The most records the store keeps; a write past it fails, as a full disk would. 100000 when left out or 0. |
| `store` | string | `"default"` | The store's name: sinks naming the same store write into it. default when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<wasm>.params -->
<a id="cfg-sync-pipelines-sinks-sink-wasm-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `path` | string | required | The plugin: a WebAssembly module, a WASI reactor, that exports akit_sync_write; fit's package plugin/wasm/guest, its names renamed, builds one from Go with GOOS=wasip1 GOARCH=wasm go build -buildmode=c-shared. |
| `allow_hosts` | list of string |  | The hosts the plugin's HTTP requests may go to: a host name or address, any port; host:port; or *.example.com for its subdomains. A request to any other fails the write. None when left out. **akit:** akit's client follows no redirect, which could lead past these hosts, and refuses a URL with user information; a request's JSON, its body included, is at most 16 MiB. |
| `config` | string |  | A string the plugin reads, for settings of its own. |
| `max_memory_bytes` | integer, 0 or more | `134217728` | The most memory the plugin's instance may have. 128 MiB when left out or 0. |
| `max_response_bytes` | integer, 0 or more | `4194304` | The largest HTTP response body the plugin may be given; a larger one fails its request. 4 MiB when left out or 0. |
| `timeout` | duration | `"30s"` | How long a write may run, its HTTP requests and sleeps included; past it the write fails, and is tried again as retry says. 30s when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<file>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<file>.params -->
<a id="cfg-sync-pipelines-sinks-sink-file-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `path` | string | required | The file the lines are written to, appended to when it is there. One sink writes a path: neither another file sink nor akit's log or access log may write it. **akit:** The file is opened through the process's log files at the first write; akit's log or access log, or another file sink, on the same path is refused there ("akit's log writes ..."), not when the config is checked. |
| `codec` | [object](#cfg-sync-pipelines-sinks-sink-file-params-codec) |  | What makes a line of a record: line when left out, which writes after's line field, or the record's canonical JSON when it has none; json writes it as JSON, csv as comma-separated values. |
| `rotate` | [object](#cfg-sync-pipelines-sinks-sink-file-params-rotate) |  | Rotates and keeps the file as a log file is: by size and time, removing old files by age, count and total size, and compressing them. The file grows without bound when left out. |
| `template` | string |  | A line made of text and placeholders, in place of codec: {name} is the row's field name (after, or before when after is null) as text, and {$namespace}, {$op}, {$key}, {$commit_time} and {$record} (its canonical JSON) are the record's; {{ is a brace. A newline ends each line. |
| `time_zone` | string |  | The zone rotate's interval turns in: local (left out), utc, or an IANA name such as Asia/Shanghai. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<file>.params.rotate`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<file>.params.rotate -->
<a id="cfg-sync-pipelines-sinks-sink-file-params-rotate"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `compress` | boolean | `true` | Gzip a file when it is rotated. On when left out. |
| `interval` | duration |  | How long a file is written before it is rotated, at the next period boundary of the log's time_zone: 24h turns at midnight, 1h on the hour; a fraction of a second, or a period over 24h that is not a whole number of days, is refused. Off when left out. |
| `max_age` | duration | `"720h"` | How long a rotated file is kept after it was last written: 720h (30 days) when left out; 0 keeps it until a count or size limit removes it. |
| `max_bytes` | integer, 0 or more | `1073741824` | How large a file may grow before it is rotated: a write that would take it past this starts a new file. 1 GiB when left out; 0 does not rotate by size. |
| `max_files` | integer, 0 or more |  | The most rotated files kept, newest first; 0 or left out has no count limit. |
| `max_total_bytes` | integer, 0 or more | `1073741824` | The most the rotated files may total, the oldest removed until they fit. 1 GiB when left out; 0 does not limit the total. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<file>.params.codec`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<file>.params.codec -->
<a id="cfg-sync-pipelines-sinks-sink-file-params-codec"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `module` | string: `canal_json`, `csv`, `debezium`, `json`, `line`, `raw`, `ticdc_simple`, `wasm` | required | The module's name within its namespace. |
| `params` | object |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<file>.params.codec<line>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<file>.params.codec<line>.params -->
<a id="cfg-sync-pipelines-sinks-sink-file-params-codec-line-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `field` | string | `"line"` | The field of after that holds the line. line when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<file>.params.codec<json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<file>.params.codec<json>.params -->
<a id="cfg-sync-pipelines-sinks-sink-file-params-codec-json-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `form` | string: `plain`, `record` | `"plain"` | plain reads and writes a row as a plain JSON object; record reads and writes whole records in their canonical JSON, which keeps every type, the operation, key and namespace. plain when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<file>.params.codec<csv>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<file>.params.codec<csv>.params -->
<a id="cfg-sync-pipelines-sinks-sink-file-params-codec-csv-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `columns` | list of string |  | The columns' names, in order. Read, a row's values are named by them, and those past them c<n>, counting from 1; written, a record's fields of these names are written, a missing one empty. Left out, they are c1, c2 and so on read, and every field of the row written. |
| `comma` | string | `","` | The separator, one character other than a quote or a line break. A comma when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<file>.params.codec<raw>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<file>.params.codec<raw>.params -->
<a id="cfg-sync-pipelines-sinks-sink-file-params-codec-raw-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `field` | string | `"value"` | The field of after that holds the value. value when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<file>.params.codec<canal_json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<file>.params.codec<canal_json>.params -->
<a id="cfg-sync-pipelines-sinks-sink-file-params-codec-canal-json-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `time_zone` | string | `"UTC"` | The zone DATETIME and TIMESTAMP values are written in: TiCDC's changefeed's time-zone, the server's for Canal. UTC when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<file>.params.codec<ticdc_simple>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<file>.params.codec<ticdc_simple>.params -->
<a id="cfg-sync-pipelines-sinks-sink-file-params-codec-ticdc-simple-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `time_zone` | string | `"UTC"` | The zone DATETIME values are written in, the changefeed's time-zone; TIMESTAMP values carry their own. UTC when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<file>.params.codec<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<file>.params.codec<wasm>.params -->
<a id="cfg-sync-pipelines-sinks-sink-file-params-codec-wasm-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `path` | string | required | The plugin: a WebAssembly module, a WASI reactor, that exports akit_sync_decode, akit_sync_encode, or both; fit's package plugin/wasm/guest, its names renamed, builds one from Go with GOOS=wasip1 GOARCH=wasm go build -buildmode=c-shared. |
| `config` | string |  | A string the plugin reads, for settings of its own. |
| `max_memory_bytes` | integer, 0 or more | `134217728` | The most memory the plugin's instance may have. 128 MiB when left out or 0. |
| `max_output_bytes` | integer, 0 or more | `16777216` | The most bytes, of records or of encoded data, a call may hand back. 16 MiB when left out or 0. |
| `timeout` | duration | `"1s"` | How long a call may run; past it the call is stopped and fails. 1s when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<elasticsearch>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<elasticsearch>.params -->
<a id="cfg-sync-pipelines-sinks-sink-elasticsearch-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `urls` | list of string | required | The cluster's HTTP endpoints, as https://es1:9200, each a node or a load balancer: the one that answered last is used, and the next in turn when it fails to (a connection's error, a timeout, a 502, 503 or 504). akio's client does not follow redirects. |
| `action` | string: `index`, `create` | `"index"` | How inserts and updates are written: index replaces the document of the _id, so a replay converges; create writes it only when there is none, as a data stream needs, and a document already there (409) counts as written, so an update to it is lost. index when left out. |
| `api_key_env` | string |  | The environment variable holding an Elasticsearch API key as its create API key call returns it encoded (base64 of id:key), sent as Authorization: ApiKey, read when the pipeline loads. Not with username. OpenSearch has no API keys: it answers one with 401. |
| `ca_file` | string |  | A PEM file of the certificates the cluster's is checked against, in place of the system's roots, for a CA of its own (Elasticsearch's http_ca.crt, OpenSearch's root-ca.pem). The check cannot be turned off. |
| `cert_file` | string |  | A PEM file of a client certificate, and the chain after it, presented to a cluster that asks for one; needs key_file. |
| `index` | string | `"{namespace}"` | The index a record goes to: text with placeholders, {namespace} the record's namespace and any other a date of the record's commit time (the time it is written when the source gives none) in time_zone, written with yyyy, yy, MM, dd and HH and the separators '.', '-' and '_': logs-{yyyy.MM.dd}; {{ is a brace. Index names are lowercase; one the cluster refuses fails its record. {namespace} when left out. |
| `key_file` | string |  | The PEM file of cert_file's private key. |
| `max_request_bytes` | integer, 0 or more | `8388608` | The most bytes of one _bulk request; a batch larger is sent in several, in order, and a document larger fails its record. 8 MiB when left out or 0. |
| `password_env` | string |  | The environment variable holding username's password, read when the pipeline loads. |
| `pipeline` | string |  | The ingest pipeline inserts and updates go through. None when left out, or the index's default. |
| `routing` | string |  | A field of the row (after, or before, or the key's for a delete) whose value routes the document to its shard; a record without it fails. None when left out. |
| `server_name` | string |  | The name the cluster's certificate must have, and the TLS server name sent; each URL's host when left out. |
| `time_zone` | string |  | The zone index's dates are in: UTC when left out, local, or an IANA name such as Asia/Shanghai. |
| `timeout` | duration | `"60s"` | How long one request may take, from connecting to the end of its answer. 60s when left out or 0. |
| `username` | string |  | The user for basic authentication, with password_env. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<mongo>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<mongo>.params -->
<a id="cfg-sync-pipelines-sinks-sink-mongo-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `auth_source` | string |  | The database the user is defined in. admin when left out. |
| `ca_file` | string |  | A PEM file of the certificates the servers' are checked against, in place of the system's roots, for a CA of its own; needs tls. |
| `cert_file` | string |  | A PEM file of a client certificate, presented to servers that ask for one; with its key in it too, as MongoDB's tlsCertificateKeyFile, unless key_file is set. Needs tls. |
| `collection` | string |  | The collection every record is written to. When left out, the record's namespace after its first '.', or the whole namespace when it has none and database is set. |
| `connect_timeout` | duration | `"10s"` | How long connecting to a server may take, its TLS, hello and authentication. 10s when left out or 0. |
| `database` | string |  | The database every record is written to. When left out, the record's namespace's part before its first '.', a namespace without one failing its record. |
| `hosts` | list of string |  | The servers to find the primary from, host or host:port (27017 when left out), in place of uri: a replica set's members (the others are learned from them), a standalone server, or mongos routers. The primary is found again after a failover. |
| `journal` | boolean |  | Ask for the writes to be in the journal before they are acknowledged (j: true). |
| `key_file` | string |  | The PEM file of cert_file's private key, when cert_file does not hold it. |
| `max_conns` | integer, 0 to 1000 | `4` | The most connections open to the primary, the open cursors' among them, shared by a job's parallel readers or writers. 4 when left out or 0. |
| `max_request_bytes` | integer, 0 to 41943040 | `8388608` | The most bytes of documents in one bulk write; a batch larger is sent in several. A document larger than 16 MiB fails its record. 8 MiB when left out or 0. |
| `password_env` | string |  | The environment variable holding the user's password, read when the pipeline loads; needs a user, in username or uri. |
| `replica_set` | string |  | The replica set's name: a server of another set is not taken. Any set when left out. |
| `server_name` | string |  | The name the servers' certificates must have, and the TLS server name sent; each server's host when left out. |
| `timeout` | duration | `"60s"` | How long one command may take, from sending it to the end of its answer: a batch of a cursor, a bulk write of up to the sink's max_request_bytes. 60s when left out or 0. |
| `tls` | boolean |  | Connect over TLS, the servers' certificates checked against the system's roots or ca_file's; the check cannot be turned off. These TLS params replace the connection string's TLS options. |
| `uri` | string |  | The servers as a connection string, mongodb://[user@]host1[:port1][,host2...][/authdb][?options], as the MongoDB drivers take it, with the options replicaSet, authSource, authMechanism (SCRAM-SHA-256), tls, tlsCAFile, tlsCertificateKeyFile, connectTimeoutMS, socketTimeoutMS, serverSelectionTimeoutMS, maxPoolSize and appName; any other is refused, and so is a password in it: password_env holds it. mongodb+srv is not read. uri or hosts; the params below replace what it sets. |
| `username` | string |  | The user to authenticate as, with SCRAM-SHA-256 and password_env, in place of a user in uri; no authentication when neither names one. |
| `write_concern` | string |  | The write concern's w: majority, a number of members (1 or more; 0, unacknowledged writes, is refused), or a tag set's name. The server's default (majority on a replica set) when left out. |
| `write_timeout` | duration |  | How long the server waits for the write concern (wtimeout) before it answers with an error, which the pipeline retries; the writes stay. Without a limit when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<mssql>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<mssql>.params -->
<a id="cfg-sync-pipelines-sinks-sink-mssql-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `address` | string | `"127.0.0.1:1433"` | The server's host and port: SQL Server 2016 or later. 127.0.0.1:1433 when left out. |
| `auth` | [object](#cfg-sync-pipelines-sinks-sink-mssql-params-auth) |  | A login other than SQL authentication's username and password: Microsoft Entra ID (Azure SQL), or Windows authentication by Kerberos or NTLM. SQL authentication when left out. **akit:** Windows logins by Kerberos (in SPNEGO, the server's AP-REP checked; AES only, TCP to the KDC) or NTLMv2 (weaker: the server is not authenticated, and the exchange can be guessed at offline), and Entra ID by an access token (a service principal's secret or certificate, a managed identity, or a token from a variable or a file) (I206b). Kerberos was tested against an MIT KDC and SQL Server 2022 on Linux, which takes the ticket and then refuses the login without Active Directory; NTLM against MS-NLMP's vectors and a stand-in server; Entra ID against stand-in token endpoints, not Azure. |
| `bulk_rows` | integer, 0 or more | `1000` | A run of at least this many inserts without a source transaction (a snapshot's, a job's) is bulk loaded (INSERT BULK) into a temporary table and merged from it into the table, rather than written as statements of parameters. A number larger than any batch turns it off. 1000 when left out or 0. |
| `ca_file` | string |  | A PEM file of the certificates the server's is checked against, in place of the system's roots. |
| `checkpoint` | string: `file`, `sink` | `"file"` | Where the pipeline's checkpoint is kept: file, in the pipeline's file alone, so that a crash between a commit and the file's next checkpoint writes the records after it again (to the same rows); sink, also in checkpoint_table, written in the same transaction as the records it covers and read back when the pipeline starts, in preference to the file, so that no record is written twice: exactly once, while every sink of the pipeline keeps it. file when left out. |
| `checkpoint_table` | string | `"_fit_sync_checkpoints"` | With checkpoint sink, the table the checkpoint is kept in, a row a pipeline, made when missing (which needs CREATE TABLE); schema.table names its schema, the login's default otherwise. _akit_sync_checkpoints when left out. |
| `database` | string |  | The database the tables are in; the login's default when left out. |
| `ddl` | string: `report`, `stop` | `"report"` | What a ddl record does: report, logged and not applied; stop, fails, so that on_error takes it, which with on_error stop stops the pipeline before it, for a person to change the table. report when left out. |
| `encrypt` | string: `on`, `strict`, `off` | `"on"` | How the connection is encrypted: on, TLS negotiated in TDS's pre-login, refused by a server that cannot; strict, TDS 8's TLS first (SQL Server 2022 and later; on Linux, 2025 and later); off, none, the password and rows in clear. The server's certificate is checked against the system's roots or ca_file's; the check cannot be turned off. on when left out. |
| `identity_insert` | boolean |  | Write the rows' values in the tables' IDENTITY columns (SET IDENTITY_INSERT ON around each statement), as a copy of another database's keys needs; the login then needs ALTER on the tables. false when left out. |
| `password_env` | string |  | The environment variable holding username's password, read when the pipeline loads; none when left out. |
| `server_name` | string |  | The name the server's certificate must have; address's host when left out. |
| `table` | string | `"{namespace}"` | The table a record goes to: text with {namespace} (or {$namespace}, as record templates write it), the record's namespace; its parts, split at dots, are schema.table or db.schema.table (a MySQL source's shop.orders is the schema shop's table orders). The table is not made: it is the user's, with a primary key or unique index on the record's key columns. {namespace} when left out. |
| `timeout` | duration | `"60s"` | How long connecting, and each wait for the server, may take. 60s when left out or 0. |
| `transactions` | string: `source`, `batch` | `"source"` | How records are grouped in the server's transactions: source, each source transaction as one, and the records without one (a snapshot's) of a batch together; batch, a batch's records up to the last that ends a source transaction in one, and those after it, a part of one source transaction, in one held open into the next batch. Either way a source transaction is never committed in part. source when left out. |
| `upsert` | string: `merge`, `update_insert` | `"merge"` | How a row is written: merge, a MERGE ... WITH (HOLDLOCK) of the run's rows; update_insert, an UPDATE by the key and, when it found no row, an INSERT, for those who keep MERGE out of their servers. merge when left out. |
| `username` | string |  | The SQL login, which needs SELECT, INSERT, UPDATE and DELETE on the tables written (and ALTER, with identity_insert); with auth, the Windows account (kerberos, ntlm). Needed but with auth's entra. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<mssql>.params.auth`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<mssql>.params.auth -->
<a id="cfg-sync-pipelines-sinks-sink-mssql-params-auth"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `method` | string: `entra`, `kerberos`, `ntlm` | required | How the login is made: entra, Microsoft Entra ID (Azure SQL Database and Managed Instance), an access token (a service principal's, a managed identity's, or one given) sent in TDS's FEDAUTH, username and password_env unused; kerberos, Windows authentication with a Kerberos ticket, username the principal (user, or user@REALM), its key from password_env or keytab_file; ntlm, Windows authentication with NTLMv2, username DOMAIN\user and password_env its password, for a server outside a domain (weaker than Kerberos: the server is not authenticated). |
| `authority` | string | `"https://login.microsoftonline.com"` | With entra and a service principal, the token endpoint's origin: another cloud's (https://login.microsoftonline.us, https://login.chinacloudapi.cn). https://login.microsoftonline.com when left out. |
| `client_certificate_file` | string |  | With entra, a PEM file of the service principal's certificate and its RSA private key, which signs the client assertion in place of a secret. |
| `client_id` | string |  | With entra, the service principal's application (client) ID; with managed_identity, a user-assigned identity's client ID (the system-assigned identity when left out). |
| `client_secret_env` | string |  | With entra, the environment variable holding the service principal's client secret, read when the pipeline loads. |
| `kdc` | list of string |  | With kerberos, the realm's KDCs, as host or host:port (88), tried in turn over TCP; krb5_conf's when left out. |
| `keytab_file` | string |  | With kerberos, a keytab file holding the principal's keys (AES), in place of password_env. |
| `krb5_conf` | string | `"/etc/krb5.conf"` | With kerberos, the krb5.conf whose default_realm and realms' kdc lines are read when realm or kdc is left out. /etc/krb5.conf when left out. |
| `managed_identity` | boolean |  | With entra, the token is the host's managed identity's, from Azure's instance metadata service (or App Service's identity endpoint, when IDENTITY_ENDPOINT is set). false when left out. |
| `realm` | string |  | With kerberos, the principal's realm; username's @REALM, or krb5_conf's default_realm, when left out. |
| `spn` | string |  | With kerberos, the server's service principal name, as MSSQLSvc/host.example.com:1433; MSSQLSvc/ with address's host and port when left out (the host must then be the name the SPN was registered with, not an IP address). |
| `tenant_id` | string |  | With entra, the service principal's directory (tenant) ID or domain. |
| `token_env` | string |  | With entra, the environment variable holding an access token for https://database.windows.net/, read at each connection, for a token got elsewhere. |
| `token_file` | string |  | With entra, a file holding an access token for https://database.windows.net/, read at each connection, so that whatever renews it may replace it. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<mysql>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<mysql>.params -->
<a id="cfg-sync-pipelines-sinks-sink-mysql-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `username` | string | required | The user to log in as, which needs INSERT, UPDATE and DELETE on the tables written. |
| `address` | string | `"127.0.0.1:3306"` | The server's host and port: MySQL 5.7 or later, MariaDB 10.11 or later, or TiDB. 127.0.0.1:3306 when left out. |
| `ca_file` | string |  | A PEM file of the certificates the server's is checked against, in place of the system's roots, for a CA of its own; needs tls. |
| `cert_file` | string |  | A PEM file of a client certificate, and the chain after it, presented to a server that asks for one; needs tls and key_file. |
| `checkpoint` | string: `file`, `sink` | `"file"` | Where the pipeline's checkpoint is kept: file, in the pipeline's file alone, so that a crash between a commit and the file's next checkpoint writes the records after it again (to the same rows); sink, also in checkpoint_table, written in the same transaction as the records it covers and read back when the pipeline starts, in preference to the file, so that no record is written twice: exactly once, while every sink of the pipeline keeps it. file when left out. |
| `checkpoint_table` | string | `"_fit_sync_checkpoints"` | With checkpoint sink, the table the checkpoint is kept in, a row a pipeline, made when missing (which needs CREATE on it); db.table names the database too, database's otherwise. _akit_sync_checkpoints when left out. |
| `database` | string |  | The database of a table named without one. |
| `ddl` | string: `report`, `stop` | `"report"` | What a ddl record does: report, logged and not applied; stop, fails, so that on_error takes it, which with on_error stop stops the pipeline before it, for a person to change the table. report when left out. |
| `key_file` | string |  | The PEM file of cert_file's private key. |
| `max_transaction_bytes` | integer, 0 or more |  | The most bytes of values one of the server's transactions holds: past it, a transaction is committed at the next record that ends a source transaction, and a source transaction larger than this alone is committed in parts, with a warning. Against TiDB, whose transactions are bounded by txn-total-size-limit, 16 MiB when left out or 0; no bound against MySQL and MariaDB. **akit:** Against MySQL and MariaDB akit bounds a transaction too, at 256 MiB when left out or 0, where fit has no bound: the rows of a source transaction held open across batches are kept in memory to be written again on a new connection, and every buffer of akit's is bounded (rule 11). A source transaction larger than that is committed in parts, with a warning, as against TiDB; set a larger value to keep larger ones whole. |
| `password_env` | string |  | The environment variable holding username's password, read when the pipeline loads; none when left out. |
| `server_name` | string |  | The name the server's certificate must have, and the TLS server name sent; address's host when left out. |
| `server_public_key_file` | string |  | A PEM file of the server's RSA public key, with which caching_sha2_password and sha256_password send the password without TLS. Without it and without TLS, a user of those plugins logs in only through the server's cache. |
| `table` | string | `"{namespace}"` | The table a record goes to: text with {namespace} (or {$namespace}, as record templates write it), the record's namespace; db.table names the database too. The table is not made: it is the user's, with a primary or unique key on the record's key columns, which the upserts rely on. {namespace} when left out. |
| `timeout` | duration | `"60s"` | How long connecting, and each wait for the server in a statement, may take. 60s when left out or 0. |
| `tls` | boolean |  | Connect over TLS, required: a server that does not offer it is refused, never spoken to in plain text. The server's certificate is checked against the system's roots or ca_file's; the check cannot be turned off. |
| `tls_rsa` | boolean |  | Offer TLS's RSA key exchange besides the default suites, for MySQL 5.7's image, which offers no other that Go has; needs tls. false when left out. **akit:** true is refused: akio-tls has no RSA key exchange, the only one MySQL 5.7's image offers beside DHE. Connect to 5.7 without tls, the password sent with server_public_key_file's key (I181, I183). |
| `transactions` | string: `source`, `batch` | `"source"` | How records are grouped in the server's transactions: source, each source transaction as one, and the records without one (a snapshot's) of a batch together; batch, a batch's records up to the last that ends a source transaction in one, several source transactions together, and those after it, a part of one source transaction, in one held open into the next batch. Either way a source transaction is never committed in part, unless it is larger than max_transaction_bytes. source when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<redis>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<redis>.params -->
<a id="cfg-sync-pipelines-sinks-sink-redis-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `address` | string | `"127.0.0.1:6379"` | The server's host and port, a standalone server or a primary (not Redis Cluster). 127.0.0.1:6379 when left out. |
| `ca_file` | string |  | A PEM file of the certificates the server's is checked against, in place of the system's roots, for a CA of its own; needs tls. |
| `cert_file` | string |  | A PEM file of a client certificate, and the chain after it, presented to a server that asks for one (tls-auth-clients); needs tls and key_file. |
| `db` | integer, 0 or more |  | The database selected. 0 when left out. |
| `entry_id` | string: `auto`, `key` | `"auto"` | With mode stream, the entry's ID: auto, the server's (XADD *), so that a batch written again after a crash adds its entries again; key, the record's key (its id field, or the key itself), an ID as ms-seq as the source redis gives, so that a replay's entries, at or below the stream's last, are refused by the server and counted as written: a stream copied exactly once. auto when left out. |
| `form` | string: `fields`, `record` | `"fields"` | With mode stream, what an entry holds: fields, the row's fields (after, or before for a delete), each value as text, maps and arrays as JSON, nulls left out; record, one field, record, holding the whole record in its canonical JSON, which the source redis reads back with every type, the operation and the key. fields when left out. |
| `key` | string | `"{namespace}:{key}"` | With mode keys, the key a record is written to: text with {namespace}, the record's namespace, and {key}, its key's text, a key of several fields their values joined by ':'. A record without a key fails. {namespace}:{key} when left out. |
| `key_file` | string |  | The PEM file of cert_file's private key. |
| `max_len` | integer, 0 or more |  | With mode stream, trim each stream to about this many entries as they are added (XADD MAXLEN ~). Not trimmed when left out or 0. |
| `max_pipeline` | integer, 0 to 100000 | `1000` | The most commands sent in one round trip; a batch with more is sent in several, in order. 1000 when left out or 0. |
| `mode` | string: `stream`, `keys` | `"stream"` | How records are written: stream, each an entry added to a stream with XADD; keys, each the value of a key of its own, set, replaced or deleted. stream when left out. |
| `op_field` | string |  | With mode stream and form fields, a field set to the record's operation (insert, update, delete, message) before the row's fields, so that a delete can be told from an insert. None when left out. |
| `password_env` | string |  | The environment variable holding the password, read when the pipeline loads; no authentication when left out. |
| `protocol` | integer, 0 to 3 |  | The RESP version spoken, 2 or 3. When left out, 3 if the server knows HELLO (Redis 6 and later, Valkey), 2 otherwise. |
| `server_name` | string |  | The name the server's certificate must have, and the TLS server name sent; address's host when left out. |
| `stream` | string | `"{namespace}"` | With mode stream, the stream's key: text with {namespace}, the record's namespace, and {key}, its key's text. {namespace} when left out. |
| `timeout` | duration | `"10s"` | How long connecting, and each round trip of a batch's commands, may take. 10s when left out or 0. |
| `tls` | boolean |  | Connect over TLS, the server's certificate checked against the system's roots or ca_file's; the check cannot be turned off. |
| `ttl` | duration |  | With mode keys, how long a key written lives (SET PX, PEXPIRE). For ever when left out or 0. |
| `username` | string |  | The ACL user to authenticate as, with password_env; the default user when left out. |
| `value` | string: `json`, `record`, `hash` | `"json"` | With mode keys, what a key holds: json, the row as a plain JSON object (SET); record, the whole record in its canonical JSON (SET); hash, the row's fields as a hash (HSET), each value as text, maps and arrays as JSON, nulls left out, the key deleted and set in one MULTI so that no field of an earlier row stays. A delete deletes the key (DEL). json when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<kafka>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<kafka>.params -->
<a id="cfg-sync-pipelines-sinks-sink-kafka-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `brokers` | list of string | required | The bootstrap brokers, host:port each; the others are found from them. |
| `acks` | string: `all`, `leader`, `none` | `"all"` | Who acknowledges a batch: all, every in-sync replica (min.insync.replicas of them at least); leader, the partition's leader alone, so a leader lost before its followers copy the batch loses it; none, no one, the batch counted as written once sent. all when left out. |
| `ca_file` | string |  | A PEM file of the certificates the brokers' are checked against, in place of the system's roots; needs tls. |
| `cert_file` | string |  | A PEM file of a client certificate, and the chain after it, for brokers that ask for one; needs tls and key_file. |
| `client_id` | string | `"fit-sync"` | The client ID the brokers see, in their logs and quotas. fit-sync when left out. |
| `codec` | [object](#cfg-sync-pipelines-sinks-sink-kafka-params-codec) |  | What makes a message's value of a record: raw when left out, after's value field as it is, or the record's canonical JSON when it has none; json for the row as plain JSON (form plain) or the whole record (form record); canal_json or debezium for those formats. |
| `compression` | string: `none`, `gzip`, `snappy`, `lz4`, `zstd` | `"lz4"` | How record batches are compressed. zstd needs Kafka 2.1 or later. lz4 when left out. |
| `compression_level` | integer, 0 to 22 |  | The codec's level: gzip 1 to 9, zstd 1 to 22; the codec's default when left out or 0. |
| `create_topics` | [object](#cfg-sync-pipelines-sinks-sink-kafka-params-create-topics) |  | Create a topic that does not exist when a record first goes to it, with these settings; a record for a missing topic fails when left out. |
| `deletes` | string: `tombstone`, `encode` | `"tombstone"` | What a delete with a key is: tombstone, a message of the key with a null value, which a compacted topic takes as the key gone and the source kafka reads back as a delete; encode, a message of what the codec makes of it. tombstone when left out. |
| `key_file` | string |  | The PEM file of cert_file's private key. |
| `max_batch_bytes` | integer, 0 or more | `1048576` | The most bytes, keys and values before compression, of one record batch to a partition; a sink batch with more for a partition sends several, in order. Keep it below the topic's max.message.bytes. 1048576 when left out or 0. |
| `password_env` | string |  | The environment variable holding the SASL password, read when the pipeline loads. |
| `sasl` | string: `PLAIN`, `SCRAM-SHA-256`, `SCRAM-SHA-512` |  | The SASL mechanism to authenticate with, with username and password_env: PLAIN (over TLS, or the password goes in clear), SCRAM-SHA-256 or SCRAM-SHA-512. None when left out. |
| `server_name` | string |  | The name the brokers' certificates must have; each broker's host when left out. |
| `timeout` | duration | `"30s"` | How long connecting, each answer, and the retries of a leader that moved may take. 30s when left out or 0. |
| `tls` | boolean |  | Connect over TLS, the brokers' certificates checked against the system's roots or ca_file's; the check cannot be turned off. |
| `topic` | string | `"{namespace}"` | The topic a record goes to: text with {namespace}, the record's namespace (a route transform can map namespaces to topics first). A record whose topic is not a name Kafka takes fails. {namespace} when left out. |
| `username` | string |  | The SASL user. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<kafka>.params.create_topics`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<kafka>.params.create_topics -->
<a id="cfg-sync-pipelines-sinks-sink-kafka-params-create-topics"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `configs` | map of string |  | The topic's configs, as cleanup.policy compact or retention.ms. |
| `partitions` | integer, 0 or more |  | The topic's partitions; the brokers' num.partitions when left out or 0. |
| `replication_factor` | integer, 0 or more |  | The copies of each partition; the brokers' default.replication.factor when left out or 0. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<kafka>.params.codec`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<kafka>.params.codec -->
<a id="cfg-sync-pipelines-sinks-sink-kafka-params-codec"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `module` | string: `canal_json`, `csv`, `debezium`, `json`, `line`, `raw`, `ticdc_simple`, `wasm` | required | The module's name within its namespace. |
| `params` | object |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<kafka>.params.codec<line>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<kafka>.params.codec<line>.params -->
<a id="cfg-sync-pipelines-sinks-sink-kafka-params-codec-line-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `field` | string | `"line"` | The field of after that holds the line. line when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<kafka>.params.codec<json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<kafka>.params.codec<json>.params -->
<a id="cfg-sync-pipelines-sinks-sink-kafka-params-codec-json-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `form` | string: `plain`, `record` | `"plain"` | plain reads and writes a row as a plain JSON object; record reads and writes whole records in their canonical JSON, which keeps every type, the operation, key and namespace. plain when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<kafka>.params.codec<csv>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<kafka>.params.codec<csv>.params -->
<a id="cfg-sync-pipelines-sinks-sink-kafka-params-codec-csv-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `columns` | list of string |  | The columns' names, in order. Read, a row's values are named by them, and those past them c<n>, counting from 1; written, a record's fields of these names are written, a missing one empty. Left out, they are c1, c2 and so on read, and every field of the row written. |
| `comma` | string | `","` | The separator, one character other than a quote or a line break. A comma when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<kafka>.params.codec<raw>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<kafka>.params.codec<raw>.params -->
<a id="cfg-sync-pipelines-sinks-sink-kafka-params-codec-raw-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `field` | string | `"value"` | The field of after that holds the value. value when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<kafka>.params.codec<canal_json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<kafka>.params.codec<canal_json>.params -->
<a id="cfg-sync-pipelines-sinks-sink-kafka-params-codec-canal-json-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `time_zone` | string | `"UTC"` | The zone DATETIME and TIMESTAMP values are written in: TiCDC's changefeed's time-zone, the server's for Canal. UTC when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<kafka>.params.codec<ticdc_simple>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<kafka>.params.codec<ticdc_simple>.params -->
<a id="cfg-sync-pipelines-sinks-sink-kafka-params-codec-ticdc-simple-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `time_zone` | string | `"UTC"` | The zone DATETIME values are written in, the changefeed's time-zone; TIMESTAMP values carry their own. UTC when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<rabbitmq>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<rabbitmq>.params -->
<a id="cfg-sync-pipelines-sinks-sink-rabbitmq-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `addresses` | list of string | required | The nodes, host:port each (5672, or 5671 for TLS), tried in order until one answers. |
| `auth` | string: `PLAIN`, `EXTERNAL` | `"PLAIN"` | How to authenticate: PLAIN, with username and password_env (over TLS, or the password goes in clear); EXTERNAL, with the TLS client certificate of cert_file, as the rabbitmq_auth_mechanism_ssl plugin takes it. PLAIN when left out. |
| `ca_file` | string |  | A PEM file of the certificates the nodes' are checked against, in place of the system's roots; needs tls. |
| `cert_file` | string |  | A PEM file of a client certificate, and the chain after it, for nodes that ask for one or for EXTERNAL; needs tls and key_file. |
| `codec` | [object](#cfg-sync-pipelines-sinks-sink-rabbitmq-params-codec) |  | What makes a message's body of a record: raw when left out, after's value field as it is, or the record's canonical JSON when it has none; json for the row as plain JSON (form plain) or the whole record (form record). |
| `content_type` | string |  | The content_type property of every message, as application/json; none when left out. |
| `exchange` | string |  | The exchange published to, which must exist; the default exchange when left out, which routes a message to the queue its routing key names. |
| `frame_max` | integer, 0 or more | `131072` | The largest frame asked for, the broker's when lower; larger messages go in several frames. 131072 when left out or 0. |
| `heartbeat` | duration | `"30s"` | The heartbeat interval asked for, the broker's when lower: a connection silent for two of them is lost. 30s when left out or 0. |
| `key_file` | string |  | The PEM file of cert_file's private key. |
| `max_message_bytes` | integer, 0 or more | `16777216` | The largest message body published: a record that makes a larger one fails, and on_error takes it. Keep it at or below the broker's max_message_size. 16 MiB when left out or 0. |
| `password_env` | string |  | The environment variable holding the password, read when the pipeline loads. |
| `routing_key` | string | `"{namespace}"` | The routing key of a record's message: text with {namespace}, the record's namespace, and {key}, its key (a string as it is, anything else as JSON). At most 255 bytes once made. {namespace} when left out. |
| `server_name` | string |  | The name the nodes' certificates must have; each node's host when left out. |
| `timeout` | duration | `"30s"` | How long connecting, each answer of the broker, each write, the wait for a batch's confirms (from the last one), the wait while the broker blocks publishing (a memory or disk alarm), and closing may take. 30s when left out or 0. |
| `tls` | boolean |  | Connect over TLS, the nodes' certificates checked against the system's roots or ca_file's; the check cannot be turned off. |
| `transient` | boolean |  | Publish messages as transient (delivery mode 1), which a classic queue keeps in memory alone; persistent when left out. Quorum and stream queues keep every message on disk. |
| `unroutable` | string: `error`, `drop` | `"error"` | What a message the exchange routes to no queue is: error, its record fails (the message is published mandatory and returned), on_error then taking it; drop, it is dropped by the broker unseen. error when left out. |
| `username` | string |  | The user, for PLAIN. |
| `vhost` | string | `"/"` | The virtual host. / when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<rabbitmq>.params.codec`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<rabbitmq>.params.codec -->
<a id="cfg-sync-pipelines-sinks-sink-rabbitmq-params-codec"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `module` | string: `canal_json`, `csv`, `debezium`, `json`, `line`, `raw`, `ticdc_simple`, `wasm` | required | The module's name within its namespace. |
| `params` | object |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<rabbitmq>.params.codec<line>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<rabbitmq>.params.codec<line>.params -->
<a id="cfg-sync-pipelines-sinks-sink-rabbitmq-params-codec-line-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `field` | string | `"line"` | The field of after that holds the line. line when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<rabbitmq>.params.codec<json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<rabbitmq>.params.codec<json>.params -->
<a id="cfg-sync-pipelines-sinks-sink-rabbitmq-params-codec-json-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `form` | string: `plain`, `record` | `"plain"` | plain reads and writes a row as a plain JSON object; record reads and writes whole records in their canonical JSON, which keeps every type, the operation, key and namespace. plain when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<rabbitmq>.params.codec<csv>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<rabbitmq>.params.codec<csv>.params -->
<a id="cfg-sync-pipelines-sinks-sink-rabbitmq-params-codec-csv-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `columns` | list of string |  | The columns' names, in order. Read, a row's values are named by them, and those past them c<n>, counting from 1; written, a record's fields of these names are written, a missing one empty. Left out, they are c1, c2 and so on read, and every field of the row written. |
| `comma` | string | `","` | The separator, one character other than a quote or a line break. A comma when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<rabbitmq>.params.codec<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<rabbitmq>.params.codec<wasm>.params -->
<a id="cfg-sync-pipelines-sinks-sink-rabbitmq-params-codec-wasm-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `path` | string | required | The plugin: a WebAssembly module, a WASI reactor, that exports akit_sync_decode, akit_sync_encode, or both; fit's package plugin/wasm/guest, its names renamed, builds one from Go with GOOS=wasip1 GOARCH=wasm go build -buildmode=c-shared. |
| `config` | string |  | A string the plugin reads, for settings of its own. |
| `max_memory_bytes` | integer, 0 or more | `134217728` | The most memory the plugin's instance may have. 128 MiB when left out or 0. |
| `max_output_bytes` | integer, 0 or more | `16777216` | The most bytes, of records or of encoded data, a call may hand back. 16 MiB when left out or 0. |
| `timeout` | duration | `"1s"` | How long a call may run; past it the call is stopped and fails. 1s when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<rabbitmq>.params.codec<raw>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<rabbitmq>.params.codec<raw>.params -->
<a id="cfg-sync-pipelines-sinks-sink-rabbitmq-params-codec-raw-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `field` | string | `"value"` | The field of after that holds the value. value when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<rabbitmq>.params.codec<canal_json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<rabbitmq>.params.codec<canal_json>.params -->
<a id="cfg-sync-pipelines-sinks-sink-rabbitmq-params-codec-canal-json-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `time_zone` | string | `"UTC"` | The zone DATETIME and TIMESTAMP values are written in: TiCDC's changefeed's time-zone, the server's for Canal. UTC when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<rabbitmq>.params.codec<ticdc_simple>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<rabbitmq>.params.codec<ticdc_simple>.params -->
<a id="cfg-sync-pipelines-sinks-sink-rabbitmq-params-codec-ticdc-simple-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `time_zone` | string | `"UTC"` | The zone DATETIME values are written in, the changefeed's time-zone; TIMESTAMP values carry their own. UTC when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<kafka>.params.codec<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<kafka>.params.codec<wasm>.params -->
<a id="cfg-sync-pipelines-sinks-sink-kafka-params-codec-wasm-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `path` | string | required | The plugin: a WebAssembly module, a WASI reactor, that exports akit_sync_decode, akit_sync_encode, or both; fit's package plugin/wasm/guest, its names renamed, builds one from Go with GOOS=wasip1 GOARCH=wasm go build -buildmode=c-shared. |
| `config` | string |  | A string the plugin reads, for settings of its own. |
| `max_memory_bytes` | integer, 0 or more | `134217728` | The most memory the plugin's instance may have. 128 MiB when left out or 0. |
| `max_output_bytes` | integer, 0 or more | `16777216` | The most bytes, of records or of encoded data, a call may hand back. 16 MiB when left out or 0. |
| `timeout` | duration | `"1s"` | How long a call may run; past it the call is stopped and fails. 1s when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<mqtt>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<mqtt>.params -->
<a id="cfg-sync-pipelines-sinks-sink-mqtt-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `servers` | list of string | required | The brokers, host:port each (1883, or 8883 with tls), tried in turn until one takes the connection. |
| `auth_method` | string: `SCRAM-SHA-1`, `SCRAM-SHA-256`, `SCRAM-SHA-512` |  | In version 5, authenticate by enhanced authentication (AUTH) with this SCRAM method, of username and password_env's password, rather than with the password in CONNECT: the password does not cross the wire, and akit checks the broker knows it. EMQX 5's SCRAM authenticator takes SCRAM-SHA-256 and SCRAM-SHA-512. The password in CONNECT when left out. |
| `ca_file` | string |  | A PEM file of the certificates the brokers' are checked against, in place of the system's roots; needs tls. |
| `cert_file` | string |  | A PEM file of a client certificate, and the chain after it, for brokers that ask for one; needs tls and key_file. |
| `client_id` | string |  | The client ID, in a clean session of its own; fit-sync- and random letters when left out. |
| `codec` | [object](#cfg-sync-pipelines-sinks-sink-mqtt-params-codec) |  | What makes a message's payload of a record, as json for a JSON object. When left out, after's (or before's) payload field, its bytes or text as they are, or the record's canonical JSON when it has none; and, in version 5, the field content_type, and the map user_properties, become the message's properties, so that the source mqtt's records are published as they were read. |
| `content_type` | string |  | In version 5, the messages' content type, as application/json. |
| `keep_alive` | duration | `"60s"` | The keep-alive told to the broker: akit pings it every half of it, and takes a ping not answered within it as the connection lost. At most 65535s; a broker of version 5 may set its own. 60s when left out or 0. |
| `key_file` | string |  | The PEM file of cert_file's private key. |
| `max_inflight` | integer, 0 to 65535 | `64` | The most messages of QoS 1 and 2 published and not yet acknowledged; lowered to the broker's receive maximum in version 5. 64 when left out or 0. |
| `max_packet_size` | integer, 0 to 268435455 | `1048576` | The most bytes of a packet akit takes from the broker. A message larger than the broker takes (its Maximum Packet Size, in version 5) fails, at once. 1048576 when left out or 0. |
| `message_expiry` | duration |  | In version 5, how long the broker keeps a message for a subscriber not connected, rounded up to seconds. None when left out. |
| `password_env` | string |  | The environment variable holding the password sent in CONNECT, read when the pipeline loads. |
| `qos` | integer, 0 to 2 | `1` | The QoS messages are published at: 0, sent and not acknowledged, so a message the connection loses is lost; 1, acknowledged (PUBACK); 2, acknowledged once handed on (PUBCOMP). 1 when left out. |
| `retain` | boolean |  | Publish retained messages: the broker keeps each topic's last, for clients that subscribe later, and a delete clears it. |
| `server_name` | string |  | The name the brokers' certificates must have; each broker's host when left out. |
| `timeout` | duration | `"30s"` | How long connecting, the broker's answer to CONNECT, and each write may take. 30s when left out or 0. |
| `tls` | boolean |  | Connect over TLS, the brokers' certificates checked against the system's roots or ca_file's; the check cannot be turned off. |
| `topic` | string | `"{namespace}"` | The topic a record goes to: text with {namespace}, the record's namespace, and {key}, its key's text (a route transform can map namespaces first). A record whose topic is empty or holds + or # fails. {namespace} when left out. |
| `user_properties` | map of string |  | In version 5, user properties every message carries, in the order of their names. |
| `username` | string |  | The user name sent in CONNECT. |
| `version` | string: `3.1.1`, `5` | `"5"` | The MQTT version spoken: 3.1.1 or 5. 5 when left out. |
| `will` | [object](#cfg-sync-pipelines-sinks-sink-mqtt-params-will) |  | A will message the broker publishes once the sink's connection ends other than by akit closing it: lost, or kept alive in vain. None when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<mqtt>.params.will`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<mqtt>.params.will -->
<a id="cfg-sync-pipelines-sinks-sink-mqtt-params-will"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `topic` | string | required | The will's topic: a topic name, without + or #. |
| `content_type` | string |  | In version 5, the will's content type, as text/plain. |
| `delay` | duration |  | In version 5, how long the broker waits, once the connection is lost, before it publishes the will, rounded up to seconds: nothing is published if akit is back within it. The broker publishes it sooner when the session ends first: at once for the sink, whose session ends with its connection. At once when left out. |
| `message_expiry` | duration |  | In version 5, how long the broker keeps the will for a subscriber not connected, rounded up to seconds. None when left out. |
| `payload` | string |  | The will's payload, as text. Empty when left out. |
| `qos` | integer, 0 to 2 |  | The will's QoS: 0, 1 or 2. 0 when left out. |
| `retain` | boolean |  | Publish the will retained: the broker keeps it for clients that subscribe later, until a message to the topic replaces it. |
| `user_properties` | map of string |  | In version 5, user properties the will carries, in the order of their names. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<mqtt>.params.codec`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<mqtt>.params.codec -->
<a id="cfg-sync-pipelines-sinks-sink-mqtt-params-codec"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `module` | string: `canal_json`, `csv`, `debezium`, `json`, `line`, `raw`, `ticdc_simple`, `wasm` | required | The module's name within its namespace. |
| `params` | object |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<mqtt>.params.codec<line>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<mqtt>.params.codec<line>.params -->
<a id="cfg-sync-pipelines-sinks-sink-mqtt-params-codec-line-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `field` | string | `"line"` | The field of after that holds the line. line when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<mqtt>.params.codec<json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<mqtt>.params.codec<json>.params -->
<a id="cfg-sync-pipelines-sinks-sink-mqtt-params-codec-json-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `form` | string: `plain`, `record` | `"plain"` | plain reads and writes a row as a plain JSON object; record reads and writes whole records in their canonical JSON, which keeps every type, the operation, key and namespace. plain when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<mqtt>.params.codec<csv>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<mqtt>.params.codec<csv>.params -->
<a id="cfg-sync-pipelines-sinks-sink-mqtt-params-codec-csv-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `columns` | list of string |  | The columns' names, in order. Read, a row's values are named by them, and those past them c<n>, counting from 1; written, a record's fields of these names are written, a missing one empty. Left out, they are c1, c2 and so on read, and every field of the row written. |
| `comma` | string | `","` | The separator, one character other than a quote or a line break. A comma when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<mqtt>.params.codec<raw>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<mqtt>.params.codec<raw>.params -->
<a id="cfg-sync-pipelines-sinks-sink-mqtt-params-codec-raw-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `field` | string | `"value"` | The field of after that holds the value. value when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<mqtt>.params.codec<canal_json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<mqtt>.params.codec<canal_json>.params -->
<a id="cfg-sync-pipelines-sinks-sink-mqtt-params-codec-canal-json-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `time_zone` | string | `"UTC"` | The zone DATETIME and TIMESTAMP values are written in: TiCDC's changefeed's time-zone, the server's for Canal. UTC when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<mqtt>.params.codec<ticdc_simple>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<mqtt>.params.codec<ticdc_simple>.params -->
<a id="cfg-sync-pipelines-sinks-sink-mqtt-params-codec-ticdc-simple-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `time_zone` | string | `"UTC"` | The zone DATETIME values are written in, the changefeed's time-zone; TIMESTAMP values carry their own. UTC when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<mqtt>.params.codec<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<mqtt>.params.codec<wasm>.params -->
<a id="cfg-sync-pipelines-sinks-sink-mqtt-params-codec-wasm-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `path` | string | required | The plugin: a WebAssembly module, a WASI reactor, that exports akit_sync_decode, akit_sync_encode, or both; fit's package plugin/wasm/guest, its names renamed, builds one from Go with GOOS=wasip1 GOARCH=wasm go build -buildmode=c-shared. |
| `config` | string |  | A string the plugin reads, for settings of its own. |
| `max_memory_bytes` | integer, 0 or more | `134217728` | The most memory the plugin's instance may have. 128 MiB when left out or 0. |
| `max_output_bytes` | integer, 0 or more | `16777216` | The most bytes, of records or of encoded data, a call may hand back. 16 MiB when left out or 0. |
| `timeout` | duration | `"1s"` | How long a call may run; past it the call is stopped and fails. 1s when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<pulsar>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<pulsar>.params -->
<a id="cfg-sync-pipelines-sinks-sink-pulsar-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `url` | string | required | The service URL: pulsar://host:6650, or pulsar+ssl://host:6651 for TLS, the broker's certificate checked against the system's roots or ca_file's (the check cannot be turned off); several hosts separated by commas are tried in order. |
| `ca_file` | string |  | A PEM file of the certificates the brokers' are checked against, in place of the system's roots; needs a pulsar+ssl:// url. |
| `cert_file` | string |  | A PEM file of a client certificate, and the chain after it, for brokers that ask for one; needs key_file. |
| `codec` | [object](#cfg-sync-pipelines-sinks-sink-pulsar-params-codec) |  | What makes a message's value of a record: raw when left out, after's value field as it is, or the record's canonical JSON when it has none; json for the row as plain JSON (form plain) or the whole record (form record). |
| `compression` | string: `none`, `lz4`, `zlib`, `zstd`, `snappy` | `"lz4"` | How batches are compressed. lz4 when left out. |
| `dedup` | string: `read_back`, `off` | `"read_back"` | How a batch written again is kept from being stored twice: read_back, the last 64 entries (Pulsar batches) of each partition read back when the producer is made (which needs the permission to consume the topic), and the records of a batch whose fit-id it, or a message stored since, has dropped; off, nothing, every record sent, so a batch written again after a crash is stored again. read_back when left out. |
| `deletes` | string: `tombstone`, `encode` | `"tombstone"` | What a delete with a key is: tombstone, a message of the key with a null value, which topic compaction takes as the key gone and the source pulsar reads back as a delete; encode, a message of what the codec makes of it. tombstone when left out. |
| `key_file` | string |  | The PEM file of cert_file's private key. |
| `max_batch_bytes` | integer, 0 or more | `1048576` | The most bytes, keys and values before compression, of one Pulsar batch; a sink batch with more for a partition sends several, in order. Keep it below the brokers' maxMessageSize (5 MiB by default). 1048576 when left out or 0. |
| `max_batch_messages` | integer, 0 or more | `1000` | The most messages of one Pulsar batch. 1000 when left out or 0. |
| `producer_name` | string | `"fit-sync"` | The producers' name, the same for every partition: the brokers deduplicate by it, so it must stay the same across restarts, and differ between two sinks writing one topic (the broker refuses a second producer of a name). fit-sync when left out. |
| `server_name` | string |  | The name the brokers' certificates must have; each broker's host when left out. |
| `timeout` | duration | `"30s"` | How long connecting and each answer, the broker's receipt of a batch among them, may take. 30s when left out or 0. |
| `token_env` | string |  | The environment variable holding a token (a JWT) to authenticate with, read when the pipeline loads; no authentication when left out. |
| `topic` | string | `"{namespace}"` | The topic a record goes to: text with {namespace}, the record's namespace (a route transform can map namespaces to topics first), a name (public/default's), tenant/namespace/name or persistent://tenant/namespace/name. A record whose topic is not a name Pulsar takes fails. The topic is not made by the sink, unless the brokers make topics when first used. {namespace} when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<pulsar>.params.codec`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<pulsar>.params.codec -->
<a id="cfg-sync-pipelines-sinks-sink-pulsar-params-codec"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `module` | string: `canal_json`, `csv`, `debezium`, `json`, `line`, `raw`, `ticdc_simple`, `wasm` | required | The module's name within its namespace. |
| `params` | object |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<pulsar>.params.codec<line>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<pulsar>.params.codec<line>.params -->
<a id="cfg-sync-pipelines-sinks-sink-pulsar-params-codec-line-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `field` | string | `"line"` | The field of after that holds the line. line when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<pulsar>.params.codec<json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<pulsar>.params.codec<json>.params -->
<a id="cfg-sync-pipelines-sinks-sink-pulsar-params-codec-json-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `form` | string: `plain`, `record` | `"plain"` | plain reads and writes a row as a plain JSON object; record reads and writes whole records in their canonical JSON, which keeps every type, the operation, key and namespace. plain when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<pulsar>.params.codec<csv>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<pulsar>.params.codec<csv>.params -->
<a id="cfg-sync-pipelines-sinks-sink-pulsar-params-codec-csv-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `columns` | list of string |  | The columns' names, in order. Read, a row's values are named by them, and those past them c<n>, counting from 1; written, a record's fields of these names are written, a missing one empty. Left out, they are c1, c2 and so on read, and every field of the row written. |
| `comma` | string | `","` | The separator, one character other than a quote or a line break. A comma when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<pulsar>.params.codec<raw>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<pulsar>.params.codec<raw>.params -->
<a id="cfg-sync-pipelines-sinks-sink-pulsar-params-codec-raw-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `field` | string | `"value"` | The field of after that holds the value. value when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<pulsar>.params.codec<canal_json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<pulsar>.params.codec<canal_json>.params -->
<a id="cfg-sync-pipelines-sinks-sink-pulsar-params-codec-canal-json-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `time_zone` | string | `"UTC"` | The zone DATETIME and TIMESTAMP values are written in: TiCDC's changefeed's time-zone, the server's for Canal. UTC when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<pulsar>.params.codec<ticdc_simple>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<pulsar>.params.codec<ticdc_simple>.params -->
<a id="cfg-sync-pipelines-sinks-sink-pulsar-params-codec-ticdc-simple-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `time_zone` | string | `"UTC"` | The zone DATETIME values are written in, the changefeed's time-zone; TIMESTAMP values carry their own. UTC when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<pulsar>.params.codec<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<pulsar>.params.codec<wasm>.params -->
<a id="cfg-sync-pipelines-sinks-sink-pulsar-params-codec-wasm-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `path` | string | required | The plugin: a WebAssembly module, a WASI reactor, that exports akit_sync_decode, akit_sync_encode, or both; fit's package plugin/wasm/guest, its names renamed, builds one from Go with GOOS=wasip1 GOARCH=wasm go build -buildmode=c-shared. |
| `config` | string |  | A string the plugin reads, for settings of its own. |
| `max_memory_bytes` | integer, 0 or more | `134217728` | The most memory the plugin's instance may have. 128 MiB when left out or 0. |
| `max_output_bytes` | integer, 0 or more | `16777216` | The most bytes, of records or of encoded data, a call may hand back. 16 MiB when left out or 0. |
| `timeout` | duration | `"1s"` | How long a call may run; past it the call is stopped and fails. 1s when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<clickhouse>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<clickhouse>.params -->
<a id="cfg-sync-pipelines-sinks-sink-clickhouse-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `urls` | list of string | required | The server's HTTP interface, as http://ch1:8123 or https://ch1:8443, each a server of the cluster or a load balancer: the one that answered last is used, and the next in turn when it fails to (a connection's error, a timeout, a 502, 503 or 504). akio's client does not follow redirects. |
| `ca_file` | string |  | A PEM file of the certificates the server's is checked against, in place of the system's roots, for a CA of its own. The check cannot be turned off. |
| `cert_file` | string |  | A PEM file of a client certificate, and the chain after it, presented to a server that asks for one; needs key_file. |
| `database` | string |  | The database of a table named without one; the user's default when left out. |
| `deleted_column` | string | `"_deleted"` | The UInt8 column set to 1 for a delete and 0 otherwise, a ReplacingMergeTree's is_deleted. _deleted when left out. |
| `deletes` | string: `flag`, `delete`, `ignore` | `"flag"` | How deletes are written: flag, as a row with the deleted column set to 1; delete, as a lightweight DELETE of the key's rows, run in order between the inserts, which are then not deduplicated (a DELETE written again would remove a row a deduplicated insert would not bring back), so a replay stores rows again and the table is best a ReplacingMergeTree; ignore, not at all. flag when left out. |
| `key_file` | string |  | The PEM file of cert_file's private key. |
| `max_request_bytes` | integer, 0 or more | `8388608` | The most bytes of one INSERT's rows; a batch larger is sent in several, in order, each with a token of its own, and a row larger fails its record. 8 MiB when left out or 0. |
| `password_env` | string |  | The environment variable holding username's password, read when the pipeline loads; none when left out. |
| `plain` | boolean |  | Write rows as they are, without the version and deleted columns, as for a log's MergeTree; deletes must then be delete or ignore. false when left out. |
| `server_name` | string |  | The name the server's certificate must have, and the TLS server name sent; each URL's host when left out. |
| `settings` | map of string |  | ClickHouse settings sent with every query, the name to the value, as {"async_insert": "1"}; they cannot be query, database, insert_deduplication_token, insert_deduplicate or a param_. |
| `table` | string | `"{namespace}"` | The table a record goes to: text with {namespace} (or {$namespace}, as record templates write it), the record's namespace; db.table names the database too. The table is not made: it is the user's, a ReplacingMergeTree(_version, _deleted) ordered by the key for updates and deletes, with non_replicated_deduplication_window set unless it is replicated, so that the deduplication token works. {namespace} when left out. |
| `timeout` | duration | `"60s"` | How long one request may take, from connecting to the end of its answer. 60s when left out or 0. |
| `username` | string |  | The user, sent with basic authentication; the server's default user when left out. |
| `version_column` | string | `"_version"` | The UInt64 column each row's version goes in, which a ReplacingMergeTree keeps the greatest of: the record's commit time in Unix nanoseconds, 0 when it has none (a snapshot's rows, which any change then outranks), or version_field's value. _version when left out. |
| `version_field` | string |  | A field of the row (an int, a uint, or a time, in Unix nanoseconds) whose value is the version, for a source whose commit times can tie for one key, as a binlog's seconds; a record without it fails. The commit time when left out, or, when the source gives none, 0: a snapshot's rows never outrank a change, and rows of one version are kept as the last written. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<influxdb>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<influxdb>.params -->
<a id="cfg-sync-pipelines-sinks-sink-influxdb-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `url` | string | required | The server's HTTP endpoint, as http://influxdb:8086 (InfluxDB 2), http://influxdb3:8181 (InfluxDB 3). akio's client does not follow redirects. |
| `api` | string: `v2`, `v3`, `v1` | `"v2"` | The write API: v2, /api/v2/write with org and bucket (InfluxDB 2, and 3's compatibility); v3, /api/v3/write_lp with database (InfluxDB 3); v1, /write with database and retention_policy (InfluxDB 1, and 2's compatibility). v2 when left out. |
| `bucket` | string |  | The bucket api v2 writes to; required with it. |
| `ca_file` | string |  | A PEM file of the certificates the server's is checked against, in place of the system's roots. The check cannot be turned off. |
| `cert_file` | string |  | A PEM file of a client certificate, and the chain after it, presented to a server that asks for one; needs key_file. |
| `database` | string |  | The database api v3 and v1 write to; required with them. |
| `deletes` | string: `skip`, `fail` | `"skip"` | What a delete does: skip leaves it out, counted as written (the line protocol has no deletes); fail fails it, which on_error takes. skip when left out. |
| `fields` | list of string |  | The row's fields written as the point's fields; every field of the row but the tags and time_field when left out. Ints, uints, floats, decimals (as floats) and bools are written as such, any other value as a string of its text (bytes in base64, maps and arrays as JSON). Null fields are left out; a point with no field fails its record. |
| `gzip` | boolean | `true` | Send requests gzipped. On when left out. |
| `key_file` | string |  | The PEM file of cert_file's private key. |
| `max_request_bytes` | integer, 0 or more | `4194304` | The most bytes of points, before gzip, one request carries; a batch larger is sent in several, in order, and a point larger fails its record. 4 MiB when left out or 0. |
| `measurement` | string | `"{namespace}"` | The measurement a record's point goes to: text with placeholders, {namespace} (or {$namespace}, as record templates write it) the record's namespace and {name} the row's field name (which the point still has as a field or tag); {{ is a brace. {namespace} when left out. |
| `org` | string |  | The organization of api v2, its name or ID. |
| `password_env` | string |  | The environment variable holding username's password, read when the pipeline loads. |
| `precision` | string: `ns`, `us`, `ms`, `s` | `"ns"` | The precision of the points' times, which are cut to it: ns, us, ms or s. Two records of a series within one unit are one point. ns when left out. |
| `retention_policy` | string |  | api v1's retention policy; the database's default when left out. |
| `server_name` | string |  | The name the server's certificate must have, and the TLS server name sent; the URL's host when left out. |
| `tags` | list of string |  | The row's fields that are the point's tags, as text; a field missing, null or empty is left out of them. Tags and the measurement are the series, which with the time is the point: keep them to fields that do not change, or bounded ones. None when left out. |
| `time_field` | string |  | The row's field the point's time is read from: a time, a date, an int of Unix nanoseconds, or a string in RFC 3339. The record's commit time when left out, or the time it is written when the source gives none, which a replay does not repeat. |
| `timeout` | duration | `"30s"` | How long one request may take, from connecting to the end of its answer. 30s when left out or 0. |
| `token_env` | string |  | The environment variable holding an API token, read when the pipeline loads: sent as Authorization: Token (v2, v1) or Bearer (v3). Not with username. |
| `username` | string |  | The user of api v1's basic authentication, with password_env. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<tdengine>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<tdengine>.params -->
<a id="cfg-sync-pipelines-sinks-sink-tdengine-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `database` | string | required | The database written to, which must exist; its precision must be precision's. |
| `password_env` | string | required | The environment variable holding username's password, read when the pipeline loads. |
| `url` | string | required | taosAdapter's HTTP endpoint, as http://tdengine:6041. akio's client does not follow redirects. |
| `username` | string | required | The user, as root. |
| `ca_file` | string |  | A PEM file of the certificates the server's is checked against, in place of the system's roots. The check cannot be turned off. |
| `cert_file` | string |  | A PEM file of a client certificate, and the chain after it, presented to a server that asks for one; needs key_file. |
| `deletes` | string: `skip`, `fail` | `"skip"` | What a delete does: skip leaves it out, counted as written; fail fails it, which on_error takes. skip when left out. |
| `fields` | list of string |  | The row's fields written as columns; every field of the row but the tags and time_field when left out. Null fields are left out. In mode schemaless ints are BIGINT, uints BIGINT UNSIGNED, floats and decimals DOUBLE, bools BOOL, and any other value a VARCHAR of its text (bytes in base64, maps and arrays as JSON). |
| `key_file` | string |  | The PEM file of cert_file's private key. |
| `max_request_bytes` | integer, 0 or more | `1048576` | The most bytes of one request: lines, or an INSERT, which TDengine's maxSQLLength bounds (1 MiB by default); a batch larger is sent in several, in order, and a row larger fails its record. 1 MiB when left out or 0. |
| `measurement` | string | `"{namespace}"` | The super table a record's row goes to: text with placeholders, {namespace} (or {$namespace}, as record templates write it) the record's namespace and {name} the row's field name; {{ is a brace. {namespace} when left out. |
| `mode` | string: `schemaless`, `sql` | `"schemaless"` | How rows are written: schemaless, as InfluxDB's line protocol, TDengine making the super tables, subtables and columns as they are first written (tags as NCHAR, ints as BIGINT, floats as DOUBLE, strings as VARCHAR; the timestamp column _ts); sql, as INSERT ... USING the super table TAGS (...) VALUES (...) into the subtable subtable names, made at its first row, the super table yours. schemaless when left out. |
| `precision` | string: `ns`, `us`, `ms` | `"ms"` | The database's precision, which timestamps are cut to: ns, us or ms. Two records of a subtable within one unit are one row. ms, TDengine's default, when left out. |
| `server_name` | string |  | The name the server's certificate must have, and the TLS server name sent; the URL's host when left out. |
| `subtable` | string |  | mode sql's subtable a record's row goes to: a template as measurement's, as d_{device}. When left out, t_ and the MD5, in hex, of the super table and the tags' names and values, so that a series keeps its subtable. |
| `tags` | list of string |  | The row's fields that are the subtable's tags. In mode schemaless a field missing, null or empty is left out of them; in mode sql it is NULL. Tags are fixed when a subtable is made. None when left out. |
| `time_column` | string | `"ts"` | mode sql's timestamp column, the super table's first. ts when left out. |
| `time_field` | string |  | The row's field the row's timestamp is read from: a time, a date, an int of Unix nanoseconds, or a string in RFC 3339. The record's commit time when left out, or the time it is written when the source gives none, which a replay does not repeat. |
| `timeout` | duration | `"30s"` | How long one request may take, from connecting to the end of its answer. 30s when left out or 0. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<s3>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<s3>.params -->
<a id="cfg-sync-pipelines-sinks-sink-s3-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `bucket` | string | required | The bucket. It is not made: it is the user's. |
| `access_key_id` | string |  | The access key's ID, sent in each request's signature; with secret_access_key_env. Requests are not signed when both are left out, for a public bucket. |
| `addressing` | string: `path`, `virtual` |  | How the bucket is named in a request: path, as https://endpoint/bucket/key, which every compatible takes; virtual, as https://bucket.endpoint/key, as AWS prefers. virtual when endpoint is left out (AWS), path otherwise. |
| `ca_file` | string |  | A PEM file of the certificates the server's is checked against, in place of the system's roots, for a CA of its own. The check cannot be turned off. |
| `codec` | [object](#cfg-sync-pipelines-sinks-sink-s3-params-codec) |  | What makes a line of a record: line when left out, which writes after's line field, or the record's canonical JSON when it has none; json writes it as JSON, csv as comma-separated values. |
| `endpoint` | string |  | The server, as https://minio.internal:9000 or https://s3.eu-west-1.amazonaws.com, with no path: an S3 compatible's address, or AWS's endpoint of region. https://s3.<region>.amazonaws.com when left out. |
| `gzip` | boolean |  | Gzip each object, its key ending in .gz through {ext}, with Content-Type application/gzip. false when left out. |
| `key` | string | `"{namespace}/{date}/{timestamp}-{position}{ext}"` | The objects' keys: text with placeholders, of the object's first record: {namespace} (a leading / dropped), {date} as 2006-01-02, {yyyy}, {mm}, {dd}, {hh}, {timestamp} as 20060102T150405.000000000Z, all from its commit time in UTC (or the time of the write, when it has none), {position}, 20 hex digits from its origin (a Kafka offset, a Pulsar message ID, a CDC transaction and place) or, without one, its position, and {ext}, the codec's extension (.txt for line, .jsonl for json, .csv for csv) and .gz when gzipped. It must have {position}, so that two objects do not have one name. {namespace}/{date}/{timestamp}-{position}{ext} when left out. |
| `max_object_bytes` | integer, 0 to 5368709120 | `67108864` | The most bytes of lines (before gzip) in one object: a batch larger is written as several, in order. A record larger is an object of its own. 64 MiB when left out or 0. |
| `region` | string | `"us-east-1"` | The region requests are signed for: the bucket's on AWS, and what the server is set to elsewhere (MinIO's and most compatibles' us-east-1, R2's auto). us-east-1 when left out. |
| `secret_access_key_env` | string |  | The environment variable holding access_key_id's secret, read when the pipeline loads. |
| `server_name` | string |  | The name the server's certificate must have, and the TLS server name sent; the endpoint's host when left out. |
| `session_token_env` | string |  | The environment variable holding a session token, for temporary credentials, sent as x-amz-security-token; none when left out. Temporary credentials are read once: they are not renewed while the pipeline runs. |
| `timeout` | duration | `"60s"` | How long one request may take, from connecting to the end of its answer. 60s when left out or 0. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<s3>.params.codec`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<s3>.params.codec -->
<a id="cfg-sync-pipelines-sinks-sink-s3-params-codec"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `module` | string: `canal_json`, `csv`, `debezium`, `json`, `line`, `raw`, `ticdc_simple`, `wasm` | required | The module's name within its namespace. |
| `params` | object |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<s3>.params.codec<line>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<s3>.params.codec<line>.params -->
<a id="cfg-sync-pipelines-sinks-sink-s3-params-codec-line-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `field` | string | `"line"` | The field of after that holds the line. line when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<s3>.params.codec<json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<s3>.params.codec<json>.params -->
<a id="cfg-sync-pipelines-sinks-sink-s3-params-codec-json-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `form` | string: `plain`, `record` | `"plain"` | plain reads and writes a row as a plain JSON object; record reads and writes whole records in their canonical JSON, which keeps every type, the operation, key and namespace. plain when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<s3>.params.codec<csv>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<s3>.params.codec<csv>.params -->
<a id="cfg-sync-pipelines-sinks-sink-s3-params-codec-csv-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `columns` | list of string |  | The columns' names, in order. Read, a row's values are named by them, and those past them c<n>, counting from 1; written, a record's fields of these names are written, a missing one empty. Left out, they are c1, c2 and so on read, and every field of the row written. |
| `comma` | string | `","` | The separator, one character other than a quote or a line break. A comma when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<s3>.params.codec<raw>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<s3>.params.codec<raw>.params -->
<a id="cfg-sync-pipelines-sinks-sink-s3-params-codec-raw-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `field` | string | `"value"` | The field of after that holds the value. value when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<s3>.params.codec<canal_json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<s3>.params.codec<canal_json>.params -->
<a id="cfg-sync-pipelines-sinks-sink-s3-params-codec-canal-json-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `time_zone` | string | `"UTC"` | The zone DATETIME and TIMESTAMP values are written in: TiCDC's changefeed's time-zone, the server's for Canal. UTC when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<s3>.params.codec<ticdc_simple>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<s3>.params.codec<ticdc_simple>.params -->
<a id="cfg-sync-pipelines-sinks-sink-s3-params-codec-ticdc-simple-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `time_zone` | string | `"UTC"` | The zone DATETIME values are written in, the changefeed's time-zone; TIMESTAMP values carry their own. UTC when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<s3>.params.codec<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<s3>.params.codec<wasm>.params -->
<a id="cfg-sync-pipelines-sinks-sink-s3-params-codec-wasm-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `path` | string | required | The plugin: a WebAssembly module, a WASI reactor, that exports akit_sync_decode, akit_sync_encode, or both; fit's package plugin/wasm/guest, its names renamed, builds one from Go with GOOS=wasip1 GOARCH=wasm go build -buildmode=c-shared. |
| `config` | string |  | A string the plugin reads, for settings of its own. |
| `max_memory_bytes` | integer, 0 or more | `134217728` | The most memory the plugin's instance may have. 128 MiB when left out or 0. |
| `max_output_bytes` | integer, 0 or more | `16777216` | The most bytes, of records or of encoded data, a call may hand back. 16 MiB when left out or 0. |
| `timeout` | duration | `"1s"` | How long a call may run; past it the call is stopped and fails. 1s when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<doris>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<doris>.params -->
<a id="cfg-sync-pipelines-sinks-sink-doris-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `urls` | list of string | required | The frontends' HTTP addresses (their http_port), as http://fe1:8030, or backends' (http://be1:8040) to load into directly: the one that answered last is used, and the next in turn when one fails to (a connection's error, a timeout, a 502, 503 or 504). A frontend's redirect to a backend is followed, with the credentials, but not from https to http; the backend's address must be one akit reaches. |
| `username` | string | required | The user to load as, which needs LOAD on the tables (INSERT on StarRocks), sent with basic authentication. |
| `ca_file` | string |  | A PEM file of the certificates the server's is checked against over https, in place of the system's roots, for a CA of its own. The check cannot be turned off. |
| `cert_file` | string |  | A PEM file of a client certificate, and the chain after it, presented to a server that asks for one; needs key_file. |
| `database` | string |  | The database of a table named without one. Needed unless every table is named as db.table. |
| `deletes` | string: `sign`, `ignore` | `"sign"` | How deletes are written: sign, as the row before (or the key, when the source has no row before) with the flavor's delete column set to 1, which a table of the unique or primary key model takes as deleting the key; ignore, not at all, for a table of another model. A run without deletes sends no delete column. sign when left out. |
| `flavor` | string: `doris`, `starrocks` | `"doris"` | The system loaded into: doris, whose deletes set __DORIS_DELETE_SIGN__ and whose partial updates are partial_columns; starrocks, whose deletes set __op and whose partial updates are partial_update. doris when left out. |
| `format` | string: `json`, `csv` | `"json"` | How rows are sent: json, a JSON object of each row's columns; csv, comma-separated values, quoted with escapes, null as \N (Doris 2.0 and StarRocks 3.0 or later). Either way the load names its columns, the union of the run's rows', so a row without a column of the union loads it null. json when left out. |
| `key_file` | string |  | The PEM file of cert_file's private key. |
| `label_prefix` | string | `"fit"` | The start of each load's label, letters, digits, _ and -, before a hash of the table, the run's positions and the lineage of the pipeline's checkpoint, which a reset changes, so that records a reset reads again are loaded again; pipelines loading the same database need prefixes of their own only when their sources' positions could match. fit when left out. **akit:** akit's checkpoints have no lineage yet (fit's I187): the label hashes the database, the table and the run's origins or positions alone, as fit's labels of a checkpoint saved before lineages do, so that a pipeline moved between fit and akit keeps its labels. After a reset, or a table made again within Doris's `label_keep_max_second`, change `label_prefix`, or the records read again are refused as already loaded. |
| `max_request_bytes` | integer, 0 or more | `16777216` | The most bytes of one load's rows; a batch larger is loaded in several, in order, each with a label of its own, and a row larger fails its record. 16 MiB when left out or 0. |
| `partial_columns` | boolean |  | Update only the columns a run's rows have, keeping the others as they are, rather than replacing the row: Doris's partial_columns, StarRocks's partial_update. Needs a unique key table with merge on write, or a primary key table. false when left out. |
| `password_env` | string |  | The environment variable holding username's password, read when the pipeline loads; none when left out. |
| `properties` | map of string |  | Stream Load's other headers, sent with every load, as {"max_filter_ratio": "0.1", "strict_mode": "true", "timeout": "600"}; they cannot be the ones the sink sets: label, format, columns, the JSON and CSV ones, partial_columns, partial_update, hidden_columns, merge_type, delete, jsonpaths, Expect. |
| `server_name` | string |  | The name the server's certificate must have, and the TLS server name sent; each URL's host when left out. |
| `table` | string | `"{namespace}"` | The table a record goes to: text with {namespace} (or {$namespace}, as record templates write it), the record's namespace; db.table names the database too. The table is not made: it is the user's, of the unique key model (merge on write) on Doris or the primary key model on StarRocks for updates and deletes. {namespace} when left out. |
| `time_zone` | string |  | The zone times are written in, as DATETIME text: UTC when left out, local, or an IANA name such as Asia/Shanghai. |
| `timeout` | duration | `"60s"` | How long one load may take, from connecting to the end of its answer. 60s when left out or 0. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<loki>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<loki>.params -->
<a id="cfg-sync-pipelines-sinks-sink-loki-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `urls` | list of string | required | Loki's HTTP address, as http://loki:3100, or a gateway's with the path before /loki (https://logs.example.com/tenant-a): /loki/api/v1/push goes after it. The one that answered last is used, and the next in turn when one fails to (a connection's error, a timeout, a 502, 503 or 504). |
| `bearer_token_env` | string |  | The environment variable holding a token sent as Authorization: Bearer, in place of username. |
| `ca_file` | string |  | A PEM file of the certificates the server's is checked against over https, in place of the system's roots, for a CA of its own. The check cannot be turned off. |
| `cert_file` | string |  | A PEM file of a client certificate, and the chain after it, presented to a server that asks for one; needs key_file. |
| `codec` | [object](#cfg-sync-pipelines-sinks-sink-loki-params-codec) |  | What makes a record's line: line when left out, which writes after's line field, or the record's canonical JSON when it has none; json writes the row as a JSON object, which Loki's json parser reads. |
| `encoding` | string: `protobuf`, `json` | `"protobuf"` | How a push is sent: protobuf, compressed with snappy, as Promtail and Alloy send it; json, Loki's JSON push. protobuf when left out. |
| `key_file` | string |  | The PEM file of cert_file's private key. |
| `labels` | map of string |  | The stream's labels, the label's name to a template of its value: text with {name}, a field of the row (after, or before when after is null), and {$namespace}, {$op}, {$source} and {$key}, the record's; {{ is a brace. A label whose value comes out empty is left out. Name only fields of few values here: each set of values is a stream of Loki's. {"job": "akit", "namespace": "{$namespace}"} when left out. |
| `max_request_bytes` | integer, 0 or more | `1048576` | The most bytes of the lines of one push, before compression; a batch larger is pushed in several, in order, and a line larger fails its record. Loki's own bound is its grpc_server_max_recv_msg_size, 4 MiB by default. 1 MiB when left out or 0. |
| `password_env` | string |  | The environment variable holding username's password, read when the pipeline loads. |
| `server_name` | string |  | The name the server's certificate must have, and the TLS server name sent; each URL's host when left out. |
| `structured_metadata` | map of string |  | Structured metadata of each line, the name to a template as labels has them, for values of many kinds (a trace ID, a user) that are not to be labels: Loki 3 with allow_structured_metadata (the default from 3.0, on schema v13). Empty values are left out. None when left out. |
| `tenant` | string |  | The tenant the lines go to, sent as X-Scope-OrgID, for a Loki with auth_enabled; none when left out. |
| `tenant_field` | string |  | A field of the row whose value is a record's tenant, in place of tenant for the records that have it: a batch is pushed in a request per tenant. |
| `timeout` | duration | `"60s"` | How long one request may take, from connecting to the end of its answer. 60s when left out or 0. |
| `timestamp_field` | string |  | A field of the row whose value is the line's time: a time, an integer of Unix seconds, milliseconds, microseconds or nanoseconds, or RFC 3339 text. The record's commit time when left out or when a record lacks it, and the time of the write when it has neither, a nanosecond apart for each record of a batch. |
| `username` | string |  | The user for basic authentication, as a gateway asks for; none when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<loki>.params.codec`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<loki>.params.codec -->
<a id="cfg-sync-pipelines-sinks-sink-loki-params-codec"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `module` | string: `canal_json`, `csv`, `debezium`, `json`, `line`, `raw`, `ticdc_simple`, `wasm` | required | The module's name within its namespace. |
| `params` | object |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<loki>.params.codec<line>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<loki>.params.codec<line>.params -->
<a id="cfg-sync-pipelines-sinks-sink-loki-params-codec-line-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `field` | string | `"line"` | The field of after that holds the line. line when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<loki>.params.codec<json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<loki>.params.codec<json>.params -->
<a id="cfg-sync-pipelines-sinks-sink-loki-params-codec-json-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `form` | string: `plain`, `record` | `"plain"` | plain reads and writes a row as a plain JSON object; record reads and writes whole records in their canonical JSON, which keeps every type, the operation, key and namespace. plain when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<loki>.params.codec<csv>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<loki>.params.codec<csv>.params -->
<a id="cfg-sync-pipelines-sinks-sink-loki-params-codec-csv-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `columns` | list of string |  | The columns' names, in order. Read, a row's values are named by them, and those past them c<n>, counting from 1; written, a record's fields of these names are written, a missing one empty. Left out, they are c1, c2 and so on read, and every field of the row written. |
| `comma` | string | `","` | The separator, one character other than a quote or a line break. A comma when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<loki>.params.codec<raw>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<loki>.params.codec<raw>.params -->
<a id="cfg-sync-pipelines-sinks-sink-loki-params-codec-raw-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `field` | string | `"value"` | The field of after that holds the value. value when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<loki>.params.codec<canal_json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<loki>.params.codec<canal_json>.params -->
<a id="cfg-sync-pipelines-sinks-sink-loki-params-codec-canal-json-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `time_zone` | string | `"UTC"` | The zone DATETIME and TIMESTAMP values are written in: TiCDC's changefeed's time-zone, the server's for Canal. UTC when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<loki>.params.codec<ticdc_simple>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<loki>.params.codec<ticdc_simple>.params -->
<a id="cfg-sync-pipelines-sinks-sink-loki-params-codec-ticdc-simple-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `time_zone` | string | `"UTC"` | The zone DATETIME values are written in, the changefeed's time-zone; TIMESTAMP values carry their own. UTC when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<loki>.params.codec<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<loki>.params.codec<wasm>.params -->
<a id="cfg-sync-pipelines-sinks-sink-loki-params-codec-wasm-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `path` | string | required | The plugin: a WebAssembly module, a WASI reactor, that exports akit_sync_decode, akit_sync_encode, or both; fit's package plugin/wasm/guest, its names renamed, builds one from Go with GOOS=wasip1 GOARCH=wasm go build -buildmode=c-shared. |
| `config` | string |  | A string the plugin reads, for settings of its own. |
| `max_memory_bytes` | integer, 0 or more | `134217728` | The most memory the plugin's instance may have. 128 MiB when left out or 0. |
| `max_output_bytes` | integer, 0 or more | `16777216` | The most bytes, of records or of encoded data, a call may hand back. 16 MiB when left out or 0. |
| `timeout` | duration | `"1s"` | How long a call may run; past it the call is stopped and fails. 1s when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<otlp_logs>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<otlp_logs>.params -->
<a id="cfg-sync-pipelines-sinks-sink-otlp-logs-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `urls` | list of string | required | The receiver's OTLP/HTTP address, as http://collector:4318, with or without the path /v1/logs, which goes after it when it is not there. The one that answered last is used, and the next in turn when one fails to (a connection's error, a timeout, a 502, 503 or 504). |
| `attributes` | map of string |  | Each log record's attributes, the name to a template as resource has them; empty values are left out. {"akit.namespace": "{$namespace}", "akit.op": "{$op}"} when left out. |
| `bearer_token_env` | string |  | The environment variable holding a token sent as Authorization: Bearer, in place of username. |
| `body` | string: `line`, `row` | `"line"` | What a log record's body is: line, the text its codec makes; row, the record's row as a map of its fields, typed (ints, floats, booleans, bytes, arrays and maps as OTLP has them; times, dates and decimals as text). line when left out. |
| `ca_file` | string |  | A PEM file of the certificates the receiver's is checked against over https, in place of the system's roots, for a CA of its own. The check cannot be turned off. |
| `cert_file` | string |  | A PEM file of a client certificate, and the chain after it, presented to a receiver that asks for one; needs key_file. |
| `codec` | [object](#cfg-sync-pipelines-sinks-sink-otlp-logs-params-codec) |  | What makes a record's line, with body line: line when left out, which writes after's line field, or the record's canonical JSON when it has none; json writes the row as a JSON object. |
| `compression` | string: `gzip`, `none` | `"gzip"` | How an export's body is compressed: gzip, or none. gzip when left out. |
| `encoding` | string: `protobuf`, `json` | `"protobuf"` | How an export is sent: protobuf (application/x-protobuf) or JSON (application/json), OTLP/HTTP's two. protobuf when left out. |
| `headers_file` | string |  | A file of headers sent with every export, one "Name: value" a line, # starting a comment, as telemetry's headers_file, for a vendor's API key kept out of the config. Read when the pipeline loads. |
| `key_file` | string |  | The PEM file of cert_file's private key. |
| `max_request_bytes` | integer, 0 or more | `4194304` | The most bytes of one export's log records, before compression; a batch larger is exported in several, in order, and a record larger fails. The Collector's own bound is its max_request_body_size, 20 MiB by default. 4 MiB when left out or 0. |
| `password_env` | string |  | The environment variable holding username's password, read when the pipeline loads. |
| `resource` | map of string |  | More attributes of the resource, the name to a template of the value: text with {name}, a field of the row (after, or before when after is null), and {$namespace}, {$op}, {$source} and {$key}, the record's; {{ is a brace. Records whose resources come out the same are exported under one. Empty values are left out. service.name and service.version are the sink's. None when left out. |
| `server_name` | string |  | The name the receiver's certificate must have, and the TLS server name sent; each URL's host when left out. |
| `service_name` | string | `"fit"` | The resource's service.name. fit when left out, as fit's telemetry has it. |
| `severity_field` | string |  | A field of the row whose value is the severity: text (trace, debug, info, warn or warning, error, fatal or critical, any case), kept as the severity text and numbered as OTLP numbers them, or a number from 1 to 24. None when left out. |
| `span_id_field` | string |  | A field of the row holding a span's ID as 16 hex digits. None when left out. |
| `timeout` | duration | `"60s"` | How long one export may take, from connecting to the end of its answer. 60s when left out or 0. |
| `timestamp_field` | string |  | A field of the row whose value is the log record's time: a time, an integer of Unix seconds, milliseconds, microseconds or nanoseconds, or RFC 3339 text. The record's commit time when left out or when a record lacks it, and none when it has neither (its observed time is the export's). |
| `trace_id_field` | string |  | A field of the row holding a trace's ID as 32 hex digits, which the log record is tied to, with span_id_field. None when left out. |
| `username` | string |  | The user for basic authentication, with password_env; none when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<otlp_logs>.params.codec`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<otlp_logs>.params.codec -->
<a id="cfg-sync-pipelines-sinks-sink-otlp-logs-params-codec"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `module` | string: `canal_json`, `csv`, `debezium`, `json`, `line`, `raw`, `ticdc_simple`, `wasm` | required | The module's name within its namespace. |
| `params` | object |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<otlp_logs>.params.codec<line>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<otlp_logs>.params.codec<line>.params -->
<a id="cfg-sync-pipelines-sinks-sink-otlp-logs-params-codec-line-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `field` | string | `"line"` | The field of after that holds the line. line when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<otlp_logs>.params.codec<json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<otlp_logs>.params.codec<json>.params -->
<a id="cfg-sync-pipelines-sinks-sink-otlp-logs-params-codec-json-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `form` | string: `plain`, `record` | `"plain"` | plain reads and writes a row as a plain JSON object; record reads and writes whole records in their canonical JSON, which keeps every type, the operation, key and namespace. plain when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<otlp_logs>.params.codec<csv>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<otlp_logs>.params.codec<csv>.params -->
<a id="cfg-sync-pipelines-sinks-sink-otlp-logs-params-codec-csv-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `columns` | list of string |  | The columns' names, in order. Read, a row's values are named by them, and those past them c<n>, counting from 1; written, a record's fields of these names are written, a missing one empty. Left out, they are c1, c2 and so on read, and every field of the row written. |
| `comma` | string | `","` | The separator, one character other than a quote or a line break. A comma when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<otlp_logs>.params.codec<raw>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<otlp_logs>.params.codec<raw>.params -->
<a id="cfg-sync-pipelines-sinks-sink-otlp-logs-params-codec-raw-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `field` | string | `"value"` | The field of after that holds the value. value when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<otlp_logs>.params.codec<canal_json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<otlp_logs>.params.codec<canal_json>.params -->
<a id="cfg-sync-pipelines-sinks-sink-otlp-logs-params-codec-canal-json-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `time_zone` | string | `"UTC"` | The zone DATETIME and TIMESTAMP values are written in: TiCDC's changefeed's time-zone, the server's for Canal. UTC when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<otlp_logs>.params.codec<ticdc_simple>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<otlp_logs>.params.codec<ticdc_simple>.params -->
<a id="cfg-sync-pipelines-sinks-sink-otlp-logs-params-codec-ticdc-simple-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `time_zone` | string | `"UTC"` | The zone DATETIME values are written in, the changefeed's time-zone; TIMESTAMP values carry their own. UTC when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<qdrant>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<qdrant>.params -->
<a id="cfg-sync-pipelines-sinks-sink-qdrant-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `collection` | string | required | The collection a record's point goes to, which must exist: text with placeholders, {namespace} (or {$namespace}, as record templates write it) the record's namespace and {name} the row's field name; {{ is a brace. **akit:** The name is escaped once in the request's path, so a name with a space or other such character reaches Qdrant as it is; fit escapes it twice (`a%2520b`). |
| `url` | string | required | Qdrant's REST endpoint, as http://qdrant:6333. akio's client does not follow redirects. |
| `api_key_env` | string |  | The environment variable holding an API key, sent as the api-key header, read when the pipeline loads. |
| `ca_file` | string |  | A PEM file of the certificates the server's is checked against, in place of the system's roots. The check cannot be turned off. |
| `cert_file` | string |  | A PEM file of a client certificate, and the chain after it, presented to a server that asks for one; needs key_file. |
| `key_file` | string |  | The PEM file of cert_file's private key. |
| `max_request_bytes` | integer, 0 or more | `8388608` | The most bytes of one request; a batch larger is sent in several, and a point larger fails its record. Below Qdrant's service.max_request_size_mb (32 MiB). 8 MiB when left out or 0. |
| `payload` | list of string |  | The row's fields kept in the point's payload; every field but vector_field when left out. |
| `server_name` | string |  | The name the server's certificate must have, and the TLS server name sent; the URL's host when left out. |
| `timeout` | duration | `"30s"` | How long one request may take, from connecting to the end of its answer. 30s when left out or 0. |
| `vector_field` | string | `"embedding"` | The row's field holding the point's vector: an array of numbers, or JSON of one, as the embed transform makes. A record without it fails. embedding when left out. |
| `vector_name` | string |  | The collection's named vector the vector is, for a collection of several; its one unnamed vector when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<milvus>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<milvus>.params -->
<a id="cfg-sync-pipelines-sinks-sink-milvus-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `collection` | string | required | The collection a record's entity goes to, which must exist with a primary key that is not auto_id: text with placeholders, {namespace} (or {$namespace}, as record templates write it) the record's namespace and {name} the row's field name; {{ is a brace. |
| `url` | string | required | Milvus's RESTful endpoint, as http://milvus:19530 (Zilliz Cloud's cluster endpoint too). akio's client does not follow redirects. |
| `ca_file` | string |  | A PEM file of the certificates the server's is checked against, in place of the system's roots. The check cannot be turned off. |
| `cert_file` | string |  | A PEM file of a client certificate, and the chain after it, presented to a server that asks for one; needs key_file. |
| `database` | string |  | The database of the collections; default when left out. |
| `fields` | list of string |  | The row's fields written, the vector fields among them, beside the primary key; every field of the row when left out, which the collection takes when its schema has them or its dynamic field is on. Vectors are arrays of numbers, as the embed transform makes. |
| `key_file` | string |  | The PEM file of cert_file's private key. |
| `max_request_bytes` | integer, 0 or more | `8388608` | The most bytes of one request; a batch larger is sent in several, and an entity larger fails its record. 8 MiB when left out or 0. |
| `password_env` | string |  | The environment variable holding username's password, read when the pipeline loads. |
| `primary_key` | string | `"id"` | The collection's primary key field, set from the record's key: an Int64 key from a single int or uint, a VarChar from any other key's text (a single value's, or a map's values joined by ':'). id when left out. |
| `server_name` | string |  | The name the server's certificate must have, and the TLS server name sent; the URL's host when left out. |
| `timeout` | duration | `"30s"` | How long one request may take, from connecting to the end of its answer. 30s when left out or 0. |
| `token_env` | string |  | The environment variable holding a token, sent as Authorization: Bearer, read when the pipeline loads: an API key, or user:password. Not with username. |
| `username` | string |  | The user, with password_env, sent as the token user:password. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<postgres>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<postgres>.params -->
<a id="cfg-sync-pipelines-sinks-sink-postgres-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `user` | string | required | The user to connect as, which needs INSERT, UPDATE and DELETE on the tables written, and TEMPORARY on the database for COPY. |
| `address` | string | `"127.0.0.1:5432"` | The server's host and port. 127.0.0.1:5432 when left out. |
| `ca_file` | string |  | A PEM file of the certificates the server's is checked against, in place of the system's roots, for a CA of its own. |
| `cert_file` | string |  | A PEM file of a client certificate, and the chain after it, presented to a server that asks for one; needs key_file. |
| `channel_binding` | string: `prefer`, `require`, `disable` | `"prefer"` | SCRAM's channel binding to the TLS connection: prefer, when the server offers it; require, refusing a server that does not authenticate with it; disable. prefer when left out. |
| `checkpoint` | string: `file`, `sink` | `"file"` | Where the pipeline's checkpoint is kept: file, in the pipeline's file alone, so that a crash between a commit and the file's next checkpoint writes the records after it again (to the same rows); sink, also in checkpoint_table, written in the same transaction as the records it covers and read back when the pipeline starts, in preference to the file, so that no record is written twice: exactly once, while every sink of the pipeline keeps it. Needs transactions source. file when left out. |
| `checkpoint_table` | string | `"_fit_sync_checkpoints"` | With checkpoint sink, the table the checkpoint is kept in, a row a pipeline, made when missing (which needs CREATE on its schema); schema.table names the schema too, found by the search_path otherwise. _akit_sync_checkpoints when left out. |
| `copy` | string: `auto`, `always`, `never` | `"auto"` | When a run of upserts is copied: COPY into a temporary table, then one INSERT ... SELECT ... ON CONFLICT DO UPDATE from it, faster for many rows, as a snapshot's: auto, a run of copy_min_rows or more; always; never. auto when left out. |
| `copy_min_rows` | integer, 0 or more | `100` | With copy auto, the fewest rows of a run that is copied. 100 when left out or 0. |
| `database` | string |  | The database; the user's name when left out, as the server has it. |
| `key_columns` | list of string |  | The columns of the key the upserts conflict on and the deletes delete by, their values taken from the record's key, or from its row. The record's key's fields when left out, so that the key must then be a map of columns. |
| `key_file` | string |  | The PEM file of cert_file's private key. |
| `max_statement_rows` | integer, 0 to 65535 | `1000` | The most rows of one INSERT or DELETE (and fewer when its parameters would pass PostgreSQL's 65535); a longer run is written in several. 1000 when left out or 0. |
| `password_env` | string |  | The environment variable holding user's password, read when the pipeline loads; none when left out. SCRAM-SHA-256 is used; MD5 and cleartext passwords are refused. |
| `server_name` | string |  | The name the server's certificate must have, and the TLS server name sent; address's host when left out. |
| `sslmode` | string: `disable`, `require`, `verify-ca`, `verify-full` | `"verify-full"` | TLS: verify-full, the server's certificate and its name checked; verify-ca, the certificate only; require, TLS without a check; disable, none. There is no prefer: a connection does not fall back to plain text. verify-full when left out. |
| `table` | string | `"{namespace}"` | The table a record goes to: text with {namespace} (or {$namespace}, as record templates write it), the record's namespace; split at its first dot into the schema and the table (shop.orders is the table orders of the schema shop), a name without a dot found by the search_path. The table is not made: it must have a primary key or unique index on the key's columns. {namespace} when left out. |
| `timeout` | duration | `"60s"` | How long connecting and writing one batch may take; a write that takes longer breaks its connection and is tried again. 60s when left out or 0. **akit:** Each wait for the server (connecting included) is bounded by it, and a batch sends no statement once it has passed since the write began; the batch is then rolled back and tried again, its connection kept when it can be. |
| `transactions` | string: `batch`, `source` | `"batch"` | What a transaction of the sink's holds: batch, each batch written; source, each of the source's transactions, its records held across batches until its last arrives, so that a reader never sees part of one. A transaction with a record the server refuses for good is then not written at all; on_error takes the record refused, or the first of the batch for one held. batch when left out, source with checkpoint sink, which batch cannot go with. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<otlp_logs>.params.codec<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<otlp_logs>.params.codec<wasm>.params -->
<a id="cfg-sync-pipelines-sinks-sink-otlp-logs-params-codec-wasm-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `path` | string | required | The plugin: a WebAssembly module, a WASI reactor, that exports akit_sync_decode, akit_sync_encode, or both; fit's package plugin/wasm/guest, its names renamed, builds one from Go with GOOS=wasip1 GOARCH=wasm go build -buildmode=c-shared. |
| `config` | string |  | A string the plugin reads, for settings of its own. |
| `max_memory_bytes` | integer, 0 or more | `134217728` | The most memory the plugin's instance may have. 128 MiB when left out or 0. |
| `max_output_bytes` | integer, 0 or more | `16777216` | The most bytes, of records or of encoded data, a call may hand back. 16 MiB when left out or 0. |
| `timeout` | duration | `"1s"` | How long a call may run; past it the call is stopped and fails. 1s when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<nats>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<nats>.params -->
<a id="cfg-sync-pipelines-sinks-sink-nats-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `servers` | list of string | required | The servers, host:port each; the others of the cluster are learnt from them, and the client connects to another when one fails. |
| `ca_file` | string |  | A PEM file of the certificates the servers' are checked against, in place of the system's roots; needs tls. |
| `cert_file` | string |  | A PEM file of a client certificate, and the chain after it, for servers that verify clients; needs tls and key_file. |
| `codec` | [object](#cfg-sync-pipelines-sinks-sink-nats-params-codec) |  | What makes a message's data of a record: raw when left out, after's value field as it is, or the record's canonical JSON when it has none; json for the row as plain JSON (form plain) or the whole record (form record). |
| `creds_file` | string |  | A creds file, as nsc writes it, holding a user's JWT and NKey seed, for servers in operator mode. |
| `key_file` | string |  | The PEM file of cert_file's private key. |
| `max_in_flight` | integer, 0 to 100000 | `256` | With mode jetstream, the most publishes waiting for the stream's acknowledgement at once. 256 when left out or 0. |
| `mode` | string: `jetstream`, `core` | `"jetstream"` | jetstream, each message acknowledged by the stream that takes its subject, deduplicated by its Nats-Msg-Id; core, published to core NATS, at most once. jetstream when left out. |
| `name` | string | `"fit-sync"` | The connection's name, in the servers' monitoring. fit-sync when left out. **akit:** akit's connections are named `akit-sync` when it is left out, fit's `fit-sync` renamed (decision 037). |
| `nkey_file` | string |  | A file holding a user's NKey seed (SU...), whose key signs the server's nonce. |
| `password_env` | string |  | The environment variable holding username's password, read when the pipeline loads. |
| `server_name` | string |  | The name the servers' certificates must have; each server's host when left out. |
| `subject` | string | `"{namespace}"` | The subject a record goes to: text with {namespace}, the record's namespace (a route transform can map namespaces to subjects first). A record whose subject is empty or holds a wildcard fails. {namespace} when left out. |
| `timeout` | duration | `"10s"` | How long connecting, and each publish's acknowledgement, may take. 10s when left out or 0. |
| `tls` | boolean |  | Connect over TLS, the servers' certificates checked against the system's roots or ca_file's; the check cannot be turned off. |
| `token_env` | string |  | The environment variable holding a token to authenticate with, read when the pipeline loads. |
| `username` | string |  | The user to authenticate as, with password_env. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<nats>.params.codec`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<nats>.params.codec -->
<a id="cfg-sync-pipelines-sinks-sink-nats-params-codec"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `module` | string: `canal_json`, `csv`, `debezium`, `json`, `line`, `raw`, `ticdc_simple`, `wasm` | required | The module's name within its namespace. |
| `params` | object |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<nats>.params.codec<line>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<nats>.params.codec<line>.params -->
<a id="cfg-sync-pipelines-sinks-sink-nats-params-codec-line-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `field` | string | `"line"` | The field of after that holds the line. line when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<nats>.params.codec<json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<nats>.params.codec<json>.params -->
<a id="cfg-sync-pipelines-sinks-sink-nats-params-codec-json-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `form` | string: `plain`, `record` | `"plain"` | plain reads and writes a row as a plain JSON object; record reads and writes whole records in their canonical JSON, which keeps every type, the operation, key and namespace. plain when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<nats>.params.codec<csv>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<nats>.params.codec<csv>.params -->
<a id="cfg-sync-pipelines-sinks-sink-nats-params-codec-csv-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `columns` | list of string |  | The columns' names, in order. Read, a row's values are named by them, and those past them c<n>, counting from 1; written, a record's fields of these names are written, a missing one empty. Left out, they are c1, c2 and so on read, and every field of the row written. |
| `comma` | string | `","` | The separator, one character other than a quote or a line break. A comma when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<nats>.params.codec<raw>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<nats>.params.codec<raw>.params -->
<a id="cfg-sync-pipelines-sinks-sink-nats-params-codec-raw-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `field` | string | `"value"` | The field of after that holds the value. value when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<nats>.params.codec<canal_json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<nats>.params.codec<canal_json>.params -->
<a id="cfg-sync-pipelines-sinks-sink-nats-params-codec-canal-json-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `time_zone` | string | `"UTC"` | The zone DATETIME and TIMESTAMP values are written in: TiCDC's changefeed's time-zone, the server's for Canal. UTC when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<nats>.params.codec<ticdc_simple>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<nats>.params.codec<ticdc_simple>.params -->
<a id="cfg-sync-pipelines-sinks-sink-nats-params-codec-ticdc-simple-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `time_zone` | string | `"UTC"` | The zone DATETIME values are written in, the changefeed's time-zone; TIMESTAMP values carry their own. UTC when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<nats>.params.codec<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<nats>.params.codec<wasm>.params -->
<a id="cfg-sync-pipelines-sinks-sink-nats-params-codec-wasm-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `path` | string | required | The plugin: a WebAssembly module, a WASI reactor, that exports akit_sync_decode, akit_sync_encode, or both; fit's package plugin/wasm/guest, its names renamed, builds one from Go with GOOS=wasip1 GOARCH=wasm go build -buildmode=c-shared. |
| `config` | string |  | A string the plugin reads, for settings of its own. |
| `max_memory_bytes` | integer, 0 or more | `134217728` | The most memory the plugin's instance may have. 128 MiB when left out or 0. |
| `max_output_bytes` | integer, 0 or more | `16777216` | The most bytes, of records or of encoded data, a call may hand back. 16 MiB when left out or 0. |
| `timeout` | duration | `"1s"` | How long a call may run; past it the call is stopped and fails. 1s when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<http>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<http>.params -->
<a id="cfg-sync-pipelines-sinks-sink-http-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `url` | string | required | The endpoint batches are sent to, http or https, as https://collector.example.com/ingest. akio's client does not follow redirects: a 3xx fails the records. |
| `bearer_token_env` | string |  | The environment variable holding a token sent as Authorization: Bearer, read when the pipeline loads. Not with username. |
| `ca_file` | string |  | A PEM file of the certificates the endpoint's is checked against, in place of the system's roots. The check cannot be turned off. |
| `cert_file` | string |  | A PEM file of a client certificate, and the chain after it, presented to an endpoint that asks for one; needs key_file. |
| `codec` | [object](#cfg-sync-pipelines-sinks-sink-http-params-codec) |  | A codec that writes the batch's records in place of format and form, the body being what it makes of them, sent with content_type. |
| `content_type` | string |  | The Content-Type of a codec's body. application/octet-stream when left out; format sets its own. |
| `form` | string: `plain`, `record` | `"plain"` | What each record's JSON is: plain, its row (after, or before when after is null) as a plain JSON object; record, the whole record in its canonical JSON, with its operation, key, namespace and position. plain when left out. |
| `format` | string: `ndjson`, `json` | `"ndjson"` | How a batch is written: ndjson, a line of JSON per record (application/x-ndjson); json, a JSON array of them (application/json). ndjson when left out; codec takes its place. |
| `headers` | map of string |  | Header fields every request carries, as an X-Tenant. Not Authorization, which username or bearer_token_env set, nor Content-Type or the idempotency header. |
| `idempotency_header` | string | `"Idempotency-Key"` | The header field the idempotency key goes in: 32 hex digits of a SHA-256 of the request's records' origins (or positions, for a source without them), its body and the lineage of the pipeline's checkpoint, the same each time the request is sent again, so a receiver can drop a request it already took, and new for the records a reset of the checkpoint reads again. Idempotency-Key when left out. |
| `key_file` | string |  | The PEM file of cert_file's private key. |
| `max_request_bytes` | integer, 0 or more | `8388608` | The most bytes of one request's body; a batch larger is sent in several, in order, and a record larger alone fails for good. 8 MiB when left out or 0. |
| `method` | string: `POST`, `PUT` | `"POST"` | The request's method. POST when left out. |
| `password_env` | string |  | The environment variable holding username's password, read when the pipeline loads. |
| `server_name` | string |  | The name the endpoint's certificate must have, and the TLS server name sent; the URL's host when left out. |
| `timeout` | duration | `"30s"` | How long one request may take, from connecting to the end of its answer; one that takes longer is tried again. 30s when left out or 0. |
| `username` | string |  | The user for basic authentication, with password_env. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<http>.params.codec`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<http>.params.codec -->
<a id="cfg-sync-pipelines-sinks-sink-http-params-codec"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `module` | string: `canal_json`, `csv`, `debezium`, `json`, `line`, `raw`, `ticdc_simple`, `wasm` | required | The module's name within its namespace. |
| `params` | object |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<http>.params.codec<line>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<http>.params.codec<line>.params -->
<a id="cfg-sync-pipelines-sinks-sink-http-params-codec-line-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `field` | string | `"line"` | The field of after that holds the line. line when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<http>.params.codec<json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<http>.params.codec<json>.params -->
<a id="cfg-sync-pipelines-sinks-sink-http-params-codec-json-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `form` | string: `plain`, `record` | `"plain"` | plain reads and writes a row as a plain JSON object; record reads and writes whole records in their canonical JSON, which keeps every type, the operation, key and namespace. plain when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<http>.params.codec<csv>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<http>.params.codec<csv>.params -->
<a id="cfg-sync-pipelines-sinks-sink-http-params-codec-csv-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `columns` | list of string |  | The columns' names, in order. Read, a row's values are named by them, and those past them c<n>, counting from 1; written, a record's fields of these names are written, a missing one empty. Left out, they are c1, c2 and so on read, and every field of the row written. |
| `comma` | string | `","` | The separator, one character other than a quote or a line break. A comma when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<http>.params.codec<raw>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<http>.params.codec<raw>.params -->
<a id="cfg-sync-pipelines-sinks-sink-http-params-codec-raw-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `field` | string | `"value"` | The field of after that holds the value. value when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<http>.params.codec<canal_json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<http>.params.codec<canal_json>.params -->
<a id="cfg-sync-pipelines-sinks-sink-http-params-codec-canal-json-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `time_zone` | string | `"UTC"` | The zone DATETIME and TIMESTAMP values are written in: TiCDC's changefeed's time-zone, the server's for Canal. UTC when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<http>.params.codec<ticdc_simple>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<http>.params.codec<ticdc_simple>.params -->
<a id="cfg-sync-pipelines-sinks-sink-http-params-codec-ticdc-simple-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `time_zone` | string | `"UTC"` | The zone DATETIME values are written in, the changefeed's time-zone; TIMESTAMP values carry their own. UTC when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<http>.params.codec<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<http>.params.codec<wasm>.params -->
<a id="cfg-sync-pipelines-sinks-sink-http-params-codec-wasm-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `path` | string | required | The plugin: a WebAssembly module, a WASI reactor, that exports akit_sync_decode, akit_sync_encode, or both; fit's package plugin/wasm/guest, its names renamed, builds one from Go with GOOS=wasip1 GOARCH=wasm go build -buildmode=c-shared. |
| `config` | string |  | A string the plugin reads, for settings of its own. |
| `max_memory_bytes` | integer, 0 or more | `134217728` | The most memory the plugin's instance may have. 128 MiB when left out or 0. |
| `max_output_bytes` | integer, 0 or more | `16777216` | The most bytes, of records or of encoded data, a call may hand back. 16 MiB when left out or 0. |
| `timeout` | duration | `"1s"` | How long a call may run; past it the call is stopped and fails. 1s when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].batch`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].batch -->
<a id="cfg-sync-pipelines-sinks-batch"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `max_bytes` | integer, 0 or more | `4194304` | The most bytes in a batch, as the records' sizes are reckoned; a record larger than it is a batch of its own. 4 MiB when left out or 0. |
| `max_records` | integer, 0 or more | `500` | The most records in a batch. 500 when left out or 0. |
| `max_wait` | duration | `"1s"` | How long a batch waits for more records after its first arrived. 1s when left out or 0. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter -->
<a id="cfg-sync-pipelines-dead-letter"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `name` | string | required | The sink's name, unique in its pipeline, which logs and errors call it by. Letters, digits, '_', '.' and '-'. |
| `sink` | [object](#cfg-sync-pipelines-dead-letter-sink) | required | What the records are written to, and its params. |
| `batch` | [object](#cfg-sync-pipelines-dead-letter-batch) |  | How records are gathered into a write: a batch is written once it holds max_records records or max_bytes bytes, or max_wait after its first record arrived, whichever comes first, and at once when the source has ended. The defaults when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink -->
<a id="cfg-sync-pipelines-dead-letter-sink"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `module` | string: `clickhouse`, `dead_letters`, `doris`, `elasticsearch`, `file`, `http`, `influxdb`, `kafka`, `loki`, `memory`, `milvus`, `mongo`, `mqtt`, `mssql`, `mysql`, `nats`, `otlp_logs`, `postgres`, `pulsar`, `qdrant`, `rabbitmq`, `redis`, `s3`, `stdout`, `tdengine`, `wasm` | required | The module's name within its namespace. |
| `params` | object |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<dead_letters>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<dead_letters>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-dead-letters-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `max_bytes` | integer, 0 or more | `67108864` | The most bytes of dead letters kept, as their lines in the file. 64 MiB when left out or 0. |
| `max_records` | integer, 0 or more | `10000` | The most dead letters kept. 10000 when left out or 0. |
| `path` | string |  | The file the dead letters are kept in, a JSON line each, a relative path being under the sync's state_dir; <state_dir>/<pipeline>.dead_letters.jsonl when left out. Two pipelines may not share one. |
| `when_full` | string: `refuse`, `drop_oldest` | `"refuse"` | What a dead letter that does not fit does: refuse fails its write, so that after its attempts the pipeline stops, its checkpoint before the record, and nothing is lost; drop_oldest drops the oldest dead letters to make room, counting them. refuse when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<memory>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<memory>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-memory-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `max_records` | integer, 0 or more | `100000` | The most records the store keeps; a write past it fails, as a full disk would. 100000 when left out or 0. |
| `store` | string | `"default"` | The store's name: sinks naming the same store write into it. default when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<wasm>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-wasm-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `path` | string | required | The plugin: a WebAssembly module, a WASI reactor, that exports akit_sync_write; fit's package plugin/wasm/guest, its names renamed, builds one from Go with GOOS=wasip1 GOARCH=wasm go build -buildmode=c-shared. |
| `allow_hosts` | list of string |  | The hosts the plugin's HTTP requests may go to: a host name or address, any port; host:port; or *.example.com for its subdomains. A request to any other fails the write. None when left out. **akit:** akit's client follows no redirect, which could lead past these hosts, and refuses a URL with user information; a request's JSON, its body included, is at most 16 MiB. |
| `config` | string |  | A string the plugin reads, for settings of its own. |
| `max_memory_bytes` | integer, 0 or more | `134217728` | The most memory the plugin's instance may have. 128 MiB when left out or 0. |
| `max_response_bytes` | integer, 0 or more | `4194304` | The largest HTTP response body the plugin may be given; a larger one fails its request. 4 MiB when left out or 0. |
| `timeout` | duration | `"30s"` | How long a write may run, its HTTP requests and sleeps included; past it the write fails, and is tried again as retry says. 30s when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<file>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<file>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-file-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `path` | string | required | The file the lines are written to, appended to when it is there. One sink writes a path: neither another file sink nor akit's log or access log may write it. **akit:** The file is opened through the process's log files at the first write; akit's log or access log, or another file sink, on the same path is refused there ("akit's log writes ..."), not when the config is checked. |
| `codec` | [object](#cfg-sync-pipelines-dead-letter-sink-file-params-codec) |  | What makes a line of a record: line when left out, which writes after's line field, or the record's canonical JSON when it has none; json writes it as JSON, csv as comma-separated values. |
| `rotate` | [object](#cfg-sync-pipelines-dead-letter-sink-file-params-rotate) |  | Rotates and keeps the file as a log file is: by size and time, removing old files by age, count and total size, and compressing them. The file grows without bound when left out. |
| `template` | string |  | A line made of text and placeholders, in place of codec: {name} is the row's field name (after, or before when after is null) as text, and {$namespace}, {$op}, {$key}, {$commit_time} and {$record} (its canonical JSON) are the record's; {{ is a brace. A newline ends each line. |
| `time_zone` | string |  | The zone rotate's interval turns in: local (left out), utc, or an IANA name such as Asia/Shanghai. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<file>.params.rotate`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<file>.params.rotate -->
<a id="cfg-sync-pipelines-dead-letter-sink-file-params-rotate"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `compress` | boolean | `true` | Gzip a file when it is rotated. On when left out. |
| `interval` | duration |  | How long a file is written before it is rotated, at the next period boundary of the log's time_zone: 24h turns at midnight, 1h on the hour; a fraction of a second, or a period over 24h that is not a whole number of days, is refused. Off when left out. |
| `max_age` | duration | `"720h"` | How long a rotated file is kept after it was last written: 720h (30 days) when left out; 0 keeps it until a count or size limit removes it. |
| `max_bytes` | integer, 0 or more | `1073741824` | How large a file may grow before it is rotated: a write that would take it past this starts a new file. 1 GiB when left out; 0 does not rotate by size. |
| `max_files` | integer, 0 or more |  | The most rotated files kept, newest first; 0 or left out has no count limit. |
| `max_total_bytes` | integer, 0 or more | `1073741824` | The most the rotated files may total, the oldest removed until they fit. 1 GiB when left out; 0 does not limit the total. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<file>.params.codec`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<file>.params.codec -->
<a id="cfg-sync-pipelines-dead-letter-sink-file-params-codec"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `module` | string: `canal_json`, `csv`, `debezium`, `json`, `line`, `raw`, `ticdc_simple`, `wasm` | required | The module's name within its namespace. |
| `params` | object |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<file>.params.codec<line>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<file>.params.codec<line>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-file-params-codec-line-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `field` | string | `"line"` | The field of after that holds the line. line when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<file>.params.codec<json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<file>.params.codec<json>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-file-params-codec-json-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `form` | string: `plain`, `record` | `"plain"` | plain reads and writes a row as a plain JSON object; record reads and writes whole records in their canonical JSON, which keeps every type, the operation, key and namespace. plain when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<file>.params.codec<csv>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<file>.params.codec<csv>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-file-params-codec-csv-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `columns` | list of string |  | The columns' names, in order. Read, a row's values are named by them, and those past them c<n>, counting from 1; written, a record's fields of these names are written, a missing one empty. Left out, they are c1, c2 and so on read, and every field of the row written. |
| `comma` | string | `","` | The separator, one character other than a quote or a line break. A comma when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<file>.params.codec<raw>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<file>.params.codec<raw>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-file-params-codec-raw-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `field` | string | `"value"` | The field of after that holds the value. value when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<file>.params.codec<canal_json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<file>.params.codec<canal_json>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-file-params-codec-canal-json-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `time_zone` | string | `"UTC"` | The zone DATETIME and TIMESTAMP values are written in: TiCDC's changefeed's time-zone, the server's for Canal. UTC when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<file>.params.codec<ticdc_simple>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<file>.params.codec<ticdc_simple>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-file-params-codec-ticdc-simple-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `time_zone` | string | `"UTC"` | The zone DATETIME values are written in, the changefeed's time-zone; TIMESTAMP values carry their own. UTC when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<file>.params.codec<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<file>.params.codec<wasm>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-file-params-codec-wasm-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `path` | string | required | The plugin: a WebAssembly module, a WASI reactor, that exports akit_sync_decode, akit_sync_encode, or both; fit's package plugin/wasm/guest, its names renamed, builds one from Go with GOOS=wasip1 GOARCH=wasm go build -buildmode=c-shared. |
| `config` | string |  | A string the plugin reads, for settings of its own. |
| `max_memory_bytes` | integer, 0 or more | `134217728` | The most memory the plugin's instance may have. 128 MiB when left out or 0. |
| `max_output_bytes` | integer, 0 or more | `16777216` | The most bytes, of records or of encoded data, a call may hand back. 16 MiB when left out or 0. |
| `timeout` | duration | `"1s"` | How long a call may run; past it the call is stopped and fails. 1s when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<elasticsearch>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<elasticsearch>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-elasticsearch-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `urls` | list of string | required | The cluster's HTTP endpoints, as https://es1:9200, each a node or a load balancer: the one that answered last is used, and the next in turn when it fails to (a connection's error, a timeout, a 502, 503 or 504). akio's client does not follow redirects. |
| `action` | string: `index`, `create` | `"index"` | How inserts and updates are written: index replaces the document of the _id, so a replay converges; create writes it only when there is none, as a data stream needs, and a document already there (409) counts as written, so an update to it is lost. index when left out. |
| `api_key_env` | string |  | The environment variable holding an Elasticsearch API key as its create API key call returns it encoded (base64 of id:key), sent as Authorization: ApiKey, read when the pipeline loads. Not with username. OpenSearch has no API keys: it answers one with 401. |
| `ca_file` | string |  | A PEM file of the certificates the cluster's is checked against, in place of the system's roots, for a CA of its own (Elasticsearch's http_ca.crt, OpenSearch's root-ca.pem). The check cannot be turned off. |
| `cert_file` | string |  | A PEM file of a client certificate, and the chain after it, presented to a cluster that asks for one; needs key_file. |
| `index` | string | `"{namespace}"` | The index a record goes to: text with placeholders, {namespace} the record's namespace and any other a date of the record's commit time (the time it is written when the source gives none) in time_zone, written with yyyy, yy, MM, dd and HH and the separators '.', '-' and '_': logs-{yyyy.MM.dd}; {{ is a brace. Index names are lowercase; one the cluster refuses fails its record. {namespace} when left out. |
| `key_file` | string |  | The PEM file of cert_file's private key. |
| `max_request_bytes` | integer, 0 or more | `8388608` | The most bytes of one _bulk request; a batch larger is sent in several, in order, and a document larger fails its record. 8 MiB when left out or 0. |
| `password_env` | string |  | The environment variable holding username's password, read when the pipeline loads. |
| `pipeline` | string |  | The ingest pipeline inserts and updates go through. None when left out, or the index's default. |
| `routing` | string |  | A field of the row (after, or before, or the key's for a delete) whose value routes the document to its shard; a record without it fails. None when left out. |
| `server_name` | string |  | The name the cluster's certificate must have, and the TLS server name sent; each URL's host when left out. |
| `time_zone` | string |  | The zone index's dates are in: UTC when left out, local, or an IANA name such as Asia/Shanghai. |
| `timeout` | duration | `"60s"` | How long one request may take, from connecting to the end of its answer. 60s when left out or 0. |
| `username` | string |  | The user for basic authentication, with password_env. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<mongo>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<mongo>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-mongo-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `auth_source` | string |  | The database the user is defined in. admin when left out. |
| `ca_file` | string |  | A PEM file of the certificates the servers' are checked against, in place of the system's roots, for a CA of its own; needs tls. |
| `cert_file` | string |  | A PEM file of a client certificate, presented to servers that ask for one; with its key in it too, as MongoDB's tlsCertificateKeyFile, unless key_file is set. Needs tls. |
| `collection` | string |  | The collection every record is written to. When left out, the record's namespace after its first '.', or the whole namespace when it has none and database is set. |
| `connect_timeout` | duration | `"10s"` | How long connecting to a server may take, its TLS, hello and authentication. 10s when left out or 0. |
| `database` | string |  | The database every record is written to. When left out, the record's namespace's part before its first '.', a namespace without one failing its record. |
| `hosts` | list of string |  | The servers to find the primary from, host or host:port (27017 when left out), in place of uri: a replica set's members (the others are learned from them), a standalone server, or mongos routers. The primary is found again after a failover. |
| `journal` | boolean |  | Ask for the writes to be in the journal before they are acknowledged (j: true). |
| `key_file` | string |  | The PEM file of cert_file's private key, when cert_file does not hold it. |
| `max_conns` | integer, 0 to 1000 | `4` | The most connections open to the primary, the open cursors' among them, shared by a job's parallel readers or writers. 4 when left out or 0. |
| `max_request_bytes` | integer, 0 to 41943040 | `8388608` | The most bytes of documents in one bulk write; a batch larger is sent in several. A document larger than 16 MiB fails its record. 8 MiB when left out or 0. |
| `password_env` | string |  | The environment variable holding the user's password, read when the pipeline loads; needs a user, in username or uri. |
| `replica_set` | string |  | The replica set's name: a server of another set is not taken. Any set when left out. |
| `server_name` | string |  | The name the servers' certificates must have, and the TLS server name sent; each server's host when left out. |
| `timeout` | duration | `"60s"` | How long one command may take, from sending it to the end of its answer: a batch of a cursor, a bulk write of up to the sink's max_request_bytes. 60s when left out or 0. |
| `tls` | boolean |  | Connect over TLS, the servers' certificates checked against the system's roots or ca_file's; the check cannot be turned off. These TLS params replace the connection string's TLS options. |
| `uri` | string |  | The servers as a connection string, mongodb://[user@]host1[:port1][,host2...][/authdb][?options], as the MongoDB drivers take it, with the options replicaSet, authSource, authMechanism (SCRAM-SHA-256), tls, tlsCAFile, tlsCertificateKeyFile, connectTimeoutMS, socketTimeoutMS, serverSelectionTimeoutMS, maxPoolSize and appName; any other is refused, and so is a password in it: password_env holds it. mongodb+srv is not read. uri or hosts; the params below replace what it sets. |
| `username` | string |  | The user to authenticate as, with SCRAM-SHA-256 and password_env, in place of a user in uri; no authentication when neither names one. |
| `write_concern` | string |  | The write concern's w: majority, a number of members (1 or more; 0, unacknowledged writes, is refused), or a tag set's name. The server's default (majority on a replica set) when left out. |
| `write_timeout` | duration |  | How long the server waits for the write concern (wtimeout) before it answers with an error, which the pipeline retries; the writes stay. Without a limit when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<mssql>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<mssql>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-mssql-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `address` | string | `"127.0.0.1:1433"` | The server's host and port: SQL Server 2016 or later. 127.0.0.1:1433 when left out. |
| `auth` | [object](#cfg-sync-pipelines-dead-letter-sink-mssql-params-auth) |  | A login other than SQL authentication's username and password: Microsoft Entra ID (Azure SQL), or Windows authentication by Kerberos or NTLM. SQL authentication when left out. **akit:** Windows logins by Kerberos (in SPNEGO, the server's AP-REP checked; AES only, TCP to the KDC) or NTLMv2 (weaker: the server is not authenticated, and the exchange can be guessed at offline), and Entra ID by an access token (a service principal's secret or certificate, a managed identity, or a token from a variable or a file) (I206b). Kerberos was tested against an MIT KDC and SQL Server 2022 on Linux, which takes the ticket and then refuses the login without Active Directory; NTLM against MS-NLMP's vectors and a stand-in server; Entra ID against stand-in token endpoints, not Azure. |
| `bulk_rows` | integer, 0 or more | `1000` | A run of at least this many inserts without a source transaction (a snapshot's, a job's) is bulk loaded (INSERT BULK) into a temporary table and merged from it into the table, rather than written as statements of parameters. A number larger than any batch turns it off. 1000 when left out or 0. |
| `ca_file` | string |  | A PEM file of the certificates the server's is checked against, in place of the system's roots. |
| `checkpoint` | string: `file`, `sink` | `"file"` | Where the pipeline's checkpoint is kept: file, in the pipeline's file alone, so that a crash between a commit and the file's next checkpoint writes the records after it again (to the same rows); sink, also in checkpoint_table, written in the same transaction as the records it covers and read back when the pipeline starts, in preference to the file, so that no record is written twice: exactly once, while every sink of the pipeline keeps it. file when left out. |
| `checkpoint_table` | string | `"_fit_sync_checkpoints"` | With checkpoint sink, the table the checkpoint is kept in, a row a pipeline, made when missing (which needs CREATE TABLE); schema.table names its schema, the login's default otherwise. _akit_sync_checkpoints when left out. |
| `database` | string |  | The database the tables are in; the login's default when left out. |
| `ddl` | string: `report`, `stop` | `"report"` | What a ddl record does: report, logged and not applied; stop, fails, so that on_error takes it, which with on_error stop stops the pipeline before it, for a person to change the table. report when left out. |
| `encrypt` | string: `on`, `strict`, `off` | `"on"` | How the connection is encrypted: on, TLS negotiated in TDS's pre-login, refused by a server that cannot; strict, TDS 8's TLS first (SQL Server 2022 and later; on Linux, 2025 and later); off, none, the password and rows in clear. The server's certificate is checked against the system's roots or ca_file's; the check cannot be turned off. on when left out. |
| `identity_insert` | boolean |  | Write the rows' values in the tables' IDENTITY columns (SET IDENTITY_INSERT ON around each statement), as a copy of another database's keys needs; the login then needs ALTER on the tables. false when left out. |
| `password_env` | string |  | The environment variable holding username's password, read when the pipeline loads; none when left out. |
| `server_name` | string |  | The name the server's certificate must have; address's host when left out. |
| `table` | string | `"{namespace}"` | The table a record goes to: text with {namespace} (or {$namespace}, as record templates write it), the record's namespace; its parts, split at dots, are schema.table or db.schema.table (a MySQL source's shop.orders is the schema shop's table orders). The table is not made: it is the user's, with a primary key or unique index on the record's key columns. {namespace} when left out. |
| `timeout` | duration | `"60s"` | How long connecting, and each wait for the server, may take. 60s when left out or 0. |
| `transactions` | string: `source`, `batch` | `"source"` | How records are grouped in the server's transactions: source, each source transaction as one, and the records without one (a snapshot's) of a batch together; batch, a batch's records up to the last that ends a source transaction in one, and those after it, a part of one source transaction, in one held open into the next batch. Either way a source transaction is never committed in part. source when left out. |
| `upsert` | string: `merge`, `update_insert` | `"merge"` | How a row is written: merge, a MERGE ... WITH (HOLDLOCK) of the run's rows; update_insert, an UPDATE by the key and, when it found no row, an INSERT, for those who keep MERGE out of their servers. merge when left out. |
| `username` | string |  | The SQL login, which needs SELECT, INSERT, UPDATE and DELETE on the tables written (and ALTER, with identity_insert); with auth, the Windows account (kerberos, ntlm). Needed but with auth's entra. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<mssql>.params.auth`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<mssql>.params.auth -->
<a id="cfg-sync-pipelines-dead-letter-sink-mssql-params-auth"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `method` | string: `entra`, `kerberos`, `ntlm` | required | How the login is made: entra, Microsoft Entra ID (Azure SQL Database and Managed Instance), an access token (a service principal's, a managed identity's, or one given) sent in TDS's FEDAUTH, username and password_env unused; kerberos, Windows authentication with a Kerberos ticket, username the principal (user, or user@REALM), its key from password_env or keytab_file; ntlm, Windows authentication with NTLMv2, username DOMAIN\user and password_env its password, for a server outside a domain (weaker than Kerberos: the server is not authenticated). |
| `authority` | string | `"https://login.microsoftonline.com"` | With entra and a service principal, the token endpoint's origin: another cloud's (https://login.microsoftonline.us, https://login.chinacloudapi.cn). https://login.microsoftonline.com when left out. |
| `client_certificate_file` | string |  | With entra, a PEM file of the service principal's certificate and its RSA private key, which signs the client assertion in place of a secret. |
| `client_id` | string |  | With entra, the service principal's application (client) ID; with managed_identity, a user-assigned identity's client ID (the system-assigned identity when left out). |
| `client_secret_env` | string |  | With entra, the environment variable holding the service principal's client secret, read when the pipeline loads. |
| `kdc` | list of string |  | With kerberos, the realm's KDCs, as host or host:port (88), tried in turn over TCP; krb5_conf's when left out. |
| `keytab_file` | string |  | With kerberos, a keytab file holding the principal's keys (AES), in place of password_env. |
| `krb5_conf` | string | `"/etc/krb5.conf"` | With kerberos, the krb5.conf whose default_realm and realms' kdc lines are read when realm or kdc is left out. /etc/krb5.conf when left out. |
| `managed_identity` | boolean |  | With entra, the token is the host's managed identity's, from Azure's instance metadata service (or App Service's identity endpoint, when IDENTITY_ENDPOINT is set). false when left out. |
| `realm` | string |  | With kerberos, the principal's realm; username's @REALM, or krb5_conf's default_realm, when left out. |
| `spn` | string |  | With kerberos, the server's service principal name, as MSSQLSvc/host.example.com:1433; MSSQLSvc/ with address's host and port when left out (the host must then be the name the SPN was registered with, not an IP address). |
| `tenant_id` | string |  | With entra, the service principal's directory (tenant) ID or domain. |
| `token_env` | string |  | With entra, the environment variable holding an access token for https://database.windows.net/, read at each connection, for a token got elsewhere. |
| `token_file` | string |  | With entra, a file holding an access token for https://database.windows.net/, read at each connection, so that whatever renews it may replace it. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<mysql>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<mysql>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-mysql-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `username` | string | required | The user to log in as, which needs INSERT, UPDATE and DELETE on the tables written. |
| `address` | string | `"127.0.0.1:3306"` | The server's host and port: MySQL 5.7 or later, MariaDB 10.11 or later, or TiDB. 127.0.0.1:3306 when left out. |
| `ca_file` | string |  | A PEM file of the certificates the server's is checked against, in place of the system's roots, for a CA of its own; needs tls. |
| `cert_file` | string |  | A PEM file of a client certificate, and the chain after it, presented to a server that asks for one; needs tls and key_file. |
| `checkpoint` | string: `file`, `sink` | `"file"` | Where the pipeline's checkpoint is kept: file, in the pipeline's file alone, so that a crash between a commit and the file's next checkpoint writes the records after it again (to the same rows); sink, also in checkpoint_table, written in the same transaction as the records it covers and read back when the pipeline starts, in preference to the file, so that no record is written twice: exactly once, while every sink of the pipeline keeps it. file when left out. |
| `checkpoint_table` | string | `"_fit_sync_checkpoints"` | With checkpoint sink, the table the checkpoint is kept in, a row a pipeline, made when missing (which needs CREATE on it); db.table names the database too, database's otherwise. _akit_sync_checkpoints when left out. |
| `database` | string |  | The database of a table named without one. |
| `ddl` | string: `report`, `stop` | `"report"` | What a ddl record does: report, logged and not applied; stop, fails, so that on_error takes it, which with on_error stop stops the pipeline before it, for a person to change the table. report when left out. |
| `key_file` | string |  | The PEM file of cert_file's private key. |
| `max_transaction_bytes` | integer, 0 or more |  | The most bytes of values one of the server's transactions holds: past it, a transaction is committed at the next record that ends a source transaction, and a source transaction larger than this alone is committed in parts, with a warning. Against TiDB, whose transactions are bounded by txn-total-size-limit, 16 MiB when left out or 0; no bound against MySQL and MariaDB. **akit:** Against MySQL and MariaDB akit bounds a transaction too, at 256 MiB when left out or 0, where fit has no bound: the rows of a source transaction held open across batches are kept in memory to be written again on a new connection, and every buffer of akit's is bounded (rule 11). A source transaction larger than that is committed in parts, with a warning, as against TiDB; set a larger value to keep larger ones whole. |
| `password_env` | string |  | The environment variable holding username's password, read when the pipeline loads; none when left out. |
| `server_name` | string |  | The name the server's certificate must have, and the TLS server name sent; address's host when left out. |
| `server_public_key_file` | string |  | A PEM file of the server's RSA public key, with which caching_sha2_password and sha256_password send the password without TLS. Without it and without TLS, a user of those plugins logs in only through the server's cache. |
| `table` | string | `"{namespace}"` | The table a record goes to: text with {namespace} (or {$namespace}, as record templates write it), the record's namespace; db.table names the database too. The table is not made: it is the user's, with a primary or unique key on the record's key columns, which the upserts rely on. {namespace} when left out. |
| `timeout` | duration | `"60s"` | How long connecting, and each wait for the server in a statement, may take. 60s when left out or 0. |
| `tls` | boolean |  | Connect over TLS, required: a server that does not offer it is refused, never spoken to in plain text. The server's certificate is checked against the system's roots or ca_file's; the check cannot be turned off. |
| `tls_rsa` | boolean |  | Offer TLS's RSA key exchange besides the default suites, for MySQL 5.7's image, which offers no other that Go has; needs tls. false when left out. **akit:** true is refused: akio-tls has no RSA key exchange, the only one MySQL 5.7's image offers beside DHE. Connect to 5.7 without tls, the password sent with server_public_key_file's key (I181, I183). |
| `transactions` | string: `source`, `batch` | `"source"` | How records are grouped in the server's transactions: source, each source transaction as one, and the records without one (a snapshot's) of a batch together; batch, a batch's records up to the last that ends a source transaction in one, several source transactions together, and those after it, a part of one source transaction, in one held open into the next batch. Either way a source transaction is never committed in part, unless it is larger than max_transaction_bytes. source when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<redis>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<redis>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-redis-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `address` | string | `"127.0.0.1:6379"` | The server's host and port, a standalone server or a primary (not Redis Cluster). 127.0.0.1:6379 when left out. |
| `ca_file` | string |  | A PEM file of the certificates the server's is checked against, in place of the system's roots, for a CA of its own; needs tls. |
| `cert_file` | string |  | A PEM file of a client certificate, and the chain after it, presented to a server that asks for one (tls-auth-clients); needs tls and key_file. |
| `db` | integer, 0 or more |  | The database selected. 0 when left out. |
| `entry_id` | string: `auto`, `key` | `"auto"` | With mode stream, the entry's ID: auto, the server's (XADD *), so that a batch written again after a crash adds its entries again; key, the record's key (its id field, or the key itself), an ID as ms-seq as the source redis gives, so that a replay's entries, at or below the stream's last, are refused by the server and counted as written: a stream copied exactly once. auto when left out. |
| `form` | string: `fields`, `record` | `"fields"` | With mode stream, what an entry holds: fields, the row's fields (after, or before for a delete), each value as text, maps and arrays as JSON, nulls left out; record, one field, record, holding the whole record in its canonical JSON, which the source redis reads back with every type, the operation and the key. fields when left out. |
| `key` | string | `"{namespace}:{key}"` | With mode keys, the key a record is written to: text with {namespace}, the record's namespace, and {key}, its key's text, a key of several fields their values joined by ':'. A record without a key fails. {namespace}:{key} when left out. |
| `key_file` | string |  | The PEM file of cert_file's private key. |
| `max_len` | integer, 0 or more |  | With mode stream, trim each stream to about this many entries as they are added (XADD MAXLEN ~). Not trimmed when left out or 0. |
| `max_pipeline` | integer, 0 to 100000 | `1000` | The most commands sent in one round trip; a batch with more is sent in several, in order. 1000 when left out or 0. |
| `mode` | string: `stream`, `keys` | `"stream"` | How records are written: stream, each an entry added to a stream with XADD; keys, each the value of a key of its own, set, replaced or deleted. stream when left out. |
| `op_field` | string |  | With mode stream and form fields, a field set to the record's operation (insert, update, delete, message) before the row's fields, so that a delete can be told from an insert. None when left out. |
| `password_env` | string |  | The environment variable holding the password, read when the pipeline loads; no authentication when left out. |
| `protocol` | integer, 0 to 3 |  | The RESP version spoken, 2 or 3. When left out, 3 if the server knows HELLO (Redis 6 and later, Valkey), 2 otherwise. |
| `server_name` | string |  | The name the server's certificate must have, and the TLS server name sent; address's host when left out. |
| `stream` | string | `"{namespace}"` | With mode stream, the stream's key: text with {namespace}, the record's namespace, and {key}, its key's text. {namespace} when left out. |
| `timeout` | duration | `"10s"` | How long connecting, and each round trip of a batch's commands, may take. 10s when left out or 0. |
| `tls` | boolean |  | Connect over TLS, the server's certificate checked against the system's roots or ca_file's; the check cannot be turned off. |
| `ttl` | duration |  | With mode keys, how long a key written lives (SET PX, PEXPIRE). For ever when left out or 0. |
| `username` | string |  | The ACL user to authenticate as, with password_env; the default user when left out. |
| `value` | string: `json`, `record`, `hash` | `"json"` | With mode keys, what a key holds: json, the row as a plain JSON object (SET); record, the whole record in its canonical JSON (SET); hash, the row's fields as a hash (HSET), each value as text, maps and arrays as JSON, nulls left out, the key deleted and set in one MULTI so that no field of an earlier row stays. A delete deletes the key (DEL). json when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<kafka>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<kafka>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-kafka-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `brokers` | list of string | required | The bootstrap brokers, host:port each; the others are found from them. |
| `acks` | string: `all`, `leader`, `none` | `"all"` | Who acknowledges a batch: all, every in-sync replica (min.insync.replicas of them at least); leader, the partition's leader alone, so a leader lost before its followers copy the batch loses it; none, no one, the batch counted as written once sent. all when left out. |
| `ca_file` | string |  | A PEM file of the certificates the brokers' are checked against, in place of the system's roots; needs tls. |
| `cert_file` | string |  | A PEM file of a client certificate, and the chain after it, for brokers that ask for one; needs tls and key_file. |
| `client_id` | string | `"fit-sync"` | The client ID the brokers see, in their logs and quotas. fit-sync when left out. |
| `codec` | [object](#cfg-sync-pipelines-dead-letter-sink-kafka-params-codec) |  | What makes a message's value of a record: raw when left out, after's value field as it is, or the record's canonical JSON when it has none; json for the row as plain JSON (form plain) or the whole record (form record); canal_json or debezium for those formats. |
| `compression` | string: `none`, `gzip`, `snappy`, `lz4`, `zstd` | `"lz4"` | How record batches are compressed. zstd needs Kafka 2.1 or later. lz4 when left out. |
| `compression_level` | integer, 0 to 22 |  | The codec's level: gzip 1 to 9, zstd 1 to 22; the codec's default when left out or 0. |
| `create_topics` | [object](#cfg-sync-pipelines-dead-letter-sink-kafka-params-create-topics) |  | Create a topic that does not exist when a record first goes to it, with these settings; a record for a missing topic fails when left out. |
| `deletes` | string: `tombstone`, `encode` | `"tombstone"` | What a delete with a key is: tombstone, a message of the key with a null value, which a compacted topic takes as the key gone and the source kafka reads back as a delete; encode, a message of what the codec makes of it. tombstone when left out. |
| `key_file` | string |  | The PEM file of cert_file's private key. |
| `max_batch_bytes` | integer, 0 or more | `1048576` | The most bytes, keys and values before compression, of one record batch to a partition; a sink batch with more for a partition sends several, in order. Keep it below the topic's max.message.bytes. 1048576 when left out or 0. |
| `password_env` | string |  | The environment variable holding the SASL password, read when the pipeline loads. |
| `sasl` | string: `PLAIN`, `SCRAM-SHA-256`, `SCRAM-SHA-512` |  | The SASL mechanism to authenticate with, with username and password_env: PLAIN (over TLS, or the password goes in clear), SCRAM-SHA-256 or SCRAM-SHA-512. None when left out. |
| `server_name` | string |  | The name the brokers' certificates must have; each broker's host when left out. |
| `timeout` | duration | `"30s"` | How long connecting, each answer, and the retries of a leader that moved may take. 30s when left out or 0. |
| `tls` | boolean |  | Connect over TLS, the brokers' certificates checked against the system's roots or ca_file's; the check cannot be turned off. |
| `topic` | string | `"{namespace}"` | The topic a record goes to: text with {namespace}, the record's namespace (a route transform can map namespaces to topics first). A record whose topic is not a name Kafka takes fails. {namespace} when left out. |
| `username` | string |  | The SASL user. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<kafka>.params.create_topics`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<kafka>.params.create_topics -->
<a id="cfg-sync-pipelines-dead-letter-sink-kafka-params-create-topics"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `configs` | map of string |  | The topic's configs, as cleanup.policy compact or retention.ms. |
| `partitions` | integer, 0 or more |  | The topic's partitions; the brokers' num.partitions when left out or 0. |
| `replication_factor` | integer, 0 or more |  | The copies of each partition; the brokers' default.replication.factor when left out or 0. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<kafka>.params.codec`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<kafka>.params.codec -->
<a id="cfg-sync-pipelines-dead-letter-sink-kafka-params-codec"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `module` | string: `canal_json`, `csv`, `debezium`, `json`, `line`, `raw`, `ticdc_simple`, `wasm` | required | The module's name within its namespace. |
| `params` | object |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<kafka>.params.codec<line>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<kafka>.params.codec<line>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-kafka-params-codec-line-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `field` | string | `"line"` | The field of after that holds the line. line when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<kafka>.params.codec<json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<kafka>.params.codec<json>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-kafka-params-codec-json-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `form` | string: `plain`, `record` | `"plain"` | plain reads and writes a row as a plain JSON object; record reads and writes whole records in their canonical JSON, which keeps every type, the operation, key and namespace. plain when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<kafka>.params.codec<csv>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<kafka>.params.codec<csv>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-kafka-params-codec-csv-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `columns` | list of string |  | The columns' names, in order. Read, a row's values are named by them, and those past them c<n>, counting from 1; written, a record's fields of these names are written, a missing one empty. Left out, they are c1, c2 and so on read, and every field of the row written. |
| `comma` | string | `","` | The separator, one character other than a quote or a line break. A comma when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<kafka>.params.codec<raw>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<kafka>.params.codec<raw>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-kafka-params-codec-raw-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `field` | string | `"value"` | The field of after that holds the value. value when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<kafka>.params.codec<canal_json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<kafka>.params.codec<canal_json>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-kafka-params-codec-canal-json-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `time_zone` | string | `"UTC"` | The zone DATETIME and TIMESTAMP values are written in: TiCDC's changefeed's time-zone, the server's for Canal. UTC when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<kafka>.params.codec<ticdc_simple>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<kafka>.params.codec<ticdc_simple>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-kafka-params-codec-ticdc-simple-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `time_zone` | string | `"UTC"` | The zone DATETIME values are written in, the changefeed's time-zone; TIMESTAMP values carry their own. UTC when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<rabbitmq>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<rabbitmq>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-rabbitmq-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `addresses` | list of string | required | The nodes, host:port each (5672, or 5671 for TLS), tried in order until one answers. |
| `auth` | string: `PLAIN`, `EXTERNAL` | `"PLAIN"` | How to authenticate: PLAIN, with username and password_env (over TLS, or the password goes in clear); EXTERNAL, with the TLS client certificate of cert_file, as the rabbitmq_auth_mechanism_ssl plugin takes it. PLAIN when left out. |
| `ca_file` | string |  | A PEM file of the certificates the nodes' are checked against, in place of the system's roots; needs tls. |
| `cert_file` | string |  | A PEM file of a client certificate, and the chain after it, for nodes that ask for one or for EXTERNAL; needs tls and key_file. |
| `codec` | [object](#cfg-sync-pipelines-dead-letter-sink-rabbitmq-params-codec) |  | What makes a message's body of a record: raw when left out, after's value field as it is, or the record's canonical JSON when it has none; json for the row as plain JSON (form plain) or the whole record (form record). |
| `content_type` | string |  | The content_type property of every message, as application/json; none when left out. |
| `exchange` | string |  | The exchange published to, which must exist; the default exchange when left out, which routes a message to the queue its routing key names. |
| `frame_max` | integer, 0 or more | `131072` | The largest frame asked for, the broker's when lower; larger messages go in several frames. 131072 when left out or 0. |
| `heartbeat` | duration | `"30s"` | The heartbeat interval asked for, the broker's when lower: a connection silent for two of them is lost. 30s when left out or 0. |
| `key_file` | string |  | The PEM file of cert_file's private key. |
| `max_message_bytes` | integer, 0 or more | `16777216` | The largest message body published: a record that makes a larger one fails, and on_error takes it. Keep it at or below the broker's max_message_size. 16 MiB when left out or 0. |
| `password_env` | string |  | The environment variable holding the password, read when the pipeline loads. |
| `routing_key` | string | `"{namespace}"` | The routing key of a record's message: text with {namespace}, the record's namespace, and {key}, its key (a string as it is, anything else as JSON). At most 255 bytes once made. {namespace} when left out. |
| `server_name` | string |  | The name the nodes' certificates must have; each node's host when left out. |
| `timeout` | duration | `"30s"` | How long connecting, each answer of the broker, each write, the wait for a batch's confirms (from the last one), the wait while the broker blocks publishing (a memory or disk alarm), and closing may take. 30s when left out or 0. |
| `tls` | boolean |  | Connect over TLS, the nodes' certificates checked against the system's roots or ca_file's; the check cannot be turned off. |
| `transient` | boolean |  | Publish messages as transient (delivery mode 1), which a classic queue keeps in memory alone; persistent when left out. Quorum and stream queues keep every message on disk. |
| `unroutable` | string: `error`, `drop` | `"error"` | What a message the exchange routes to no queue is: error, its record fails (the message is published mandatory and returned), on_error then taking it; drop, it is dropped by the broker unseen. error when left out. |
| `username` | string |  | The user, for PLAIN. |
| `vhost` | string | `"/"` | The virtual host. / when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<rabbitmq>.params.codec`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<rabbitmq>.params.codec -->
<a id="cfg-sync-pipelines-dead-letter-sink-rabbitmq-params-codec"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `module` | string: `canal_json`, `csv`, `debezium`, `json`, `line`, `raw`, `ticdc_simple`, `wasm` | required | The module's name within its namespace. |
| `params` | object |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<rabbitmq>.params.codec<line>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<rabbitmq>.params.codec<line>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-rabbitmq-params-codec-line-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `field` | string | `"line"` | The field of after that holds the line. line when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<rabbitmq>.params.codec<json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<rabbitmq>.params.codec<json>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-rabbitmq-params-codec-json-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `form` | string: `plain`, `record` | `"plain"` | plain reads and writes a row as a plain JSON object; record reads and writes whole records in their canonical JSON, which keeps every type, the operation, key and namespace. plain when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<rabbitmq>.params.codec<csv>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<rabbitmq>.params.codec<csv>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-rabbitmq-params-codec-csv-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `columns` | list of string |  | The columns' names, in order. Read, a row's values are named by them, and those past them c<n>, counting from 1; written, a record's fields of these names are written, a missing one empty. Left out, they are c1, c2 and so on read, and every field of the row written. |
| `comma` | string | `","` | The separator, one character other than a quote or a line break. A comma when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<rabbitmq>.params.codec<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<rabbitmq>.params.codec<wasm>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-rabbitmq-params-codec-wasm-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `path` | string | required | The plugin: a WebAssembly module, a WASI reactor, that exports akit_sync_decode, akit_sync_encode, or both; fit's package plugin/wasm/guest, its names renamed, builds one from Go with GOOS=wasip1 GOARCH=wasm go build -buildmode=c-shared. |
| `config` | string |  | A string the plugin reads, for settings of its own. |
| `max_memory_bytes` | integer, 0 or more | `134217728` | The most memory the plugin's instance may have. 128 MiB when left out or 0. |
| `max_output_bytes` | integer, 0 or more | `16777216` | The most bytes, of records or of encoded data, a call may hand back. 16 MiB when left out or 0. |
| `timeout` | duration | `"1s"` | How long a call may run; past it the call is stopped and fails. 1s when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<rabbitmq>.params.codec<raw>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<rabbitmq>.params.codec<raw>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-rabbitmq-params-codec-raw-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `field` | string | `"value"` | The field of after that holds the value. value when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<rabbitmq>.params.codec<canal_json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<rabbitmq>.params.codec<canal_json>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-rabbitmq-params-codec-canal-json-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `time_zone` | string | `"UTC"` | The zone DATETIME and TIMESTAMP values are written in: TiCDC's changefeed's time-zone, the server's for Canal. UTC when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<rabbitmq>.params.codec<ticdc_simple>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<rabbitmq>.params.codec<ticdc_simple>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-rabbitmq-params-codec-ticdc-simple-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `time_zone` | string | `"UTC"` | The zone DATETIME values are written in, the changefeed's time-zone; TIMESTAMP values carry their own. UTC when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<kafka>.params.codec<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<kafka>.params.codec<wasm>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-kafka-params-codec-wasm-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `path` | string | required | The plugin: a WebAssembly module, a WASI reactor, that exports akit_sync_decode, akit_sync_encode, or both; fit's package plugin/wasm/guest, its names renamed, builds one from Go with GOOS=wasip1 GOARCH=wasm go build -buildmode=c-shared. |
| `config` | string |  | A string the plugin reads, for settings of its own. |
| `max_memory_bytes` | integer, 0 or more | `134217728` | The most memory the plugin's instance may have. 128 MiB when left out or 0. |
| `max_output_bytes` | integer, 0 or more | `16777216` | The most bytes, of records or of encoded data, a call may hand back. 16 MiB when left out or 0. |
| `timeout` | duration | `"1s"` | How long a call may run; past it the call is stopped and fails. 1s when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<mqtt>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<mqtt>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-mqtt-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `servers` | list of string | required | The brokers, host:port each (1883, or 8883 with tls), tried in turn until one takes the connection. |
| `auth_method` | string: `SCRAM-SHA-1`, `SCRAM-SHA-256`, `SCRAM-SHA-512` |  | In version 5, authenticate by enhanced authentication (AUTH) with this SCRAM method, of username and password_env's password, rather than with the password in CONNECT: the password does not cross the wire, and akit checks the broker knows it. EMQX 5's SCRAM authenticator takes SCRAM-SHA-256 and SCRAM-SHA-512. The password in CONNECT when left out. |
| `ca_file` | string |  | A PEM file of the certificates the brokers' are checked against, in place of the system's roots; needs tls. |
| `cert_file` | string |  | A PEM file of a client certificate, and the chain after it, for brokers that ask for one; needs tls and key_file. |
| `client_id` | string |  | The client ID, in a clean session of its own; fit-sync- and random letters when left out. |
| `codec` | [object](#cfg-sync-pipelines-dead-letter-sink-mqtt-params-codec) |  | What makes a message's payload of a record, as json for a JSON object. When left out, after's (or before's) payload field, its bytes or text as they are, or the record's canonical JSON when it has none; and, in version 5, the field content_type, and the map user_properties, become the message's properties, so that the source mqtt's records are published as they were read. |
| `content_type` | string |  | In version 5, the messages' content type, as application/json. |
| `keep_alive` | duration | `"60s"` | The keep-alive told to the broker: akit pings it every half of it, and takes a ping not answered within it as the connection lost. At most 65535s; a broker of version 5 may set its own. 60s when left out or 0. |
| `key_file` | string |  | The PEM file of cert_file's private key. |
| `max_inflight` | integer, 0 to 65535 | `64` | The most messages of QoS 1 and 2 published and not yet acknowledged; lowered to the broker's receive maximum in version 5. 64 when left out or 0. |
| `max_packet_size` | integer, 0 to 268435455 | `1048576` | The most bytes of a packet akit takes from the broker. A message larger than the broker takes (its Maximum Packet Size, in version 5) fails, at once. 1048576 when left out or 0. |
| `message_expiry` | duration |  | In version 5, how long the broker keeps a message for a subscriber not connected, rounded up to seconds. None when left out. |
| `password_env` | string |  | The environment variable holding the password sent in CONNECT, read when the pipeline loads. |
| `qos` | integer, 0 to 2 | `1` | The QoS messages are published at: 0, sent and not acknowledged, so a message the connection loses is lost; 1, acknowledged (PUBACK); 2, acknowledged once handed on (PUBCOMP). 1 when left out. |
| `retain` | boolean |  | Publish retained messages: the broker keeps each topic's last, for clients that subscribe later, and a delete clears it. |
| `server_name` | string |  | The name the brokers' certificates must have; each broker's host when left out. |
| `timeout` | duration | `"30s"` | How long connecting, the broker's answer to CONNECT, and each write may take. 30s when left out or 0. |
| `tls` | boolean |  | Connect over TLS, the brokers' certificates checked against the system's roots or ca_file's; the check cannot be turned off. |
| `topic` | string | `"{namespace}"` | The topic a record goes to: text with {namespace}, the record's namespace, and {key}, its key's text (a route transform can map namespaces first). A record whose topic is empty or holds + or # fails. {namespace} when left out. |
| `user_properties` | map of string |  | In version 5, user properties every message carries, in the order of their names. |
| `username` | string |  | The user name sent in CONNECT. |
| `version` | string: `3.1.1`, `5` | `"5"` | The MQTT version spoken: 3.1.1 or 5. 5 when left out. |
| `will` | [object](#cfg-sync-pipelines-dead-letter-sink-mqtt-params-will) |  | A will message the broker publishes once the sink's connection ends other than by akit closing it: lost, or kept alive in vain. None when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<mqtt>.params.will`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<mqtt>.params.will -->
<a id="cfg-sync-pipelines-dead-letter-sink-mqtt-params-will"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `topic` | string | required | The will's topic: a topic name, without + or #. |
| `content_type` | string |  | In version 5, the will's content type, as text/plain. |
| `delay` | duration |  | In version 5, how long the broker waits, once the connection is lost, before it publishes the will, rounded up to seconds: nothing is published if akit is back within it. The broker publishes it sooner when the session ends first: at once for the sink, whose session ends with its connection. At once when left out. |
| `message_expiry` | duration |  | In version 5, how long the broker keeps the will for a subscriber not connected, rounded up to seconds. None when left out. |
| `payload` | string |  | The will's payload, as text. Empty when left out. |
| `qos` | integer, 0 to 2 |  | The will's QoS: 0, 1 or 2. 0 when left out. |
| `retain` | boolean |  | Publish the will retained: the broker keeps it for clients that subscribe later, until a message to the topic replaces it. |
| `user_properties` | map of string |  | In version 5, user properties the will carries, in the order of their names. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<mqtt>.params.codec`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<mqtt>.params.codec -->
<a id="cfg-sync-pipelines-dead-letter-sink-mqtt-params-codec"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `module` | string: `canal_json`, `csv`, `debezium`, `json`, `line`, `raw`, `ticdc_simple`, `wasm` | required | The module's name within its namespace. |
| `params` | object |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<mqtt>.params.codec<line>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<mqtt>.params.codec<line>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-mqtt-params-codec-line-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `field` | string | `"line"` | The field of after that holds the line. line when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<mqtt>.params.codec<json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<mqtt>.params.codec<json>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-mqtt-params-codec-json-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `form` | string: `plain`, `record` | `"plain"` | plain reads and writes a row as a plain JSON object; record reads and writes whole records in their canonical JSON, which keeps every type, the operation, key and namespace. plain when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<mqtt>.params.codec<csv>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<mqtt>.params.codec<csv>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-mqtt-params-codec-csv-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `columns` | list of string |  | The columns' names, in order. Read, a row's values are named by them, and those past them c<n>, counting from 1; written, a record's fields of these names are written, a missing one empty. Left out, they are c1, c2 and so on read, and every field of the row written. |
| `comma` | string | `","` | The separator, one character other than a quote or a line break. A comma when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<mqtt>.params.codec<raw>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<mqtt>.params.codec<raw>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-mqtt-params-codec-raw-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `field` | string | `"value"` | The field of after that holds the value. value when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<mqtt>.params.codec<canal_json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<mqtt>.params.codec<canal_json>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-mqtt-params-codec-canal-json-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `time_zone` | string | `"UTC"` | The zone DATETIME and TIMESTAMP values are written in: TiCDC's changefeed's time-zone, the server's for Canal. UTC when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<mqtt>.params.codec<ticdc_simple>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<mqtt>.params.codec<ticdc_simple>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-mqtt-params-codec-ticdc-simple-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `time_zone` | string | `"UTC"` | The zone DATETIME values are written in, the changefeed's time-zone; TIMESTAMP values carry their own. UTC when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<mqtt>.params.codec<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<mqtt>.params.codec<wasm>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-mqtt-params-codec-wasm-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `path` | string | required | The plugin: a WebAssembly module, a WASI reactor, that exports akit_sync_decode, akit_sync_encode, or both; fit's package plugin/wasm/guest, its names renamed, builds one from Go with GOOS=wasip1 GOARCH=wasm go build -buildmode=c-shared. |
| `config` | string |  | A string the plugin reads, for settings of its own. |
| `max_memory_bytes` | integer, 0 or more | `134217728` | The most memory the plugin's instance may have. 128 MiB when left out or 0. |
| `max_output_bytes` | integer, 0 or more | `16777216` | The most bytes, of records or of encoded data, a call may hand back. 16 MiB when left out or 0. |
| `timeout` | duration | `"1s"` | How long a call may run; past it the call is stopped and fails. 1s when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<pulsar>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<pulsar>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-pulsar-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `url` | string | required | The service URL: pulsar://host:6650, or pulsar+ssl://host:6651 for TLS, the broker's certificate checked against the system's roots or ca_file's (the check cannot be turned off); several hosts separated by commas are tried in order. |
| `ca_file` | string |  | A PEM file of the certificates the brokers' are checked against, in place of the system's roots; needs a pulsar+ssl:// url. |
| `cert_file` | string |  | A PEM file of a client certificate, and the chain after it, for brokers that ask for one; needs key_file. |
| `codec` | [object](#cfg-sync-pipelines-dead-letter-sink-pulsar-params-codec) |  | What makes a message's value of a record: raw when left out, after's value field as it is, or the record's canonical JSON when it has none; json for the row as plain JSON (form plain) or the whole record (form record). |
| `compression` | string: `none`, `lz4`, `zlib`, `zstd`, `snappy` | `"lz4"` | How batches are compressed. lz4 when left out. |
| `dedup` | string: `read_back`, `off` | `"read_back"` | How a batch written again is kept from being stored twice: read_back, the last 64 entries (Pulsar batches) of each partition read back when the producer is made (which needs the permission to consume the topic), and the records of a batch whose fit-id it, or a message stored since, has dropped; off, nothing, every record sent, so a batch written again after a crash is stored again. read_back when left out. |
| `deletes` | string: `tombstone`, `encode` | `"tombstone"` | What a delete with a key is: tombstone, a message of the key with a null value, which topic compaction takes as the key gone and the source pulsar reads back as a delete; encode, a message of what the codec makes of it. tombstone when left out. |
| `key_file` | string |  | The PEM file of cert_file's private key. |
| `max_batch_bytes` | integer, 0 or more | `1048576` | The most bytes, keys and values before compression, of one Pulsar batch; a sink batch with more for a partition sends several, in order. Keep it below the brokers' maxMessageSize (5 MiB by default). 1048576 when left out or 0. |
| `max_batch_messages` | integer, 0 or more | `1000` | The most messages of one Pulsar batch. 1000 when left out or 0. |
| `producer_name` | string | `"fit-sync"` | The producers' name, the same for every partition: the brokers deduplicate by it, so it must stay the same across restarts, and differ between two sinks writing one topic (the broker refuses a second producer of a name). fit-sync when left out. |
| `server_name` | string |  | The name the brokers' certificates must have; each broker's host when left out. |
| `timeout` | duration | `"30s"` | How long connecting and each answer, the broker's receipt of a batch among them, may take. 30s when left out or 0. |
| `token_env` | string |  | The environment variable holding a token (a JWT) to authenticate with, read when the pipeline loads; no authentication when left out. |
| `topic` | string | `"{namespace}"` | The topic a record goes to: text with {namespace}, the record's namespace (a route transform can map namespaces to topics first), a name (public/default's), tenant/namespace/name or persistent://tenant/namespace/name. A record whose topic is not a name Pulsar takes fails. The topic is not made by the sink, unless the brokers make topics when first used. {namespace} when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<pulsar>.params.codec`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<pulsar>.params.codec -->
<a id="cfg-sync-pipelines-dead-letter-sink-pulsar-params-codec"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `module` | string: `canal_json`, `csv`, `debezium`, `json`, `line`, `raw`, `ticdc_simple`, `wasm` | required | The module's name within its namespace. |
| `params` | object |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<pulsar>.params.codec<line>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<pulsar>.params.codec<line>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-pulsar-params-codec-line-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `field` | string | `"line"` | The field of after that holds the line. line when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<pulsar>.params.codec<json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<pulsar>.params.codec<json>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-pulsar-params-codec-json-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `form` | string: `plain`, `record` | `"plain"` | plain reads and writes a row as a plain JSON object; record reads and writes whole records in their canonical JSON, which keeps every type, the operation, key and namespace. plain when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<pulsar>.params.codec<csv>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<pulsar>.params.codec<csv>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-pulsar-params-codec-csv-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `columns` | list of string |  | The columns' names, in order. Read, a row's values are named by them, and those past them c<n>, counting from 1; written, a record's fields of these names are written, a missing one empty. Left out, they are c1, c2 and so on read, and every field of the row written. |
| `comma` | string | `","` | The separator, one character other than a quote or a line break. A comma when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<pulsar>.params.codec<raw>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<pulsar>.params.codec<raw>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-pulsar-params-codec-raw-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `field` | string | `"value"` | The field of after that holds the value. value when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<pulsar>.params.codec<canal_json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<pulsar>.params.codec<canal_json>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-pulsar-params-codec-canal-json-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `time_zone` | string | `"UTC"` | The zone DATETIME and TIMESTAMP values are written in: TiCDC's changefeed's time-zone, the server's for Canal. UTC when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<pulsar>.params.codec<ticdc_simple>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<pulsar>.params.codec<ticdc_simple>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-pulsar-params-codec-ticdc-simple-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `time_zone` | string | `"UTC"` | The zone DATETIME values are written in, the changefeed's time-zone; TIMESTAMP values carry their own. UTC when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<pulsar>.params.codec<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<pulsar>.params.codec<wasm>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-pulsar-params-codec-wasm-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `path` | string | required | The plugin: a WebAssembly module, a WASI reactor, that exports akit_sync_decode, akit_sync_encode, or both; fit's package plugin/wasm/guest, its names renamed, builds one from Go with GOOS=wasip1 GOARCH=wasm go build -buildmode=c-shared. |
| `config` | string |  | A string the plugin reads, for settings of its own. |
| `max_memory_bytes` | integer, 0 or more | `134217728` | The most memory the plugin's instance may have. 128 MiB when left out or 0. |
| `max_output_bytes` | integer, 0 or more | `16777216` | The most bytes, of records or of encoded data, a call may hand back. 16 MiB when left out or 0. |
| `timeout` | duration | `"1s"` | How long a call may run; past it the call is stopped and fails. 1s when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<clickhouse>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<clickhouse>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-clickhouse-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `urls` | list of string | required | The server's HTTP interface, as http://ch1:8123 or https://ch1:8443, each a server of the cluster or a load balancer: the one that answered last is used, and the next in turn when it fails to (a connection's error, a timeout, a 502, 503 or 504). akio's client does not follow redirects. |
| `ca_file` | string |  | A PEM file of the certificates the server's is checked against, in place of the system's roots, for a CA of its own. The check cannot be turned off. |
| `cert_file` | string |  | A PEM file of a client certificate, and the chain after it, presented to a server that asks for one; needs key_file. |
| `database` | string |  | The database of a table named without one; the user's default when left out. |
| `deleted_column` | string | `"_deleted"` | The UInt8 column set to 1 for a delete and 0 otherwise, a ReplacingMergeTree's is_deleted. _deleted when left out. |
| `deletes` | string: `flag`, `delete`, `ignore` | `"flag"` | How deletes are written: flag, as a row with the deleted column set to 1; delete, as a lightweight DELETE of the key's rows, run in order between the inserts, which are then not deduplicated (a DELETE written again would remove a row a deduplicated insert would not bring back), so a replay stores rows again and the table is best a ReplacingMergeTree; ignore, not at all. flag when left out. |
| `key_file` | string |  | The PEM file of cert_file's private key. |
| `max_request_bytes` | integer, 0 or more | `8388608` | The most bytes of one INSERT's rows; a batch larger is sent in several, in order, each with a token of its own, and a row larger fails its record. 8 MiB when left out or 0. |
| `password_env` | string |  | The environment variable holding username's password, read when the pipeline loads; none when left out. |
| `plain` | boolean |  | Write rows as they are, without the version and deleted columns, as for a log's MergeTree; deletes must then be delete or ignore. false when left out. |
| `server_name` | string |  | The name the server's certificate must have, and the TLS server name sent; each URL's host when left out. |
| `settings` | map of string |  | ClickHouse settings sent with every query, the name to the value, as {"async_insert": "1"}; they cannot be query, database, insert_deduplication_token, insert_deduplicate or a param_. |
| `table` | string | `"{namespace}"` | The table a record goes to: text with {namespace} (or {$namespace}, as record templates write it), the record's namespace; db.table names the database too. The table is not made: it is the user's, a ReplacingMergeTree(_version, _deleted) ordered by the key for updates and deletes, with non_replicated_deduplication_window set unless it is replicated, so that the deduplication token works. {namespace} when left out. |
| `timeout` | duration | `"60s"` | How long one request may take, from connecting to the end of its answer. 60s when left out or 0. |
| `username` | string |  | The user, sent with basic authentication; the server's default user when left out. |
| `version_column` | string | `"_version"` | The UInt64 column each row's version goes in, which a ReplacingMergeTree keeps the greatest of: the record's commit time in Unix nanoseconds, 0 when it has none (a snapshot's rows, which any change then outranks), or version_field's value. _version when left out. |
| `version_field` | string |  | A field of the row (an int, a uint, or a time, in Unix nanoseconds) whose value is the version, for a source whose commit times can tie for one key, as a binlog's seconds; a record without it fails. The commit time when left out, or, when the source gives none, 0: a snapshot's rows never outrank a change, and rows of one version are kept as the last written. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<influxdb>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<influxdb>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-influxdb-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `url` | string | required | The server's HTTP endpoint, as http://influxdb:8086 (InfluxDB 2), http://influxdb3:8181 (InfluxDB 3). akio's client does not follow redirects. |
| `api` | string: `v2`, `v3`, `v1` | `"v2"` | The write API: v2, /api/v2/write with org and bucket (InfluxDB 2, and 3's compatibility); v3, /api/v3/write_lp with database (InfluxDB 3); v1, /write with database and retention_policy (InfluxDB 1, and 2's compatibility). v2 when left out. |
| `bucket` | string |  | The bucket api v2 writes to; required with it. |
| `ca_file` | string |  | A PEM file of the certificates the server's is checked against, in place of the system's roots. The check cannot be turned off. |
| `cert_file` | string |  | A PEM file of a client certificate, and the chain after it, presented to a server that asks for one; needs key_file. |
| `database` | string |  | The database api v3 and v1 write to; required with them. |
| `deletes` | string: `skip`, `fail` | `"skip"` | What a delete does: skip leaves it out, counted as written (the line protocol has no deletes); fail fails it, which on_error takes. skip when left out. |
| `fields` | list of string |  | The row's fields written as the point's fields; every field of the row but the tags and time_field when left out. Ints, uints, floats, decimals (as floats) and bools are written as such, any other value as a string of its text (bytes in base64, maps and arrays as JSON). Null fields are left out; a point with no field fails its record. |
| `gzip` | boolean | `true` | Send requests gzipped. On when left out. |
| `key_file` | string |  | The PEM file of cert_file's private key. |
| `max_request_bytes` | integer, 0 or more | `4194304` | The most bytes of points, before gzip, one request carries; a batch larger is sent in several, in order, and a point larger fails its record. 4 MiB when left out or 0. |
| `measurement` | string | `"{namespace}"` | The measurement a record's point goes to: text with placeholders, {namespace} (or {$namespace}, as record templates write it) the record's namespace and {name} the row's field name (which the point still has as a field or tag); {{ is a brace. {namespace} when left out. |
| `org` | string |  | The organization of api v2, its name or ID. |
| `password_env` | string |  | The environment variable holding username's password, read when the pipeline loads. |
| `precision` | string: `ns`, `us`, `ms`, `s` | `"ns"` | The precision of the points' times, which are cut to it: ns, us, ms or s. Two records of a series within one unit are one point. ns when left out. |
| `retention_policy` | string |  | api v1's retention policy; the database's default when left out. |
| `server_name` | string |  | The name the server's certificate must have, and the TLS server name sent; the URL's host when left out. |
| `tags` | list of string |  | The row's fields that are the point's tags, as text; a field missing, null or empty is left out of them. Tags and the measurement are the series, which with the time is the point: keep them to fields that do not change, or bounded ones. None when left out. |
| `time_field` | string |  | The row's field the point's time is read from: a time, a date, an int of Unix nanoseconds, or a string in RFC 3339. The record's commit time when left out, or the time it is written when the source gives none, which a replay does not repeat. |
| `timeout` | duration | `"30s"` | How long one request may take, from connecting to the end of its answer. 30s when left out or 0. |
| `token_env` | string |  | The environment variable holding an API token, read when the pipeline loads: sent as Authorization: Token (v2, v1) or Bearer (v3). Not with username. |
| `username` | string |  | The user of api v1's basic authentication, with password_env. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<tdengine>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<tdengine>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-tdengine-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `database` | string | required | The database written to, which must exist; its precision must be precision's. |
| `password_env` | string | required | The environment variable holding username's password, read when the pipeline loads. |
| `url` | string | required | taosAdapter's HTTP endpoint, as http://tdengine:6041. akio's client does not follow redirects. |
| `username` | string | required | The user, as root. |
| `ca_file` | string |  | A PEM file of the certificates the server's is checked against, in place of the system's roots. The check cannot be turned off. |
| `cert_file` | string |  | A PEM file of a client certificate, and the chain after it, presented to a server that asks for one; needs key_file. |
| `deletes` | string: `skip`, `fail` | `"skip"` | What a delete does: skip leaves it out, counted as written; fail fails it, which on_error takes. skip when left out. |
| `fields` | list of string |  | The row's fields written as columns; every field of the row but the tags and time_field when left out. Null fields are left out. In mode schemaless ints are BIGINT, uints BIGINT UNSIGNED, floats and decimals DOUBLE, bools BOOL, and any other value a VARCHAR of its text (bytes in base64, maps and arrays as JSON). |
| `key_file` | string |  | The PEM file of cert_file's private key. |
| `max_request_bytes` | integer, 0 or more | `1048576` | The most bytes of one request: lines, or an INSERT, which TDengine's maxSQLLength bounds (1 MiB by default); a batch larger is sent in several, in order, and a row larger fails its record. 1 MiB when left out or 0. |
| `measurement` | string | `"{namespace}"` | The super table a record's row goes to: text with placeholders, {namespace} (or {$namespace}, as record templates write it) the record's namespace and {name} the row's field name; {{ is a brace. {namespace} when left out. |
| `mode` | string: `schemaless`, `sql` | `"schemaless"` | How rows are written: schemaless, as InfluxDB's line protocol, TDengine making the super tables, subtables and columns as they are first written (tags as NCHAR, ints as BIGINT, floats as DOUBLE, strings as VARCHAR; the timestamp column _ts); sql, as INSERT ... USING the super table TAGS (...) VALUES (...) into the subtable subtable names, made at its first row, the super table yours. schemaless when left out. |
| `precision` | string: `ns`, `us`, `ms` | `"ms"` | The database's precision, which timestamps are cut to: ns, us or ms. Two records of a subtable within one unit are one row. ms, TDengine's default, when left out. |
| `server_name` | string |  | The name the server's certificate must have, and the TLS server name sent; the URL's host when left out. |
| `subtable` | string |  | mode sql's subtable a record's row goes to: a template as measurement's, as d_{device}. When left out, t_ and the MD5, in hex, of the super table and the tags' names and values, so that a series keeps its subtable. |
| `tags` | list of string |  | The row's fields that are the subtable's tags. In mode schemaless a field missing, null or empty is left out of them; in mode sql it is NULL. Tags are fixed when a subtable is made. None when left out. |
| `time_column` | string | `"ts"` | mode sql's timestamp column, the super table's first. ts when left out. |
| `time_field` | string |  | The row's field the row's timestamp is read from: a time, a date, an int of Unix nanoseconds, or a string in RFC 3339. The record's commit time when left out, or the time it is written when the source gives none, which a replay does not repeat. |
| `timeout` | duration | `"30s"` | How long one request may take, from connecting to the end of its answer. 30s when left out or 0. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<s3>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<s3>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-s3-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `bucket` | string | required | The bucket. It is not made: it is the user's. |
| `access_key_id` | string |  | The access key's ID, sent in each request's signature; with secret_access_key_env. Requests are not signed when both are left out, for a public bucket. |
| `addressing` | string: `path`, `virtual` |  | How the bucket is named in a request: path, as https://endpoint/bucket/key, which every compatible takes; virtual, as https://bucket.endpoint/key, as AWS prefers. virtual when endpoint is left out (AWS), path otherwise. |
| `ca_file` | string |  | A PEM file of the certificates the server's is checked against, in place of the system's roots, for a CA of its own. The check cannot be turned off. |
| `codec` | [object](#cfg-sync-pipelines-dead-letter-sink-s3-params-codec) |  | What makes a line of a record: line when left out, which writes after's line field, or the record's canonical JSON when it has none; json writes it as JSON, csv as comma-separated values. |
| `endpoint` | string |  | The server, as https://minio.internal:9000 or https://s3.eu-west-1.amazonaws.com, with no path: an S3 compatible's address, or AWS's endpoint of region. https://s3.<region>.amazonaws.com when left out. |
| `gzip` | boolean |  | Gzip each object, its key ending in .gz through {ext}, with Content-Type application/gzip. false when left out. |
| `key` | string | `"{namespace}/{date}/{timestamp}-{position}{ext}"` | The objects' keys: text with placeholders, of the object's first record: {namespace} (a leading / dropped), {date} as 2006-01-02, {yyyy}, {mm}, {dd}, {hh}, {timestamp} as 20060102T150405.000000000Z, all from its commit time in UTC (or the time of the write, when it has none), {position}, 20 hex digits from its origin (a Kafka offset, a Pulsar message ID, a CDC transaction and place) or, without one, its position, and {ext}, the codec's extension (.txt for line, .jsonl for json, .csv for csv) and .gz when gzipped. It must have {position}, so that two objects do not have one name. {namespace}/{date}/{timestamp}-{position}{ext} when left out. |
| `max_object_bytes` | integer, 0 to 5368709120 | `67108864` | The most bytes of lines (before gzip) in one object: a batch larger is written as several, in order. A record larger is an object of its own. 64 MiB when left out or 0. |
| `region` | string | `"us-east-1"` | The region requests are signed for: the bucket's on AWS, and what the server is set to elsewhere (MinIO's and most compatibles' us-east-1, R2's auto). us-east-1 when left out. |
| `secret_access_key_env` | string |  | The environment variable holding access_key_id's secret, read when the pipeline loads. |
| `server_name` | string |  | The name the server's certificate must have, and the TLS server name sent; the endpoint's host when left out. |
| `session_token_env` | string |  | The environment variable holding a session token, for temporary credentials, sent as x-amz-security-token; none when left out. Temporary credentials are read once: they are not renewed while the pipeline runs. |
| `timeout` | duration | `"60s"` | How long one request may take, from connecting to the end of its answer. 60s when left out or 0. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<s3>.params.codec`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<s3>.params.codec -->
<a id="cfg-sync-pipelines-dead-letter-sink-s3-params-codec"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `module` | string: `canal_json`, `csv`, `debezium`, `json`, `line`, `raw`, `ticdc_simple`, `wasm` | required | The module's name within its namespace. |
| `params` | object |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<s3>.params.codec<line>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<s3>.params.codec<line>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-s3-params-codec-line-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `field` | string | `"line"` | The field of after that holds the line. line when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<s3>.params.codec<json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<s3>.params.codec<json>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-s3-params-codec-json-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `form` | string: `plain`, `record` | `"plain"` | plain reads and writes a row as a plain JSON object; record reads and writes whole records in their canonical JSON, which keeps every type, the operation, key and namespace. plain when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<s3>.params.codec<csv>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<s3>.params.codec<csv>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-s3-params-codec-csv-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `columns` | list of string |  | The columns' names, in order. Read, a row's values are named by them, and those past them c<n>, counting from 1; written, a record's fields of these names are written, a missing one empty. Left out, they are c1, c2 and so on read, and every field of the row written. |
| `comma` | string | `","` | The separator, one character other than a quote or a line break. A comma when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<s3>.params.codec<raw>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<s3>.params.codec<raw>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-s3-params-codec-raw-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `field` | string | `"value"` | The field of after that holds the value. value when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<s3>.params.codec<canal_json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<s3>.params.codec<canal_json>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-s3-params-codec-canal-json-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `time_zone` | string | `"UTC"` | The zone DATETIME and TIMESTAMP values are written in: TiCDC's changefeed's time-zone, the server's for Canal. UTC when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<s3>.params.codec<ticdc_simple>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<s3>.params.codec<ticdc_simple>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-s3-params-codec-ticdc-simple-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `time_zone` | string | `"UTC"` | The zone DATETIME values are written in, the changefeed's time-zone; TIMESTAMP values carry their own. UTC when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<s3>.params.codec<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<s3>.params.codec<wasm>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-s3-params-codec-wasm-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `path` | string | required | The plugin: a WebAssembly module, a WASI reactor, that exports akit_sync_decode, akit_sync_encode, or both; fit's package plugin/wasm/guest, its names renamed, builds one from Go with GOOS=wasip1 GOARCH=wasm go build -buildmode=c-shared. |
| `config` | string |  | A string the plugin reads, for settings of its own. |
| `max_memory_bytes` | integer, 0 or more | `134217728` | The most memory the plugin's instance may have. 128 MiB when left out or 0. |
| `max_output_bytes` | integer, 0 or more | `16777216` | The most bytes, of records or of encoded data, a call may hand back. 16 MiB when left out or 0. |
| `timeout` | duration | `"1s"` | How long a call may run; past it the call is stopped and fails. 1s when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<doris>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<doris>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-doris-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `urls` | list of string | required | The frontends' HTTP addresses (their http_port), as http://fe1:8030, or backends' (http://be1:8040) to load into directly: the one that answered last is used, and the next in turn when one fails to (a connection's error, a timeout, a 502, 503 or 504). A frontend's redirect to a backend is followed, with the credentials, but not from https to http; the backend's address must be one akit reaches. |
| `username` | string | required | The user to load as, which needs LOAD on the tables (INSERT on StarRocks), sent with basic authentication. |
| `ca_file` | string |  | A PEM file of the certificates the server's is checked against over https, in place of the system's roots, for a CA of its own. The check cannot be turned off. |
| `cert_file` | string |  | A PEM file of a client certificate, and the chain after it, presented to a server that asks for one; needs key_file. |
| `database` | string |  | The database of a table named without one. Needed unless every table is named as db.table. |
| `deletes` | string: `sign`, `ignore` | `"sign"` | How deletes are written: sign, as the row before (or the key, when the source has no row before) with the flavor's delete column set to 1, which a table of the unique or primary key model takes as deleting the key; ignore, not at all, for a table of another model. A run without deletes sends no delete column. sign when left out. |
| `flavor` | string: `doris`, `starrocks` | `"doris"` | The system loaded into: doris, whose deletes set __DORIS_DELETE_SIGN__ and whose partial updates are partial_columns; starrocks, whose deletes set __op and whose partial updates are partial_update. doris when left out. |
| `format` | string: `json`, `csv` | `"json"` | How rows are sent: json, a JSON object of each row's columns; csv, comma-separated values, quoted with escapes, null as \N (Doris 2.0 and StarRocks 3.0 or later). Either way the load names its columns, the union of the run's rows', so a row without a column of the union loads it null. json when left out. |
| `key_file` | string |  | The PEM file of cert_file's private key. |
| `label_prefix` | string | `"fit"` | The start of each load's label, letters, digits, _ and -, before a hash of the table, the run's positions and the lineage of the pipeline's checkpoint, which a reset changes, so that records a reset reads again are loaded again; pipelines loading the same database need prefixes of their own only when their sources' positions could match. fit when left out. **akit:** akit's checkpoints have no lineage yet (fit's I187): the label hashes the database, the table and the run's origins or positions alone, as fit's labels of a checkpoint saved before lineages do, so that a pipeline moved between fit and akit keeps its labels. After a reset, or a table made again within Doris's `label_keep_max_second`, change `label_prefix`, or the records read again are refused as already loaded. |
| `max_request_bytes` | integer, 0 or more | `16777216` | The most bytes of one load's rows; a batch larger is loaded in several, in order, each with a label of its own, and a row larger fails its record. 16 MiB when left out or 0. |
| `partial_columns` | boolean |  | Update only the columns a run's rows have, keeping the others as they are, rather than replacing the row: Doris's partial_columns, StarRocks's partial_update. Needs a unique key table with merge on write, or a primary key table. false when left out. |
| `password_env` | string |  | The environment variable holding username's password, read when the pipeline loads; none when left out. |
| `properties` | map of string |  | Stream Load's other headers, sent with every load, as {"max_filter_ratio": "0.1", "strict_mode": "true", "timeout": "600"}; they cannot be the ones the sink sets: label, format, columns, the JSON and CSV ones, partial_columns, partial_update, hidden_columns, merge_type, delete, jsonpaths, Expect. |
| `server_name` | string |  | The name the server's certificate must have, and the TLS server name sent; each URL's host when left out. |
| `table` | string | `"{namespace}"` | The table a record goes to: text with {namespace} (or {$namespace}, as record templates write it), the record's namespace; db.table names the database too. The table is not made: it is the user's, of the unique key model (merge on write) on Doris or the primary key model on StarRocks for updates and deletes. {namespace} when left out. |
| `time_zone` | string |  | The zone times are written in, as DATETIME text: UTC when left out, local, or an IANA name such as Asia/Shanghai. |
| `timeout` | duration | `"60s"` | How long one load may take, from connecting to the end of its answer. 60s when left out or 0. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<loki>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<loki>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-loki-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `urls` | list of string | required | Loki's HTTP address, as http://loki:3100, or a gateway's with the path before /loki (https://logs.example.com/tenant-a): /loki/api/v1/push goes after it. The one that answered last is used, and the next in turn when one fails to (a connection's error, a timeout, a 502, 503 or 504). |
| `bearer_token_env` | string |  | The environment variable holding a token sent as Authorization: Bearer, in place of username. |
| `ca_file` | string |  | A PEM file of the certificates the server's is checked against over https, in place of the system's roots, for a CA of its own. The check cannot be turned off. |
| `cert_file` | string |  | A PEM file of a client certificate, and the chain after it, presented to a server that asks for one; needs key_file. |
| `codec` | [object](#cfg-sync-pipelines-dead-letter-sink-loki-params-codec) |  | What makes a record's line: line when left out, which writes after's line field, or the record's canonical JSON when it has none; json writes the row as a JSON object, which Loki's json parser reads. |
| `encoding` | string: `protobuf`, `json` | `"protobuf"` | How a push is sent: protobuf, compressed with snappy, as Promtail and Alloy send it; json, Loki's JSON push. protobuf when left out. |
| `key_file` | string |  | The PEM file of cert_file's private key. |
| `labels` | map of string |  | The stream's labels, the label's name to a template of its value: text with {name}, a field of the row (after, or before when after is null), and {$namespace}, {$op}, {$source} and {$key}, the record's; {{ is a brace. A label whose value comes out empty is left out. Name only fields of few values here: each set of values is a stream of Loki's. {"job": "akit", "namespace": "{$namespace}"} when left out. |
| `max_request_bytes` | integer, 0 or more | `1048576` | The most bytes of the lines of one push, before compression; a batch larger is pushed in several, in order, and a line larger fails its record. Loki's own bound is its grpc_server_max_recv_msg_size, 4 MiB by default. 1 MiB when left out or 0. |
| `password_env` | string |  | The environment variable holding username's password, read when the pipeline loads. |
| `server_name` | string |  | The name the server's certificate must have, and the TLS server name sent; each URL's host when left out. |
| `structured_metadata` | map of string |  | Structured metadata of each line, the name to a template as labels has them, for values of many kinds (a trace ID, a user) that are not to be labels: Loki 3 with allow_structured_metadata (the default from 3.0, on schema v13). Empty values are left out. None when left out. |
| `tenant` | string |  | The tenant the lines go to, sent as X-Scope-OrgID, for a Loki with auth_enabled; none when left out. |
| `tenant_field` | string |  | A field of the row whose value is a record's tenant, in place of tenant for the records that have it: a batch is pushed in a request per tenant. |
| `timeout` | duration | `"60s"` | How long one request may take, from connecting to the end of its answer. 60s when left out or 0. |
| `timestamp_field` | string |  | A field of the row whose value is the line's time: a time, an integer of Unix seconds, milliseconds, microseconds or nanoseconds, or RFC 3339 text. The record's commit time when left out or when a record lacks it, and the time of the write when it has neither, a nanosecond apart for each record of a batch. |
| `username` | string |  | The user for basic authentication, as a gateway asks for; none when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<loki>.params.codec`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<loki>.params.codec -->
<a id="cfg-sync-pipelines-dead-letter-sink-loki-params-codec"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `module` | string: `canal_json`, `csv`, `debezium`, `json`, `line`, `raw`, `ticdc_simple`, `wasm` | required | The module's name within its namespace. |
| `params` | object |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<loki>.params.codec<line>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<loki>.params.codec<line>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-loki-params-codec-line-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `field` | string | `"line"` | The field of after that holds the line. line when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<loki>.params.codec<json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<loki>.params.codec<json>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-loki-params-codec-json-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `form` | string: `plain`, `record` | `"plain"` | plain reads and writes a row as a plain JSON object; record reads and writes whole records in their canonical JSON, which keeps every type, the operation, key and namespace. plain when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<loki>.params.codec<csv>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<loki>.params.codec<csv>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-loki-params-codec-csv-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `columns` | list of string |  | The columns' names, in order. Read, a row's values are named by them, and those past them c<n>, counting from 1; written, a record's fields of these names are written, a missing one empty. Left out, they are c1, c2 and so on read, and every field of the row written. |
| `comma` | string | `","` | The separator, one character other than a quote or a line break. A comma when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<loki>.params.codec<raw>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<loki>.params.codec<raw>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-loki-params-codec-raw-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `field` | string | `"value"` | The field of after that holds the value. value when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<loki>.params.codec<canal_json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<loki>.params.codec<canal_json>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-loki-params-codec-canal-json-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `time_zone` | string | `"UTC"` | The zone DATETIME and TIMESTAMP values are written in: TiCDC's changefeed's time-zone, the server's for Canal. UTC when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<loki>.params.codec<ticdc_simple>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<loki>.params.codec<ticdc_simple>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-loki-params-codec-ticdc-simple-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `time_zone` | string | `"UTC"` | The zone DATETIME values are written in, the changefeed's time-zone; TIMESTAMP values carry their own. UTC when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<loki>.params.codec<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<loki>.params.codec<wasm>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-loki-params-codec-wasm-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `path` | string | required | The plugin: a WebAssembly module, a WASI reactor, that exports akit_sync_decode, akit_sync_encode, or both; fit's package plugin/wasm/guest, its names renamed, builds one from Go with GOOS=wasip1 GOARCH=wasm go build -buildmode=c-shared. |
| `config` | string |  | A string the plugin reads, for settings of its own. |
| `max_memory_bytes` | integer, 0 or more | `134217728` | The most memory the plugin's instance may have. 128 MiB when left out or 0. |
| `max_output_bytes` | integer, 0 or more | `16777216` | The most bytes, of records or of encoded data, a call may hand back. 16 MiB when left out or 0. |
| `timeout` | duration | `"1s"` | How long a call may run; past it the call is stopped and fails. 1s when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<otlp_logs>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<otlp_logs>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-otlp-logs-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `urls` | list of string | required | The receiver's OTLP/HTTP address, as http://collector:4318, with or without the path /v1/logs, which goes after it when it is not there. The one that answered last is used, and the next in turn when one fails to (a connection's error, a timeout, a 502, 503 or 504). |
| `attributes` | map of string |  | Each log record's attributes, the name to a template as resource has them; empty values are left out. {"akit.namespace": "{$namespace}", "akit.op": "{$op}"} when left out. |
| `bearer_token_env` | string |  | The environment variable holding a token sent as Authorization: Bearer, in place of username. |
| `body` | string: `line`, `row` | `"line"` | What a log record's body is: line, the text its codec makes; row, the record's row as a map of its fields, typed (ints, floats, booleans, bytes, arrays and maps as OTLP has them; times, dates and decimals as text). line when left out. |
| `ca_file` | string |  | A PEM file of the certificates the receiver's is checked against over https, in place of the system's roots, for a CA of its own. The check cannot be turned off. |
| `cert_file` | string |  | A PEM file of a client certificate, and the chain after it, presented to a receiver that asks for one; needs key_file. |
| `codec` | [object](#cfg-sync-pipelines-dead-letter-sink-otlp-logs-params-codec) |  | What makes a record's line, with body line: line when left out, which writes after's line field, or the record's canonical JSON when it has none; json writes the row as a JSON object. |
| `compression` | string: `gzip`, `none` | `"gzip"` | How an export's body is compressed: gzip, or none. gzip when left out. |
| `encoding` | string: `protobuf`, `json` | `"protobuf"` | How an export is sent: protobuf (application/x-protobuf) or JSON (application/json), OTLP/HTTP's two. protobuf when left out. |
| `headers_file` | string |  | A file of headers sent with every export, one "Name: value" a line, # starting a comment, as telemetry's headers_file, for a vendor's API key kept out of the config. Read when the pipeline loads. |
| `key_file` | string |  | The PEM file of cert_file's private key. |
| `max_request_bytes` | integer, 0 or more | `4194304` | The most bytes of one export's log records, before compression; a batch larger is exported in several, in order, and a record larger fails. The Collector's own bound is its max_request_body_size, 20 MiB by default. 4 MiB when left out or 0. |
| `password_env` | string |  | The environment variable holding username's password, read when the pipeline loads. |
| `resource` | map of string |  | More attributes of the resource, the name to a template of the value: text with {name}, a field of the row (after, or before when after is null), and {$namespace}, {$op}, {$source} and {$key}, the record's; {{ is a brace. Records whose resources come out the same are exported under one. Empty values are left out. service.name and service.version are the sink's. None when left out. |
| `server_name` | string |  | The name the receiver's certificate must have, and the TLS server name sent; each URL's host when left out. |
| `service_name` | string | `"fit"` | The resource's service.name. fit when left out, as fit's telemetry has it. |
| `severity_field` | string |  | A field of the row whose value is the severity: text (trace, debug, info, warn or warning, error, fatal or critical, any case), kept as the severity text and numbered as OTLP numbers them, or a number from 1 to 24. None when left out. |
| `span_id_field` | string |  | A field of the row holding a span's ID as 16 hex digits. None when left out. |
| `timeout` | duration | `"60s"` | How long one export may take, from connecting to the end of its answer. 60s when left out or 0. |
| `timestamp_field` | string |  | A field of the row whose value is the log record's time: a time, an integer of Unix seconds, milliseconds, microseconds or nanoseconds, or RFC 3339 text. The record's commit time when left out or when a record lacks it, and none when it has neither (its observed time is the export's). |
| `trace_id_field` | string |  | A field of the row holding a trace's ID as 32 hex digits, which the log record is tied to, with span_id_field. None when left out. |
| `username` | string |  | The user for basic authentication, with password_env; none when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<otlp_logs>.params.codec`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<otlp_logs>.params.codec -->
<a id="cfg-sync-pipelines-dead-letter-sink-otlp-logs-params-codec"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `module` | string: `canal_json`, `csv`, `debezium`, `json`, `line`, `raw`, `ticdc_simple`, `wasm` | required | The module's name within its namespace. |
| `params` | object |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<otlp_logs>.params.codec<line>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<otlp_logs>.params.codec<line>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-otlp-logs-params-codec-line-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `field` | string | `"line"` | The field of after that holds the line. line when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<otlp_logs>.params.codec<json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<otlp_logs>.params.codec<json>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-otlp-logs-params-codec-json-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `form` | string: `plain`, `record` | `"plain"` | plain reads and writes a row as a plain JSON object; record reads and writes whole records in their canonical JSON, which keeps every type, the operation, key and namespace. plain when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<otlp_logs>.params.codec<csv>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<otlp_logs>.params.codec<csv>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-otlp-logs-params-codec-csv-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `columns` | list of string |  | The columns' names, in order. Read, a row's values are named by them, and those past them c<n>, counting from 1; written, a record's fields of these names are written, a missing one empty. Left out, they are c1, c2 and so on read, and every field of the row written. |
| `comma` | string | `","` | The separator, one character other than a quote or a line break. A comma when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<otlp_logs>.params.codec<raw>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<otlp_logs>.params.codec<raw>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-otlp-logs-params-codec-raw-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `field` | string | `"value"` | The field of after that holds the value. value when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<otlp_logs>.params.codec<canal_json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<otlp_logs>.params.codec<canal_json>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-otlp-logs-params-codec-canal-json-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `time_zone` | string | `"UTC"` | The zone DATETIME and TIMESTAMP values are written in: TiCDC's changefeed's time-zone, the server's for Canal. UTC when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<otlp_logs>.params.codec<ticdc_simple>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<otlp_logs>.params.codec<ticdc_simple>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-otlp-logs-params-codec-ticdc-simple-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `time_zone` | string | `"UTC"` | The zone DATETIME values are written in, the changefeed's time-zone; TIMESTAMP values carry their own. UTC when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<qdrant>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<qdrant>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-qdrant-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `collection` | string | required | The collection a record's point goes to, which must exist: text with placeholders, {namespace} (or {$namespace}, as record templates write it) the record's namespace and {name} the row's field name; {{ is a brace. **akit:** The name is escaped once in the request's path, so a name with a space or other such character reaches Qdrant as it is; fit escapes it twice (`a%2520b`). |
| `url` | string | required | Qdrant's REST endpoint, as http://qdrant:6333. akio's client does not follow redirects. |
| `api_key_env` | string |  | The environment variable holding an API key, sent as the api-key header, read when the pipeline loads. |
| `ca_file` | string |  | A PEM file of the certificates the server's is checked against, in place of the system's roots. The check cannot be turned off. |
| `cert_file` | string |  | A PEM file of a client certificate, and the chain after it, presented to a server that asks for one; needs key_file. |
| `key_file` | string |  | The PEM file of cert_file's private key. |
| `max_request_bytes` | integer, 0 or more | `8388608` | The most bytes of one request; a batch larger is sent in several, and a point larger fails its record. Below Qdrant's service.max_request_size_mb (32 MiB). 8 MiB when left out or 0. |
| `payload` | list of string |  | The row's fields kept in the point's payload; every field but vector_field when left out. |
| `server_name` | string |  | The name the server's certificate must have, and the TLS server name sent; the URL's host when left out. |
| `timeout` | duration | `"30s"` | How long one request may take, from connecting to the end of its answer. 30s when left out or 0. |
| `vector_field` | string | `"embedding"` | The row's field holding the point's vector: an array of numbers, or JSON of one, as the embed transform makes. A record without it fails. embedding when left out. |
| `vector_name` | string |  | The collection's named vector the vector is, for a collection of several; its one unnamed vector when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<milvus>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<milvus>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-milvus-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `collection` | string | required | The collection a record's entity goes to, which must exist with a primary key that is not auto_id: text with placeholders, {namespace} (or {$namespace}, as record templates write it) the record's namespace and {name} the row's field name; {{ is a brace. |
| `url` | string | required | Milvus's RESTful endpoint, as http://milvus:19530 (Zilliz Cloud's cluster endpoint too). akio's client does not follow redirects. |
| `ca_file` | string |  | A PEM file of the certificates the server's is checked against, in place of the system's roots. The check cannot be turned off. |
| `cert_file` | string |  | A PEM file of a client certificate, and the chain after it, presented to a server that asks for one; needs key_file. |
| `database` | string |  | The database of the collections; default when left out. |
| `fields` | list of string |  | The row's fields written, the vector fields among them, beside the primary key; every field of the row when left out, which the collection takes when its schema has them or its dynamic field is on. Vectors are arrays of numbers, as the embed transform makes. |
| `key_file` | string |  | The PEM file of cert_file's private key. |
| `max_request_bytes` | integer, 0 or more | `8388608` | The most bytes of one request; a batch larger is sent in several, and an entity larger fails its record. 8 MiB when left out or 0. |
| `password_env` | string |  | The environment variable holding username's password, read when the pipeline loads. |
| `primary_key` | string | `"id"` | The collection's primary key field, set from the record's key: an Int64 key from a single int or uint, a VarChar from any other key's text (a single value's, or a map's values joined by ':'). id when left out. |
| `server_name` | string |  | The name the server's certificate must have, and the TLS server name sent; the URL's host when left out. |
| `timeout` | duration | `"30s"` | How long one request may take, from connecting to the end of its answer. 30s when left out or 0. |
| `token_env` | string |  | The environment variable holding a token, sent as Authorization: Bearer, read when the pipeline loads: an API key, or user:password. Not with username. |
| `username` | string |  | The user, with password_env, sent as the token user:password. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<postgres>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<postgres>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-postgres-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `user` | string | required | The user to connect as, which needs INSERT, UPDATE and DELETE on the tables written, and TEMPORARY on the database for COPY. |
| `address` | string | `"127.0.0.1:5432"` | The server's host and port. 127.0.0.1:5432 when left out. |
| `ca_file` | string |  | A PEM file of the certificates the server's is checked against, in place of the system's roots, for a CA of its own. |
| `cert_file` | string |  | A PEM file of a client certificate, and the chain after it, presented to a server that asks for one; needs key_file. |
| `channel_binding` | string: `prefer`, `require`, `disable` | `"prefer"` | SCRAM's channel binding to the TLS connection: prefer, when the server offers it; require, refusing a server that does not authenticate with it; disable. prefer when left out. |
| `checkpoint` | string: `file`, `sink` | `"file"` | Where the pipeline's checkpoint is kept: file, in the pipeline's file alone, so that a crash between a commit and the file's next checkpoint writes the records after it again (to the same rows); sink, also in checkpoint_table, written in the same transaction as the records it covers and read back when the pipeline starts, in preference to the file, so that no record is written twice: exactly once, while every sink of the pipeline keeps it. Needs transactions source. file when left out. |
| `checkpoint_table` | string | `"_fit_sync_checkpoints"` | With checkpoint sink, the table the checkpoint is kept in, a row a pipeline, made when missing (which needs CREATE on its schema); schema.table names the schema too, found by the search_path otherwise. _akit_sync_checkpoints when left out. |
| `copy` | string: `auto`, `always`, `never` | `"auto"` | When a run of upserts is copied: COPY into a temporary table, then one INSERT ... SELECT ... ON CONFLICT DO UPDATE from it, faster for many rows, as a snapshot's: auto, a run of copy_min_rows or more; always; never. auto when left out. |
| `copy_min_rows` | integer, 0 or more | `100` | With copy auto, the fewest rows of a run that is copied. 100 when left out or 0. |
| `database` | string |  | The database; the user's name when left out, as the server has it. |
| `key_columns` | list of string |  | The columns of the key the upserts conflict on and the deletes delete by, their values taken from the record's key, or from its row. The record's key's fields when left out, so that the key must then be a map of columns. |
| `key_file` | string |  | The PEM file of cert_file's private key. |
| `max_statement_rows` | integer, 0 to 65535 | `1000` | The most rows of one INSERT or DELETE (and fewer when its parameters would pass PostgreSQL's 65535); a longer run is written in several. 1000 when left out or 0. |
| `password_env` | string |  | The environment variable holding user's password, read when the pipeline loads; none when left out. SCRAM-SHA-256 is used; MD5 and cleartext passwords are refused. |
| `server_name` | string |  | The name the server's certificate must have, and the TLS server name sent; address's host when left out. |
| `sslmode` | string: `disable`, `require`, `verify-ca`, `verify-full` | `"verify-full"` | TLS: verify-full, the server's certificate and its name checked; verify-ca, the certificate only; require, TLS without a check; disable, none. There is no prefer: a connection does not fall back to plain text. verify-full when left out. |
| `table` | string | `"{namespace}"` | The table a record goes to: text with {namespace} (or {$namespace}, as record templates write it), the record's namespace; split at its first dot into the schema and the table (shop.orders is the table orders of the schema shop), a name without a dot found by the search_path. The table is not made: it must have a primary key or unique index on the key's columns. {namespace} when left out. |
| `timeout` | duration | `"60s"` | How long connecting and writing one batch may take; a write that takes longer breaks its connection and is tried again. 60s when left out or 0. **akit:** Each wait for the server (connecting included) is bounded by it, and a batch sends no statement once it has passed since the write began; the batch is then rolled back and tried again, its connection kept when it can be. |
| `transactions` | string: `batch`, `source` | `"batch"` | What a transaction of the sink's holds: batch, each batch written; source, each of the source's transactions, its records held across batches until its last arrives, so that a reader never sees part of one. A transaction with a record the server refuses for good is then not written at all; on_error takes the record refused, or the first of the batch for one held. batch when left out, source with checkpoint sink, which batch cannot go with. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<otlp_logs>.params.codec<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<otlp_logs>.params.codec<wasm>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-otlp-logs-params-codec-wasm-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `path` | string | required | The plugin: a WebAssembly module, a WASI reactor, that exports akit_sync_decode, akit_sync_encode, or both; fit's package plugin/wasm/guest, its names renamed, builds one from Go with GOOS=wasip1 GOARCH=wasm go build -buildmode=c-shared. |
| `config` | string |  | A string the plugin reads, for settings of its own. |
| `max_memory_bytes` | integer, 0 or more | `134217728` | The most memory the plugin's instance may have. 128 MiB when left out or 0. |
| `max_output_bytes` | integer, 0 or more | `16777216` | The most bytes, of records or of encoded data, a call may hand back. 16 MiB when left out or 0. |
| `timeout` | duration | `"1s"` | How long a call may run; past it the call is stopped and fails. 1s when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<nats>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<nats>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-nats-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `servers` | list of string | required | The servers, host:port each; the others of the cluster are learnt from them, and the client connects to another when one fails. |
| `ca_file` | string |  | A PEM file of the certificates the servers' are checked against, in place of the system's roots; needs tls. |
| `cert_file` | string |  | A PEM file of a client certificate, and the chain after it, for servers that verify clients; needs tls and key_file. |
| `codec` | [object](#cfg-sync-pipelines-dead-letter-sink-nats-params-codec) |  | What makes a message's data of a record: raw when left out, after's value field as it is, or the record's canonical JSON when it has none; json for the row as plain JSON (form plain) or the whole record (form record). |
| `creds_file` | string |  | A creds file, as nsc writes it, holding a user's JWT and NKey seed, for servers in operator mode. |
| `key_file` | string |  | The PEM file of cert_file's private key. |
| `max_in_flight` | integer, 0 to 100000 | `256` | With mode jetstream, the most publishes waiting for the stream's acknowledgement at once. 256 when left out or 0. |
| `mode` | string: `jetstream`, `core` | `"jetstream"` | jetstream, each message acknowledged by the stream that takes its subject, deduplicated by its Nats-Msg-Id; core, published to core NATS, at most once. jetstream when left out. |
| `name` | string | `"fit-sync"` | The connection's name, in the servers' monitoring. fit-sync when left out. **akit:** akit's connections are named `akit-sync` when it is left out, fit's `fit-sync` renamed (decision 037). |
| `nkey_file` | string |  | A file holding a user's NKey seed (SU...), whose key signs the server's nonce. |
| `password_env` | string |  | The environment variable holding username's password, read when the pipeline loads. |
| `server_name` | string |  | The name the servers' certificates must have; each server's host when left out. |
| `subject` | string | `"{namespace}"` | The subject a record goes to: text with {namespace}, the record's namespace (a route transform can map namespaces to subjects first). A record whose subject is empty or holds a wildcard fails. {namespace} when left out. |
| `timeout` | duration | `"10s"` | How long connecting, and each publish's acknowledgement, may take. 10s when left out or 0. |
| `tls` | boolean |  | Connect over TLS, the servers' certificates checked against the system's roots or ca_file's; the check cannot be turned off. |
| `token_env` | string |  | The environment variable holding a token to authenticate with, read when the pipeline loads. |
| `username` | string |  | The user to authenticate as, with password_env. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<nats>.params.codec`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<nats>.params.codec -->
<a id="cfg-sync-pipelines-dead-letter-sink-nats-params-codec"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `module` | string: `canal_json`, `csv`, `debezium`, `json`, `line`, `raw`, `ticdc_simple`, `wasm` | required | The module's name within its namespace. |
| `params` | object |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<nats>.params.codec<line>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<nats>.params.codec<line>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-nats-params-codec-line-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `field` | string | `"line"` | The field of after that holds the line. line when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<nats>.params.codec<json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<nats>.params.codec<json>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-nats-params-codec-json-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `form` | string: `plain`, `record` | `"plain"` | plain reads and writes a row as a plain JSON object; record reads and writes whole records in their canonical JSON, which keeps every type, the operation, key and namespace. plain when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<nats>.params.codec<csv>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<nats>.params.codec<csv>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-nats-params-codec-csv-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `columns` | list of string |  | The columns' names, in order. Read, a row's values are named by them, and those past them c<n>, counting from 1; written, a record's fields of these names are written, a missing one empty. Left out, they are c1, c2 and so on read, and every field of the row written. |
| `comma` | string | `","` | The separator, one character other than a quote or a line break. A comma when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<nats>.params.codec<raw>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<nats>.params.codec<raw>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-nats-params-codec-raw-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `field` | string | `"value"` | The field of after that holds the value. value when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<nats>.params.codec<canal_json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<nats>.params.codec<canal_json>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-nats-params-codec-canal-json-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `time_zone` | string | `"UTC"` | The zone DATETIME and TIMESTAMP values are written in: TiCDC's changefeed's time-zone, the server's for Canal. UTC when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<nats>.params.codec<ticdc_simple>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<nats>.params.codec<ticdc_simple>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-nats-params-codec-ticdc-simple-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `time_zone` | string | `"UTC"` | The zone DATETIME values are written in, the changefeed's time-zone; TIMESTAMP values carry their own. UTC when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<nats>.params.codec<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<nats>.params.codec<wasm>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-nats-params-codec-wasm-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `path` | string | required | The plugin: a WebAssembly module, a WASI reactor, that exports akit_sync_decode, akit_sync_encode, or both; fit's package plugin/wasm/guest, its names renamed, builds one from Go with GOOS=wasip1 GOARCH=wasm go build -buildmode=c-shared. |
| `config` | string |  | A string the plugin reads, for settings of its own. |
| `max_memory_bytes` | integer, 0 or more | `134217728` | The most memory the plugin's instance may have. 128 MiB when left out or 0. |
| `max_output_bytes` | integer, 0 or more | `16777216` | The most bytes, of records or of encoded data, a call may hand back. 16 MiB when left out or 0. |
| `timeout` | duration | `"1s"` | How long a call may run; past it the call is stopped and fails. 1s when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<http>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<http>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-http-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `url` | string | required | The endpoint batches are sent to, http or https, as https://collector.example.com/ingest. akio's client does not follow redirects: a 3xx fails the records. |
| `bearer_token_env` | string |  | The environment variable holding a token sent as Authorization: Bearer, read when the pipeline loads. Not with username. |
| `ca_file` | string |  | A PEM file of the certificates the endpoint's is checked against, in place of the system's roots. The check cannot be turned off. |
| `cert_file` | string |  | A PEM file of a client certificate, and the chain after it, presented to an endpoint that asks for one; needs key_file. |
| `codec` | [object](#cfg-sync-pipelines-dead-letter-sink-http-params-codec) |  | A codec that writes the batch's records in place of format and form, the body being what it makes of them, sent with content_type. |
| `content_type` | string |  | The Content-Type of a codec's body. application/octet-stream when left out; format sets its own. |
| `form` | string: `plain`, `record` | `"plain"` | What each record's JSON is: plain, its row (after, or before when after is null) as a plain JSON object; record, the whole record in its canonical JSON, with its operation, key, namespace and position. plain when left out. |
| `format` | string: `ndjson`, `json` | `"ndjson"` | How a batch is written: ndjson, a line of JSON per record (application/x-ndjson); json, a JSON array of them (application/json). ndjson when left out; codec takes its place. |
| `headers` | map of string |  | Header fields every request carries, as an X-Tenant. Not Authorization, which username or bearer_token_env set, nor Content-Type or the idempotency header. |
| `idempotency_header` | string | `"Idempotency-Key"` | The header field the idempotency key goes in: 32 hex digits of a SHA-256 of the request's records' origins (or positions, for a source without them), its body and the lineage of the pipeline's checkpoint, the same each time the request is sent again, so a receiver can drop a request it already took, and new for the records a reset of the checkpoint reads again. Idempotency-Key when left out. |
| `key_file` | string |  | The PEM file of cert_file's private key. |
| `max_request_bytes` | integer, 0 or more | `8388608` | The most bytes of one request's body; a batch larger is sent in several, in order, and a record larger alone fails for good. 8 MiB when left out or 0. |
| `method` | string: `POST`, `PUT` | `"POST"` | The request's method. POST when left out. |
| `password_env` | string |  | The environment variable holding username's password, read when the pipeline loads. |
| `server_name` | string |  | The name the endpoint's certificate must have, and the TLS server name sent; the URL's host when left out. |
| `timeout` | duration | `"30s"` | How long one request may take, from connecting to the end of its answer; one that takes longer is tried again. 30s when left out or 0. |
| `username` | string |  | The user for basic authentication, with password_env. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<http>.params.codec`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<http>.params.codec -->
<a id="cfg-sync-pipelines-dead-letter-sink-http-params-codec"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `module` | string: `canal_json`, `csv`, `debezium`, `json`, `line`, `raw`, `ticdc_simple`, `wasm` | required | The module's name within its namespace. |
| `params` | object |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<http>.params.codec<line>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<http>.params.codec<line>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-http-params-codec-line-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `field` | string | `"line"` | The field of after that holds the line. line when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<http>.params.codec<json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<http>.params.codec<json>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-http-params-codec-json-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `form` | string: `plain`, `record` | `"plain"` | plain reads and writes a row as a plain JSON object; record reads and writes whole records in their canonical JSON, which keeps every type, the operation, key and namespace. plain when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<http>.params.codec<csv>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<http>.params.codec<csv>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-http-params-codec-csv-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `columns` | list of string |  | The columns' names, in order. Read, a row's values are named by them, and those past them c<n>, counting from 1; written, a record's fields of these names are written, a missing one empty. Left out, they are c1, c2 and so on read, and every field of the row written. |
| `comma` | string | `","` | The separator, one character other than a quote or a line break. A comma when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<http>.params.codec<raw>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<http>.params.codec<raw>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-http-params-codec-raw-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `field` | string | `"value"` | The field of after that holds the value. value when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<http>.params.codec<canal_json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<http>.params.codec<canal_json>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-http-params-codec-canal-json-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `time_zone` | string | `"UTC"` | The zone DATETIME and TIMESTAMP values are written in: TiCDC's changefeed's time-zone, the server's for Canal. UTC when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<http>.params.codec<ticdc_simple>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<http>.params.codec<ticdc_simple>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-http-params-codec-ticdc-simple-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `time_zone` | string | `"UTC"` | The zone DATETIME values are written in, the changefeed's time-zone; TIMESTAMP values carry their own. UTC when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<http>.params.codec<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<http>.params.codec<wasm>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-http-params-codec-wasm-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `path` | string | required | The plugin: a WebAssembly module, a WASI reactor, that exports akit_sync_decode, akit_sync_encode, or both; fit's package plugin/wasm/guest, its names renamed, builds one from Go with GOOS=wasip1 GOARCH=wasm go build -buildmode=c-shared. |
| `config` | string |  | A string the plugin reads, for settings of its own. |
| `max_memory_bytes` | integer, 0 or more | `134217728` | The most memory the plugin's instance may have. 128 MiB when left out or 0. |
| `max_output_bytes` | integer, 0 or more | `16777216` | The most bytes, of records or of encoded data, a call may hand back. 16 MiB when left out or 0. |
| `timeout` | duration | `"1s"` | How long a call may run; past it the call is stopped and fails. 1s when left out. |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.batch`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.batch -->
<a id="cfg-sync-pipelines-dead-letter-batch"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `max_bytes` | integer, 0 or more | `4194304` | The most bytes in a batch, as the records' sizes are reckoned; a record larger than it is a batch of its own. 4 MiB when left out or 0. |
| `max_records` | integer, 0 or more | `500` | The most records in a batch. 500 when left out or 0. |
| `max_wait` | duration | `"1s"` | How long a batch waits for more records after its first arrived. 1s when left out or 0. |
<!-- END GENERATED -->

### `sync.pipelines[].queue`

<!-- BEGIN GENERATED: sync.pipelines[].queue -->
<a id="cfg-sync-pipelines-queue"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `max_bytes` | integer, 0 or more | `67108864` | The most bytes, as the records' sizes are reckoned, read and not yet acknowledged by every sink. A record larger than all of it waits until the queue is empty, and then goes through alone. 64 MiB when left out or 0. |
| `max_records` | integer, 0 or more | `10000` | The most records read and not yet acknowledged by every sink. 10000 when left out or 0. |
<!-- END GENERATED -->

### `sync.pipelines[].retry`

<!-- BEGIN GENERATED: sync.pipelines[].retry -->
<a id="cfg-sync-pipelines-retry"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `backoff` | duration | `"200ms"` | The wait before the first try again, doubled at each after. 200ms when left out or 0. |
| `max_attempts` | integer, 0 to 1000 | `5` | How many times a write is tried, the first included, before on_error applies. 5 when left out or 0. |
| `max_backoff` | duration | `"30s"` | The longest wait between tries. 30s when left out or 0. |
<!-- END GENERATED -->

### `sync.pipelines[].job`

<!-- BEGIN GENERATED: sync.pipelines[].job -->
<a id="cfg-sync-pipelines-job"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `max_parallel` | integer, 0 to 256 | `4` | How many chunks of the source's snapshot are read at once, and how many writers each sink that can take writes at once (the memory sink, the database sinks) has, a record's key always going to the same writer, so that one key is never written out of order. A source that cannot split its snapshot is read whole, and a sink that cannot take writes at once has one writer. 4 when left out or 0. |
| `schedule` | string |  | When the job starts again, in cron's five fields (minute, hour, day of the month, month, day of the week, as 0 3 * * * for 03:00 every day) or a descriptor (@hourly, @daily, @weekly, @monthly, @yearly), in time_zone. A run never overlaps one still going: times passing while a job runs are skipped. A job interrupted, by a crash or a restart, goes on at once; one finished waits for the next time. Without a schedule a job runs once, when its pipeline starts, and not again once finished. |
| `time_zone` | string | `"UTC"` | The IANA time zone the schedule is in, as Asia/Shanghai, or Local for the host's. UTC when left out. Times a daylight saving change skips do not run; times it repeats run once. |
<!-- END GENERATED -->

## Handlers

A route's `handler` answers its requests: one of these, named by `module`, with its `params`. A
module of another crate, built into akit with `akit build` ([modules](../modules.md)), is named
the same way, its params checked by the module.

<!-- BEGIN GENERATED: modules:routes[].handler -->
| Module | Status |
| --- | --- |
| `bt_publish` | supported: [params](#cfg-routes-handler-bt-publish-params) |
| `bt_stream` | supported: [params](#cfg-routes-handler-bt-stream-params) |
| `bt_tracker` | supported: [params](#cfg-routes-handler-bt-tracker-params) |
| `fastcgi` | supported: [params](#cfg-routes-handler-fastcgi-params) |
| `forward_proxy` | supported: [params](#cfg-routes-handler-forward-proxy-params) |
| `hls` | supported: [params](#cfg-routes-handler-hls-params) |
| `httpflv` | supported: [params](#cfg-routes-handler-httpflv-params) |
| `media_pages` | supported: [params](#cfg-routes-handler-media-pages-params) |
| `media_tokens` | supported: [params](#cfg-routes-handler-media-tokens-params) |
| `proxy` | supported: [params](#cfg-routes-handler-proxy-params) |
| `respond` | supported: [params](#cfg-routes-handler-respond-params) |
| `static` | supported: [params](#cfg-routes-handler-static-params) |
| `stream_whep` | supported: [params](#cfg-routes-handler-stream-whep-params) |
| `stream_whip` | supported: [params](#cfg-routes-handler-stream-whip-params) |
| `sync_ingest` | supported: [params](#cfg-routes-handler-sync-ingest-params) |
| `vod` | supported: [params](#cfg-routes-handler-vod-params) |
| `webdav` | supported: [params](#cfg-routes-handler-webdav-params) |
| `webrtc_proxy` | supported: [params](#cfg-routes-handler-webrtc-proxy-params) |
| `websockify` | supported: [params](#cfg-routes-handler-websockify-params) |
| `whep` | supported: [params](#cfg-routes-handler-whep-params) |
| `whip` | supported: [params](#cfg-routes-handler-whip-params) |
<!-- END GENERATED -->

### `respond`

A fixed answer: a health check, a maintenance page, a 404 for what no other route takes.

```fit
listener web :8080

route {
	match { path /health }
	handler respond { status 200; body ok; headers { Cache-Control no-store } }
}
```

<!-- BEGIN GENERATED: routes[].handler<respond>.params -->
<a id="cfg-routes-handler-respond-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `body` | string |  | The response body. |
| `headers` | map of string |  | Response headers. Content-Type defaults to text/plain; charset=utf-8 when there is a body. |
| `status` | integer, 100 to 599 | `200` | The status code; 200 when left out. |
<!-- END GENERATED -->

### `static`

Serves files from `root`, small ones from memory, with conditional and range requests, listings
(`browse`), precompressed twins, compressed copies of files kept in memory, and `try_files` for
single-page apps. Files are opened and read on akio's file pool, never on an I/O thread. A path with
a segment that starts with a dot (`/.git/config`, `/.env`) is answered 404, but `/.well-known/`;
`dotfiles: allow` serves them. The [static files guide](../guides/static-files.md) has more.

A request cannot name a file outside `root` (a `..` segment, a NUL or a backslash is refused with
400), but symbolic links under `root` are followed wherever they lead, as fit follows them: whoever
can create a link under the root decides what it serves. Keep the root writable by its publisher
alone, and leave links out of it unless they are meant
([threat model, L7](../security/threat-model.md#known-limitations)).

```fit
route {
	match { host example.com }
	handler static {
		root public
		try_files {path} {path}/ /index.html
		precompressed br gzip
		compress zstd br gzip
	}
}
```

<!-- BEGIN GENERATED: routes[].handler<static>.params -->
<a id="cfg-routes-handler-static-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `root` | string | required | The directory files are served from. On a file system that folds case, as Windows' and macOS' do by default, a request whose path is not written as the names on disk are, or for a file whose extension a fastcgi handler's split_path names, in any case, is answered 404, so that a route matching names, as \.php$, is not passed by. |
| `browse` | boolean |  | List a directory that has no index file, rather than answering 404. Files whose names start with a dot are left out. |
| `browse_max_entries` | integer, 0 or more | `10000` | The most entries a listing reads and shows; a directory with more is listed in part, and says so. 10000 when left out or 0. |
| `check_interval` | duration | `"5s"` | How long what the handler learned of a request path, the file it names and its validators, is trusted before the disk is looked at again, where no watch reports its changes. On Linux a watch of the directories under the root reports a change within moments, a file written, replaced or removed, a directory renamed, or a symbolic link on the way to the root pointed elsewhere, and what it watches is trusted until it does; this interval is for other systems, and for a file that is a symbolic link, whose target's changes the watch does not see. A file is told by its size, modification and status change times and inode, so one replaced by another of the same size and modification time is seen too. 0 looks at the disk for every request, with no watch, so that a response always carries the file as it is on disk then, also on a network file system, whose changes from other machines no watch sees. 5s when left out. |
| `compress` | list of string: `zstd`, `br`, `gzip` |  | Encodings a file kept in memory is also kept compressed with, for a client that accepts one: the one it prefers by Accept-Encoding, and among equals the first listed. Each copy is made once, on the file pool, at a level that makes it small (gzip 9, brotli 9, zstd's best), the first time a client asks for it, and kept until the file changes; until then the file goes as it is, for a compress middleware to compress. A file smaller than 1400 bytes, of a type that does not compress, as images and archives, or that compresses by less than a twentieth is not; nor is a ranged request answered from a copy. The copies count in max_cache_bytes. A precompressed twin on disk goes ahead of a copy. None when left out. |
| `default_type` | string |  | The Content-Type of a file whose extension gives none, as nginx's default_type, such as application/octet-stream; when left out, such a file's type is sniffed from its first 512 bytes, as net/http's is, which costs a read of a file not in memory. |
| `disk_io` | string: `pool`, `auto` | `"pool"` | Where a request that needs the disk looks at it, for a file the cache does not hold: pool on the file pool, which keeps a disk that hangs off akio's I/O threads altogether, a request waiting on it past the pool's timeout answered 503; auto on akio's worker that serves it, as nginx does in its event loop, while no more requests than a quarter of the process's CPUs do so at once, and on the file pool past that. A request on akio's worker waits for the disk however long it takes: with auto a disk that hangs holds no more of akio's I/O threads than that quarter, and the requests past them get the pool's 503. On a disk that answers from memory, as tmpfs or a page cache that holds the files does, auto serves a few percent more than pool (2.6% at 20 KiB files), with the 99th percentile at saturation 5-12% longer. pool when left out. **akit:** Only `pool`: akit looks at the disk on akio's file pool, never on an I/O thread, and refuses `auto` as not supported yet. |
| `dotfiles` | string: `deny`, `allow` | `"deny"` | Whether files and directories whose names start with a dot, as .git, .env and .htpasswd do, are served: deny answers a request for one, or for anything under a dot directory, 404, as for a file not there, but /.well-known/ under the root, for ACME's HTTP-01 challenge and security.txt; allow serves them as other files. Listings leave them out either way. On Windows deny also hides a path with a segment shaped as an 8.3 short name, as GIT~1 for .git, which NTFS may give a dotfile. deny when left out. |
| `index` | list of string | `["index.html"]` | The files that stand for a directory, tried in order; ["index.html"] when left out, and none for []. |
| `max_cache_bytes` | integer, 0 or more | `67108864` | How many bytes of files are kept in memory at most; 64 MiB when left out. |
| `max_file_bytes` | integer, 0 or more | `1048576` | The largest file kept in memory, in bytes; 1 MiB when left out. |
| `max_ranges` | integer, 0 or more |  | The most ranges one Range request may ask for; a request with more gets 416. 0, no limit, when left out. Several ranges are answered as multipart/byteranges from memory, or with the whole file when it is sent from disk, as RFC 9110 allows. |
| `precompressed` | list of string: `br`, `zstd`, `gzip` |  | Encodings whose compressed twins, name.br, name.zst and name.gz, are served in place of a file to a client that accepts them: the one it prefers by Accept-Encoding, and among equals the first listed. None when left out. |
| `strip_prefix` | string |  | A prefix removed from the request path before it is looked up under the root; a request whose path lacks it gets 404. |
| `try_files` | list of string |  | Paths tried in turn for a request, as nginx's try_files: {path} stands for the request's path, and one ending in / for a directory, served by its index file. The first that exists is served, and when none does the answer is 404; ["{path}", "{path}/", "/index.html"] serves a single-page app. A directory asked for without its slash is not redirected then. |
<!-- END GENERATED -->

### `proxy`

Proxies to an [upstream](#upstreams) by name; or, with `upstreams`, splits requests over several by
weight, as a canary release does. `failover` names an upstream that takes over when none of the
first's addresses is in rotation, `mirror` copies a share of the requests elsewhere (requests whose
bodies came whole, at most 256 under way, never waited for), and `retry` sends a failed request
again, within a budget. Bodies are streamed both ways with linked backpressure; WebSockets (HTTP/1.1
upgrades and HTTP/2 and HTTP/3 extended CONNECTs) and gRPC calls are proxied too. The upstream
request is given up whenever the client goes. The [reverse proxy guide](../guides/reverse-proxy.md)
has more.

```fit
upstream app 10.0.0.1:8080
upstream app-canary 10.0.0.2:8080
upstream app-backup 10.0.0.3:8080

route {
	match { host example.com; path /api/* }
	handler proxy {
		upstreams { upstream app; weight 95 }
		upstreams { upstream app-canary; weight 5 }
		failover app-backup
		host_header api.internal
		retry { attempts 2; statuses 502 503 }
		timeout 30s
	}
}
```

<!-- BEGIN GENERATED: routes[].handler<proxy>.params -->
<a id="cfg-routes-handler-proxy-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `failover` | string |  | An upstream that takes the requests when none of the chosen upstream's backends is in rotation, for failing or for its health checks, and one of its own is. |
| `host_header` | string |  | The Host header sent upstream; the client's when left out. |
| `mirror` | [object](#cfg-routes-handler-proxy-params-mirror) |  | Send a copy of a share of the requests whose bodies arrive whole (64KB at most) to another upstream, and drop its answers. At most 256 copies are under way at once; past that, requests are not copied. The requests themselves do not wait for their copies. |
| `retry` | [object](#cfg-routes-handler-proxy-params-retry) |  | Send a request that failed again, to the backend the upstream picks next: one whose connection could not be made, whatever its method, and, for GET, HEAD, OPTIONS, TRACE, PUT and DELETE, one that failed before its response began or was answered with a status of statuses. A request whose body streams (past 64KB, or still arriving) is never sent again. No retries when left out. |
| `splice_uploads` | boolean | `true` | **Not supported yet**: refused by name. On Linux, move a large upload (128KB or more, framed by its Content-Length) from a client's HTTP/1.1 connection without TLS to an HTTP/1.1 upstream without TLS with splice(2), the kernel passing its pages from one socket to the other, rather than copying it through the proxy. An upload that cannot go so, to an h2, h2c or TLS upstream, or chunked, goes the ordinary way. It costs the proxy about 40% less CPU on such uploads and the upstream about 5% more, which reads the body cold rather than as the proxy just wrote it, and more once the upstream itself is the bottleneck: false suits an upstream whose CPU is scarcer than the proxy's. False copies every upload. True when left out. **akit:** Not planned yet: `splice(2)` needs `unsafe` or an akio API. |
| `timeout` | duration |  | The most a request may take, from when the proxy takes it to the end of its response, retries included: one past it before its response began is answered 504, and one whose response is under way is cut short. None when left out. |
| `trusted_proxies` | list of string |  | The addresses ("10.0.0.1") and networks ("10.0.0.0/8") of proxies in front of this one, whose X-Forwarded-* and Forwarded fields are believed. None when left out. |
| `tunnel_idle_timeout` | duration | `"10m"` | How long a tunnel, as a WebSocket the proxy has joined to its upstream is, may carry nothing either way before it is closed; 10m when left out. |
| `upstream` | string |  | The name of the upstream requests go to; or upstreams. |
| `upstreams` | list of [object](#cfg-routes-handler-proxy-params-upstreams) |  | Upstreams requests are spread over at random by weight, as a canary release does, in place of upstream. |
<!-- END GENERATED -->

#### `upstreams[]` in `proxy`

<!-- BEGIN GENERATED: routes[].handler<proxy>.params.upstreams[] -->
<a id="cfg-routes-handler-proxy-params-upstreams"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `upstream` | string | required | The name of the upstream. |
| `weight` | integer, 1 to 1000 | required | Its share of the requests, against the others' weights. |
<!-- END GENERATED -->

#### `mirror` in `proxy`

<!-- BEGIN GENERATED: routes[].handler<proxy>.params.mirror -->
<a id="cfg-routes-handler-proxy-params-mirror"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `upstream` | string | required | The name of the upstream the copies go to. |
| `percent` | number, 0 to 100 | `100` | The share of requests copied, chosen at random; all of them when left out. |
<!-- END GENERATED -->

#### `retry` in `proxy`

<!-- BEGIN GENERATED: routes[].handler<proxy>.params.retry -->
<a id="cfg-routes-handler-proxy-params-retry"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `attempts` | integer, 1 to 10 | `2` | How many times a request may be sent again after the first; 2 when left out. |
| `budget_min_per_second` | number, 0 or more | `10` | Retries allowed each second beyond budget_ratio, so that a proxy taking few requests may still retry; 10 when left out. |
| `budget_ratio` | number, 0 to 1 | `0.2` | Retries may add at most this share of the requests the proxy takes, so that retries cannot multiply the load on an upstream already failing; 0.2 when left out. |
| `statuses` | list of integer |  | Statuses of the upstream's, 5xx ones, that have a request of an idempotent method sent again, as 502, 503 and 504; none when left out, so that only requests that got no response are. |
<!-- END GENERATED -->

### `bt_publish`

The [`bittorrent.client`](#cfg-bittorrent-client)'s publish entries: a request whose path's last
segment is empty or `index.json` gets their index in JSON (each torrent with its `torrent_url`
and `magnet_url`, relative to the index), `<id>.torrent` a .torrent file, `<id>.magnet` a magnet
link as text; another 404, a method but GET and HEAD 405, and 503 while no client runs. `publish`
names the entries served, every entry when left out.

```fit
listener web :8080

route torrents { match { path /torrents/* }; handler bt_publish { publish releases } }
```

<!-- BEGIN GENERATED: routes[].handler<bt_publish>.params -->
<a id="cfg-routes-handler-bt-publish-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `publish` | list of string |  | The publish entries of the bittorrent.client served, by name; a name the client has not is listed in the index with its error. Every entry when left out. |
<!-- END GENERATED -->

### `bt_stream`

A file of a torrent of the [`bittorrent.client`](#cfg-bittorrent-client), served with Range while
it downloads, so that a browser or a player plays it as it streams in (I155):
`<prefix><info hash>/<file path>` (the path as the torrent lists it, its name first),
`<prefix><info hash>/<file index>`, or `<prefix><info hash>/` for the torrent's largest file. A
range's pieces are asked for before any other, the next `readahead_bytes` after them, and a read
waits at most `read_timeout` for them: 504 before the body began, the body cut after. With
`magnet` (which needs `auth`, its `publish` on `bt/<info hash>`), a URL whose `magnet` query is a
magnet link of the path's torrent adds it on the fly, temporary: it downloads only the files
streamed, `max_temporary` and `max_temporary_bytes` bound such torrents, and it is removed with
its data `temporary_ttl` after its last stream ended. 503 while the client does not run, or past
`max_streams`.

```fit
listener web :8080
media_auth site { public play; tokens studio { token 0123456789abcdef-studio; publish bt/* } }

route films { match { path /bt/* }; handler bt_stream { auth site; magnet true } }
```

<!-- BEGIN GENERATED: routes[].handler<bt_stream>.params -->
<a id="cfg-routes-handler-bt-stream-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `auth` | string |  | The media_auth policy every request must satisfy, play on the stream bt/<info hash>: a bearer token, Basic, the token query parameter or the fit_media_token cookie, or, with the policy's url_signing, a URL signed for <prefix><info hash>/. Adding a torrent by magnet link takes publish on the same stream as well. Everyone may play when left out; magnet needs it. |
| `cache_control` | string |  | Sent as Cache-Control with every file. None when left out. |
| `cors` | string |  | Sent as Access-Control-Allow-Origin, as "*", for players on other origins. None when left out. |
| `info_timeout` | duration | `"60s"` | How long a request waits for the info of a torrent added from a magnet link to arrive from peers; past it the answer is 504. 60s when left out. |
| `magnet` | boolean |  | Lets a request add the torrent its path names when the role does not have it, from the magnet link in its magnet query parameter, which must be of that torrent: /bt/<info hash>/?magnet=<link>, escaped. Such torrents are temporary: they download only the files streamed, are bounded by max_temporary and max_temporary_bytes, and are removed with their data temporary_ttl after their last stream ended, and when akit starts. Needs auth, whose publish on bt/<info hash> the request must have. Off when left out. |
| `max_streams` | integer, 0 or more | `32` | The most responses the handler streams at once, each with a thread of its own while it reads; past it a request is answered 503. At most 4096. 32 when left out or 0. |
| `max_temporary` | integer, 0 or more | `4` | The most temporary torrents, added by magnet link on the fly, the role holds at once; past it adding one is answered 503. At most 1000. 4 when left out or 0. |
| `max_temporary_bytes` | integer, 0 or more | `17179869184` | The most bytes the temporary torrents may want of the disk together: a torrent whose files streamed would take it past this is answered 507, and removed when it was just added. 16 GiB when left out or 0. |
| `prefix` | string | `"/bt/"` | The part of the path before a torrent's info hash: with /bt/, /bt/<info hash>/<file path> is a file of the torrent by its path as the torrent lists it, its name first, /bt/<info hash>/<n> its file of index n, and /bt/<info hash>/ its largest file. The info hash is the bittorrent.client role's torrent ID, 40 hex digits. /bt/ when left out. |
| `read_timeout` | duration | `"60s"` | How long a read waits for the piece it needs to arrive: past it a response not begun is answered 504, and one begun is cut short. 60s when left out. |
| `readahead_bytes` | integer, 0 or more | `8388608` | How far past what a response reads the pieces are fetched before all others, nearest first. 64 KiB to 256 MiB. 8 MiB when left out or 0. |
| `temporary_ttl` | duration | `"10m"` | How long a temporary torrent stays after its last stream ended, for the next range a player asks: then it is removed with its data. At most 7 days. 10m when left out. |
<!-- END GENERATED -->

### `bt_tracker`

The [`bittorrent.tracker`](#cfg-bittorrent-tracker) role's HTTP announces and scrapes (BEP 3, 23, 7
and 48): a request whose path's last segment begins with `announce` is an announce, one beginning
with `scrape` a scrape, whatever comes before, so that `/announce` and `/tracker/announce` both
work; another path gets 404. Refusals (a torrent not on the allow-list, a client the tracker's
`access` refuses, a full store) are answered 200 with a failure reason, as BEP 3 has them; 503
while the role does not run. It takes no params: the route's match decides where the tracker
lives, and the route's listeners, TLS and middleware apply as to any handler.

```fit
listener web :8080

route tracker { match { path /tracker/* }; handler bt_tracker }
```

<a id="cfg-routes-handler-bt-tracker-params"></a>

### `sync_ingest`

Hands the bodies posted to its route to the `http` source of the [sync](#sync) pipeline it names
(I178): JSON (an object, an array of objects, or several of them, as NDJSON), or the format of
the source's `codec`, becomes records, and the request is answered 200 with `{"records": n}` only
once every sink of the pipeline has acknowledged them. It answers 503 with `Retry-After` while
the pipeline does not run, when the source's pending requests or bytes are full, or when the
wait passes `timeout`, so that a client that sends a request again until it is answered 200 loses
nothing; 413 past `max_body_bytes`, 415 for a `Content-Type` the source does not read, 400 for a
body it cannot read (nothing of it written), 405 for a method other than `POST`. The body is read
as it comes, without holding an I/O thread; the route's middleware (authentication, limits)
applies as to any handler.

```fit
listener web :8080

route ingest { match { path /ingest }; handler sync_ingest { pipeline events; timeout 10s } }
```

<!-- BEGIN GENERATED: routes[].handler<sync_ingest>.params -->
<a id="cfg-routes-handler-sync-ingest-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `pipeline` | string | required | The sync pipeline whose source, an http source, takes the bodies. While it is not running (not in the config, starting again, or stopped), requests are answered 503. |
| `max_body_bytes` | integer, 0 to 1073741824 | `8388608` | The largest body taken; a larger one is answered 413. 8 MiB when left out or 0. |
| `retry_after` | duration | `"1s"` | The Retry-After a 503 carries, in whole seconds, at least 1. 1s when left out or 0. |
| `timeout` | duration | `"30s"` | How long a request waits for every sink to acknowledge its records before it is answered 503; its records may still be written, and a client sending it again then writes them twice, which an idempotent sink folds. 30s when left out or 0. |
<!-- END GENERATED -->

### `fastcgi`

Answers requests from a FastCGI application, as PHP-FPM is, over TCP or a Unix socket, through a
bounded pool of connections, bodies streamed both ways. `try_files` sends paths that are no script
of their own to a front controller, as most PHP frameworks want. A script whose path has a segment
that starts with a dot is not run but answered 404; `dotfiles: allow` runs it.

```fit
route {
	match { host example.com }
	handler fastcgi {
		address unix//run/php/php-fpm.sock
		root /var/www/app/public
		try_files {path} {path}/index.php /index.php
	}
}
```

<!-- BEGIN GENERATED: routes[].handler<fastcgi>.params -->
<a id="cfg-routes-handler-fastcgi-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `address` | string | required | Where the application listens: a host and port, as "127.0.0.1:9000", or "unix/" and a socket's path, as "unix//run/php/php-fpm.sock". |
| `root` | string | required | The document root, which SCRIPT_FILENAME, DOCUMENT_ROOT and PATH_TRANSLATED are made from, as the application sees it. |
| `connect_timeout` | duration | `"5s"` | How long connecting may take; 5s when left out. A request that times out connecting is answered 504. |
| `dotfiles` | string: `deny`, `allow` | `"deny"` | Whether scripts whose paths have a segment starting with a dot, as /.git/x.php or /.env, run: deny answers a request for one 404, and try_files passes over it, but /.well-known/ under the root; allow runs them as other scripts. On Windows deny also refuses a script with a segment shaped as an 8.3 short name, as GIT~1 for .git, which NTFS may give a dotfile. The path info after a script is not looked at. deny when left out. |
| `env` | map of string |  | More parameters for the application, set after akit's own. |
| `idle_timeout` | duration | `"60s"` | How long an idle connection is kept; 60s when left out. |
| `index` | string | `"index.php"` | The script a path ending in / runs; index.php when left out. |
| `max_conns` | integer, 0 or more | `64` | The most connections to the application, each carrying one request at a time. 64 when left out or 0. |
| `max_header_bytes` | integer, 0 or more | `65536` | The most bytes the response's CGI header may take; past it the request is answered 502. 64 KiB when left out or 0. |
| `max_idle_conns` | integer, 0 or more | `16` | The most idle connections kept for later requests. 16 when left out or 0. |
| `max_pending` | integer, 0 or more | `1024` | How many requests may wait for a connection when max_conns are busy; past it a request is answered 503. 1024 when left out or 0. |
| `response_header_timeout` | duration | `"60s"` | How long the application may take to begin its response; 60s when left out. |
| `response_idle_timeout` | duration | `"60s"` | How long the application may go silent in the middle of a response; 60s when left out. |
| `split_path` | list of string | `[".php"]` | What ends a script's name in a path, the rest being PATH_INFO: "/index.php/a/b" runs /index.php with PATH_INFO /a/b. A static handler on a file system that folds case serves no file with one of these extensions, in any case. [".php"] when left out. |
| `timeout` | duration | `"10m"` | The most a whole exchange may take; 10m when left out. |
| `try_files` | list of string |  | Paths tried in turn, as nginx's try_files, for the script to run: {path} stands for the request's path, and the first whose script exists under root runs; ["{path}", "{path}/index.php", "/index.php"] sends what is no script of its own to the front controller, as most PHP applications want. Looked up on a pool of threads of its own. Left out, the path runs as it is. |
<!-- END GENERATED -->

### `webdav`

Serves a directory over WebDAV (RFC 4918, classes 1 and 2) for Finder, Windows Explorer, davfs2,
rclone and the like, as fit's `webdav` handler, its disk work on a bounded pool; see the
[WebDAV guide](../guides/webdav.md). With `library`, a media library is served read-only in `root`'s place.

<!-- BEGIN GENERATED: routes[].handler<webdav>.params -->
<a id="cfg-routes-handler-webdav-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `allow_propfind_infinity` | boolean |  | Let PROPFIND list a whole tree, Depth infinity, which a request with no Depth header asks for too. Without it such a request is refused 403, as Apache's mod_dav does by default, and clients list one collection at a time. |
| `browse` | boolean | `true` | Answer a browser's GET of a directory with an HTML list of what is in it. False answers it 403, as nginx's autoindex off does; WebDAV clients list with PROPFIND, which is not affected. True when left out. |
| `disk_io_timeout` | duration | `"30s"` | How long a request's disk work may wait for a worker of the pool it runs on before the request is answered 503 with Retry-After, as when the disk is too slow for the requests that keep coming. Once taken up, the work runs as long as the disk takes. 30s when left out. |
| `dotfiles` | string: `allow`, `deny` | `"allow"` | Whether files and directories whose names start with a dot are served: allow serves them as other names, as macOS Finder needs for the ._ and .DS_Store files it writes beside those it copies; deny answers a request for one, or for anything under a dot directory, 404, refuses one as the destination of a COPY or MOVE with 403, and leaves such names out of PROPFIND and listings, though a DELETE, COPY or MOVE of their directory takes them along. On Windows deny also hides a name shaped as an 8.3 short name, as GIT~1 for .git. Names starting with .davprops or .fib-webdav-, the handler's own, are refused 403 either way. allow when left out. |
| `library` | string |  | Serve a media_library read-only, in root's place: the files of its items that can be served, their renditions, audio, subtitles and posters, at their paths under their roots, the roots merged into one tree, for Infuse, Kodi, VLC and the like to browse and play. Listings come from the library's catalog, not the disk, and change as each scan ends; files are read on the library's file pool, as the vod handler reads them, and one changed since the scan is answered 404. With it, only prefix, read_only, dotfiles, browse and the PROPFIND and XML bounds apply. |
| `max_lock_timeout` | duration | `"1h"` | The longest a lock is granted for without a refresh, whatever the client asks. 1h when left out. |
| `max_locks` | integer, 0 or more | `10000` | The most locks the handler holds at once; a LOCK past it is answered 503 with Retry-After. davfs2 takes a lock for each file it opens. 10000 when left out or 0. |
| `max_propfind_responses` | integer, 0 or more | `100000` | The most resources one PROPFIND answers for; past it the answer ends with a 507 for the request's URL. 100000 when left out or 0. |
| `max_upload_bytes` | integer, 0 or more |  | The largest PUT body, in bytes: one whose Content-Length is larger is answered 413 before anything is written, and one streamed past it is given up at once, its temporary file removed and the old content left, and answered 413. Every body is bounded by limits.max_streamed_body_bytes too, 1 GiB by default, which applies to every listener: raise it for larger uploads. No bound of the handler's own when left out or 0. |
| `max_xml_bytes` | integer, 0 or more | `1048576` | The largest XML body of a PROPFIND, PROPPATCH or LOCK, in bytes; a larger one is answered 413. 1 MiB when left out or 0. |
| `prefix` | string |  | The URL path the directory is served under, taken off each request's path and put in front of every href the handler answers with, as /dav. When left out, the route's own: the part before * of its match.path, when its paths all share it, as /dav for ["/dav", "/dav/*"]; / for a route matched otherwise, by path_regexp, expr or nothing. |
| `read_only` | boolean |  | Serve the directory without changing it: OPTIONS, GET, HEAD and PROPFIND are served, and every other method, LOCK included, is answered 405. OPTIONS then reports WebDAV class 1 alone, with which macOS and Windows mount the share read-only. |
| `read_only_users` | list of string |  | Users served as read_only serves everyone: OPTIONS, GET, HEAD and PROPFIND, and every other method answered 405. A user is who the middleware of the route authenticated, as basic_auth's username. |
| `root` | string |  | The directory served. No request reaches outside it, by .. or by a symbolic link that leads out. It must exist. Set root or library. |
| `shared_locks` | [object](#cfg-routes-handler-webdav-params-shared-locks) |  | Keep the locks in Redis rather than in this instance's memory, so that the instances of akit serving one directory, on NFS say, through a load balancer, see each other's: a file one client locked through one instance cannot be changed by another through another. max_locks then bounds all of theirs together. A lock operation that cannot reach Redis is answered 503 with Retry-After. |
| `user_dirs` | boolean |  | Give each user a directory of their own, root/<user>, made on their first request: a user is who a middleware of the route authenticated the request as, and alice is served root/alice as the whole share, reaching nothing of anyone else's, their locks included. A request no middleware authenticated as a user is answered 403, and so is a user whose name cannot be a directory's: empty, starting with a dot, or holding a slash, a backslash, a control character or one of <>:"\|?*, or differing only in case from a user served before. At most 10000 users are served a directory for the life of a config; one past them is answered 503. |
| `write_users` | list of string |  | When set, the only users who may change what they are served; everyone else, a request no middleware authenticated included, is served as read_only serves everyone. A user in read_only_users may not be in it. Anyone may write when left out, but read_only_users. |
<!-- END GENERATED -->

`shared_locks`:

<!-- BEGIN GENERATED: routes[].handler<webdav>.params.shared_locks -->
<a id="cfg-routes-handler-webdav-params-shared-locks"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `redis` | [object](#cfg-routes-handler-webdav-params-shared-locks-redis) | required | The Redis the locks are kept in: Redis 6.2 or later (or Valkey), a standalone server or a primary (not Redis Cluster). Each lock operation is one Lua script run, on Redis's clock. Its maxmemory-policy must not evict keys (noeviction): max_locks bounds them instead. |
| `name` | string |  | Which directory's locks these are: the instances that serve one directory set the same name, and those that serve another a different one. The root's absolute path when left out, which is enough when every instance mounts the directory at the same path. |
| `prefix` | string | `"fit/webdav/"` | What the keys start with, before name. fit/webdav/ when left out. |
| `request_timeout` | duration | `"2s"` | How long a lock operation may wait for Redis, connecting included; past it, or while Redis cannot be reached, the request is answered 503 with Retry-After rather than served as if nothing were locked. 2s when left out. |
<!-- END GENERATED -->

`shared_locks.redis`:

<!-- BEGIN GENERATED: routes[].handler<webdav>.params.shared_locks.redis -->
<a id="cfg-routes-handler-webdav-params-shared-locks-redis"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `address` | string | `"127.0.0.1:6379"` | The server's host and port. 127.0.0.1:6379 when left out. |
| `ca_file` | string |  | A PEM file with the CAs the server's certificate is verified with, over TLS; the system's when left out. |
| `cert_file` | string |  | A PEM file with the client certificate sent over TLS; with key_file. |
| `db` | integer, 0 or more |  | The database selected. 0 when left out. |
| `key_file` | string |  | A PEM file with cert_file's private key. |
| `password_file` | string |  | A file holding the password to authenticate with, read at each connection; none when left out. |
| `tls` | boolean |  | Connect over TLS. |
| `username` | string |  | The ACL user to authenticate as, with password_file; the default user when left out. |
<!-- END GENERATED -->

### `websockify`

Bridges a WebSocket to a TCP service (noVNC, web terminals, game clients) in `binary` (default) or
`base64` subprotocol mode. The target is fixed by `address`, a named `upstream`, or a `tokens` map
selected by `token_param`.

<!-- BEGIN GENERATED: routes[].handler<websockify>.params -->
<a id="cfg-routes-handler-websockify-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `address` | string |  | The TCP service every WebSocket is bridged to, a host and a port, as "127.0.0.1:5900". One of address, upstream and tokens. |
| `connect_timeout` | duration | `"10s"` | How long connecting to the target may take; past it the request is answered 504. With upstream, the upstream's connect_timeout applies instead. 10s when left out or 0. |
| `idle_timeout` | duration | `"10m"` | How long a bridge may carry nothing either way before it is closed: the WebSocket with 1001 and the target's connection with it. 10m when left out or 0. |
| `max_conns` | integer, 0 or more | `1024` | The most WebSockets the handler bridges, or is opening, at once; one past it is answered 503. 1024 when left out or 0. |
| `max_frame_bytes` | integer, 0 to 67108864 | `1048576` | The largest WebSocket frame the client may send, which is what a browser sends a message as; a larger one closes the WebSocket with 1009. Messages are passed on frame by frame, so a message of many frames may be larger. 1 MiB when left out or 0. |
| `name` | string |  | The bridge's name in the metrics, the label bridge of the fit_websockify_ families. The address, the upstream's name, or tokens when left out. |
| `origins` | list of string |  | The origins whose pages may open the WebSocket, as "https://example.com", or "*" for any; a request with another Origin is answered 403, and one without any, which is not from a browser, is let through. When left out, only a page of the host the request is for (its Origin names the request's Host), which keeps other sites from opening it with the user's cookies. |
| `token_param` | string | `"token"` | With tokens, the query parameter that names a request's token, as in /websockify?token=desk1. token when left out. |
| `tokens` | map of string |  | Targets by token, as websockify's token plugin keeps them, each a host and a port: {"desk1": "10.0.0.5:5900"}. The query parameter token_param names a request's token; a request without one, or with one not listed, is answered 403. One of address, upstream and tokens. |
| `upstream` | string |  | The upstream whose addresses the WebSockets are bridged to, picked by its load_balancing; a connect that fails is tried on the next address, up to 3, and its connect_timeout, deny_internal, max_fails and health checks apply. One of address, upstream and tokens. |
<!-- END GENERATED -->

### `forward_proxy`

An HTTP CONNECT proxy for the clients `clients` lists, to the destinations `allow` and `deny`
permit; a listener's [`socks`](#cfg-listeners-socks) does the same for SOCKS. Loopback, link-local
(`169.254.169.254` among them), unspecified and multicast addresses and the host's own are refused
unless `allow` names them; a host name is decided by the address it was connected to, before
anything is sent.

The proxy has no authentication of its own (no `Proxy-Authorization`, SOCKS5 without methods):
`clients` alone says who may use it, so keep it to the hosts meant to. Private ranges (`10.0.0.0/8`,
`172.16.0.0/12`, `192.168.0.0/16`, `100.64.0.0/10`, `fc00::/7`) are reachable unless `deny` lists
them, as in fit: a proxy whose clients come from outside should deny the internal network, as
`deny 10.0.0.0/8 172.16.0.0/12 192.168.0.0/16 100.64.0.0/10 fc00::/7`
([threat model, L6](../security/threat-model.md#known-limitations)).

```fit
listener web :8080

route {
	match { method CONNECT }
	handler forward_proxy { clients 10.0.0.0/8; allow *.example.com; ports 443 }
}
```

<!-- BEGIN GENERATED: routes[].handler<forward_proxy>.params -->
<a id="cfg-routes-handler-forward-proxy-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `clients` | list of string | required | The addresses and CIDR ranges of the clients that may use the proxy, as "10.0.0.0/8"; others are answered 403. |
| `allow` | list of string |  | The destinations the proxy connects to: host names, "*.example.com" for every name below example.com, IP addresses and CIDR ranges, which also hold the address a host name resolves to. Every destination deny does not hold when left out, but for loopback, link-local (169.254.169.254, the metadata service of most clouds, among them), unspecified and multicast addresses and the host's own, which are refused unless a range here lies inside theirs, as "127.0.0.0/8" does and "0.0.0.0/0" does not, or, for the host's own, names that address alone; others are answered 403, or 502 for a host name whose address decides. |
| `connect_timeout` | duration | `"10s"` | How long resolving and connecting to a destination may take; past it the request is answered 504. 10s when left out. |
| `deny` | list of string |  | Destinations refused, written as in allow, whatever allow holds. |
| `idle_timeout` | duration | `"5m"` | How long a tunnel may carry nothing either way before it and its connection to the destination are closed. 5m when left out. |
| `ports` | list of integer |  | The destination ports allowed; any when left out. |
<!-- END GENERATED -->

### `whip`

Takes WebRTC streams published with WHIP (RFC 9725) into akit's media server, `webrtc.media`, by
name: the stream's `stream`, or the last segment of the POST's path. `akit run` serves it (I113),
a POST's credentials checked by `auth` (publish), a `media_auth` policy (I126).

<!-- BEGIN GENERATED: routes[].handler<whip>.params -->
<a id="cfg-routes-handler-whip-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `auth` | string |  | The media_auth policy a POST must satisfy to publish the stream: its credentials, a bearer token or a user and password, need publish on the stream's name, or the policy makes publish public. Missing or bad credentials are answered 401 with a Bearer challenge, others 403. A session's URL takes its DELETE without credentials: its ID, 128 random bits, is the capability. Everyone may publish when left out, as the route's middleware allow. |
| `stream` | string |  | The stream's name. When left out, the name is the last segment of the path a POST is sent to, as cam1 in /whip/cam1 on a route of /whip/*: one route takes every stream. A session's URL is the path of its POST followed by its ID, which the route must match too, as /live/* beside /live. |
<!-- END GENERATED -->

### `whep`

Plays the streams of `webrtc.media` to viewers with WHEP, by name, as `whip` takes them; `auth`
checks play (I126).

<!-- BEGIN GENERATED: routes[].handler<whep>.params -->
<a id="cfg-routes-handler-whep-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `auth` | string |  | The media_auth policy a POST must satisfy to play the stream: its credentials need play on the stream's name, or the policy makes play public. Missing or bad credentials are answered 401 with a Bearer challenge, others 403. A session's URL takes its DELETE without credentials, as whip's. Everyone may play when left out, as the route's middleware allow. |
| `stream` | string |  | The stream's name. When left out, the name is the last segment of the path a POST is sent to, as cam1 in /whep/cam1 on a route of /whep/*: one route plays every stream. A session's URL is the path of its POST followed by its ID, which the route must match too, as /watch/* beside /watch. |
<!-- END GENERATED -->

### `webrtc_proxy`

Passes WHIP and WHEP to the media servers of an upstream, and relays their peers' media through
`webrtc.proxy`'s one UDP port. `akit run` serves it (I114); an offer is checked by `auth` and
`action` before a media server sees it (I126).

<!-- BEGIN GENERATED: routes[].handler<webrtc_proxy>.params -->
<a id="cfg-routes-handler-webrtc-proxy-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `upstream` | string | required | The upstream of the media servers, picked by its load balancing for each offer: akit's own whip and whep, or any WHIP or WHEP server. Its health checks and timeouts apply. |
| `action` | string: `publish`, `play` |  | What an offer asks of auth: publish for a WHIP endpoint, play for a WHEP one. Required with auth. |
| `auth` | string |  | The media_auth policy an offer must satisfy before it is sent to a media server: its credentials need action on the stream, the last segment of the POST's path, which must then be 1 to 128 letters, digits, '.', '_', '~' and '-', decoded, or the offer is answered 400. Missing or bad credentials are answered 401 with a Bearer challenge, others 403. A session's URL is passed on without credentials, its ID being the capability; the request's Authorization goes on to the media server as it came. Everyone may when left out, as the route's middleware allow. |
| `max_sdp_bytes` | integer, 0 or more | `32768` | The largest request and answer passed on, an offer and an answer among them; a larger request is answered 413, and a larger answer 502. 32 KiB when left out or 0. |
| `media_addrs` | map of string |  | The address akit relays a media server's peers to, by the media server's address in the upstream, as {"10.0.0.2:8080": "10.0.0.2:8189"}, or an IP alone, which takes the port of its answer's candidate. When left out, the answer's first host candidate, or server-reflexive one, IPv4 first. |
| `timeout` | duration | `"10s"` | The most a request may take, from its last byte to the media server's answer read whole; past it, it is answered 504. 10s when left out. |
<!-- END GENERATED -->

### `media_tokens`

A route a site's backend calls, behind a middleware that authenticates it (`jwt`, `basic_auth`,
`forward_auth`, or `client_cert` without `optional`), to sign `media_auth` tokens in batches
(`POST <prefix>`, with `key` naming a key of the policy's keyring) and to revoke the tokens of the
policy's secret, of one key or of all keys (`POST <prefix>/revoke`), a new secret written to its
`secret_file` first (I143). The policy needs `secret_file`, or a keyring whose keys each have one.
Since I144 it signs playback URLs too (`POST <prefix>/urls`, with `url_base` and `url_prefixes`), for a
policy with `url_signing`.

```fit
listener web :8080
media_auth site { keys { key a; secret_file /etc/akit/media-a }; keys { key b; secret_file /etc/akit/media-b } }

route tokens {
	match { path /media-tokens /media-tokens/* }
	middleware basic_auth { users { username api; password_hash "$2y$04$n.ddWQ.hfkNRsx7o3Y1w3eongqIP2oVF8Ka9OEQQwsoVnWY6O.jlW" } }
	handler media_tokens { auth site; prefixes mtg-; max_ttl 2h }
}
```

<!-- BEGIN GENERATED: routes[].handler<media_tokens>.params -->
<a id="cfg-routes-handler-media-tokens-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `auth` | string |  | The media_auth policy that signs the tokens, as whip's auth names one: it must set secret_file, or a keyring whose keys each set secret_file, so that a revoke can rotate a secret file and outlive a restart. |
| `max_body_bytes` | integer, 256 to 1048576 | `65536` | The largest request body the route takes; a larger one is answered 413. 64 KiB when left out. |
| `max_tokens` | integer, 1 to 1000 | `100` | The most tokens one request may ask for; more is answered 400. 100 when left out. |
| `max_ttl` | duration | `"24h"` | The longest a request may ask a token to be good for; a longer ttl is answered 400. 24h when left out. |
| `prefix` | string | `"/media-tokens"` | The path the route serves under: the route must match it and what is below it, as /media-tokens and /media-tokens/*; a request outside it gets 404. /media-tokens when left out. |
| `prefixes` | list of string |  | The stream-name prefixes this route may sign for: every publish and play pattern of a request must start with one of them, so that a token cannot be signed for a stream outside them, as mtg- for mtg-42-*. Any valid pattern when left out. |
| `revoke_timeout` | duration | `"10s"` | How long a revoke may wait for the secret file's write before it is answered 504; the write, one at a time on a pool of its own, never blocks a worker. 10s when left out. |
| `url_base` | string |  | What the URLs <prefix>/urls answers start with, before their paths: the scheme and host viewers reach akit's vod, hls and httpflv routes at, as https://media.example.com. The paths and their queries alone when left out. |
| `url_prefixes` | list of string |  | The path prefixes <prefix>/urls may sign URLs for: every path of a request must start with one of them, as /vod/films/, so that a URL cannot be signed for a resource outside them. Any path when left out. |
<!-- END GENERATED -->

### `vod`

Serves a media library's items as video on demand over HLS (I142):
`/vod/films/films/bbb/index.m3u8` is the multivariant playlist of the item `films/bbb` of the
library `films`; its renditions' media playlists of fMP4 or MPEG-TS segments, cut at keyframes by
akio-media's planner near `segment_duration`, their initialization sections, its subtitles as
WebVTT, its poster and the files themselves with ranges. With `encrypt` (I147), its segments are
AES-128 under the item's key of the library's secret, fit's byte for byte, served as `aes.key`.

```fit
listener web :8080
media_library films { roots /srv/media/films }

route vod { match { path /vod/* }; handler vod { library films } }
```

<!-- BEGIN GENERATED: routes[].handler<vod>.params -->
<a id="cfg-routes-handler-vod-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `library` | string | required | The media_library whose items are served. |
| `auth` | string |  | The media_auth policy every request, playlist, segment, subtitle and file, must satisfy, play on the stream vod/<library>/<id>: a bearer token, Basic, the token query parameter or the fit_media_token cookie. A playlist fetched with a token in its query names its playlists, segments and subtitles with the token too, so that a player that sends no header (Safari, ffmpeg) plays on. With the policy's url_signing, a signed URL of the item plays too, and its playlists hand what they name a grant of their own. Everyone may play when left out. |
| `cache_control` | string |  | Sent as Cache-Control with every playlist, segment, subtitle and file, so that a CDN keeps them, as "public, max-age=86400": they change only when their file does, which their ETag and Last-Modified say. None when left out. |
| `container` | string: `fmp4`, `ts` | `"fmp4"` | The segments of index.m3u8: fmp4, fragmented MP4 for H.264, H.265, AV1, AAC and Opus, or ts, MPEG-TS for H.264, H.265, AAC and Opus, for older players. Either is played by its own name too, index.fmp4.m3u8 and index.ts.m3u8. fmp4 when left out. |
| `cors` | string |  | Sent as Access-Control-Allow-Origin, as "*", for players on other origins. None when left out. |
| `encrypt` | boolean |  | Encrypts the segments with AES-128 (METHOD=AES-128), fMP4 and MPEG-TS alike, each item under a key of its own derived from the library's secret, which the media playlists name as aes.key in the item's directory and the handler serves only to a request auth lets play that item: segments copied, as a CDN keeps them, do not play without it. The files themselves are then not served; initialization sections, subtitles and posters stay clear. Needs auth and the library's secret or secret_file. Off when left out. **akit:** Run by `akit run` (I147): the keys and IVs are fit's byte for byte, given the same library name and secret, so a key fetched from fit decrypts akit's segments and the other way round. A segment's ETag carries the keys' ID, so a new secret makes new ETags (decision 043). |
| `max_cache_bytes` | integer, 0 or more | `268435456` | The most memory the handler keeps of what it builds from the files, for the next request: how each is cut into segments, its playlists, its segments and subtitles, the least recently used dropped; and of what it is building. 256 MiB when left out or 0. **akit:** What is being built holds none of it: builds are bounded by the library's file pool and `max_segment_bytes`, and what is built is admitted when done (decision row 90). |
| `max_segment_bytes` | integer, 0 or more | `33554432` | The largest segment: one that would be larger is cut at an earlier keyframe, or without one when there is none. 64 KiB to 1 GiB, and at most a quarter of max_cache_bytes. 32 MiB when left out or 0. **akit:** A segment whose samples pass it is answered 500 rather than cut at an earlier keyframe, as akio-media's planner cuts by time alone (decision row 90). |
| `prefix` | string |  | The part of the path before an item's ID: with /vod/films/, /vod/films/films/bbb/index.m3u8 is the playlist of the item films/bbb. /vod/<library>/ when left out. |
| `segment_duration` | duration | `"4s"` | About how long segments are: a file with video is cut at the keyframe nearest this after a segment's start, so set it to the keyframe interval the files were made with, or a multiple of it. 1s to 60s. 4s when left out. **akit:** akit cuts with akio-media's planner: a segment starts at the first keyframe at least this long after the one before (ffmpeg's `-hls_time`), where fit cuts at the keyframe nearest it; the last segment ends with the file's latest track (decision row 90). |
| `timeout` | duration | `"30s"` | How long a request may wait for what it needs to be read and built on the library's file pool; past it the answer is 503. 30s when left out. **akit:** Timed by a thread of akit-media's own until akio gives handlers a timer (akio A296). |
<!-- END GENERATED -->

### `httpflv`

Plays the streaming role's streams as HTTP-FLV, and as WebSocket-FLV to a WebSocket upgrade:
`/live/cam.flv` plays `live/cam`. A player's credentials (a bearer token, Basic, `?token=` or the
`akit_media_token` cookie) are checked by `auth`; without the role running, 503 (I123).

```fit
listener web :8080
media_auth live { public play }

route flv { match { path /live/* }; handler httpflv { auth live; cors * } }
```

<!-- BEGIN GENERATED: routes[].handler<httpflv>.params -->
<a id="cfg-routes-handler-httpflv-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `auth` | string |  | The media_auth policy a player must satisfy, play on the stream's path: a bearer token, Basic, the token query parameter (/live/cam.flv?token=T) or the fit_media_token cookie. 401 with a Bearer challenge without credentials, 403 when they do not allow it. With the policy's url_signing, a signed URL of the stream plays too. Everyone may play when left out, as the route's middleware allow. |
| `cors` | string |  | Sent as Access-Control-Allow-Origin, which a web player on another origin (flv.js, mpegts.js) needs, as "*". None when left out. |
| `prefix` | string |  | The part of the path before the stream's: with /flv/, /flv/live/cam.flv plays live/cam. / when left out: /live/cam.flv plays live/cam, the stream rtmp://host/live/cam publishes. |
| `wait` | duration |  | How long a player may wait for a stream with no publisher yet, or for the next one after its publisher leaves. 404 at once for a stream without a publisher when left out. |
<!-- END GENERATED -->

### `hls`

Plays the streaming role's streams over HLS: `/hls/live/cam/index.m3u8` with `prefix /hls/`,
fMP4 segments or MPEG-TS ones (`format`, the other with `?format=`), Low-Latency HLS with
`part_duration`. A playlist fetched with `?token=` names what it lists with the token too (I123).

```fit
listener web :8080
media_auth live { public play }

route hls { match { path /hls/* }; handler hls { prefix /hls/; auth live } }
```

<!-- BEGIN GENERATED: routes[].handler<hls>.params -->
<a id="cfg-routes-handler-hls-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `auth` | string |  | The media_auth policy every request, playlist and segment, must satisfy, play on the stream's path: a bearer token, Basic, the token query parameter or the fit_media_token cookie. A playlist fetched with a token in its query names its playlists, segments and parts with the token too, so that a player that sends no header (Safari, ffmpeg) plays on. With the policy's url_signing, a signed URL of the stream plays too, and its playlists hand what they name a grant of their own. Everyone may play when left out. |
| `cors` | string |  | Sent as Access-Control-Allow-Origin, as "*", for players on other origins. None when left out. |
| `format` | string: `fmp4`, `ts` |  | The segment format of a playlist's URL without a format query parameter: fmp4, fragmented MP4 for H.264, H.265, AV1, AAC and Opus, or ts, MPEG-TS for H.264, H.265, AAC and Opus. The other is played with ?format=ts or ?format=fmp4. fmp4 when left out. |
| `idle_timeout` | duration | `"30s"` | How long a stream's segmenting runs without a request before it stops. 30s when left out. |
| `max_bytes` | integer, 0 or more | `33554432` | The bytes of segments one stream and format holds; the oldest go first. 32 MiB when left out or 0. |
| `part_duration` | duration |  | Turns on Low-Latency HLS with parts this long, 200ms to 1s being usual: blocking playlist reloads, EXT-X-PART and preload hints. Off when left out. |
| `play_wait` | duration |  | How long a playlist request may wait for a stream with no publisher yet. 404 at once when left out. |
| `playlist_size` | integer, 0 to 100 | `6` | How many segments a playlist lists. 6 when left out or 0. |
| `prefix` | string |  | The part of the path before the stream's: with /hls/, /hls/live/cam/index.m3u8 is the playlist of live/cam. / when left out. |
| `target_duration` | duration | `"2s"` | How long segments are: a stream with video is cut at the first key frame after it. Set it to the key frame interval. 2s when left out. |
<!-- END GENERATED -->

### `stream_whip`

Takes WebRTC streams published with WHIP (RFC 9725) into the streaming role's hub, which plays them
over every protocol: a POST of an offer to `/whip/live/cam` publishes `live/cam`, its credentials
checked by `auth` (publish). The answer's `Location` is the POST's path followed by the session's
ID, which takes PATCH (trickle ICE) and DELETE without credentials; the route must match it too.
It needs `streaming.webrtc`, without which it answers 503 (I124).

```fit
listener web :8080
media_auth live { public play; tokens studio { token 0123456789abcdef-studio; publish live/* } }
streaming { webrtc { listen :8188 } }

route whip { match { path /whip/* }; handler stream_whip { auth live } }
```

<!-- BEGIN GENERATED: routes[].handler<stream_whip>.params -->
<a id="cfg-routes-handler-stream-whip-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `auth` | string |  | The media_auth policy a POST must satisfy, publish on the stream's path: a bearer token, Basic, the token query parameter or the fit_media_token cookie. 401 with a Bearer challenge without credentials, 403 when they do not allow it. A session's URL takes PATCH and DELETE without credentials, its random ID being the capability (RFC 9725). Everyone may publish when left out, as the route's middleware allow. |
| `prefix` | string |  | The part of the path before the stream's. /whip/ when left out. |
| `stream` | string |  | The stream's path. When left out, it is the path after prefix a POST is sent to, as live/cam in /whip/live/cam. A session's URL is the path of its POST followed by its ID, which the route must match too. |
<!-- END GENERATED -->

### `stream_whep`

Plays the streaming role's streams to WebRTC viewers with WHEP, whatever they were published over:
a POST of an offer to `/whep/live/cam` plays `live/cam` (H.264, H.265, VP8, VP9, AV1, Opus and
G.711; AAC is not sent), its credentials checked by `auth` (play), as `stream_whip`'s (I124).

```fit
listener web :8080
media_auth live { public play }
streaming { webrtc { listen :8188 } }

route whep { match { path /whep/* }; handler stream_whep { auth live } }
```

<!-- BEGIN GENERATED: routes[].handler<stream_whep>.params -->
<a id="cfg-routes-handler-stream-whep-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `auth` | string |  | The media_auth policy a POST must satisfy, play on the stream's path, as stream_whip's. A session's URL takes PATCH and DELETE without credentials. Everyone may play when left out. |
| `prefix` | string |  | The part of the path before the stream's. /whep/ when left out. |
| `stream` | string |  | The stream's path. When left out, it is the path after prefix a POST is sent to, as live/cam in /whep/live/cam. A session's URL is the path of its POST followed by its ID, which the route must match too. |
<!-- END GENERATED -->

### `media_pages`

akit's media pages under `prefix` (I125): an index with a login, a room call, and publish and play
pages over WHIP and WHEP (`whip` and `whep`, the WebRTC track's or the streaming role's), built into
the binary, fit's renamed (decision 037). Behind them, a login against the `auth` policy's users,
which answers a token the policy signs, set as the HttpOnly cookie `akit_media_token` too, and a
room API through which the members of a call announce their microphone and camera, follow the
room with Server-Sent Events and talk in its chat. With `libraries` and `channels` (I148), a library
page lists the media libraries' items and the streaming role's channels the viewer may play, and a
player page plays them with hls.js, through URLs signed for the viewer with the policy's
`url_signing` ([the media library guide](../guides/media-library.md)).

```fit
listener web :8080
media_auth live { users ann { password ann-password; publish room1-*; play room1-* } }

route media { match { path /media /media/* }; handler media_pages { auth live; login true } }
```

<!-- BEGIN GENERATED: routes[].handler<media_pages>.params -->
<a id="cfg-routes-handler-media-pages-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `auth` | string |  | The media_auth policy the room API checks, and the pages' login and tokens belong to: joining a room and following it needs play on <room>-*, announcing that one publishes publish on <room>-<name>, as the WHIP and WHEP endpoints the pages use check with their own auth, which should name the same policy. Everyone may use the room API when left out, as the route's middleware allow. |
| `cam_default` | boolean |  | Whether a member's camera is on when it joins a call in the pages: off when left out, for the member to switch on, and a publisher sends a frame with its name while it is off, so a switch never renegotiates. The URL's cam=0 or cam=1 overrides it. |
| `channels` | boolean |  | List the streaming role's channels on the library page too, those the viewer may play, with what each plays now and next, played from hls, which must be set, through a playback URL signed for the viewer as an item's is. Off when left out. |
| `chat` | boolean | `true` | Whether a room call has a chat: the pages show it, and the room API carries the members' text messages and small files between them. False answers the chat's API 404 and shows no chat window. True when left out. |
| `hls` | string |  | The URL of a stream's HLS playlist, {stream} standing for its name, as /hls/{stream}/index.m3u8 for the streaming role's hls handler: the play page plays it where the browser plays HLS itself, with the page's token. None when left out. |
| `ice_servers` | list of [object](#cfg-routes-handler-media-pages-params-ice-servers) |  | STUN and TURN servers the pages' PeerConnections use, as a browser's iceServers. None when left out: akit's media server is an ICE lite agent that browsers reach directly, and tells them of its own ICE servers in its answers' Link headers. |
| `libraries` | list of string |  | The media_library names whose items the library page lists, at most 16: those the viewer may play, play on vod/<library>/<id> under auth, that can be served, with their posters, searched and paged; the player page plays one with hls.js, vendored in the binary. With the auth policy's url_signing, and playing not public, the player plays through a playback URL the pages sign for the viewer, its address and a session of its own, good for url_signing's ttl, whose playlists hand the player its grant; otherwise through the plain URL, which the login's cookie lets in. None when left out: no library page. |
| `links` | list of [object](#cfg-routes-handler-media-pages-params-links) |  | Further URLs the publish and play pages show for a stream, for tools outside the browser, as the streaming role's RTMP, RTSP, SRT and HTTP-FLV ones: {stream} stands for the stream's name, {token} for the page's token, {host} for the host the page was loaded from. |
| `login` | boolean |  | Show a login form for the users of the auth policy: a right password is answered with a token the policy signs, for its token_ttl, set as the HttpOnly cookie fit_media_token (SameSite=Strict, Secure over TLS), which the WHIP, WHEP and HLS requests of the pages carry, and handed to the page too. Without it the pages ask for a token instead, as akit media-token prints, when auth needs one. **akit:** The cookie is `akit_media_token` (decision 037); the pages send their chat's member in `X-Akit-Member` and `X-Akit-Room-Key`. |
| `max_file_bytes` | integer, 1024 to 33554432 | `5242880` | The largest file a member may send in a room's chat, in bytes; a larger one is answered 413, and the page refuses it before sending. 5 MiB (5242880) when left out. **akit:** A file's body is read whole by the listener, within its `max_body_bytes`, before its member is checked, where fit checks the member and reserves the bytes before it reads the body: a file past the listener's `max_body_bytes` is answered 413 by the listener. |
| `max_members` | integer, 1 to 256 | `16` | How many members a room may have; a join past it is answered 503. A room may have twice as many watchers, its members' event streams among them. 16 when left out. |
| `max_message_bytes` | integer, 256 to 65536 | `1024` | The largest body a request of the room API or the login may have, in bytes; a larger one is answered 413. 1024 when left out. |
| `max_rooms` | integer, 1 or more | `64` | How many rooms may have members or watchers at once; a join or a watch past it is answered 503. 64 when left out. |
| `member_ttl` | duration | `"30s"` | How long a member stays in its room without a heartbeat: the pages send one every third of it. 30s when left out. |
| `mic_default` | boolean |  | Whether a member's microphone is on when it joins a call in the pages: off when left out, for the member to switch on, and a publisher sends a silent track while it is off, so a switch never renegotiates. The URL's mic=0 or mic=1 overrides it. |
| `pages` | boolean | `true` | Serve the pages: the index, the call, the publish and the play pages, and their script and style. False serves none of them: their paths answer 404, for a deployment whose page is its own; the login and the room API stay, for that page. True when left out. |
| `prefix` | string | `"/media"` | The path the pages are served under, which the route must match with what is below it, as /media/* beside /media; a request outside it gets 404. /media when left out. |
| `stall_timeout` | duration | `"30s"` | How long a room's event stream may wait for its browser to take what it was sent before it is cut off. 30s when left out. **akit:** A reload keeps the rooms and their event streams, which go on under the new config: akit does not drain them as fit does. |
| `title` | string |  | The pages' title; akit media when left out. **akit:** `akit media` when left out (decision 037). |
| `vod` | string | `"/vod/{library}/{id}/index.m3u8"` | The URL of an item's multivariant playlist, as a vod handler serves it, {library} standing for its library's name and {id} for its ID: a path on this server or an http or https URL, ending in {id}/ and the playlist's name. The item's poster is beside it, poster and its extension. /vod/{library}/{id}/index.m3u8 when left out, the vod handler's own prefix. |
| `whep` | string | `"/whep/{stream}"` | The URL streams are played from with WHEP, {stream} standing for the stream's name. /whep/{stream} when left out. |
| `whip` | string | `"/whip/{stream}"` | The URL streams are published to with WHIP, {stream} standing for the stream's name: a whip handler's, or stream_whip's for the streaming role, on this server or another. /whip/{stream} when left out. |
<!-- END GENERATED -->

<!-- BEGIN GENERATED: routes[].handler<media_pages>.params.links[] -->
<a id="cfg-routes-handler-media-pages-params-links"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `name` | string | required | What the URL is, as RTMP or SRT. |
| `url` | string | required | The URL, with {stream}, {token} and {host} filled in by the page. |
<!-- END GENERATED -->

<!-- BEGIN GENERATED: routes[].handler<media_pages>.params.ice_servers[] -->
<a id="cfg-routes-handler-media-pages-params-ice-servers"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `urls` | list of string | required | The server's stun:, stuns:, turn: or turns: URLs. |
| `credential` | string |  | A TURN server's password. |
| `username` | string |  | A TURN server's username. |
<!-- END GENERATED -->

## Middleware

A route's `middleware` is a list of these, each named by `module`, with its `params`, which a
request passes through in order before the handler; a middleware may answer itself, as
authentication does when it refuses. Each route's chain is built when the config is loaded.

<!-- BEGIN GENERATED: modules:routes[].middleware[] -->
| Module | Status |
| --- | --- |
| `basic_auth` | supported: [params](#cfg-routes-middleware-basic-auth-params) |
| `body_limit` | supported: [params](#cfg-routes-middleware-body-limit-params) |
| `cache` | supported: [params](#cfg-routes-middleware-cache-params) |
| `circuit_breaker` | supported: [params](#cfg-routes-middleware-circuit-breaker-params) |
| `client_cert` | supported: [params](#cfg-routes-middleware-client-cert-params) |
| `compress` | supported: [params](#cfg-routes-middleware-compress-params) |
| `concurrency_limit` | supported: [params](#cfg-routes-middleware-concurrency-limit-params) |
| `forward_auth` | supported: [params](#cfg-routes-middleware-forward-auth-params) |
| `headers` | supported: [params](#cfg-routes-middleware-headers-params) |
| `jwt` | supported: [params](#cfg-routes-middleware-jwt-params) |
| `rate_limit` | supported: [params](#cfg-routes-middleware-rate-limit-params) |
| `redirect` | supported: [params](#cfg-routes-middleware-redirect-params) |
| `rewrite` | supported: [params](#cfg-routes-middleware-rewrite-params) |
| `wasm` | supported: [params](#cfg-routes-middleware-wasm-params) |
<!-- END GENERATED -->

### `basic_auth`

Asks for a user name and password, checked against bcrypt hashes (`htpasswd -B` makes them) on
akio's pool, never on an I/O thread.

```fit
route {
	match { host example.com; path /admin/* }
	middleware basic_auth {
		realm admin
		users {
			username alice
			password_hash $2a$14$Zkx19XLiW6VYouLHR5NmfOFU0z2GTNmpkT/5qqR7hx4IjWJPDhjvG
		}
		user_header X-User
	}
	handler respond { body hello }
}
```

<!-- BEGIN GENERATED: routes[].middleware[]<basic_auth>.params -->
<a id="cfg-routes-middleware-basic-auth-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `users` | list of [object](#cfg-routes-middleware-basic-auth-params-users) | required | The users allowed in, with their passwords' bcrypt hashes. |
| `forward_authorization` | boolean |  | Leave the Authorization field, with the password, on the request the handler sees; it is removed when left out. |
| `realm` | string | `"akit"` | The realm the browser shows when it asks for a user and password; akit when left out. **akit:** fit's default is `fit`, renamed (decision 037). |
| `user_header` | string |  | A request field to set to the user's name for the handler, and the upstream a proxy sends the request to; any the client sent, also spelled with _ for -, is replaced. |
<!-- END GENERATED -->

#### `users[]` in `basic_auth`

<!-- BEGIN GENERATED: routes[].middleware[]<basic_auth>.params.users[] -->
<a id="cfg-routes-middleware-basic-auth-params-users"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `password_hash` | string | required | The bcrypt hash of the user's password, as htpasswd -B makes it. |
| `username` | string | required | The user's name; it may not contain a colon. |
<!-- END GENERATED -->

### `body_limit`

A route's own limit on request bodies, below the listeners' `limits.max_body_bytes`.

```fit
listener web :8080

route {
	match { path /upload }
	middleware body_limit { max_bytes 100000000 }
	handler respond { body ok }
}
```

<!-- BEGIN GENERATED: routes[].middleware[]<body_limit>.params -->
<a id="cfg-routes-middleware-body-limit-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `max_bytes` | integer, 0 or more | required | The most bytes a request's body may have. |
<!-- END GENERATED -->

### `cache`

Keeps responses by RFC 9111's rules, in a bounded memory tier shared by the routes of a zone and,
with `disk`, on disk, on a pool of its own; one request fetches what many ask for at once (the cache
lock), and the rest wait for it; answers stale while refreshing, or when the upstream fails, if told
to. Purged through the Admin API's `POST /cache/purge`, by URL, URL prefix, tag or zone. The
[caching guide](../guides/caching.md) has more.

```fit
listener web :8080

upstream app 127.0.0.1:9000

route {
	match { path /assets/* }
	middleware cache {
		zone assets
		max_bytes 256MiB
		default_ttl 10m
		stale_while_revalidate 1m
		disk { path cache/assets; max_bytes 10GiB }
	}
	handler proxy { upstream app }
}
```

<!-- BEGIN GENERATED: routes[].middleware[]<cache>.params -->
<a id="cfg-routes-middleware-cache-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `default_ttl` | duration |  | How long a response is fresh for when it gives no lifetime of its own (no s-maxage, max-age or Expires) and its status allows one to be assumed (200, 203, 300, 301, 308, 404, 405, 410, 414, 501): in place of a tenth of the time since its Last-Modified, at most a day, which is used when this is left out. |
| `disable_lock` | boolean |  | Lets every request that misses fetch for itself. When left out, a request that misses while another fetches the same response waits for that fetch, up to lock_timeout, and is answered from what it keeps (a cache lock), so that many requests for a response not kept make one fetch. |
| `disk` | [object](#cfg-routes-middleware-cache-params-disk) |  | A disk tier for the zone: every response kept in memory is written to disk too, on a pool of threads of its own, and one the memory no longer holds is read back from disk, on that pool, and kept in memory again. None when left out. Caches of one zone take the disk of the last one loaded. |
| `lock_timeout` | duration | `"5s"` | How long a request waits for another's fetch of its response before it goes on to fetch for itself. 5s when left out. |
| `max_bytes` | integer, 0 or more | `134217728` | The most bytes the zone keeps in memory, bodies, fields and keys counted; past it the least recently used responses go. 128 MiB when left out or 0. Caches of one zone take the size of the last one loaded. |
| `max_entry_bytes` | integer, 0 or more | `1048576` | The largest body kept; a larger response goes to its client without being kept. At most a sixteenth of max_bytes. 1 MiB when left out or 0. |
| `max_entry_size` | integer, 0 or more | `1048576` | Deprecated. Renamed max_entry_bytes; the old name goes in config version 2. |
| `max_size` | integer, 0 or more | `134217728` | Deprecated. Renamed max_bytes; the old name goes in config version 2. |
| `stale_if_error` | duration |  | How long past its lifetime a response may still be answered when fetching it again fails, with no response or a 500, 502, 503 or 504, for a response that does not say how long itself (Cache-Control stale-if-error, RFC 5861). None when left out. |
| `stale_while_revalidate` | duration |  | How long past its lifetime a response may still be answered while the cache fetches it again in the background, for a response that does not say how long itself (Cache-Control stale-while-revalidate, RFC 5861). None when left out. A response that says must-revalidate, proxy-revalidate or s-maxage is never answered stale. |
| `zone` | string | `"default"` | The store responses are kept in. Caches of the same zone, in one route or several, share it, its size and its keys; it is kept across reloads while a cache uses it. default when left out. |
<!-- END GENERATED -->

#### `disk` in `cache`

<!-- BEGIN GENERATED: routes[].middleware[]<cache>.params.disk -->
<a id="cfg-routes-middleware-cache-params-disk"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `path` | string | required | The directory the zone's responses are kept in, made if it is missing. It is the zone's alone: no other zone may name it. What it holds is found again when akit starts. |
| `max_bytes` | integer, 0 or more | `1073741824` | The most bytes the zone keeps on disk; past it the least recently used responses go. 1 GiB when left out or 0. |
| `max_entries` | integer, 0 or more | `100000` | The most responses the zone keeps on disk, which bounds the memory their index takes, a few hundred bytes each. 100000 when left out or 0. |
| `max_size` | integer, 0 or more | `1073741824` | Deprecated. Renamed max_bytes; the old name goes in config version 2. |
<!-- END GENERATED -->

### `circuit_breaker`

Answers 503 at once while too many of a route's requests fail or are slow, then lets a few
through to try again.

```fit
listener web :8080

upstream app 127.0.0.1:9000

route {
	middleware circuit_breaker {
		window 10s
		error_ratio 0.5
		slow_threshold 2s
		open_duration 30s
	}
	handler proxy { upstream app }
}
```

<!-- BEGIN GENERATED: routes[].middleware[]<circuit_breaker>.params -->
<a id="cfg-routes-middleware-circuit-breaker-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `error_ratio` | number, 0 to 1 | `0.5` | The share of failures in the window that opens it; 0.5 when left out. |
| `half_open_requests` | integer, 1 or more | `5` | How many requests it lets through, half-open, that must all fare well for it to close; 5 when left out. Others are answered 503 meanwhile. |
| `min_requests` | integer, 1 or more | `20` | How many requests the window must have counted before it can open; 20 when left out. |
| `open_duration` | duration | `"30s"` | How long it stays open before letting requests through to try; 30s when left out. |
| `slow_ratio` | number, 0 to 1 | `0.5` | With slow_threshold, the share of slow responses in the window that opens it; 0.5 when left out. |
| `slow_threshold` | duration |  | A response that takes longer than this to begin counts as slow; none is when left out. |
| `statuses` | list of integer |  | The statuses that count as failures; 500 to 599 when left out. |
| `window` | duration | `"10s"` | How far back requests are counted, in ten steps; 10s when left out. |
<!-- END GENERATED -->

### `client_cert`

Requires a client certificate on a route of a listener whose `tls.client_auth` mode is
`verify_if_given`, and passes its subject on.

```fit
listener mtls :8443 http/1.1 h2 {
	tls {
		certificates { cert_file certs/example.com.pem; key_file certs/example.com.key }
		client_auth { ca_files certs/ca.pem; mode verify_if_given }
	}
}

upstream app 127.0.0.1:9000

route {
	match { path /internal/* }
	middleware client_cert { subject_header X-Client-Subject }
	handler proxy { upstream app }
}
```

<!-- BEGIN GENERATED: routes[].middleware[]<client_cert>.params -->
<a id="cfg-routes-middleware-client-cert-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `optional` | boolean |  | Let a request without a certificate through as well, unauthenticated; refused with 403 Forbidden when left out. |
| `subject_header` | string |  | A request field to set to the certificate's subject, as in "CN=alice,O=Example", for the handler and the upstream a proxy sends the request to; any the client sent, also spelled with _ for -, is removed, with or without a certificate. |
<!-- END GENERATED -->

### `compress`

Compresses responses with zstd, brotli or gzip, by the client's `Accept-Encoding` and its q values,
streamed bodies encoded write by write.

Compression over TLS can give away a secret (BREACH): when a response carries a secret (a CSRF token,
a session identifier) and also reflects what the request sent (a query parameter, a form field),
an attacker who can make the victim's browser send many requests learns the secret, byte by byte,
from the compressed lengths. Leave such routes out of `compress`, or have the application mask the
secret anew for each response, as nginx's and Caddy's docs advise
([threat model, L13](../security/threat-model.md#known-limitations)).

```fit
listener web :8080

route {
	middleware compress { encodings zstd br gzip; min_bytes 1024 }
	handler static { root public }
}
```

<!-- BEGIN GENERATED: routes[].middleware[]<compress>.params -->
<a id="cfg-routes-middleware-compress-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `brotli_level` | integer, 1 to 11 |  | brotli's quality, 1 to 11, in place of the one level gives it: 1 is fastest, 4 default, 6 better and 11 the smallest, many times slower. |
| `encodings` | list of string: `zstd`, `br`, `gzip` | `["zstd", "gzip", "br"]` | The encodings offered, the one the client prefers most chosen, and among those it prefers as much, the first here; zstd, gzip and br when left out, gzip ahead of br since at the levels a response is compressed at as it goes, brotli is slower than gzip for about the same size. |
| `gzip_level` | integer, 1 to 9 |  | gzip's level, 1 to 9, in place of the one level gives it: 1 is fastest, 5 default, 7 better and 9 the smallest. |
| `level` | string: `fastest`, `default`, `better` | `"fastest"` | How hard the compressors work: fastest (gzip 1, brotli 1, zstd 1), default (gzip 5, brotli 4, zstd 3) or better (gzip 7, brotli 6, zstd 6); fastest when left out. gzip_level, brotli_level and zstd_level set one encoding's level by number instead. |
| `max_in_flight` | integer, 1 or more | `1024` | How many responses are compressed at once; past it, responses go uncompressed, so that the compressors' memory, a few hundred kilobytes each, is bounded. 1024 when left out. |
| `min_bytes` | integer, 0 or more | `1400` | The shortest declared body compressed; 1400 when left out, below which a response goes in one packet either way. A body that declares no length, as one that streams, is compressed. |
| `min_length` | integer, 0 or more | `1400` | Deprecated. Renamed min_bytes; the old name goes in config version 2. |
| `zstd_level` | integer, 1 to 22 |  | zstd's level, 1 to 22, in place of the one level gives it: 1 is fastest, 3 default, 6 better and 10 the smallest. The encoder has four speeds, which the levels fall into: 1-2, 3-5, 6-9 and 10-22. |
<!-- END GENERATED -->

### `concurrency_limit`

At most `max` of a route's requests under way at once; one more is answered at once with `status`.

```fit
listener web :8080

upstream app 127.0.0.1:9000

route {
	middleware concurrency_limit { max 100 }
	handler proxy { upstream app }
}
```

<!-- BEGIN GENERATED: routes[].middleware[]<concurrency_limit>.params -->
<a id="cfg-routes-middleware-concurrency-limit-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `max` | integer, 1 or more | required | The most requests under way at once. |
| `status` | integer | `429` | The status of a request refused; 429 when left out, or 503 as nginx's limit_conn answers. |
<!-- END GENERATED -->

### `forward_auth`

Asks an auth service whether a request may pass, on akio's client, the request suspended
meanwhile: a 2xx lets it through, with the fields `copy_headers` names copied onto it, and any other
answer goes back to the client.

```fit
listener web :8080

upstream auth 127.0.0.1:9091
upstream app 127.0.0.1:9000

route {
	middleware forward_auth {
		upstream auth
		uri /verify
		copy_headers Remote-User Remote-Email
	}
	handler proxy { upstream app }
}
```

<!-- BEGIN GENERATED: routes[].middleware[]<forward_auth>.params -->
<a id="cfg-routes-middleware-forward-auth-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `upstream` | string | required | The name of the upstream the auth service is. |
| `copy_headers` | list of string |  | Fields copied from a 2xx answer onto the request, for the handler and the upstream a proxy sends it to. Any of these the client sent, also spelled with _ for -, are removed, so that it cannot pass them off as the auth service's. |
| `request_headers` | list of string |  | The request's fields sent to the auth service; all but the hop-by-hop ones and those of the body when left out. |
| `timeout` | duration | `"10s"` | How long to wait for the auth service's answer, after which the request is answered 504 Gateway Timeout; 10s when left out. A service that cannot be reached is answered 502 Bad Gateway. |
| `uri` | string | `"/"` | The path, and query, of the request sent to the auth service; / when left out. |
<!-- END GENERATED -->

### `headers`

Sets, adds and deletes header fields of the request on its way in and of the response on its way
out.

```fit
listener web :8080

route {
	middleware headers {
		request { set { X-Forwarded-Proto https } }
		response {
			set { Strict-Transport-Security "max-age=31536000" }
			delete Server
		}
	}
	handler respond { body hello }
}
```

<!-- BEGIN GENERATED: routes[].middleware[]<headers>.params -->
<a id="cfg-routes-middleware-headers-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `request` | [object](#cfg-routes-middleware-headers-params-request) |  | Changes to the request's fields, made before the handler, and the upstream a proxy sends the request to, sees them. |
| `response` | [object](#cfg-routes-middleware-headers-params-response) |  | Changes to the response's fields, made just before it is sent, whichever handler wrote it. |
<!-- END GENERATED -->

#### `request` and `response` in `headers`

<!-- BEGIN GENERATED: routes[].middleware[]<headers>.params.request -->
<a id="cfg-routes-middleware-headers-params-request"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `add` | map of list of string |  | Values to add to fields, after any already there. |
| `delete` | list of string |  | Fields to delete: names, or a prefix ending in "*", as in "X-Debug-*". |
| `set` | map of string |  | Fields to set, each replacing any of the same name. |
<!-- END GENERATED -->

`response` has the same fields:

<!-- BEGIN GENERATED: routes[].middleware[]<headers>.params.response -->
<a id="cfg-routes-middleware-headers-params-response"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `add` | map of list of string |  | Values to add to fields, after any already there. |
| `delete` | list of string |  | Fields to delete: names, or a prefix ending in "*", as in "X-Debug-*". |
| `set` | map of string |  | Fields to set, each replacing any of the same name. |
<!-- END GENERATED -->

### `jwt`

Verifies JSON Web Tokens with akio-crypto, keys from PEM files, a secret or a JWK set fetched by
akio's client and refreshed, and passes claims on as header fields.

```fit
listener web :8080

route {
	middleware jwt {
		jwks_url https://auth.example.com/.well-known/jwks.json
		issuer https://auth.example.com/
		audience api
		claims_headers { sub X-User }
	}
	handler respond { body hello }
}
```

<!-- BEGIN GENERATED: routes[].middleware[]<jwt>.params -->
<a id="cfg-routes-middleware-jwt-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `algorithms` | list of string: `RS256`, `RS384`, `RS512`, `PS256`, `PS384`, `PS512`, `ES256`, `ES384`, `ES512`, `EdDSA`, `HS256`, `HS384`, `HS512` |  | The algorithms tokens may be signed with; any that fits the keys when left out. none never is. |
| `audience` | list of string |  | Audiences of which a token's aud must name one; any when left out. |
| `claims_headers` | map of string |  | Request fields to set to claims, as {"X-User": "sub"}: a string as it is, anything else as JSON. Any of these fields the client sent, also spelled with _ for -, are removed, with or without the claim. |
| `hmac_secret_file` | string |  | A file whose contents are the secret of tokens signed with HS256, HS384 or HS512; at least 32 bytes. |
| `issuer` | string |  | The iss a token must have; any when left out. |
| `jwks_refresh` | duration | `"1h"` | Deprecated. Renamed jwks_refresh_interval; the old name goes in config version 2. |
| `jwks_refresh_interval` | duration | `"1h"` | How often the JWK set is fetched again; 1h when left out. A token naming a kid the set does not have has it fetched sooner, at most every 10s. |
| `jwks_url` | string |  | The URL of a JWK set (RFC 7517) whose signing keys tokens are verified with. |
| `leeway` | duration |  | How far exp and nbf may be off, for clocks that differ; none when left out. |
| `public_key_files` | list of string |  | PEM files of public keys or certificates (RSA, ECDSA or Ed25519) tokens are verified with. |
| `token_from` | string | `"header"` | Where the token is: header, after Bearer in the Authorization field; header:Name, the whole of that field; cookie:name; or query:name. header when left out. |
<!-- END GENERATED -->

### `rate_limit`

Limits each client, or each value of a key, to `rate` requests a second with bursts of `burst`; the
keys kept are bounded by `max_keys`.

```fit
listener web :8080

route {
	middleware rate_limit { rate 10; burst 20 }
	handler respond { body hello }
}
```

<!-- BEGIN GENERATED: routes[].middleware[]<rate_limit>.params -->
<a id="cfg-routes-middleware-rate-limit-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `rate` | number | required | How many requests a second each key may make, on average; at least 0.001. |
| `burst` | integer, 0 or more |  | How many requests a key may make at once, after it has been idle: the bucket's size. The rate, rounded up, when left out. |
| `ipv6_prefix` | integer, 0 to 128 | `64` | How many leading bits of an IPv6 client address name the client with key ip: a host is given a /64 to pick its addresses from, so counting each address apart would let it make a fresh key with each request. 64 when left out or 0; 128 counts each address apart. |
| `key` | string | `"ip"` | What requests are counted by: ip, the client's address; route, every request of the route together; or header:Name, a header's value, with a request without it counted by ip. ip when left out. |
| `max_keys` | integer, 0 or more | `100000` | The most keys kept at once, which bounds the memory the buckets take: under 100 bytes each, and up to 128 more for a header; 100000 when left out or 0. |
| `status` | integer | `429` | The status of a request refused; 429 when left out. |
| `trusted_proxies` | list of string |  | The addresses ("10.0.0.1") and networks ("10.0.0.0/8") of proxies in front of akit: for a request that comes from one, the client's address is the last in X-Forwarded-For that is not one of them. None when left out, and the client is the connection's peer. |
<!-- END GENERATED -->

### `redirect`

Answers with a redirect, to a fixed URL or to one made from a regular expression's groups.

```fit
route {
	match { host www.example.com }
	middleware redirect { to https://example.com{uri}; status 301 }
	handler respond
}
```

<!-- BEGIN GENERATED: routes[].middleware[]<redirect>.params -->
<a id="cfg-routes-middleware-redirect-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `to` | string | required | Where to: a URL or a path, in which {scheme}, {host} (with its port, as the client sent it), {path}, {query} (without the '?') and {uri} (the path and query) stand for the request's, and, with regexp, $1 or ${name} for its groups, as in "https://{host}{uri}" or "/new/$1". |
| `regexp` | string |  | A regular expression in Go's syntax that the path, as escaped ("/a%20b", "/a%2Fb"), must match for the request to be redirected; the rest go on to the handler. Every request is redirected when left out. A URL made from the request that would leave the site, which to does not, is answered 400: one that starts with "//" or "/\", and, when to starts with a group ($1), one with a scheme. |
| `status` | integer | `302` | The status: 301 and 308 are permanent, 302, 303 and 307 temporary; 307 and 308 keep the method and body. 302 when left out. |
<!-- END GENERATED -->

### `rewrite`

Rewrites the path before the handler sees it: prefixes stripped or added, or a regular expression
replaced.

```fit
listener web :8080

upstream app 127.0.0.1:9000

route {
	match { path /api/* }
	middleware rewrite { strip_prefix /api }
	handler proxy { upstream app }
}
```

<!-- BEGIN GENERATED: routes[].middleware[]<rewrite>.params -->
<a id="cfg-routes-middleware-rewrite-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `add_prefix` | string |  | A prefix put before the path, as in "/v2". |
| `regexp` | string |  | A regular expression in Go's syntax; each match in the path is replaced with replacement. |
| `replacement` | string |  | What replaces each match of regexp, in which $1 or ${name} stand for the regexp's groups. |
| `strip_prefix` | list of string |  | Prefixes to take off the path: the first that the path starts with, at a segment boundary, is removed, and what is left starts with '/'. "/api" makes "/api/users" "/users" and "/api" "/", and leaves "/apix" alone. |
<!-- END GENERATED -->

### `wasm`

Runs a WebAssembly plugin of fit's ABI, or of proxy-wasm's, unchanged, on akio-wasm's pool of
instances, bounded in time and memory, never on an I/O thread. The [WebAssembly
guide](../guides/wasm.md) has more.

```fit
listener web :8080

route {
	middleware wasm {
		path plugins/headers.wasm
		instances 4
		timeout 50ms
	}
	handler respond { body hello }
}
```

<!-- BEGIN GENERATED: routes[].middleware[]<wasm>.params -->
<a id="cfg-routes-middleware-wasm-params"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `path` | string | required | The plugin: a WebAssembly module that exports akit_on_request, as a WASI reactor; fit's package plugin/wasm/guest, its names renamed, builds one from Go with GOOS=wasip1 GOARCH=wasm go build -buildmode=c-shared. **akit:** The plugin runs on akio-wasm's instance pool, never on an I/O thread. akit's ABI is fit's with its names renamed (decision 037): a plugin of fit's is built again with fit's guest package renamed (as tools/plugin-guest.sh does); Proxy-Wasm filters run unchanged. |
| `config` | string |  | A string the plugin reads, for settings of its own. |
| `instances` | integer, 0 or more |  | How many instances of the plugin run calls at once, each with its own memory: the CPUs akit has, at most 16, when left out or 0. |
| `max_body_bytes` | integer, 0 or more | `1048576` | For a Proxy-Wasm plugin given the response's body, how much of it the plugin may hold, pausing it to see more, or make it; past it the response fails, or goes on without the plugin when on_error is skip. 1 MiB when left out or 0. |
| `max_memory` | integer, 0 or more | `134217728` | Deprecated. Renamed max_memory_bytes; the old name goes in config version 2. |
| `max_memory_bytes` | integer, 0 or more | `134217728` | The most memory an instance may have; one that asks for more fails its call. 128 MiB when left out or 0. |
| `max_streams` | integer, 0 or more | `1024` | For a Proxy-Wasm plugin that follows responses, how many an instance follows at once, each keeping its context; past it a request is answered 503. 1024 when left out or 0. |
| `on_error` | string: `fail`, `skip` | `"fail"` | What a call that fails, traps or runs past its timeout leads to: fail answers 500, or fails a response under way, closing its HTTP/1 connection or resetting its stream; skip lets the request or its response go on as if the plugin were not there. fail when left out. |
| `properties` | list of [object](#cfg-routes-middleware-wasm-params-properties) |  | For a Proxy-Wasm plugin, properties it reads by their path (proxy_get_property), beside the request's own: request.path, request.url_path, request.query, request.host, request.method, request.scheme, request.protocol, source.address and plugin_name. |
| `queue` | integer, 0 or more | `1024` | How many requests may wait for an instance; past it a request is answered 503. 1024 when left out or 0. |
| `response` | string: `all`, `headers`, `none` | `"all"` | For a Proxy-Wasm plugin that exports response callbacks, which it is given: all, the header, the body and the trailer; headers, the header alone, the body going by untouched; none, none of them, the plugin forgetting each request once it has gone on. all when left out. |
| `timeout` | duration | `"100ms"` | How long a call may run; past it the call is stopped and its instance replaced, and the request goes as a failure does (on_error). 100ms when left out. |
| `vm_config` | string |  | For a Proxy-Wasm plugin, its VM configuration, which it reads as it starts; config is its plugin configuration. |
| `wait_timeout` | duration | `"1s"` | How long a request may wait for an instance; past it it is answered 503. 1s when left out. |
<!-- END GENERATED -->

#### `properties[]` in `wasm`

<!-- BEGIN GENERATED: routes[].middleware[]<wasm>.params.properties[] -->
<a id="cfg-routes-middleware-wasm-params-properties"></a>

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `path` | list of string | required | The property's path, by segment, as ["route_metadata", "filter_metadata", "envoy.filters.http.wasm", "auth"]. |
| `value` | string |  | Its value. |
<!-- END GENERATED -->

## akit's extensions

A few fields are akit's own, for what akio can do and fit's engine cannot. Each has a decision note,
which says why, and is to be proposed to fit; a config that sets one is akit's alone until fit takes
it, since fit refuses it as an unknown field.

<!-- BEGIN GENERATED: extensions -->
| Field | Type | Since | Decision |
| --- | --- | --- | --- |
| `engine.scheduling` | string: `work_stealing`, `event_loops` | decision 092 | [092](../decisions/../decisions-pending.md): how the listeners' connections are scheduled on epoll/kqueue: akio's work stealing or event loops |
| `listeners[].sockmap` | boolean | I51b | [010](../decisions/010-sockmap-relay.md): a `tcp` listener's connections spliced in the kernel by akio's eBPF sockmap relay where it loads |
<!-- END GENERATED -->

## What akit does not read yet

These parts of fit's config are refused whole, by name, as not supported yet: `pprof`, and fit's
handler `websockify`. Within the parts akit reads, fit's sync
connectors and transforms other than `generate`, `memory` and `stdout` are refused by name, and
the fields marked **Not supported yet** in the tables above are refused the same way. The
[roadmap](../roadmap.md) says when each comes, and the [compatibility page](../compatibility.md)
lists every field.
