---
title: Changelog
nav_order: 7
---

# Changelog

What changed from release to release – newest first. A release (`.github/workflows/release.yml`) takes its notes from
its section here: a heading `## [x.y.z] – YYYY-MM-DD` with the version the code has (`scripts/release-version.py`).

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
