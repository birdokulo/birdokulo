# birdokulo-map-prep

Turns OpenStreetMap extracts into tiles of the birdokulo map engine, and serves them.

Part of **birdokulo** – free, self-hosted geocoding from official address data and OpenStreetMap, with its own map.
A [falkOSS](https://falkoss.org) project: everything included, no telemetry.

```sh
cargo install birdokulo-map-prep
```

Or ready to run, from the release: `cargo binstall birdokulo-map-prep` (macOS arm64, Windows x64, Linux x64/arm64).
Raster images drawn on the server (`serve --raster`, also without a GPU) are built into the macOS, Windows and Linux
glibc programs (glibc 2.35 or later), not into the static musl ones; `cargo install birdokulo-map-prep --features
raster` builds them from source.

Documentation: https://birdokulo.github.io/birdokulo/ · Source: https://github.com/birdokulo/birdokulo ·
Licence: AGPL-3.0-or-later.
