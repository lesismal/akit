# Guides

[English](README.md) | [简体中文](README.zh-CN.md)

How to do the main things with akit, each guide with configs to start from. The
[config reference](../reference/config.md) has every field; every config in these guides is checked
by a test that runs `akit validate` on it.

- [Getting started](getting-started.md): from nothing to a site served over HTTPS, with files, a
  proxied app and a config changed while it runs.
- [Reverse proxy and load balancing](reverse-proxy.md): upstreams, load balancing, health checks,
  timeouts and retries, canary releases, WebSockets and gRPC, layer 4.
- [Static files and PHP](static-files.md): sites, single-page apps, compression, PHP-FPM.
- [HTTPS and certificates](https.md): HTTPS by default, ACME, certificates of your own and on
  demand, several instances, client certificates.
- [The Admin API and reloads](admin-api.md): SIGHUP, `-watch`, reading and changing the running
  config, rollbacks, metrics.
- [The console](console.md): web pages with logins, from which the running config is read and
  changed; `akit hash-password`.
- [Managing many akits](cluster.md): a manager of akit and fit members, their state and
  credentials (`admin.cluster`).
- [Caching](caching.md): the `cache` middleware, its disk tier and purges.
- [WebDAV](webdav.md): a directory served over WebDAV, users and their directories, locks, the
  Admin API's `/webdav`.
- [WebAssembly plugins](wasm.md): fit's and Proxy-Wasm plugins, their bounds and cost.
- [Media library and a video site](media-library.md): films served on demand and as channels,
  playback URLs that expire, encrypted segments, the library and player pages.
- [Sync](sync.md): data pipelines from files, databases' changes, queues and stores to others,
  every connector, checkpoints and exactly once, batch jobs, `akit sync`, dead letters.

Coming from another server:

- [fit](migrating-from-fit.md): what akit does not run yet, and what to look at.
- [nginx](migrating-from-nginx.md), with `akit adapt -from nginx`.
- [Caddy](migrating-from-caddy.md), with `akit adapt -from caddyfile`.
- [Traefik](migrating-from-traefik.md).
