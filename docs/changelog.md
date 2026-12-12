---
title: Changelog
nav_order: 10
---

# Changelog

What changed from release to release – newest first. A release (`.github/workflows/release.yml`) takes its notes from
its section here: a heading `## [x.y.z] – YYYY-MM-DD` with the version the code has (`scripts/release-version.py`).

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
