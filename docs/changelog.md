---
title: Changelog
nav_order: 10
---

# Changelog

What changed from release to release – newest first. A release (`.github/workflows/release.yml`) takes its notes from
its section here: a heading `## [x.y.z] – YYYY-MM-DD` with the version the code has (`scripts/release-version.py`).

## [0.2.0] – 2026-12-12

The geocoder can replace a hosted one, and the map can be built into apps of others.

Geocoder:

- Search as you type: `complete=true` completes the start of a street or place, and after a house number the start
  of a postcode (spec § 5.5). The web app and the terminal interface use it.
- A structured search, `/api/v1/search/structured`: street, house number, postcode and place as fields.
- `lat`/`lon` rank the closer of equally good answers first – the Bismarckstraße near you –, `bbox` keeps answers
  inside a box.
- Results name the municipality's official key (`municipality_key`), the state (`DE-BE`) and the country (`DE`).
- `/api/v1/health` for a proxy or service manager, `/api/v1/data` with the version, the files, each source's date,
  attribution and addresses, and what the data covers per state.
- `serve --listen` (another address than 127.0.0.1), `--no-web` (the API alone), `--threads` (default: the
  processors, at most 4); it stops on SIGTERM too.
- Less memory: under 1.7 GB for Germany after some thousand queries, instead of 2.1 GB – why it grows at all is
  explained in spec § 9.
- The index file has layout 2, with the municipality key and the date of each source's data
  (`birdokulo index --date osm=YYYY-MM-DD`).
- Both SDKs' `Geocoder` follow: `complete`, a point and a box, `searchStructured`, `health()`, `data()`, the new
  fields.

Map:

- Project and unproject many points at once (logical pixels, at the ground's height; NaN behind the camera), with a
  view revision that grows with every change of the view – `viewchange` in the TypeScript SDK, `onViewChange` and
  `viewChanges` in Flutter.
- `fitBounds` (with padding, at any pitch and bearing) and a zoom range of one's own (0 to 22; default 2 to 19).
- A 2D mode – footprints, flat terrain, north up; the SDKs leave out turning and tilting.
- Errors as values – no adapter, limits too small, no device, device lost, frame: C ABI codes with
  `birdokulo_map_error`, `BirdokuloMapError` in WASM, `MapError` in the TypeScript SDK and in Flutter.
- C ABI 1.1 with `birdokulo_map_abi_version()`; the header is the public interface. Releases carry it beside the
  native libraries, and `SHA256SUMS` covers every asset (`docs/map.md`, "Using the C ABI directly").
- The attribution as data – every source with id, licence and link (`sources()` in every binding).
- `meta.json` from `birdokulo-map-prep` names the data's date and its sources as objects; the engine reads them
  (`dataDate`, `metaSources`). `birdokulo-map-prep build --lang de` labels with `name:de` where there is one.
- Styles may extend styles of one's own (`addStyle`) and name a light and dark pair (`setAppearance`); cigno and
  korvo are one.
- The TypeScript SDK runs under a strict Content Security Policy (`script-src 'self' 'wasm-unsafe-eval'`), with a
  test page checked in CI.

Project:

- `docs/operation.md`: listening for others behind a reverse proxy, a service unit, changing data, memory,
  logs. `docs/stability.md`: what is public, the rules before 1.0 (no backward compatibility yet), the release
  rhythm.
- Licences decided: what other apps embed – the map crates and both SDKs – is MIT, everything else
  AGPL-3.0-or-later.
- The data workflow writes the date of each source's data into its index file and the release notes.

Breaking – data is built again for 0.2:

- Only index layout 2 is read: index files of 0.1 (and `.falgis` files) are refused – run `birdokulo index` again.
  The intermediate format needs its `area` column.
- Only tile format 8 with the magic `BMT1`/`BMA1` is read: tile sets from before the rename (`FGT1`/`FGA1`) and
  `meta.json` files with sources as texts are prepared again with `birdokulo-map-prep`.
- Flutter: `MapView.onError` now gets a `MapError` for the map itself; tile errors moved to `onTileError`.
- `MapEngine.create` (Flutter) throws `MapError` and refuses a native library of another ABI major or an older minor.

## [0.1.2] – 2026-12-12

- `birdo` – Esperanto for bird – the short alias of `birdokulo`: `cargo install birdokulo` installs both.
- The SDKs search: `Geocoder` in `birdokulo_sdk` (Flutter) and `@birdokulo/sdk` (web), the client of a birdokulo
  geocoder – typed results, the server's message on errors. The examples use it.
- Ready-to-run programs at every release: `birdokulo` (with `birdo`) and `birdokulo-map-prep` for macOS arm64,
  Windows x64 and Linux x64/arm64 (static, musl), with `SHA256SUMS`; `cargo binstall` finds them.
- The Flutter example runs on iOS and Android too (safe area, settings via `--dart-define`); CI builds an Android APK
  and an iOS simulator app. The build hook links Android with the NDK's clang.
- `birdokulo-map-prep serve` builds on Windows.

## [0.1.1] – 2026-12-12

The SDKs, released: the map for Flutter and for the web.

- Flutter: `birdokulo_sdk` on pub.dev. Its build hook brings the map engine along – the native library from this
  release (macOS and iOS arm64, Android arm64, Windows x64, Linux x64 and arm64), checked by SHA-256; inside the
  repository it builds it with cargo.
- Web: `@birdokulo/sdk` on npm, with the WASM core beside its JavaScript and types.
- The release builds the native library for every platform and attaches it; CI builds it on every change of the map.

## [0.1.0] – 2026-12-12

The first release – early, not stable yet: geocoding from official house coordinates and OpenStreetMap, and a map of
its own, drawn on the GPU.

- Geocoding: `birdokulo build` (official house coordinates HK-DE, Shapefile, GML; OpenStreetMap extracts),
  `index`, `search`, `tui` (keyboard and mouse), `serve` (HTTP API under `/api/v1`, described in OpenAPI, and the web
  app). House numbers with blocks and lists, German spellings, results with their quality.
- The map: `birdokulo-map-prep` prepares, packs (`.bmap`) and serves tiles from OpenStreetMap, LoD2 buildings and
  terrain; `birdokulo-map` draws them with wgpu; themes cigno, korvo and amtlich.
- On crates.io: `birdokulo` and `birdokulo-map-prep` to install, the libraries they are built from. The Flutter package
  `birdokulo_sdk` and the TypeScript SDK `@birdokulo/sdk` are not published yet.
