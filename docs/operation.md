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

The geo file (`--geo`) and one's own objects (`--objects`) are loaded again with them, all or none (since 0.4); the geo
file too must be replaced by renaming.

**Rename, never overwrite in place.** Since 0.2.2 the server keeps its index files open and reads a street's houses
from them when a search needs them (`--memory disk`, the default; § *Memory*). A file moved over the old one is a new
file: on Unix the server keeps reading the old one through the handle it holds – the old data stays whole until the
reload swaps it, and its disk space is freed when the server lets go of it. A file written over in place (`cp new
de.birdokulo`, a download into the same name) changes under the running server: answers would lose house numbers or
get wrong ones until the reload – never a crash, every house is checked as it is read, but wrong answers. `birdokulo
index` itself writes beside its target and renames.

**On Windows** the server opens its files with `FILE_SHARE_DELETE` (Rust's default), so they may be renamed over and
deleted while open, and Rust's `std::fs::rename` – what `birdokulo index` uses – first tries `MoveFileExW` and, where
the target is held open, renames with POSIX semantics (`FileRenameInfoEx`, `FILE_RENAME_FLAG_POSIX_SEMANTICS`): the
open file keeps its old data, as on Unix (Rust's `library/std/src/sys/fs/windows.rs`, read 2026-12-13). CI runs the
store's tests on Windows, among them a new index file renamed over one held open and loaded again (job `windows` in
`.github/workflows/ci.yml`, since 0.2.3; passed, last checked in the run of 2026-12-16). Other tools may not do the same: `move` or
PowerShell's `Move-Item -Force` may fail on a file held open (**OPEN**, not tried). Where renaming over the open file
fails, either swap with a pause (below), or serve with `--memory full`: the file is read whole and closed, so it can
be replaced freely, at the cost of holding all of it in memory.

**Memory during a reload:** while the new file is read, the old data still answers, and queries that started on it
hold it until they end – so both are held for a moment, but with `--memory disk` only what each keeps in memory, not
the houses. Measured 2026-12-13 with Germany (1.17 GB file, the same file reloaded; [spec § 9](spec.md#9-operation)):
353 MB resident before, 660 MB at the peak, 0.34–0.41 s; with `--memory full` 1,245 MB before and 2,440 MB at the
peak, as in 0.2.1. No query sent meanwhile failed.

**With a pause**, if you prefer – or with `--memory full` where the memory does not allow twice the index:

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

`--memory` says how index files are held (0.2.2):

- **`disk`** (default): all of a file but its houses is read into memory – strings, streets, key maps and lists, named
  places –, and a street's houses are read from the file when a search needs them, one read per street. The operating
  system's page cache keeps what was read: shared with other processes, given back when memory is short, and not
  counted as the server's own. Germany (1.17 GB file): **287 MB after the start**, 0.35–0.57 s to the first answer;
  since 0.2.3 **0.39 GB after 100,000 to 300,000 mixed queries** (0.2.2: 0.8–1.2 GB). Answers within a few tenths of a
  millisecond of `full` ([spec § 9](spec.md#9-operation), 2026-12-13).
- **`full`**: each file is read into memory whole and closed, as up to 0.2.1. Germany: 1.18 GB after the start;
  up to 0.2.2 1.6–2.1 GB after some thousand queries, since 0.2.3 1.27 GB after 100,000 mixed queries (below). For a disk too slow for random reads (network storage; OPEN: measured only on an SSD), or where a
  file must be replaceable in place.

Up to 0.2.2 the server grew beyond what it holds of the files with its first queries: each thread kept the last eight
typing-error automata, up to 40 MB each. Since 0.2.3 typing errors are found without them, and a query holds only what
it needs while it runs: with `--memory disk` 0.29 GB after the start, 0.36 GB after 10,000 and 0.39 GB after 100,000 to
300,000 mixed queries on 4 threads ([spec § 9](spec.md#9-operation), 2026-12-13). The minimum is a VM with 2 vCPU and 4 GB. Building index
files needs more memory and time – you build them yourself, on another machine if you like ([building the data](build-data.md)).

A **geo file** (`--geo`, 0.4) adds about 0.12 GB for Germany, with or without buildings: areas are held in memory,
streets and buildings read when needed. The first question for objects near a point adds a few tens of MB once.

## Logs

The server logs its start line and nothing else: no query, no coordinate, no header, no client address – and it
connects nowhere ([spec § 9](spec.md#9-operation)). Whatever a reverse proxy logs is the operator's; queries are
addresses, often of people, so leave them out of access logs.

## Container image

From 0.2.1 each release publishes `ghcr.io/birdokulo/birdokulo:<version>` for linux/amd64 and linux/arm64
(`packaging/Containerfile`, built by `release.yml`; its digest is in the release notes) – published
since 0.2.1 (the 0.2.1 image without attestation, see `release.yml`). It holds the static binary and the licences (its own and those of what others made and is in it, in
`/usr/share/doc/birdokulo`; `birdokulo licenses` prints them), nothing else: no shell, no libc, user 65532, the index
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
- **Memory** as above (Germany: 0.29 GB after the start with the default `--memory disk`, 1.2 GB with `full`); a
  limit of 3 GB as in the systemd unit leaves room. The page cache that holds the houses is not the container's own
  memory, but under cgroup v2 it counts towards its limit and is reclaimed when the limit is reached.
- **Several files:** `… ghcr.io/birdokulo/birdokulo:<version> serve --listen 0.0.0.0:8080 --data /data/be.birdokulo
  --data /data/osm-de.birdokulo`.
- **New data:** replace the file on the host (beside it, then rename) and send the container SIGHUP (`podman kill
  --signal HUP <name>`, `docker kill --signal HUP <name>`) – it loads the data again while the old answers (as in
  "Changing the data"); restarting the container works too.

## Raster images without a GPU

`birdokulo-map-prep serve --raster` draws map images on the server – PNG tiles and static views for clients that
cannot draw the map themselves ([map engine](map.md), "Raster images").
It needs a GPU or a software rasteriser. A VM without a GPU draws with **Mesa's lavapipe** (Vulkan on the CPU, the
same LLVM rasteriser as llvmpipe for OpenGL): install it, and the server finds it as its only Vulkan device – or
forces wgpu's fallback adapter with `--raster-software`. The log names what it draws on
(`raster images: drawn on llvmpipe (LLVM …, 256 bits) (Vulkan, Cpu)`).

**The program (0.2.3):** the release has `birdokulo-map-prep` for Linux twice. The static musl programs
(`…-x86_64-unknown-linux-musl`, `…-aarch64-unknown-linux-musl`) run anywhere but cannot draw raster images: a static
program cannot load the Vulkan driver. The glibc programs (`…-x86_64-unknown-linux-gnu`, `…-aarch64-unknown-linux-gnu`)
have `--raster`; they are built on Ubuntu 22.04 and need **glibc 2.35 or later** (Debian 12 and later, Ubuntu 22.04
and later, Fedora 36 and later; not RHEL 9 with 2.34 – build from source there, OPEN: not tried) and no shared library
beyond glibc's own – the driver is loaded when `--raster` starts. `cargo binstall birdokulo-map-prep` takes the glibc
program on a glibc system. CI runs it as downloaded on Ubuntu 22.04 (x64 and arm64) with nothing but lavapipe (job
`raster-programs` in `ci.yml`; passed for x64 and arm64, last checked in the run of 2026-12-16).

**The driver** – the package with lavapipe (`libvulkan_lvp.so`) and the Vulkan loader (`libvulkan.so.1`):

| System | Install | Checked |
|---|---|---|
| Debian, Ubuntu | `apt-get install --no-install-recommends mesa-vulkan-drivers` (brings `libvulkan1`) | in CI on Ubuntu 22.04 and 24.04 |
| Fedora | `dnf install mesa-vulkan-drivers vulkan-loader` | package contents only (2026-12-13), not run |
| Alpine | `apk add mesa-vulkan-swrast vulkan-loader` | package contents only (2026-12-13), not run |

Alpine is musl: the glibc program does not run there, and the static musl one cannot load the driver. Build it on
Alpine itself with Alpine's Rust (`apk add cargo`, then `cargo install birdokulo-map-prep --features raster`), which
links dynamically against musl – OPEN: not tried. The packages pull in LLVM (the installed size is OPEN).

**Speed:** lavapipe draws on the CPU with all its threads (`LP_NUM_THREADS` limits them). Tiles are drawn four at a
time (metatiles of 2 × 2 tiles, [map engine](map.md), "Raster images"): the first tile of a metatile waits for all
four, its neighbours come from the cache. Every image is cached (`--raster-cache-mb`, default 256) and has an ETag, so
a cache or CDN in front takes most of the load.

Measured with `scripts/raster-bench.sh` (0.3.1): it starts `serve --raster`, asks for a square of 8 × 8 distinct tiles
(16 metatiles) around a point at each zoom and reads the server's `Server-Timing` – reading the tiles, drawing and PNG
encoding, not the network; the first image (pipelines, glyphs) is drawn before. The table gives the **median time
per metatile** (four tiles); per tile it is a quarter of that once a client asks for the neighbours, as map clients
do. Machine (2026-12-18): a Linux VM (aarch64, NixOS, 6 vCPUs and 12 GB on an Apple M1 Max) with Mesa 26.2.4's
lavapipe (LLVM 21, 128 bits), the program cross-built for glibc 2.35; the server restricted to **two CPUs**
(`taskset -c 0,1`, `LP_NUM_THREADS=2`), and for comparison to one CPU (`taskset -c 0`, `LP_NUM_THREADS=0`: lavapipe
draws in the server's thread); data: the 0.3.0 base map of Germany cut to Berlin (2 493 tiles, z0–14, drawn the same
as from the whole archive – checked on Metal), centred on 13.40° E, 52.52° N, cigno. The host was shared with other
jobs (load average 7–24), so single images vary a lot (p90 up to several seconds); two runs, both medians given:

| Zoom | 256 px, 2 CPUs | 512 px (`@2x`), 2 CPUs | 256 px, 1 CPU | 512 px, 1 CPU |
|---|---|---|---|---|
| 12 | 197 / 826 ms | 349 / 383 ms | 323 / 556 ms | 625 / 571 ms |
| 14 | 265 / 316 ms | 431 / 433 ms | 444 / 477 ms | 728 / 721 ms |
| 15 | 455 / 477 ms | 657 / 708 ms | 904 / 836 ms | 1 193 / 1 161 ms |
| 16 | 237 / 288 ms | 394 / 397 ms | 421 / 397 ms | 705 / 699 ms |

So on two CPUs a metatile takes about 0.2–0.5 s at 256 px (one run's z12: 0.8 s) and 0.35–0.7 s at `@2x` – roughly
**50–120 ms per 256-pixel tile** and 90–180 ms per `@2x` tile, 8–20 tiles a second while the cache is cold. A second CPU makes it 1.5–2 times
faster. For comparison, on the M1 Max's GPU (Metal, same data and method, 2026-12-18): 23–74 ms per metatile at
256 px, 58–99 ms at `@2x`. **Memory:** the server's peak on lavapipe was 0.88–0.92 GB (`VmHWM`, with the image cache
far from full), on Metal 0.25 GB RSS – a host with 4 GB has room; the unit below allows 2 GB.

OPEN: these are Apple cores in a VM, not a cloud VM's – a typical 2-vCPU x86 VM may be slower (its two vCPUs are often
the two threads of one core). CI measures the same on a GitHub Linux runner (x64) restricted to two CPUs, on the
synthetic town (job *headless drawing (lavapipe)* in `map.yml`, `bench.log` in the artifact `map-snapshots`); the
town is sparse, so those times are a floor – OPEN until it runs. Not measured: many clients at once (one thread
draws; the others wait), x86 at all.

To measure a host of your own, with the program and an archive there:

```sh
LP_NUM_THREADS=2 WRAP="taskset -c 0,1" sh scripts/raster-bench.sh de.bmap out 13.40 52.52 /usr/local/bin/birdokulo-map-prep
```

A systemd unit for a VM without a GPU – the same hardening as the geocoder's above; Mesa's shader cache goes to the
unit's cache directory (OPEN: not run under systemd yet; the program itself is checked by CI as above):

```ini
# /etc/systemd/system/birdokulo-map-prep.service
[Unit]
Description=birdokulo map tiles and raster images
After=network.target

[Service]
ExecStart=/usr/local/bin/birdokulo-map-prep serve --archive /var/lib/birdokulo/de.bmap --raster --port 18098
DynamicUser=yes
ReadOnlyPaths=/var/lib/birdokulo
CacheDirectory=birdokulo-map-prep
Environment=MESA_SHADER_CACHE_DIR=%C/birdokulo-map-prep
# Environment=LP_NUM_THREADS=4
ProtectSystem=strict
ProtectHome=yes
PrivateTmp=yes
NoNewPrivileges=yes
MemoryMax=2G
Restart=on-failure

[Install]
WantedBy=multi-user.target
```

It listens on 127.0.0.1 (`--host` for another address); put the reverse proxy in front as for the geocoder. A tile
set moved over the old archive is opened again by itself – no reload needed. `MemoryMax` leaves room for the image
cache (256 MB) and the drawing: lavapipe peaked at 0.92 GB in the measurement above (Berlin, z12–16, the cache far
from full). Themes of one's own (`--style`, [map engine](map.md), "Raster images") are read at start – restart the
unit to change one (`systemctl restart`; there is no reload).

**Container image (0.2.3):** `ghcr.io/birdokulo/birdokulo-map-prep:<version>` (linux/amd64, linux/arm64;
`packaging/Containerfile.raster`, built and attested by `release.yml`, its digest in the release notes – **OPEN until
the first release run**) holds the glibc program on Debian 13 (slim) with `mesa-vulkan-drivers`, user 65532, and
serves the archive `/data/de.bmap` with `--raster` on port 8080. Unlike the geocoder's image it has a libc and a
shell – the driver needs them; Mesa's shader cache is off, so it runs with a read-only root file system:

```sh
podman run -d --name map --read-only -p 127.0.0.1:18098:8080 \
  -v /srv/birdokulo:/data:ro ghcr.io/birdokulo/birdokulo-map-prep:<version>@sha256:<digest>
```

Other arguments replace the default (`… serve --host 0.0.0.0 --port 8080 --dir /data/tiles --raster`). Verify it with
`gh attestation verify oci://ghcr.io/birdokulo/birdokulo-map-prep:<version> --repo birdokulo/birdokulo`. The release
also leaves one tag per platform (`<version>-amd64`, `<version>-arm64`), from which the manifest is joined.
