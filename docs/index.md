---
title: Home
nav_order: 1
---

# birdokulo

**Free, self-hosted geocoding – official address data and OpenStreetMap, in Rust.** A [falkOSS](https://falkoss.org) project – everything included, no telemetry.

birdokulo finds addresses – on your own server, from data you load yourself: the states' official house coordinates
and OpenStreetMap, as separate layers. House numbers are a type of their own (blocks like `7-9`, lists like
`72 & 74`), German spellings are understood. Version 0.1 is an early release: Berlin and Brandenburg first, the rest of
Germany to follow. It brings its own map as well – vector tiles drawn on the GPU, with packages for Flutter and the web.

## Install

```sh
cargo install birdokulo            # the geocoder: command line, terminal interface, API and web app (alias: birdo)
cargo install birdokulo-map-prep   # the map's tiles: prepare, pack, serve
```

Ready-to-run programs for macOS (Apple Silicon), Windows (x64) and Linux (x64, arm64; static) are attached to every
[release](https://github.com/birdokulo/birdokulo/releases) – with `SHA256SUMS` – and `cargo binstall birdokulo`
fetches them for you. For apps: `flutter pub add birdokulo_sdk` and `npm install @birdokulo/sdk` – the geocoder's
client and the map.

```sh
birdokulo build --hk adressen-be.txt --osm brandenburg-latest.osm.pbf --out bb-be.csv
birdokulo index --data bb-be.csv --out bb-be.birdokulo
birdokulo serve --data bb-be.birdokulo       # the API and the web app on http://127.0.0.1:18095
```

The project publishes no index files for now – build your own index file and map: [Building the data](build-data.md);
map tiles of Germany are built monthly into a draft release a maintainer publishes, and a small Berlin set serves
for tests.
Where the data comes from: [Sources](sources.md). How well it answers: [Quality](quality.md). The API: [API](api.md). The design: [Specification](spec.md).
The map: [Map](map.md). What changed: [Changelog](https://birdokulo.dev/changelog.html). The code:
[github.com/birdokulo/birdokulo](https://github.com/birdokulo/birdokulo).
