---
title: Operation
nav_order: 8
---

# Running birdokulo

One binary and one index file – no database, no import, no connection anywhere. This page is how to run it for others:
listen address, reverse proxy, service manager, changing data, memory. Measurements and the reasons behind them:
[spec § 9](spec.md#9-operation).

## Start

```sh
birdokulo serve --data de.birdokulo
```

It loads the index (Germany: 0.4 s), then listens on `http://127.0.0.1:18095` – the web app at `/`, the API under
`/api/v1` ([API](api.md)). Several `--data` are searched as one (one file per source, [spec § 7.2](spec.md#72-build)).

| Option | What |
|---|---|
| `--port 18095` | the port on 127.0.0.1 |
| `--listen 127.0.0.1:8080` | address and port instead, IPv6 too (`[::1]:8080`) |
| `--no-web` | the API alone; `/` answers 404 |
| `--threads 4` | threads that answer queries; default: the processors, at most 4 |

## For others: behind a reverse proxy

birdokulo has **no TLS and no authentication** of its own. It listens on the device itself by default; to serve
others, put a reverse proxy in front that brings TLS – and authentication or rate limits where wanted – and let
birdokulo listen on the loopback address only. `--listen 0.0.0.0:…` is for a container or a host network behind a
firewall, never for the open internet.

An example for nginx, with the API alone (`--no-web`); the proxying part was run against birdokulo 0.2 (2026-12-12:
`GET` passes, `POST` is refused); the TLS lines are nginx's usual ones:

```nginx
upstream birdokulo {
  server 127.0.0.1:18095;
  keepalive 16;
}
server {
  listen 443 ssl;
  server_name geocoder.example.org;
  ssl_certificate     /etc/ssl/geocoder.crt;
  ssl_certificate_key /etc/ssl/geocoder.key;
  access_log off;                     # or a format without the query string – see "Logs" below
  location /api/v1/ {
    proxy_pass http://birdokulo;
    proxy_http_version 1.1;
    proxy_set_header Connection "";
    limit_except GET { deny all; }
  }
}
```

## Service manager

birdokulo needs no root and writes nothing: it reads its index files and listens (checked 2026-12-12 with a
read-only index file and a read-only working directory). It stops on SIGTERM and Ctrl-C, and loads its data again on
SIGHUP (below). A systemd unit that says so – CI runs exactly this block on an Ubuntu runner (job `systemd` in
`ci.yml`, `scripts/test-systemd.sh`: start, `/api/v1/health`, a search, `systemctl reload`, stop – **OPEN until its
first run**):

```ini
# /etc/systemd/system/birdokulo.service
[Unit]
Description=birdokulo geocoder
After=network.target

[Service]
ExecStart=/usr/local/bin/birdokulo serve --data /var/lib/birdokulo/de.birdokulo --no-web
ExecReload=/bin/kill -HUP $MAINPID
DynamicUser=yes
ReadOnlyPaths=/var/lib/birdokulo
ProtectSystem=strict
ProtectHome=yes
PrivateTmp=yes
NoNewPrivileges=yes
MemoryMax=3G
Restart=on-failure

[Install]
WantedBy=multi-user.target
```

## Changing the data

**Without a pause (0.2.1, Unix):** move the new index file over the old one and send the server `SIGHUP`. It loads
the files given with `--data` again while the old data answers, then swaps them at once; a query that started before
keeps the data it started with. If loading fails – a damaged file, one of another layout – the old data stays and
stderr says why (`birdokulo: reload failed, the old data stays: …`); after a reload it says
`birdokulo: reloaded – … addresses …`. `GET /api/v1/data` then shows the new files, the date of each source's data and
what they cover.

```sh
mv de.birdokulo.new /var/lib/birdokulo/de.birdokulo    # on the same file system: no reader sees half a file
systemctl reload birdokulo                             # with ExecReload=/bin/kill -HUP $MAINPID in the unit
```

**Memory is doubled for a moment:** while the new file is read, the old one is still in memory, and queries that
started on the old data hold it until they end. Measured 2026-12-12 with Germany (from the index without named places,
1.0 GB, to the one with them, 1.17 GB): 1.0 GB resident before, 2.2 GB at the peak, 1.2 GB after; the reload took
1.2 s, and 36 queries sent meanwhile were all answered. Leave that room under `MemoryMax` – the 3G below is just
enough for Germany; raise it if the server has grown with many threads (§ *Memory*). Without it – a memory map of the index file would let the operating system share the
pages instead – birdokulo would need `unsafe` code in `birdokulo-store`, which the workspace forbids: **OPEN**, a
decision for the maintainer ([spec § 11](spec.md#11-open)).

**With a pause**, where the memory does not allow twice the index:

1. stop the server;
2. move the new file over the old one;
3. start the server;
4. wait until `GET /api/v1/health` answers – it listens only once the data is loaded; for Germany 0.45 s from start
   to the first answer (2026-12-12).

```sh
systemctl stop birdokulo
mv de.birdokulo.new /var/lib/birdokulo/de.birdokulo
systemctl start birdokulo
until curl -fs http://127.0.0.1:18095/api/v1/health; do sleep 0.2; done
```

Behind a reverse proxy, requests in that half second get an error from the proxy.

## Memory

Germany (22.3 million addresses): 0.95 GB after the start – the index file is read whole –, under 1.7 GB with
4 threads after some thousand queries ([spec § 9](spec.md#9-operation) explains why it grows). With the named places
(0.2.1, 1.17 GB file): 1.2 GB after the start, between 1.6 and 1.9 GB over a million mixed queries on 4 threads, with
no trend – measured at 10,000, 100,000 and every 100,000 up to 1,000,000 (2026-12-12). The minimum is a VM
with 2 vCPU and 4 GB. Fewer threads hold less: each keeps its own cache of typing-error automata. Building index
files needs far more memory; they come built ([getting the data](data.md)).

## Logs

The server logs its start line and nothing else: no query, no coordinate, no header, no client address – and it
connects nowhere ([spec § 9](spec.md#9-operation)). Whatever a reverse proxy logs is the operator's; queries are
addresses, often of people, so leave them out of access logs.

## Container image

From 0.2.1 each release publishes `ghcr.io/birdokulo/birdokulo:<version>` for linux/amd64 and linux/arm64
(`packaging/Containerfile`, built by `release.yml`; its digest is in the release notes) – **OPEN until the first
release run**. It holds the static binary and its licences, nothing else: no shell, no libc, user 65532, the index
files read from `/data`. By default it runs `serve --listen 0.0.0.0:8080 --no-web --data /data/de.birdokulo`; other
arguments replace that.

```sh
podman run -d --name birdokulo --read-only -p 127.0.0.1:8080:8080 \
  -v /srv/birdokulo:/data:ro ghcr.io/birdokulo/birdokulo:<version>@sha256:<digest>
```

- **Pin the digest** from the release notes; verify the image with
  `gh attestation verify oci://ghcr.io/birdokulo/birdokulo:<version> --repo birdokulo/birdokulo`.
- **Read-only:** the root file system (`--read-only`, Compose `read_only: true`) and the data volume (`:ro`) – it
  writes nothing.
- **Listening on 0.0.0.0** is right inside the container; publish the port on the host's loopback address only (as
  above) and put the reverse proxy in front ("For others" above).
- **Health:** the image has no shell, so no `HEALTHCHECK`; let the orchestrator ask `GET /api/v1/health` (it answers
  once the data is loaded), e.g. a Kubernetes `readinessProbe` with `httpGet` on path `/api/v1/health`, port 8080.
- **Memory** as above: the index is read whole (Germany: 0.95 GB after the start); set the limit to 3 GB as in the
  systemd unit.
- **Several files:** `… ghcr.io/birdokulo/birdokulo:<version> serve --listen 0.0.0.0:8080 --data /data/be.birdokulo
  --data /data/osm-de.birdokulo`.
- **New data:** replace the file on the host (beside it, then rename) and send the container SIGHUP (`podman kill
  --signal HUP <name>`, `docker kill --signal HUP <name>`) – it loads the data again while the old answers (as in
  "Changing the data"); restarting the container works too.
