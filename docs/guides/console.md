# The console

[English](console.md) | [简体中文](console.zh-CN.md)

The console is a set of web pages behind a user name and password, from which the running config is
read and changed: fit's console, which akit serves with fit's own pages under akit's names. It is `admin.console`,
beside the [Admin API](admin-api.md), whose endpoints it calls in process behind its own logins, so
that a change made in the console is applied by the one path every config takes, with the same
checks, and is in `/versions` as the console's. The [reference](../reference/config.md#the-console)
has every field; [decision 036](../decisions/036-console.md) says where akit differs from fit.

## Setting it up

A user is a name and a bcrypt hash; a password is never written in clear text. `akit
hash-password` prints a password's hash, read from standard input (`-cost` sets bcrypt's cost, 10 by
default; a password is at most 72 bytes). It never takes the password as an argument, which other
users of the machine could see. From a terminal it asks twice, but cannot hide what is typed yet
(akio's A233); to hide it:

```bash
read -rs p; printf '%s\n' "$p" | akit hash-password
```

fit's hashes work as they are. Then:

```fit
admin {
	address 127.0.0.1:2019
	console {
		address 127.0.0.1:2020
		users { username admin; password_hash "$2b$10$r4CnBqUvPHMEJ2c8gc9SsOZeUyDeOB3PHsKffYxFv2ckCM4qrof.C" }
	}
}

listener web :8080 http/1.1 h2c
route { handler respond { body "hello\n" } }
```

and open <http://127.0.0.1:2020/>. A config of `admin` alone, with no listener, is valid: the rest
can be added from the console.

**Quickest, with `akit run -admin`.** It serves the Admin API and the console with their defaults
where the config leaves them out, and keeps the config in a store beside the config file
(`site.json` gives `site.store`, and its key file `site.store.key`, made 0600; `akit.store` with no
config file). With no console user in the config, the user `admin` logs in with the password
`admin`, which must be changed within `-timeout` (30m): until then the console asks for that change
and nothing else, and the Admin API refuses every request; past it, the password works no more and
akit must be restarted with `-admin`. The changed password is kept in the store.

**Off loopback, the console needs TLS**: an address that is not a loopback one must have
`cert_file` and `key_file`, so that passwords never cross a network in the clear; `akit validate`
refuses one without. On a loopback address TLS is optional, as for a console reached through an SSH
tunnel. `access` says which client addresses it serves ([access lists](../reference/config.md#access-lists)),
deciding before the global `access`, which applies to the console too: `allow 127.0.0.1 ::1` keeps
local access whatever the global access says. Unlike the rest of `admin.console`, read when akit
starts, `access` follows every config applied, and the certificate files are read again when they
change, as the Admin API's are: with `-watch-certs` (on by default) every `-watch-interval`, and on
SIGHUP. A renewed certificate is served to new connections without a restart, and logins are kept;
files that do not load are logged in the `admin` logger and the running certificate stays. fit reads
the console's certificate only when it starts.

## Logins and sessions

- **Checking a password.** A name that is not a user is checked against a dummy hash, so the time
  taken does not tell names apart; at most two checks run at once, on a pool of their own (one
  running, 16 waiting, then `503`), never on the console's I/O thread.
- **Lockouts.** A client address that fails 5 times in 15 minutes is refused for 15 minutes, with
  `429` and `Retry-After`; each further lockout before it has been quiet for 15 minutes lasts twice
  as long, up to an hour. An IPv6 address counts by its /64. One check from an address runs at a
  time; 4,096 addresses are kept.
- **Slowed users.** A user whose password fails 10 times in a row, from any addresses, has its checks
  refused for 2 seconds, then twice as long after each further failure, up to 5 minutes.
- **Sessions.** A login gives a session: 32 random bytes in the cookie `akit_console_<port>`,
  `HttpOnly`, `SameSite=Strict`, and `Secure` over TLS. The console keeps only its SHA-256, and ends
  it after `session_timeout` (30m) without a request, after `session_lifetime` (12h) in all, at
  logout, or as the oldest when `max_sessions` (64) are kept. Sessions are in memory: a restart logs
  everyone out.
- **Other web pages.** Every request but a read carries the session's CSRF token in `X-Akit-Csrf`,
  or gets `403`; a request whose `Origin` is not the console's own gets `403`. Answers carry a
  Content-Security-Policy that allows the pages' own files only and `frame-ancestors 'none'`,
  `X-Frame-Options: DENY`, `Referrer-Policy: no-referrer`, and over TLS `Strict-Transport-Security`;
  the API's answers `Cache-Control: no-store`.

The `admin` logger records who logged in and from where, each failed login, each logout, and each
change a user made with the config version it applied.

**Passwords are changed with a store.** A user changes its own password (the current one checked
as a login's is: a wrong one counts as a failed login, toward the lockout) or sets another's; the
new hash is kept in the store ([`admin.store`](../reference/config.md#adminstore), or the one `akit
run -admin` keeps), beside the config, and replaces the config's for that user at every start, so
that the config file need not change. The user's other sessions end. Without a store the endpoints
answer `409`, so that nothing is lost at the next restart. fit's stores and akit's open in either.

## The pages

After logging in, the workbench: fit's own pages (fit's `app/workbench/web` at the fit commit the
compatibility gate pins), with fit's names renamed as akit's
([decision 037](../decisions/037-akit-names.md)): they say "akit", send `X-Akit-Csrf`, read
`Akit-Config-Version`. `tools/console-pages.py` copies them and applies a fixed list of renames,
which `crates/akit-admin/console/CHANGES` lists; nothing else of fit's pages changes. Its menu is
one flat list: the config's global pages first (overview, listeners, the engine's ports, the global
settings, the whole config as JSON, the versions with rollback, the consistency check, the logs and
the account pages), then the protocol and feature pages. Each config page is a form made from fit's
config schema, with each field's doc, and `.conf`, `.yaml` and `.json` tabs that edit its part of
the config as text; **Save and apply** sends the draft (or the tab's text) with `If-Match`, and
**Check** sends it with `?dry_run=1`. A config with errors is refused and its errors are shown at
their paths (and, from a text tab, at their lines).

The **Logs** page (fit's I157) lists each file output of `log` and the access log: the loggers
writing there, the format and zone, the rotation and retention, the files on disk with their sizes
and ages; **Rotate now** and **Clean up now** (with a preview), each in the `admin` logger; and the
forms of `log` and `access_log`, whose zone, rotation and retention apply without a restart.

The **Sync** menu (I197, fit's I190) holds the sync role's pipelines: **Pipelines**, each one's
state, throughput and lag as sparklines of the page's polls, records read and acknowledged, errors
and the last one, its queue and the dead letters it keeps (and the draft's pipelines that do not run
yet), and **New pipeline**; a pipeline's **Overview** with Pause, Resume, New snapshot, Test
connection and Dry run, its counts, sinks and job; **Edit** (its form made from the schema, in the
shared draft, whose Test connection and Dry run check the draft before Save and apply);
**Checkpoint** (set or reset) and **Dead letters** (replayed or dropped); and **Sync config** for the
whole `sync` member. Each change that skips, replays or loses records asks first. The pages call
the Admin API's `/sync/...` ([the Admin API](admin-api.md#sync)); its dead letters come with I196.

The assistant reads them with four read tools, which change no pipeline: pausing, resuming, a
snapshot, the checkpoint and dead letters stay the person's, on the pages.

| Tool | Level | What it does |
| --- | --- | --- |
| `sync_pipelines` | `read` | every pipeline's state, last error, counts, throughput, lag and dead letters kept; or one pipeline's whole status with its config as it runs, secrets redacted |
| `sync_test` | `read` | a running pipeline's source and sink connections tested, writing no record |
| `sync_dry_run` | `read` | a running pipeline's first records (5, at most 20) through its transforms, from its checkpoint or its start, writing nothing |
| `sync_dead_letters` | `read` | a pipeline's dead letters (20, at most 100, after an ID): error, where it failed, attempts and record |

The records of a dry run and of dead letters are the person's data: each value of their key and rows
reaches the model as its kind only (`(string)`, `(int)`, a map's fields by name) unless
`admin.assistant.data.send_records` is set (the Settings page's **Send the records of sync dry runs
and dead letters as they are**); namespaces, operations, positions and errors always go. On a
manager, `sync_pipelines` and `sync_dead_letters` take `member`. The skill `sync-pipeline` builds a
pipeline and finds why one stalls, lags, stops or keeps dead letters; a pipeline's last error and
its dead letters have Ask AI buttons that run it.

### Since I214: the redesigned workbench, reviewed saves and filled forms

I214 moved the pages to fit's workbench of 2026-12-03 (fit `352b70dc`, its I243 to I246):

- **The menu** lists the modules under section headings (Gateway, Configuration, Cluster, Features,
  Data & transfer, Roles, Administration), filtered with **Ctrl+K**, **⌘K** or **/**; the themes
  are Light, Dark, Ocean, Sunset and Graphite, or the system's. Every file input is also a drop
  zone. The pages as they were before are kept at `/legacy/` (**Legacy UI** at the foot of the
  menu), deprecated: they use the same API, get no new features, and go in a later release.
- **Pages of a feature this binary lacks are not shown**: `GET /api/workbench` sends `built`, the
  IDs of akit's roles and of the Admin API's parts a build may leave out (`cache`, `cache.prefix`,
  `sync`). WebDAV is not among them until akit serves it, so its page is hidden; a role's own
  console sends `null`, which hides nothing.
- **Common settings first**: a form of an object with many fields shows its common fields (the
  schema's `x-akit-common`, fit's `x-fit-common`), its required ones and those the config sets, and
  folds the rest under **More settings**.
- **A module's routes are edited in its module**: Streaming routes, WebRTC routes, Token routes
  (Media auth), Library routes (Media library), Ingest routes (Sync) and Routes (BitTorrent), each a
  routes form of that module's handlers; the cache page edits the cached routes, the certificates
  page each listener's `tls`.
- **Every save is reviewed first**: **Save and apply**, an import, a rollback, the assistant's
  Settings and the save of each role's and feature's forms and dialogs first open **Review the
  changes before saving**, which lists each point added, removed or changed at its path (a secret
  only as changed) and, for a text, its changed lines; nothing is sent until **Confirm and save**.
  **Ask AI to review** runs the built-in skill `change-review` on the points. The review is the
  workbench's: the Admin API and `akit` commands save as before.
- **The assistant fills forms, never saves**: on a page with a form, or in an open dialog, a user
  whose level is `edit` or above has the assistant fill it with the page tool `page_fill`
  (`{"summary", "fields": [{"field", "value"}]}`, by the ids `editable.fields` lists; a string, a
  number or a boolean; at most 100 fields and 64 KiB a value). akit refuses a field the page did not
  list, a secret field (so marked, a password, or a label naming a password, secret, token or key)
  and any other value before the page gets the call; the page checks again. It never submits:
  the person saves, and the save is reviewed. `page_fill` is offered only while the page shows a
  form, `page_edit` only while it edits the config, and `page_revert` takes fills back too. While
  the assistant answers, a status line says what it is doing and for how long.

What akit does not run yet shows as fit has it, and akit answers it as it answers the config:

- The pages of fit's features that akit refuses in a config (streaming, media auth, WebRTC, the
  tunnel and LLM roles, the media library, BitTorrent) are in the menu; their forms edit the
  draft, and a save that sets one is refused as "not supported yet".
- Endpoints akit does not have answer 404, and the page that calls them says so: the consistency
  check (`/config/check`), **This node** (`/node`), the cluster manager's marks
  (`/node/managed`), and the media and BitTorrent pages' own.
- The `store` format of the transfer page exports a `fitstore` file sealed with the password given
  there, or with the running store's key, and imports one opened with its password or the store's
  (fit's and akit's alike); without a store a password must be given. One file's key is derived at
  a time: another meanwhile is answered 503.

## For scripts

The console's own endpoints, as fit's:

| Endpoint | |
| --- | --- |
| `POST /api/login` | `{"username", "password"}`, answered with `{"user", "csrf"}` and the session's cookie |
| `POST /api/logout` | ends the session (`204`) |
| `GET /api/session` | `{"user", "csrf"}` |
| `GET /api/workbench` | `{"user", "modules", "built"}`: the user, the modules served (`admin` and the roles'), and what this binary was built with (I214; `null` on a role's own console) |
| `GET /api/m/admin/users` | the signed-in user, the users, and whether a store keeps them |
| `POST /api/m/admin/account/password` | `{"current_password", "password"}`: the user's own password changed (`409` without a store) |
| `POST /api/m/admin/users/password` | `{"username", "password"}`: another user's password set (`409` without a store) |
| `GET /api/m/admin/schema` | fit's config schema, renamed as the pages are, which their forms are made from |
| `/api/m/admin/<path>` | the Admin API's `/<path>`, behind the session instead of the token, as `GET /api/m/admin/config` |

A program keeps the cookie and sends `csrf` in `X-Akit-Csrf` on every request but a GET or a HEAD
(fit's scripts, which send `X-Fit-Csrf`, take akit's name):

```bash
curl -c jar -H 'Content-Type: application/json' \
  -d '{"username": "admin", "password": "change me"}' http://127.0.0.1:2020/api/login
curl -b jar http://127.0.0.1:2020/api/m/admin/config
```

## Limits

| | |
| --- | --- |
| Connections | `max_conns` (32); past it a new connection is closed as it is accepted |
| A request's header | read within 10s |
| A request's body | `admin.max_config_bytes` and 64 KiB, read within 30s; a login's 4 KiB |
| A connection | kept 2 minutes between requests; an answer to a request without a valid session closes it |
| Password checks at once | 2, on a pool of one thread with 16 waiting |
| Failed logins | 5 an address (an IPv6 /64) in 15 minutes, then refused for 15 minutes, one check at a time; 4,096 addresses kept |

fit also closes a connection without a login 5 seconds after it opens, and when `max_conns` are
open closes the oldest one without a login to make room, keeping a quarter for those with one; akit
waits for akio to let it (A232).
