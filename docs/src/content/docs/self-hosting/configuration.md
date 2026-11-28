---
title: Configuration
description: The config file, environment variables, runtime settings, which value wins, and the connections the server makes, with how each goes through an HTTP proxy.
---

The server reads two kinds of configuration:

- **Bootstrap configuration** is what the server needs before it can reach its database:
  where to listen, the database's URL, and how to report logs, metrics and traces. It is read
  once, at start.
- **Runtime settings** are everything else, such as the instance's name. They can change while
  the server runs, and their values can be kept in the database. The
  [settings reference](/docs/reference/settings/) lists them all.

Both come from the same two places, a YAML file and the environment.

## The config file

The server reads `neon.yaml` in the directory it runs from, or the file `NEON_CONFIG` names
instead. It has seven sections:

| Section | What it holds |
|---|---|
| `server` | `listen`, the address the app's port binds, `0.0.0.0:8080` unless set; `public_url`, the address people use to reach the instance; `trusted_proxies`, see [below](#the-client-address); `data_dir`, where the server keeps what is not in Postgres, attachments on local disk, `data` unless set, see [File storage](/docs/self-hosting/storage/). |
| `database` | `url`, the Postgres connection URL; `max_connections`, the size of the connection pool; `auto_migrate`, whether the server updates the schema as it starts, `true` unless set. |
| `admin` | `email` and `password` of the first admin; see [below](#the-first-admin). |
| `secrets` | `keys`, the keys that seal secrets kept in the database; see [below](#secret-keys). |
| `updates` | `github_api_url`, the GitHub API the [release check](/docs/self-hosting/upgrading/#release-checks) asks for the releases of Neon Teamspace, `https://api.github.com` unless set: another for a mirror of the API, whose path, if any, comes before the API's own. |
| `observability` | Logs, metrics, traces, profiles and the internal [admin listener](/docs/architecture/observability/#the-admin-listener), in five sections; see [below](#the-observability-section). |
| `settings` | Runtime settings, each under its key, nested at its dots. |

For example:

```yaml
server:
  listen: 0.0.0.0:8080
  public_url: https://neon.example.com

database:
  url: postgres://neon:secret@db.internal:5432/neon
  max_connections: 20

observability:
  logging:
    level: info,sqlx=warn
  tracing:
    enabled: true
    endpoint: http://otel-lgtm:4318
  admin:
    addr: 127.0.0.1:9090

settings:
  instance:
    name: Acme Workspace
```

The repository's `.gitignore` keeps `neon.yaml` and `*.local.yaml` out of git, as they often
hold a password. Secrets are better kept in the environment than in a file.

The file is YAML 1.2, so the booleans are `true` and `false`, which may also be written
`True`, `TRUE`, `False` or `FALSE`. Words that older YAML read as booleans, such as `on`,
`off`, `yes` and `no`, are plain words, and `mode: off` needs no quotes.
`neon.example.yaml` in the repository lists every key with its default.

## The public URL

Set `server.public_url` to the address people type, such as `https://neon.example.com`,
with no path. Browsers' `Origin` must match it on every request that changes something, or
the server refuses the request. Over https the session cookie is `Secure` and named
`__Host-neon_session`. Unset, the server compares `Origin` with the `Host` each request was
sent to, and the cookie is `neon_session` without `Secure`, which suits development on
plain http. [Security model](/docs/architecture/security/#cross-site-requests) has the
details.

## The client address

Rate limits count by the client's address, an IPv6 address by its /64. The server takes it
from the connection, unless the connection comes from one of `server.trusted_proxies`: then
it takes the last entry of `X-Forwarded-For`, the one the proxy wrote, without a port when it
has one. When that entry is no address, the proxy's own address counts, never an entry before
it, which the client could have written. The default trusts loopback alone, `127.0.0.0/8`
and `::1`, for a reverse proxy on the same machine. A proxy elsewhere is named by its
address. Name as little as possible: a client whose address a range covers, and that reaches
the server directly, could pick the address it is counted by. The variable takes the ranges
separated by commas:

```sh
NEON_SERVER__TRUSTED_PROXIES=10.1.0.4,192.168.10.0/24
```

The Compose stack sets it to the private networks, where Docker puts the stack's own network:
the server's port is not published there, so only the stack's containers reach it, and
Caddy replaces `X-Forwarded-For` with the one address it sees.

## The first admin

`admin.email` and `admin.password` make the first admin as the server starts, while no
admin can sign in. Set both or neither. Once an admin exists, they do nothing, so they can
stay set. The password is better kept in `NEON_ADMIN__PASSWORD` than in the file. The server
reads these variables as typed, so a password of digits stays a string of digits.
`neon admin create` makes an admin without them; see
[Accounts and registration](/docs/guides/accounts/#the-first-admin).

## Secret keys

`secrets.keys` lists the keys that seal secrets kept in the database: copies of invite codes,
so admins can copy them again, secret settings, and mail waiting in the job queue, whose
links work once. Each entry is an id and 32 random bytes in base64, joined by a colon. Make
a key with:

```sh
echo "$(date +%Y):$(openssl rand -base64 32)"
```

The first key seals new values, and every listed key opens what it sealed. To rotate, put a
new key first and keep the old one after it. In the environment, separate the entries with
commas:

```sh
NEON_SECRETS__KEYS=2027:<new key>,2026:<old key>
```

Without keys, the server still runs. Invite codes show once, when they are made, saving a
secret setting is refused with a message that names `secrets.keys`, and no mail goes out. A
key that does not parse stops the start, with an error naming the entry and never its
material. Losing a key loses what it sealed: invite codes can no longer be copied, secret
settings must be saved again, and mail still waiting in the queue is dropped. Back the keys
up, apart from the database backups.

## The observability section

The server reads it as it starts, and installs logs, metrics, traces and profiling from it
before anything else. Every key is optional.

| Key | Default | What it sets |
|---|---|---|
| `logging.level` | `info,sqlx::postgres::notice=warn,opentelemetry=warn` | A filter directive, such as `info` or `info,sqlx=warn`. The default is `info` with Postgres notices and OpenTelemetry's own messages kept to warnings; a level that is set replaces it whole. It filters what is logged, not what is traced. A level below `info`, such as `debug`, also traces spans down to it. |
| `logging.format` | `json` | `json`, one object per line, or `pretty`, indented text for reading in a terminal. |
| `metrics.enabled` | `true` | Records metrics and serves them at `/metrics` on the admin listener. |
| `tracing.enabled` | `false` | Exports spans over OTLP. Trace IDs exist and pass on to job rows either way. |
| `tracing.endpoint` | unset | The collector's base URL, such as `http://otel-lgtm:4318`; `/v1/traces` is added unless the path ends with it. Unset, the standard `OTEL_EXPORTER_OTLP_*` variables apply, then `http://localhost:4318`. Plain `http` only: TLS belongs to a collector on the internal network. |
| `tracing.protocol` | `http` | OTLP/HTTP with protobuf bodies. `grpc` is not built in and fails the check. |
| `tracing.sample_ratio` | `1.0` | The share of new traces exported, from 0 to 1. A trace continued from a job row, or from a trusted caller, keeps the decision it started with. |
| `tracing.trust_incoming` | `false` | Continues the `traceparent` and keeps the `baggage` that HTTP callers send. While off, each request starts a new trace that links to the caller's. Turn it on only when every caller is trusted, for example behind a proxy that removes or rewrites these headers; see [Traces](/docs/architecture/observability/#traces). |
| `profiling.mode` | `off` | `off`, `pull` to serve profiles on the admin listener, or `push` to send them to Pyroscope. |
| `profiling.profiles` | `[cpu]` | The profiles to collect, `cpu`, `heap` or both. Heap profiles have [requirements](/docs/architecture/observability/#heap-profiles). |
| `profiling.push.server_address` | unset | The Pyroscope server, such as `http://pyroscope:4040`. Required in `push` mode. |
| `profiling.push.upload_interval_seconds` | `10` | Seconds between uploads, at least 1. |
| `profiling.push.tags` | none | Labels on every profile, such as `env: prod`. |
| `admin.enabled` | `true` | Starts the admin listener, with `/metrics`, `/livez`, `/readyz` and profiles. |
| `admin.addr` | `127.0.0.1:9090` | Its address. Keep it on loopback or a private network. |

The server checks the whole section as it starts. A setting that cannot work, such as a
`sample_ratio` of 2, `push` mode without a `server_address`, or `pull` mode with the admin
listener off, is an error: the server reports it with any other configuration error and does
not start. A setting that only has no effect, such as an `endpoint` while `tracing.enabled`
is `false`, is a warning, which the server logs once logging is up. `neon config check`
checks the section the same way and prints it, with the warnings as comments at the top.

## Environment variables

Every key has a variable: `NEON_`, then the key's path in capitals, with `__`, two
underscores, between its levels.

| Key | Variable |
|---|---|
| `server.listen` | `NEON_SERVER__LISTEN` |
| `server.trusted_proxies` | `NEON_SERVER__TRUSTED_PROXIES` |
| `database.url` | `NEON_DATABASE__URL` |
| `admin.email` | `NEON_ADMIN__EMAIL` |
| `admin.password` | `NEON_ADMIN__PASSWORD` |
| `secrets.keys` | `NEON_SECRETS__KEYS` |
| `updates.github_api_url` | `NEON_UPDATES__GITHUB_API_URL` |
| `database.max_connections` | `NEON_DATABASE__MAX_CONNECTIONS` |
| `observability.logging.level` | `NEON_OBSERVABILITY__LOGGING__LEVEL` |
| `observability.tracing.trust_incoming` | `NEON_OBSERVABILITY__TRACING__TRUST_INCOMING` |
| `observability.admin.addr` | `NEON_OBSERVABILITY__ADMIN__ADDR` |
| `settings.instance.name` | `NEON_SETTINGS__INSTANCE__NAME` |
| `settings.mail.password` | `NEON_SETTINGS__MAIL__PASSWORD` |

The separator is two underscores because keys have single ones of their own:
`NEON_DATABASE__MAX_CONNECTIONS` can only mean `database.max_connections`.

An unknown key in `neon.yaml`, or a `NEON_SETTINGS__` variable that names no setting, stops
the start, as it is almost always a typo. Any other `NEON_` variable that sets no key is
ignored, and the server logs a warning that names it: other tools use the prefix too, such as
Neon's Postgres tooling with `NEON_API_KEY`.

## Which value wins

For bootstrap configuration, the first of these with a value wins:

1. The environment variable.
2. `neon.yaml`.
3. The default.

Runtime settings have one more place, between the file and the default: the database, where
the admin page saves them.

```mermaid
flowchart LR
  env[Environment variable] -- unset --> yaml[neon.yaml] -- unset --> db[Saved in the database] -- unset --> def[Default]
```

So an operator can fix any value with the deployment, and admins change the rest while the
server runs.

Admins read every setting, with its value, its default and where the value comes from, at
`GET /api/v1/admin/settings`, and change them with `PATCH /api/v1/admin/settings`. The
[admin page](/docs/admin/settings/) in the web app works on these routes.

## Pinned settings

A runtime setting that an environment variable or `neon.yaml` sets is **pinned**. Its value
comes from there whatever the database holds. The settings routes mark it `pinned` and
refuse to change it, naming the variable or the file. Pinning suits values managed with the deployment, such as the
instance's name on a hosted instance.

Removing the variable or the key unpins the setting: a value saved in the database applies
again, or else the default.

## Changing settings while the server runs

A value saved in the database applies without a restart. Before a value is saved, the
settings registry checks it, and checks it against the other settings where they depend on
each other, so a combination that cannot work is refused rather than discovered later.
`auth.requests`, for example, cannot be on unless `auth.registration` is `invite`, and
neither it nor `auth.verify_email` can be on while [mail](/docs/self-hosting/mail/) is not
set up.

Secret settings are kept sealed with the [secret keys](#secret-keys), each bound to its key.
They, and the settings that say where a secret goes, such as `mail.host`, change only from a
browser session: an API token is refused, even an admin's.

## The settings audit

Each change to a setting kept in the database is recorded in an audit table: the setting,
its value before and after, who changed it and when. Secret values are never recorded, only
that they changed.

## Outgoing traffic and proxies

Where outgoing traffic must go through an HTTP proxy, the server and the updater read the
standard variables, `HTTPS_PROXY`, `HTTP_PROXY` and `NO_PROXY`. The table lists every
connection the stack makes, and whether each one follows them.

| Connection | From | To | Through the proxy |
|---|---|---|---|
| [Release checks](/docs/self-hosting/upgrading/#release-checks) | server | `api.github.com:443`, or the host of `updates.github_api_url` | Yes. |
| [Outgoing webhooks](/docs/guides/webhooks/#where-webhooks-may-go) | server | each webhook's URL | `https` ones, to the public address the server checked, as [below](#webhooks-through-a-proxy). `http` ones and private addresses directly. |
| An [S3-compatible store](/docs/self-hosting/storage/#an-s3-compatible-store) | server | `attachments.s3.endpoint` | Yes, unless `NO_PROXY` names its host. |
| Traces and pushed profiles | server | `observability.tracing.endpoint`, `observability.profiling.push.server_address` | Yes, through a client of their own, as [below](#traces-and-profiles). |
| The [updater](/docs/self-hosting/upgrading/#one-click-updates) | server | `updates.updater_url`, `http://updater:8080` | Never: it is inside the stack. |
| [Mail](/docs/self-hosting/mail/) | server | the SMTP server, `mail.host` | Never: SMTP is not HTTP. |
| The database | server | `database.url` | Never: Postgres is not HTTP. |
| The docker CLI | updater | Docker's socket | Never: a socket, not the network. |
| Pulling images | Docker's daemon | `ghcr.io` | As the daemon is set up, which none of this changes. |
| [The signature check](/docs/self-hosting/upgrading/#the-signature-check) | cosign, in an update's container | `ghcr.io` and Sigstore's public services | Yes, with the variables the updater passes on, as [below](#the-updater). |
| Certificates for `NEON_DOMAIN` | web, Caddy | Let's Encrypt | Only if the web service gets the variables too, as [below](#in-the-compose-stack). |

### The variables

- `HTTPS_PROXY` is the proxy of `https` destinations, such as GitHub's API.
- `HTTP_PROXY` is the proxy of `http` destinations, such as a store at `http://seaweedfs:8333`.
- `NO_PROXY` lists the hosts that are reached directly, as [below](#no_proxy).

The server also reads each in lowercase, as `https_proxy` and so on, and the name in
capitals wins when both are set. A blank variable counts as unset. Setting `HTTPS_PROXY`
alone sends `https` destinations through the proxy and leaves `http` ones direct. The server
reads the variables once, as it starts, so a change applies at the next start. Unlike the
server's own settings, they come from the environment only, never from `neon.yaml`.

A proxy is an `http://` URL, such as `http://192.168.1.10:3128`. The server takes a value
without a scheme as `http://`, and port 80 when the URL names none. A proxy that asks for
credentials gets them in the URL, `http://user:password@192.168.1.10:3128`, with an `@`, `:`
or `%` in either written as `%40`, `%3A` or `%25`. The server sends them as
`Proxy-Authorization: Basic` and never logs them. It does not support `https://` proxies,
which it would speak TLS to, or SOCKS proxies. Given one, it does not start, and its error
names the variable, never its value.

Connections to `https` destinations stay encrypted from the server to the destination. The
server asks the proxy for a tunnel with `CONNECT`, such as `CONNECT api.github.com:443`, and
runs TLS inside it, checking the destination's certificate as it does without a proxy. It
tunnels `http` destinations the same way, rather than handing the request to the proxy, so a
proxy that allows `CONNECT` to port 443 alone, as Squid's default configuration does,
refuses the rest.

### `NO_PROXY`

`NO_PROXY` lists the hosts the server reaches directly, separated by commas, with spaces
around them ignored:

| Entry | Keeps direct |
|---|---|
| `*` | Every host. |
| `example.com`, `.example.com` or `*.example.com` | `example.com` and every name under it, such as `api.example.com`, but not `notexample.com`. |
| `seaweedfs` | That name, and the names under it. |
| `127.0.0.1`, `::1` or `[::1]` | A host written as that address. |
| `192.168.1.0/24` or `fd00::/8` | A host written as an address in that range. |

These are curl's rules, with four additions. Each keeps a host direct where curl would send it
to the proxy, so a test with curl can differ. The server's start-up line shows the entries as
it matches them, as [Checking it](#checking-it) describes.

- A port after an entry, such as `seaweedfs:8333`, is ignored, so the entry keeps the host
  direct on every port. curl matches no host with such an entry.
- `*` keeps every host direct wherever it is in the list. curl does so only when `*` is the
  whole value.
- `*.example.com` is the same as `.example.com`. curl matches no host with it.
- An IPv6 entry may be in brackets, such as `[::1]`. curl matches no host with it.

Names match whatever their case, and with or without a dot at the end. An entry matches the
host as the URL writes it, never the addresses a name resolves to:
`192.168.1.0/24` keeps `http://192.168.1.20:9000` direct, but not `http://nas.lan:9000`, even
where that name resolves into the range. List names by name.

The server keeps nothing direct that the list does not name. That includes `localhost`,
loopback addresses and names without a dot, such as the stack's own services. As with curl,
the proxy gets them unless the list names them, so list each service of the stack that an
outgoing client may reach, such as `seaweedfs`.

### In the Compose stack

The Compose file passes none of these variables to any service, so a proxy exported in the
shell that runs `docker compose` never reaches the stack. Docker's own client configuration
does reach it. `proxies` in `~/.docker/config.json` of the user who runs `docker compose` puts
these variables in every container Compose creates, and the server follows them. An
`https://` value there, as Docker's documentation shows for `httpsProxy`, stops the server,
which takes `http://` proxies alone. After upgrading, check the server's start-up line, as
[Checking it](#checking-it) shows. If it names a proxy, add the stack's services, such as
`seaweedfs`, to `noProxy` in that file, or give the server values of its own as below, which
win over the file's. A [one-click update](/docs/self-hosting/upgrading/#one-click-updates)
runs Compose in a container of its own, without that file, so the services it recreates lose
the file's values. Values in a Compose file of your own stay.

To give the stack a proxy, set the variables on each service that needs them, in a Compose
file of your own beside `docker-compose.yml`, such as `deployments/docker-compose.proxy.yml`:

```yaml
services:
  server:
    environment:
      HTTPS_PROXY: http://192.168.1.10:3128
      NO_PROXY: localhost,127.0.0.1,::1,postgres,seaweedfs,updater,otel-lgtm,100.64.0.0/10,fd7a:115c:a1e0::/48,.ts.net,192.168.1.0/24
  updater:
    environment:
      HTTPS_PROXY: http://192.168.1.10:3128
      NO_PROXY: localhost,127.0.0.1,::1,postgres,seaweedfs,updater,otel-lgtm,100.64.0.0/10,fd7a:115c:a1e0::/48,.ts.net,192.168.1.0/24
```

That `NO_PROXY` keeps these direct:

- `localhost,127.0.0.1,::1`, the container itself.
- `postgres,seaweedfs,updater,otel-lgtm`, the stack's services. The server never proxies
  `postgres` or `updater` anyway. Listed, they stay direct for cosign in the update's
  container too.
- `100.64.0.0/10,fd7a:115c:a1e0::/48,.ts.net`, a Tailscale tailnet's addresses and its
  MagicDNS names.
- `192.168.1.0/24`, the LAN.

Use your own proxy's address and your own ranges. The proxy itself needs no entry, as the
server connects to it directly.

Name the file after the stack's own on each command, as with `docker-compose.build.yml`:

```sh
docker compose -f deployments/docker-compose.yml -f deployments/docker-compose.proxy.yml up -d --wait
```

[One-click updates](/docs/self-hosting/upgrading/#one-click-updates) keep it, as the updater
runs Compose with the files the stack was started with. For the server alone,
`deployments/server.env` takes the variables too, as it takes any.

Set the names in capitals on the updater. Its health check runs BusyBox's `wget` against
`http://127.0.0.1:8080`, and that `wget` reads `http_proxy` in lowercase. Leave the web
service out unless Caddy must reach Let's Encrypt through the proxy for `NEON_DOMAIN`'s
certificate. Caddy then reads the variables itself. Give it `server` in its `NO_PROXY`, so it
keeps reaching the server directly.

### Webhooks through a proxy

Webhooks keep their address checks behind a proxy, and only `https` ones go through it. For
those, the server resolves the URL's host itself and checks every address, as
[Where webhooks may go](/docs/guides/webhooks/#where-webhooks-may-go) describes. It then asks
the proxy to `CONNECT` to the address it checked, written as an address and a port, such as
`CONNECT 93.184.215.14:443`, never to the host's name. TLS inside the tunnel checks the
certificate against the URL's host, and the request's `Host` is the URL's host, as without a
proxy. A proxy that takes the tunnel elsewhere, such as to a private address that a second
answer for the name gives, as DNS rebinding does, reaches a server without that host's
certificate. The handshake fails, the delivery fails as `tls`, and the request is never sent.

`http` webhooks are always sent directly, with the same checks, and `HTTP_PROXY` does not
apply to them. Their request names the host in the clear, and a proxy can act on that name
instead of the address the server asked for, with nothing like TLS to stop it.

Some proxies replace the address a `CONNECT` names with the host name they read from the TLS
handshake, and resolve that name themselves. Xray and V2Ray do with sniffing on and
`routeOnly` off, and sing-box and mihomo do when set to override the destination. Through
one of them, a webhook goes wherever the proxy's DNS sends its host, and TLS still requires
that host's certificate there. Where the proxy's answer is a server without it, such as a
private address on the proxy's side, the delivery fails as `tls` before the request is sent.
Turn the override off for the server's traffic to keep deliveries at the address the server
checked.

The server needs DNS of its own for webhooks, even behind a proxy: a host it cannot resolve
fails as `unresolvable`, whatever the proxy could resolve.

A delivery the proxy refuses fails as `connect`. The proxy's own rules apply on top of the
server's, so one that allows `CONNECT` to port 443 alone refuses webhooks to other ports.

An address that only `webhooks.allow_private` admits, such as a receiver on the LAN or on the
server's own host, is always reached directly from the server, never through the proxy. The
proxy's loopback and network are not the server's, so naming such an address to it would
reach something else. When a name resolves to several addresses and any one of them is
private, the server reaches them all directly. These receivers need no `NO_PROXY` entry.

### Traces and profiles

The OTLP exporter of traces and the Pyroscope agent that pushes profiles each have an HTTP
client of their own, reqwest's, which reads the same variables itself, with four differences:
it also reads `ALL_PROXY`; a variable in capitals that is set but blank hides its lowercase
form instead of counting as unset; it hands the proxy an `http` destination's request instead
of tunnelling it; and a `NO_PROXY` entry with a port matches no host. Both send plain `http`,
so `HTTP_PROXY` is the one that applies. With it set, list the collector, such as
`otel-lgtm`, in `NO_PROXY`.

### The updater

The server's client of the updater never goes through a proxy, whatever the variables say:
the updater is on the stack's own network, at `http://updater:8080`.

The updater runs the docker CLI, which talks to Docker's daemon over its socket. The daemon
pulls the images, as its own proxy settings say, and these variables on the updater do not
change that. The updater passes each of them it has, under its name in capitals, to the
container each update runs in. There cosign reaches `ghcr.io` and Sigstore through the proxy
as it checks the images' signatures. The docker CLI gets them by name alone, so their values,
a proxy's password among them, stay off its command line. With `NEON_UPDATER_VERIFY=false`,
the update's container has no network and gets none of them.

### Checking it

- With a proxy, the server logs as it starts that the release check, the S3 store and
  `https` webhooks to public addresses connect through it, with the proxies by their
  addresses and `NO_PROXY` as it reads it. Without one, it logs nothing about proxies. To
  find the line:

  ```sh
  docker compose -f deployments/docker-compose.yml logs server | grep proxy
  ```
- **Check now** in **Admin > Settings** asks GitHub at once, and the proxy's log shows
  `CONNECT api.github.com:443`. When the proxy refuses, the panel's error names the proxy and
  its answer, such as `the proxy at 192.168.1.10:3128 answered 407`.
- An `https` webhook's **Send test event** shows in the proxy's log as a `CONNECT` to an
  address and a port, never to the webhook's host. An `http` webhook, or one to a private
  address, does not show there at all.
- With an S3 store, an upload shows in the proxy's log as a `CONNECT` to the store's host, or
  not at all when `NO_PROXY` names it.
- The updater logs, as it starts, the names of the proxy variables each update gets. During an
  update, the proxy's log shows cosign's requests to `ghcr.io` and Sigstore.
