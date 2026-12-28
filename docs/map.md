---
title: Map
nav_order: 6
---

# The map engine

The map of birdokulo: drawn on the client's GPU from vector tiles that the server only delivers. One Rust core
(wgpu) runs natively (Flutter via a C ABI, headless snapshots) and in the browser (WebAssembly, WebGPU with a WebGL 2
fallback). No third-party tile servers, fonts or scripts: everything comes from your own data and your own server.

Status: prototype, 2026-12. Measurements are from one machine (Apple M1 Max, macOS, Metal) and one data set
(Geofabrik `germany-latest.osm.pbf`); other hardware is OPEN.

## Layout

| Path | What | Licence |
|---|---|---|
| `crates/birdokulo-map-format` | tile format `.bmt` and archive `.bmap` (encode, validating parser, Web Mercator, triangles by the method of earcut) | MIT AND ISC |
| `crates/birdokulo-map` | the engine: camera, tile cache, wgpu renderer, labels, themes; the label font (Noto Sans, OFL-1.1) | MIT |
| `crates/birdokulo-map-ffi` | C ABI for Flutter and other native hosts (`include/birdokulo_map.h`) | MIT |
| `crates/birdokulo-map-wasm` | WebAssembly binding (wasm-bindgen) | MIT |
| `crates/birdokulo-map-prep` | OSM PBF, LoD2 and terrain → tiles; packs them; a small static tile server | AGPL-3.0-or-later |
| `packages/flutter` | Flutter package `birdokulo_sdk`: the binding and the map widget | MIT |
| `packages/flutter/example` | its example: a macOS app with search and a theme menu | AGPL-3.0-or-later |
| `packages/ts` | TypeScript SDK `@birdokulo/sdk`: the map class, tile sources, the WASM core | MIT |
| `packages/ts/examples/solid` | its example with SolidJS: the map with search and a theme menu | AGPL-3.0-or-later |
| `packages/ts/examples/csp` | a page under a strict Content Security Policy, checked in CI | AGPL-3.0-or-later |

**Licences:** what other apps embed (format, engine, ffi, wasm, the Flutter package, the TypeScript SDK) is MIT – with
one part of the format that follows earcut, ISC, whose notice goes along; the
preparation, the server and the examples are AGPL-3.0-or-later (decided 2026-12-12). Map data © OpenStreetMap contributors, ODbL 1.0 – every client must show the
attribution (`birdokulo_map::ATTRIBUTION`, grown by the sources of what is drawn: `attribution()`; as data with
licence and link: `sources()`, see "Attribution and meta.json").

**Native library of the Flutter package:** the package's build hook (`packages/flutter/hook/build.dart`) bundles it as
the code asset `package:birdokulo_sdk/birdokulo_map_ffi` (`engine.dart` binds it with `@Native`). Inside the repository
it builds it with cargo for the target Flutter asks for; from pub.dev it downloads the release's build
(`birdokulo_map_ffi-<platform>.<ext>`, made by `.github/workflows/map-native.yml`) and checks it against the SHA-256 in
`hook/hashes.json`, which the release writes into the package. Platforms: macOS arm64 and x64, iOS arm64, Android
arm64, x64 and armv7, Windows x64 and arm64, Linux x64 and arm64 (the four added in 0.2.1 built in every release
since). The web SDK ships its WASM core in the npm package; the release carries it too ("Using the WASM module
directly").

## Build and run

Tools come from nix; Rust from `rust-toolchain.toml`. Commands run in the repository; data lives in `../.local/data/`
beside it (never in Git).

```bash
nix shell nixpkgs#rustup -c cargo build --release -p birdokulo-map-prep
```

**Prepare tiles** (Germany with labels – street names, stations, points of interest, house numbers: about 95 s
and 10.1 GB peak memory on an M1 Max, 4.3 GB of tiles; see
["Measurements"](#measurements)):

```bash
target/release/birdokulo-map-prep build --input ../.local/data/osm/germany-latest.osm.pbf --out ../.local/data/map/de
```

**3D buildings** (z14 tiles, drawn from z15): `--buildings` extrudes every OpenStreetMap building (ways and
multipolygons, with `building:part` parts; about 5 minutes and 7.3 GB more for Germany, peak memory 6.8 GB;
`--building-bands N` trades passes for memory, default 8), `--buildings-bbox west,south,east,north` limits them to
boxes (repeatable, for quick tests), `--lod2 <state>=<path>` (repeatable; `--lod2-by <path>` for Bavaria) adds the
states' LoD2 models with their roofs in place of the OSM buildings they cover – CityGML files, ZIPs of them, or
directories of either, read per band so that memory stays bounded. All of Germany with 14 states' LoD2 and terrain:
35 minutes, peak memory 19.2 GB, 55 M LoD2 buildings, 12.7 GB of tiles ("Measurements"):

```bash
L=../.local/data/lod2
target/release/birdokulo-map-prep build --input ../.local/data/osm/germany-latest.osm.pbf --out ../.local/data/map/de \
  --buildings --building-bands 32 --terrain ../.local/data/dem/bkg-dgm200/unpacked/dgm200/dgm200_utm32s.tif \
  --lod2 by=$L/by/files --lod2 bw=$L/bw/files --lod2 nw=$L/nw/files   # … one per state
```

**Terrain:** `--terrain <file.tif>` lays everything on an elevation model (GeoTIFF in ETRS89 / UTM; the BKG DGM200,
200 m, dl-de/by-2.0, from `daten.gdz.bkg.bund.de/produkte/dgm/dgm200/aktuell/`): a 17 × 17 height grid per tile,
fills and lines cut along it where the ground bends, buildings standing on it with level roofs (Brandenburg:
+44 MB, 175 MB in all):

```bash
target/release/birdokulo-map-prep build --input ../.local/data/osm/germany-latest.osm.pbf --out ../.local/data/map/de \
  --buildings --terrain ../.local/data/dem/bkg-dgm200/unpacked/dgm200/dgm200_utm32s.tif
```

**Serve them** (static files work as well: `meta.json` plus `z/x/y.bmt`; missing tiles are 404):

```bash
target/release/birdokulo-map-prep serve --dir ../.local/data/map/de --port 18098
```

Tiles are stored zlib-compressed. **Pack them into one file** (identical tiles once) and serve that – or put the
`.bmap` on any static host with range requests and open the web demo with `?archive=<url>`:

```bash
target/release/birdokulo-map-prep pack --dir ../.local/data/map/de --out ../.local/data/map/de.bmap
```

```bash
target/release/birdokulo-map-prep serve --archive ../.local/data/map/de.bmap --port 18098
```

**Base map and 3D as separate sets (0.2.1).** One build makes one tile set; which layers go in is chosen at build
time. Two documented variants (measurements in ["2D base map for Germany"](#2d-base-map-for-germany-2026-12-12)):

| Variant | What | Command |
|---|---|---|
| **(a) base map** | OSM: land use, water and sea, roads with numbers, railways, borders, labels; OSM buildings (footprints in 2D, extruded in 3D) – no LoD2, no terrain | `build --input germany-latest.osm.pbf --out de-base --buildings --building-bands 16` |
| **(b) full set** | (a) plus the states' LoD2 models and the terrain | `build … --buildings --building-bands 32 --terrain dgm200_utm32s.tif --lod2 by=… --lod2 bw=… …` (above) |

A client switches between them by pointing at the other set (another directory, archive or `/v…` path); both are
complete maps, so (a) alone is enough for a 2D map. **3D as a true add-on (proposal, not built):** today buildings
and terrain live in the same z14 tiles as the base map, so (b) repeats all of (a). A cheaper split: the preparation
writes the building stage into a second tile set of its own (only building sections and the terrain grid, same
`z/x/y`; `build --buildings-only`), and the engine loads a second source per tile id and draws its buildings over the
base tile's fills and lines (one more `tile_loaded` per tile, the base tile's terrain grid taken from the add-on when
present). The format would not change (a tile with only buildings is valid today); what is missing is the engine's
second source (`crates/birdokulo-map`, not part of the preparation – OPEN).

**Headless snapshot** (PNG plus frame times; `BIRDOKULO_PITCH` and `BIRDOKULO_BEARING` tilt and turn the view,
`BIRDOKULO_THEME` picks `cigno`, `korvo`, `amtlich` or a style file `*.json`):

```bash
nix shell nixpkgs#rustup -c cargo run --release -p birdokulo-map --example snapshot -- ../.local/data/map/de 13.41 52.52 11 1200 900 2 berlin.png
```

**Web** – the TypeScript SDK `@birdokulo/sdk` and its SolidJS example (needs `wasm-bindgen-cli` in exactly the version of the `wasm-bindgen` crate, 0.2.130; nixpkgs has 0.2.129
– `cargo install wasm-bindgen-cli --version =0.2.130 --locked --root <dir>` and put `<dir>/bin` on `PATH`):

```bash
cd packages/ts && nix shell nixpkgs#rustup -c bash scripts/build-wasm.sh
```

```bash
cd packages/ts && nix shell nixpkgs#nodejs_26 nixpkgs#pnpm -c bash -c 'pnpm install && pnpm build && pnpm --dir examples/solid dev'
```

The example uses the SDK as it is built (`dist/`, as an app from npm would): after changing the SDK, `pnpm build` again.

The dev server (port 8096) proxies `/tiles` to the tile server (18098) and `/api` to the birdokulo geocoder (18097).
`?gl` forces WebGL 2; `?q=…` searches and picks the first hit; `?theme=korvo` (or `amtlich`) picks a theme.
`?maps=N` shows N maps in a grid (`&share`: on one device or WebGL 2 context), `?bench&maps=N` measures them (see
"Several maps on one device").
`?lon=&lat=&zoom=&pitch=&bearing=` sets the first view; `?labels=` picks the label layers (bits: 1 places, 2 street
names, 4 water names, 8 stations and points of interest, 16 house numbers, 32 stations alone; default 63); `?terrain=` the terrain
exaggeration (0 flat, 1 true heights, the default). `BIRDOKULO_TILES` and
`BIRDOKULO_WEB_PORT` move the tile server and the dev server. Right-drag or
Ctrl-drag turns and tilts; two fingers twist to turn and move up or down together to tilt; the 2D/3D button switches between flat footprints on flat terrain and buildings on the terrain (the camera stays free); the compass shows where north is and turns the map back to north; the third button looks straight down again.

**Flutter** – the package `birdokulo_sdk` and its example, a macOS app: Apple Silicon, macOS 27 or later. Build it once (needs nix; the first build also makes a
writable shadow of the Flutter SDK under `../.local/tools/`, about 730 MB, because Flutter cannot thin its read-only
framework from the Nix store):

```bash
nix shell nixpkgs#flutter nixpkgs#rustup -c packages/flutter/example/scripts/build-macos.sh
```

The app is `packages/flutter/example/build/macos/Build/Products/Release/birdokulo_map_demo.app`, signed ad hoc for this machine (no
App Store). It reads the tile archive straight from disk – by default `../.local/data/map/de.bmap`; another one as
the second argument of the script (`build-macos.sh release <file.bmap> [geocoder URL]`). The sandbox may read only
that folder (entitlements made by the script). Search needs the birdokulo geocoder running first (this repository,
port 18095):

```bash
birdokulo serve --data ../.local/data/de.birdokulo
open packages/flutter/example/build/macos/Build/Products/Release/birdokulo_map_demo.app
```

On **iOS and Android** the example reads tiles from a tile server (`birdokulo-map-prep serve`, port 18098) and searches
the geocoder (18095) on the development machine; other addresses via `--dart-define=BIRDOKULO_TILES=…` and
`BIRDOKULO_GEOCODER=…`. The iOS simulator (Apple Silicon, iOS 27 or later):

```bash
rustup target add aarch64-apple-ios-sim
nix shell nixpkgs#flutter nixpkgs#rustup -c packages/flutter/example/scripts/build-ios-simulator.sh
xcrun simctl install booted packages/flutter/example/build/ios/iphonesimulator/Runner.app
```

Android 13 or later, arm64 (the build hook links with the NDK's clang that Flutter brings along): `rustup target add
aarch64-linux-android`, then `flutter run` in `packages/flutter/example` – the emulator reaches the development
machine as `10.0.2.2`, the only address besides localhost that may use plain HTTP.

Without it the map works and the search box says the geocoder is not reachable. Settings live in the bundle
(`Contents/Resources/birdokulo.json`); the environment overrides them: `BIRDOKULO_ARCHIVE`, `BIRDOKULO_TILES` (a tile server
instead of the archive), `BIRDOKULO_GEOCODER`. Demo: `BIRDOKULO_DEMO_QUERY`, `BIRDOKULO_DEMO_VIEW=lon,lat,zoom`,
`BIRDOKULO_DEMO_PITCH`, `BIRDOKULO_DEMO_BEARING`, `BIRDOKULO_DEMO_LABELS` (label layers as `?labels=`), `BIRDOKULO_DEMO_TERRAIN`
(exaggeration), `BIRDOKULO_SCREENSHOT`, `BIRDOKULO_DEMO_EXIT=1` (start the binary in `Contents/MacOS/` for these).
Right-drag or Ctrl-drag turns and tilts; trackpad rotation turns; the 2D/3D button switches between flat footprints on flat terrain and buildings on the terrain (the camera stays free); the compass shows where north is and turns the map back to north; the third button looks straight down again.

**Themes**: three built in (cigno, korvo, amtlich), and styles of one's own as JSON that extend one of
them and change only what they name – format and API in ["Styles and themes"](#styles-and-themes). Both
demos have a theme menu.

**Geocoder**: the search box calls `GET /api/v1/search?q=…&limit=…` of `birdokulo serve`.

## Goals

- **Rendering on the client, data from the server.** The server delivers prepared tiles as static files; it does
  not draw. Everything a style decides (colour, width, order, labels) happens on the client's GPU.
- **One core, many hosts.** The same Rust crate draws in Flutter (native, via a C ABI), in the browser (WebAssembly)
  and headless (tests, snapshots).
- **Self-hosted.** No third-party tile servers, fonts, scripts or telemetry. A target server has 2 vCPU and 4 GB.
- **Germany first, correctly:** Web Mercator, pan and zoom, country and state borders, coastline and water, the main
  roads, settlements with labels, level of detail per zoom.

## Architecture

```
germany-latest.osm.pbf ──► birdokulo-map-prep build ──► <dir>/meta.json, <dir>/z/x/y.bmt
                                                         │  (static files; `birdokulo-map-prep serve` or any web server)
                                                         ▼
              ┌──────────── host: fetches tiles, forwards input ────────────┐
              │  Flutter (dart:ffi → crates/birdokulo-map-ffi)   Web (wasm → crates/birdokulo-map-wasm)  │
              └──────────────────────────┬──────────────────────────────────┘
                                         ▼
                        crates/birdokulo-map (birdokulo-map): MapState (camera, tile cache,
                        label placement; no wgpu) + wgpu pipelines – no I/O
                                         ▼
                              Metal / Vulkan / DX12 / WebGPU / WebGL 2
```

The engine does **no I/O** and owns no event loop. The host asks `requests()` for the tiles to fetch, answers with
`tile_loaded(id, bytes)` or `tile_missing(id)`, forwards input (`pan`, `zoom_around`, `set_view`) and calls
`render()` when `needs_redraw()` says so. That keeps the core the same on every platform: fetching, threads and
caching over HTTP belong to the host.

**Feature `gpu` (on by default; after 0.2.4).** The renderer – `Map`, its device, the pipelines and the host's
layers – needs wgpu; themes and styles (`Theme`, `Library`, `style`), the camera (`Camera`, `MapState`), the tile
cache, label placement, text and PNG do not. Built with `default-features = false`, `birdokulo-map` leaves wgpu out
and keeps those, for hosts that draw on their own: the terminal interface ([TUI](tui.md)) reads the same themes as
the GPU map. CI builds and tests both.

**`MapState`: the map without wgpu (0.2.6).** The camera's state and its animations (`motion.rs`: `ease_to`, `fling`,
`tick` …), which tiles the screen needs (`visible`, `requests`), the tile cache with its limits (`TileCache`,
`memory.rs`) and label placement with the labels' fading (`labels.rs`, `occlusion.rs`) live in `MapState<T>`
(`crates/birdokulo-map/src/state.rs`), which builds without the feature. `Map` owns a `MapState` and adds only what
draws: the device and pipelines (`gpu.rs`), the glyph atlas's texture, the host's layers, add-ons, captures and the
theme it draws in; its methods for the camera, tiles and labels hand on to the state. The cache is generic over
`CachedTile` – the GPU map keeps uploaded tiles in it, the terminal decoded ones (`birdokulo-tui`, `TileSource`). The
public API of `Map`, the C ABI and the WASM binding did not change; the snapshot views of `scripts/render-fixtures.sh`
were byte-identical before and after (drawn on one machine, Apple M1 Max, Metal).

**The terminal's camera (0.3.0).** `Camera` has two more fields: `pixel_aspect`, how much higher a physical pixel is
than wide (1: square, as the GPU map's; a terminal's cell about 2), and `wrap`, whether the centre goes round the
world at 180° instead of stopping at its edge. With an aspect, screen coordinates count those pixels across and down
and the projection makes the ground come out undistorted on them: the distance of the camera is taken from the
viewport's height times the aspect, and screen y is divided by it (`to_screen_at`, `to_world`, the tile matrix);
logical pixels, as `pan` and `zoom_around` take them, are physical ones over the pixel ratio in each direction. With
the wrap, `pan`, `zoom_around`, `rotate_tilt_around`, `fit_bounds` and flights wrap the centre, and `ease_to` takes
the shorter way across 180°; the world's copies beyond the edge are not drawn and `visible` names tiles of the world
only (OPEN, the terminal does not need them yet). `MapState::set_pixel_aspect` (0.1 to 10) and `MapState::set_wrap`
set them; `Map` keeps square pixels and no wrap, so neither is in the C ABI or WASM, which did not change. The
terminal keeps a `MapState` with cells as pixels (8 logical pixels across, `pixel_ratio` 1/8), flat (`set_2d`), the
wrap on and fading off. The snapshot views of `scripts/render-fixtures.sh` were byte-identical before and after
(Apple M1 Max, Metal), as were the 45 frames of the terminal's `frame` example compared (five looks, three themes,
three zooms). A breaking change of the Rust API: code that builds a `Camera` by its fields names the two new ones;
`format::LabelView` is now the same type as `format::Label`, so hosts that decode whole tiles hand their labels to
the engine as they are.

**Packages (decided 2026-12-11, split 2026-12-12):** the Flutter package `birdokulo_sdk` (`packages/flutter`) and the
TypeScript SDK `@birdokulo/sdk` (`packages/ts`) are thin wrappers of the Rust core (`crates/birdokulo-map-ffi`,
`crates/birdokulo-map-wasm`): every feature is built in Rust and exposed 1:1, the wrappers add only platform glue
(texture, fetching, gestures). The demos are their examples (`packages/flutter/example`, `packages/ts/examples/solid`):
UI only. Everything lives in this repository, like the geocoder (until 2026-12-12 a repository of its own, `engine`).

### Why a plain C ABI for Flutter

flutter_rust_bridge would generate bindings and async plumbing, but adds a code generator, a Dart package and a
runtime to keep in step with both toolchains. The API here is small (about 50 functions, numbers in and out, one
byte buffer each way), so a hand-written C ABI (`crates/birdokulo-map-ffi/include/birdokulo_map.h`) plus `dart:ffi` is less to
maintain, needs no Dart packages and serves any other native host (Swift, Kotlin, C) as well. The library owns the
staging buffer for tile bytes, so Dart needs no allocator.

On iOS and macOS the map widget draws into IOSurfaces that Flutter shows as a `Texture`, on Android into the surface
of a Flutter `SurfaceProducer` – no copy through the CPU (since 0.2.3, see "Flutter without a copy"). Elsewhere it
renders offscreen and copies RGBA pixels into a `ui.Image` (engine 1–2 ms, the copy into Flutter 6–11 ms per frame).

## Using the C ABI directly

Any native host – Swift, Kotlin, C, C++, a game engine – can use the engine without the Flutter package: the release
carries the built library and its header as assets of their own, at stable addresses:

```
https://github.com/birdokulo/birdokulo/releases/download/v<version>/birdokulo_map_ffi-<platform>.<ext>
https://github.com/birdokulo/birdokulo/releases/download/v<version>/birdokulo_map.h
https://github.com/birdokulo/birdokulo/releases/download/v<version>/SHA256SUMS
https://github.com/birdokulo/birdokulo/releases/download/v<version>/birdokulo_map_ffi.sha256.json
```

Platforms: `macos-arm64`, `macos-x64`, `ios-arm64`, `ios-sim-arm64` (`.dylib`), `android-arm64`, `android-x64`,
`android-armv7`, `linux-x64`, `linux-arm64` (`.so`), `windows-x64`, `windows-arm64` (`.dll`) – `macos-x64`,
`android-x64`, `android-armv7` and `windows-arm64` since 0.2.1. `SHA256SUMS` (for `sha256sum -c`) covers every asset;
the JSON holds the libraries' hashes per platform as the Flutter package's build hook reads them. Pin a version and
check the hash; the asset names stay as they are. Every 64-bit Android library has its LOAD segments aligned to
16 KB, as Google Play requires (`.cargo/config.toml`; `scripts/check-page-size.py` checks it in CI – the 0.2.0
`android-arm64` library already had 0x4000 on all four).

**Apple platforms, statically:** `BirdokuloMap.xcframework.zip` (since 0.2.1) holds static libraries for
`ios-arm64`, `ios-arm64_x86_64-simulator` and `macos-arm64_x86_64` with the header and a module map – what an App
Store app links, where a loose `.dylib` is not accepted. In Swift, `import BirdokuloMap`; the module map links the
system frameworks the engine needs (Metal, QuartzCore, CoreGraphics, Foundation, CoreFoundation, IOSurface, objc, iconv). Swift
Package Manager takes it as a `binaryTarget(url:checksum:)` – the checksum is its SHA-256 from `SHA256SUMS`.
`scripts/build-xcframework.sh` builds it (macOS with Xcode; built and linked into a Swift program for macOS, the iOS
device and the iOS simulator on 2026-12-12; zipped about 57 MB, the static libraries are not stripped).

**Third-party licences:** `THIRD_PARTY_LICENSES-map.txt` holds the licence texts of all that others made and is in the
native libraries, the XCFramework and the WASM core: the crates, Rust's standard library, the label font and earcut. The npm
package carries it as `THIRD_PARTY_LICENSES.txt`; the Flutter package as `licenses/engine.txt`, which Flutter shows with the
other licences of an app (`showLicensePage`). `THIRD_PARTY_LICENSES-programs.txt` is the same for the programs, which also
print theirs: `birdokulo licenses` (with the web app's, served at `/licenses.txt`), `birdokulo-map-prep licenses`.
`scripts/licenses.py` writes the texts as `licenses.toml` says, and CI checks that they are current.

**The header is the interface:** `crates/birdokulo-map-ffi/include/birdokulo_map.h` declares every exported
function (CI checks that it compiles as C99 and matches the library's symbols). Everything is numbers, UTF-8 strings
and byte buffers; strings the library returns stay valid until the next call of the same function on the same map;
the library owns its buffers (tile bytes, points), so a host needs no allocator. One map is used from one thread.

**ABI version:** `birdokulo_map_abi_version()` returns `major << 16 | minor` – today **1.6** (`BIRDOKULO_MAP_ABI_MAJOR`,
`_MINOR` in the header). A minor version only adds functions; a major version changes or removes one. Check it
before the first call: the same major and at least the minor the host was written for. The ABI version is separate
from the release version (0.2.0 ships ABI 1.1, 0.2.1 ABI 1.2, 0.2.2 ABI 1.3, 0.2.3 to 0.2.5 ABI 1.4, 0.2.6 to 0.3.0 ABI 1.5, 0.3.1 ABI 1.6). The header declares its functions
`extern "C"` for C++ hosts (since 0.2.2; before, a C++ host had to wrap the `#include` itself).

**Errors are values:** `birdokulo_map_new` returns NULL when the GPU cannot draw; `birdokulo_map_error(NULL)` then
gives the code and `birdokulo_map_error_text(NULL)` the message (per thread). On a running map
`birdokulo_map_error(map)` reports a lost device or a failed frame. Codes: 0 none, 1 no adapter, 2 limits (the
adapter offers less than the engine needs; the message names the limit), 3 device, 4 device lost, 5 frame. 1–3 are
permanent for this GPU (see "When the GPU cannot draw").

New in ABI 1.1 (0.2): `birdokulo_map_abi_version`, `_error`, `_error_text`, `_view_revision`, `_points`,
`_project`, `_unproject`, `_fit_bounds`, `_set_zoom_range`, `_set_2d`, `_sources`, `_set_meta`, `_meta_text`,
`_add_style`, `_set_appearance`; `birdokulo_map_view` 5/6 (zoom range) and 7 (2D); `birdokulo_map_theme_text` 2/3
(the pair).

New in ABI 1.3 (0.2.2): `birdokulo_map_addon_add`, `_addon_remove`, `_addon_requests`, `_addon_loaded`,
`_addon_missing` – 3D add-ons over a base map (see "Split maps: base and 3D add-on").

New in ABI 1.4 (0.2.3, raster): `birdokulo_map_adapter_type`, `_context_adapter_type`, `_context_new_software` –
drawing without a GPU (see "When the GPU cannot draw"). WASM: `WebMap.adapterType()`; TypeScript: `BirdokuloMap.adapterType()`; Flutter: `MapEngine.adapterType`.

## Using the WASM module directly

A web app that does not want the TypeScript SDK can load the engine's WebAssembly module itself – the same files the
npm package ships in `dist/pkg`, as release assets of their own (since 0.2.1), in `SHA256SUMS`:

```
https://github.com/birdokulo/birdokulo/releases/download/v<version>/birdokulo_map_wasm_bg.wasm
https://github.com/birdokulo/birdokulo/releases/download/v<version>/birdokulo_map_wasm.js
https://github.com/birdokulo/birdokulo/releases/download/v<version>/birdokulo_map_wasm.d.ts
https://github.com/birdokulo/birdokulo/releases/download/v<version>/birdokulo_map_wasm_bg.wasm.d.ts
```

`birdokulo_map_wasm.js` is wasm-bindgen's binding (`--target web`, an ES module) and `.d.ts` its types – the public
interface ([stability](stability.md)). Serve the files from your own origin (a page may not load the module from
GitHub, and the Content Security Policy above applies), side by side: the binding looks for the `.wasm` beside
itself. Then:

```js
import init, { WebMap, abi_version } from "./birdokulo_map_wasm.js";

await init(); // fetches birdokulo_map_wasm_bg.wasm next to this file; or init({ module_or_path: url })
const abi = abi_version(); // major << 16 | minor, as birdokulo_map_abi_version() of the C ABI
if (abi >> 16 !== 1 || (abi & 0xffff) < 2) throw new Error("birdokulo map engine: ABI 1.2 or later needed");

const canvas = document.querySelector("canvas");
const map = await WebMap.create(canvas, devicePixelRatio, 14, false); // throws a BirdokuloMapError without a GPU
map.set_view(13.405, 52.52, 12);
async function frame() {
  const wanted = map.requests(); // z, x, y of each tile to fetch
  for (let i = 0; i < wanted.length; i += 3) {
    const [z, x, y] = wanted.subarray(i, i + 3);
    fetch(`/tiles/${z}/${x}/${y}.bmt`).then(async (r) =>
      r.ok ? map.tile_loaded(z, x, y, new Uint8Array(await r.arrayBuffer())) : map.tile_missing(z, x, y));
  }
  map.render();
  requestAnimationFrame(frame);
}
requestAnimationFrame(frame);
```

That is the whole loop; input, attribution (`sources()`), themes and the rest are methods of `WebMap` as declared in
the `.d.ts`. The SDK (`packages/ts/src/map.ts`) adds gestures, fetching with a cache and an archive reader on top of
exactly these calls – read it as the reference host. `abi_version()` exists since 0.2.1 (ABI 1.2). The example was
written against the 0.2.1 `.d.ts`, not run as it stands (OPEN); the Solid example's `?bench` page
(`examples/solid/src/bench.ts`) is a host that uses the module directly and runs. Several maps share one device with
`WebContext` – `await WebContext.create()` (WebGPU) or `await WebContext.create_webgl()` (WebGL 2, since 0.2.3), then
`WebMap.create_in(context, canvas, devicePixelRatio, 14)` per map (see "Several maps on one device").

### Size of the WASM module

Measured 2026-12-18 on the code of 0.3.1 (`packages/ts/scripts/build-wasm.sh`: profile `wasm` – `opt-level = "s"`,
fat LTO, one codegen unit –, wasm-bindgen 0.2.130; compressed with `gzip -9` and `brotli -q 11`):

| Build | `.wasm` | gzip | brotli |
|---|---|---|---|
| before: 0.3.0's settings (function names kept, the full variable font) | 6,512,892 | 2,282,250 | 1,718,109 |
| without the function names (`--remove-name-section`) | 4,694,112 | 2,052,405 | 1,575,946 |
| … and `wasm-opt -Oz` (binaryen 132) on top | 4,378,443 | 2,099,359 | 1,616,830 |
| without the names, the label font stripped (**0.3.1**) | **3,417,452** | **1,263,739** | **969,959** |
| … and `opt-level = "z"` | 3,112,512 | 1,164,159 | 916,787 |

What 0.3.1 does: wasm-bindgen leaves out the name section (1.8 MB: the names of the functions, only for stack traces
in the browser's tools; `BIRDOKULO_WASM_NAMES=1` keeps them), and the embedded Noto Sans keeps only the tables the
engine reads (1.58 MB → 0.31 MB, `scripts/strip-font.py`; every glyph rasterised byte for byte as before). Together
−48 % raw, −45 % with gzip, −44 % with brotli. Not done: `wasm-opt -Oz` makes the module smaller but its compressed
size larger – what goes over the wire grows; `opt-level = "z"` saves another 9 % raw (8 % gzip) but trades speed
for it, which was not measured (OPEN – a choice for later).

**No separate 2D module:** of the rest, wgpu (core, HAL, naga – the WebGL 2 path translates WGSL to GLSL in the page)
is about 1.7 MB of code, the engine itself 0.29 MB, and the functions for shadows, terrain, buildings, outlines,
occlusion and add-ons about 31 KB by their names (plus parts of the two shaders, 30 KB of WGSL in all): a module
without 3D would save a few per cent, not enough for a second artifact and a cargo feature through the renderer.
A module for WebGPU only (without the WebGL 2 path) is not measured (OPEN).

## Ready-made tile sets

**Monthly, as a draft** (since 0.3.1; until then the project published no tile sets, decided 2026-12-13): the workflow
*Map data* (`.github/workflows/map-data.yml`) runs on the 4th of each month (and by hand) and builds a split map of
Germany (see "Split maps: base and 3D add-on") from Geofabrik's extract into a draft release that a maintainer
publishes – one a month; a run that finds the month's release builds nothing. The tiles are under the ODbL 1.0
([building the data](build-data.md#published-tile-sets)); labels carry the local names (no `--lang`). You can always
build the map yourself – [building the data](build-data.md) takes you through it.

- `de-YYYY-MM-base.bmap` – the 2D base: `build --buildings --water` with OpenStreetMap's water polygons (fetched in
  the job from osmdata.openstreetmap.de; no checksum published there, the job logs the file's date and size);
- `de-YYYY-MM-3d.bmap` – its 3D add-on: `build --addon-of … --terrain --buildings` with the BKG's DGM200 (fetched
  and checked against its `.md5`). The states' LoD2 models are not fetched in CI (OPEN: one download per state, each
  under the state's own terms), so the add-on of the workflow has terrain and OSM buildings on it.

Each archive is packed and split into numbered parts (GitHub takes no release asset of 2 GiB or more), with both
`meta.json` files (with `data_date`, the extract's own date) and `SHA256SUMS` of the archives and of each part,
attested like the software releases, in a draft release `map-YYYY-MM` that a maintainer publishes. To use it:

```sh
cat de-2027-01-base.bmap.part-* > de-2027-01-base.bmap   # the parts in order: 000, 001, …
cat de-2027-01-3d.bmap.part-* > de-2027-01-3d.bmap
sha256sum -c SHA256SUMS --ignore-missing                  # the archives and the parts
birdokulo-map-prep serve --archive de-2027-01-base.bmap   # or any static host with range requests
```

**OPEN:** the first run (publishing its draft is the maintainer's go), its time, memory and disk on a hosted runner
(16 GB of memory; disk after "Make room" OPEN; measured locally: see "Split maps for Germany"), and whether
GitHub releases are the right host for the archives every month or another host is needed.

## Headless drawing in CI

The job `snapshot` of `map.yml` draws six fixed views (2D and 3D – tilted and turned – in cigno, korvo and amtlich;
the 3D views of korvo and amtlich since 0.2.6) of a
synthetic town (`tests/fixtures/map/musterstadt.osm`, converted with osmium and prepared with
`birdokulo-map-prep build --buildings`) with the snapshot example on a Linux runner without a GPU: Mesa's lavapipe,
Vulkan on the CPU (`scripts/render-fixtures.sh`). `scripts/compare-images.py` compares them with
`tests/fixtures/map/reference/*.png`: a pixel differs when a channel differs by more than 24 of 255, a picture fails
when more than 0.5 % of its pixels differ; a picture of the differences goes into the artifact `map-snapshots`
beside the candidates.

**Reference pictures** come from that job, not from a developer's machine (Metal or a real GPU anti-aliases
differently): run *Map packages* by hand, take the pictures from the artifact `map-snapshots`, look at each, and
check them in under `tests/fixtures/map/reference/` with the Mesa version from the job's log. Do the same when a
change to the engine changes the pictures on purpose, or when the runner's Mesa changes them. The six references
were checked in for 0.3.0 (2026-12-17) from the runs of 9034325 and 8dbea67, whose pictures were byte for byte the
same: runner image `ubuntu-26.04` 20261129.15.1, `mesa-vulkan-drivers` 26.2.4-1ubuntu1~26.04.1, llvmpipe with LLVM
22.1.2. Since two runs drew the same bytes, the tolerance only has to absorb a new Mesa; whether 24/255 and 0.5 % suit
that is **OPEN** until the runner's Mesa changes. Locally the script draws the same views with the machine's GPU
(checked 2026-12-12 on Metal, the six views on 2026-12-16).

New in ABI 1.2 (0.2.1; see "Embedding"): `birdokulo_map_context_new`, `_context_free`, `_context_adapter`,
`birdokulo_map_new_in`, `_new_for_surface`, `_present`, `_rotate_tilt_around`, `_fling`, `_ease_to`,
`_fit_bounds_animated`, `_cancel_animation`, `_is_animating`, `_tick`, `_set_limits`, `_memory`, `_trim_memory`,
`_screenshot_png`, `_set_label_occlusion`; `birdokulo_map_stat` 8/9 (labels hidden by buildings or hills, ms placing
labels). The WASM module exports `abi_version()`, equal to `birdokulo_map_abi_version()` of the same release.

New in ABI 1.3 (0.2.2): `birdokulo_map_present_read` (see "Drawing into a surface"). The WASM module's `abi_version()`
says 1.3 as well; on the web a canvas is read back with `capture()` as before.

New in ABI 1.4 (0.2.3): `birdokulo_map_new_for_iosurfaces`, `_set_iosurfaces`, `_present_iosurface` (see "Drawing
into IOSurfaces"; on platforms other than iOS and macOS they exist and fail with error 3), and
`birdokulo_map_set_surface`: a surface map's surface taken away (handle NULL) and given again – the map keeps its
size, tiles and settings, `present` returns 1 in between (see "Flutter without a copy", Android). The WASM module's
`abi_version()` says 1.4; the web has nothing like them.

New in ABI 1.5 (0.2.6): `birdokulo_map_set_label_fade` and `_label_fade` – labels that fade in and out (see
"Labels"). The WASM module has them as `set_label_fade` and `label_fade`, and its `abi_version()` says 1.5; the
TypeScript SDK as `labelFade` and `setLabelFade`, the Flutter package as `MapEngine.setLabelFade`.

New in ABI 1.6 (0.3.1): `birdokulo_map_is_moving` – the camera moves by itself, not just labels fading (see
"Animated flights"); WASM `is_moving`, TypeScript `isMoving()`, Flutter `MapEngine.isMoving`. And
`birdokulo_map_android_window_from_surface` and `_android_release_window` – a `Surface`'s window from a host's own JNI
code (see "Android without the Flutter package"; on other platforms they return NULL); the web has nothing like them.
The WASM module's `abi_version()` says 1.6.

## Embedding

What a host needs beyond drawing one map into RGBA (0.2.1). Everything is in `birdokulo-map` and exposed 1:1: C ABI
(`birdokulo_map_*`), WASM (`WebMap`, `WebContext`, `WebCapture`), TypeScript (`BirdokuloMap`) and Flutter
(`MapEngine`, `MapContext`).

### Drawing into a surface

`birdokulo_map_new_for_surface(context, kind, handle, display, width, height, pixel_ratio, max_zoom)` makes a map that
draws straight into a surface the host owns – no read-back, no copy through the CPU. Draw with
`birdokulo_map_present(map)` (0 drawn, 1 the surface was busy or out of date and is configured again – draw again, −1
error); `birdokulo_map_resize` reconfigures the surface; `birdokulo_map_render` (RGBA) returns NULL for such a map,
`birdokulo_map_screenshot_png` works. With a context the map uses its device (the adapter must be able to present to
the surface); with NULL it gets a device of its own, picked for the surface. The handles must outlive the map.
Window ids are passed cast to a pointer.

| kind | platform | `handle` | `display` | tested (0.2.3; CI: *Map packages* on main, 2026-12-13) |
|---|---|---|---|---|
| 1 | iOS, macOS | `CAMetalLayer *` | NULL | passed locally (macOS host program, unit test; iOS simulator with its screenshot) and in CI (macOS runner, iOS 27.2 simulator: read back and screenshot) |
| 2 | macOS | `NSView *` (wgpu adds a Metal layer) | NULL | passed locally and in CI |
| 3 | iOS | `UIView *` | NULL | passed locally and in CI (simulator, read back and screenshot); no device yet (OPEN) |
| 4 | Android | `ANativeWindow *` (`ANativeWindow_fromSurface`) | NULL | passed in CI: x86_64 emulator, Vulkan by SwiftShader, read back and `screencap`; no device yet (OPEN) |
| 5 | Windows | `HWND` | `HINSTANCE` or NULL | passed in CI (Windows Server 2025, Direct3D 12 on WARP) |
| 6 | Linux | `wl_surface *` | `wl_display *` (required) | passed in CI with Vulkan (weston headless, lavapipe). With GL (llvmpipe) the frame draws but cannot be read back – wgpu's OpenGL backend cannot copy from a surface (`present_read` gives error 3), and Wayland has no copy of the window: skipped by design, not checked |
| 7 | Linux | Xlib `Window` | `Display *` | passed in CI (Xvfb; Vulkan by lavapipe, GL by llvmpipe), the window read back from the X server too – with GL only from there (`present_read` cannot copy from a GL surface) |
| 8 | Linux | XCB window id | `xcb_connection_t *` | passed in CI (Xvfb, lavapipe), the window read back from the X server too |
| 9 | Windows (XAML) | `ISwapChainPanelNative *` of a `SwapChainPanel` (DX12) | NULL | host program `windows/swapchainpanel.cpp` (system XAML in a XAML island) added in 0.2.3, built and run in CI – did not compile until 0.2.6 (see "Host programs without an SDK"), OPEN until its first passing run; WinUI 3's panel (Windows App SDK) not run (OPEN) |
| 10 | Windows | `IDCompositionVisual *` (DX12) | NULL | passed in CI (the runner's session has DirectComposition; where it has not, skipped with a warning) |

A kind the platform does not have fails with error 3 and a message. On Linux, wgpu picks Vulkan or GL (EGL) for the
surface by what the adapter offers. A surface map without a context gets a wgpu instance of its own that knows the
host's display (EGL needs it on Linux and Android) and honours wgpu's environment variables, so
`WGPU_BACKEND=gl` (or `vulkan`, `dx12`, `metal`) picks the backend – CI runs the Xlib and Wayland hosts with both.
The surface's format is 8-bit BGRA or RGBA where the surface offers one (since 0.2.2; Wayland and Android may list
10-bit or half-float formats first). The Flutter package binds the functions (`MapEngine.createForSurface`,
`present`, `presentRead`, `setSurface`); its `MapView` draws into IOSurfaces on iOS and macOS and into a
`SurfaceProducer`'s window on Android ("Flutter without a copy"), and RGBA into an image elsewhere.

**Busy frames:** `birdokulo_map_present` returns 1 when the surface gives no texture – out of date (it is configured
again), a timeout, or, on macOS, a window that is occluded or not on screen yet (wgpu skips those frames rather than
wait a second for the next drawable). Draw again when the window is visible; the macOS host waits for that before its
first frame.

**Reading a frame back (ABI 1.3):** `birdokulo_map_present_read(map, &width, &height)` draws and presents a frame like
`_present` and copies that frame from the surface's texture: RGBA, `width × height × 4` physical pixels, valid until
the next call. The first call configures the surface again so that it can be copied from (`COPY_SRC`; a surface whose
adapter cannot copy from it, or whose format is not 8-bit RGBA or BGRA, gives NULL with error 3 and the reason in
`birdokulo_map_error_text(NULL)`; a busy surface gives NULL with error 0 – draw again). It proves the engine drew into
the host's surface; that the compositor shows it is what a platform screenshot adds.

**Measured** (macOS, M1 Max, real tiles, Berlin Mitte z16, pitch 50°, 60 frames, ignored test
`v12::tests::surface_against_rgba`): at 2400 × 1600 the RGBA path (draw, read back, copy) took a median of 10.1–15.3 ms
per frame, the surface (draw, present, waiting until the GPU is done) 8.9–12.1 ms; without waiting the calling thread
spends 8.6–9.0 ms (the GPU works on in parallel). At 1200 × 800 both were about 5 ms (RGBA 4.8, surface 5.3): the
saving is the read-back, which grows with the pixels.

### Drawing into IOSurfaces

On iOS and macOS a host can hand the engine IOSurfaces instead of a layer or view (ABI 1.4): whatever takes an
IOSurface then shows the frame without a copy – Flutter's texture registry (a `CVPixelBuffer` backed by the
IOSurface), a `CALayer`'s `contents`, AVFoundation.

```c
IOSurfaceRef surfaces[3];   // same size, 8-bit BGRA (kCVPixelFormatType_32BGRA), e.g. from CVPixelBuffers made
                            // with kCVPixelBufferIOSurfacePropertiesKey and kCVPixelBufferMetalCompatibilityKey
BirdokuloMap *map = birdokulo_map_new_for_iosurfaces(NULL, (void *const *)surfaces, 3, 2.0, 14);
int32_t i = birdokulo_map_present_iosurface(map);   // the surface drawn into: show surfaces[i]
birdokulo_map_set_iosurfaces(map, (void *const *)bigger, 3, 2.0);   // a new size
```

- **Size and format:** the map takes the surfaces' size (physical pixels); all must have the same size and the
  pixel format `'BGRA'`, else NULL / −1 with error 3 and the reason in `birdokulo_map_error_text(NULL)`. 1 to 8
  surfaces; three let the engine draw while the compositor still shows the frame before.
- **Lifetime:** the library keeps references of its own to the surfaces (released when the map is freed or gets new
  ones), so the host may release its own at any time. It never locks them or touches their bytes on the CPU.
- **Synchronisation:** `birdokulo_map_present_iosurface` draws into the next surface in turn, **waits until the GPU
  is done** with it and returns its index; from then on the host may show it, on any queue or in any process. It
  touches no other surface, so the one shown before may still be read. `birdokulo_map_stat(map, 0)` is the time
  the call took (drawing and the wait).
- **Resizing:** give new surfaces with `birdokulo_map_set_iosurfaces` (it waits for the GPU before letting the old
  ones go). After `birdokulo_map_resize` alone, `_present_iosurface` refuses (−1, error 3) until the surfaces fit.
- The textures are made with Metal from the IOSurfaces (`newTextureWithDescriptor:iosurface:plane:`) and wrapped
  for wgpu (`create_texture_from_hal`) – in `crates/birdokulo-map-ffi/src/iosurface.rs`, the only place with `unsafe`.
  `birdokulo_map_render` returns NULL for such a map, `birdokulo_map_screenshot_png` works.

Checked by the unit test `iosurface::tests::draws_into_iosurfaces_in_turn` (each surface's first pixel read on the CPU)
and the macOS host (`examples/hosts/macos/run.sh`, `--kind iosurface`: three IOSurfaces, the one drawn shown as the
window layer's contents, its pixels read on the CPU and checked – passed locally on 2026-12-13, M1 Max).

**Measured** (M1 Max, real tiles, Berlin Mitte z16, pitch 50°, turning 1° a frame, 60 frames, ignored test
`iosurface::tests::iosurfaces_against_rgba`, three runs): at 1600 × 1200 drawing into an IOSurface until the GPU is done
took a median of 7.1–8.6 ms per frame, drawing offscreen and reading RGBA back 8.0–10.4 ms. The engine side saves
only the read-back; the large saving is in the host, which no longer copies the pixels (below).

### Flutter without a copy

On iOS and macOS the package is also a Flutter plugin (`packages/flutter/darwin/`, Swift; Swift Package Manager and
CocoaPods): asked for a texture of a size, it makes three IOSurface-backed, Metal-compatible `CVPixelBuffer`s in
8-bit BGRA, registers a `FlutterTexture` and hands the IOSurfaces' addresses to Dart; `MapView` makes the engine with
`MapEngine.createForIOSurfaces`, draws with `presentIOSurface` and tells the plugin which buffer is done, whose
`copyPixelBuffer` then gives Flutter that buffer (retained, not copied). A new size gets three new buffers; the old
ones are shown until the first frame in the new ones is done. `MapView(zeroCopy: false)` keeps the RGBA path; it is
also taken when the plugin is missing (tests, other embedders) or cannot make the buffers.

**Measured** in the demo (`packages/flutter/example`, macOS release build, M1 Max, window 800 × 600 at 2× = 1600 ×
1200 physical pixels, Berlin Mitte z16, pitch 50°, 60 frames turned by 1°, `BIRDOKULO_DEMO_FRAMES=60`, median of the
time from the start of a frame until it is handed to Flutter, two runs each):

| Path | Per frame | of which the engine |
|---|---|---|
| RGBA copied into a `ui.Image` (`BIRDOKULO_ZERO_COPY=0`) | 11.3–11.5 ms | 6.2–6.8 ms (draw, read back) |
| IOSurface as a `Texture` (default) | 5.2–5.7 ms | 5.1–6.0 ms (draw, GPU done) |

On the iOS simulator (iPhone Air, iOS 27.2, 1260 × 2736 physical pixels, debug build – Flutter builds no release
for the simulator –, same view and frames, two runs each) the texture path took 6.3–7.3 ms, the RGBA path
23.6–25.8 ms. The screenshot of the demo
(`RepaintBoundary.toImage`) shows the texture's frame, so the scripted demo works on both paths.

**Android (0.2.3):** the package's Kotlin side (`packages/flutter/android/`, plugin class `BirdokuloSdkPlugin`, the
same channel `birdokulo_sdk/texture`) makes a Flutter `SurfaceProducer` (`SurfaceLifecycle.resetInBackground`) of the
size asked for and turns its `Surface` into an `ANativeWindow`: `ANativeWindow_fromSurface` needs JNI, so the engine's
library exports two JNI functions on Android only (`crates/birdokulo-map-ffi/src/android.rs`, class
`org.birdokulo.sdk.BirdokuloNative`; public since 0.2.4, for hosts without the package too – "Android without the
Flutter package" below) and Kotlin loads the same library the build hook bundles.
`MapView` makes the engine with `MapEngine.createForSurface(4, window, …)`, draws with `present()` and shows the
producer's texture. A new size: `setSize`, and if the producer made a new surface, its window goes to the engine with
`setSurface` (ABI 1.4). When the producer takes its surface away (`onSurfaceCleanup`, the app in the background) the
engine lets it go (`setSurface(4, null)`) and draws nothing until `onSurfaceAvailable` gives a new window; each window
keeps a reference of its own until Dart hands it back after the engine has let it go, so the engine never draws into
a released window – frames presented between the producer's cleanup and Dart hearing of it go nowhere (Flutter asks
for rendering to stop synchronously in `onSurfaceCleanup`; across the platform channel it stops a moment later).
Without the plugin, without the JNI functions or when the window cannot be drawn into, `MapView` takes the RGBA path;
`zeroCopy: false` chooses it. It is **proved only in CI** (no Android SDK on the development machine): the job
*android / flutter SurfaceProducer* in `map-hosts.yml` builds the example for x86_64 with
`BIRDOKULO_DEMO_CHECK=surface`, runs it on the emulator (SwiftShader), waits for `birdokulo-demo: drawn PASS` (tiles
drawn into the surface, not into RGBA), checks a `screencap`, sends the app to the background with a trim of its
memory and back, and waits for `resumed PASS` (`packages/flutter/example/scripts/run-android-emulator.sh`). On a
device: OPEN; measurements as on iOS: OPEN.

### Host programs without an SDK

`examples/hosts/` (AGPL) holds a small program per platform that does what an embedding host does: make a window or
view, `birdokulo_map_new_for_surface`, feed tiles from an archive through `birdokulo_archive_*`, draw until nothing is
left to load, read the frame back with `birdokulo_map_present_read` and check it is not blank (enough pixels away from
the theme's background, at least 16 colours; `common/host.c`, plain C99). The archive is the synthetic town of
`tests/fixtures/map/musterstadt.osm`, prepared and packed by `examples/hosts/build-archive.sh` (needs osmium; about
6 KB). The workflow *Map engine, hosts* (`map-hosts.yml`, called by `map.yml`) runs them on hosted runners without a
GPU.

| Platform | Program | Run | Platform check besides the read-back |
|---|---|---|---|
| macOS | `macos/host.m` (Objective-C, AppKit): `--kind nsview`, `metal-layer` or `iosurface` (ABI 1.4) | `macos/run.sh <archive>` – passed locally on 2026-12-13 (M1 Max, all three kinds; also `host <de-2d.bmap> 13.405 52.52 15`, the 7.6 GB base map of Germany read by byte ranges) and in CI (nsview, metal-layer) | `iosurface`: the IOSurface's pixels read on the CPU; otherwise – (a screen capture needs the user's permission) |
| iOS | `ios/main.m` (UIKit app without an Xcode project; scene life cycle) | `ios/run-simulator.sh <archive>` – boots a simulator headless, installs, launches per kind; passed locally on 2026-12-13 (iOS 27.2 simulator, both kinds) | `simctl io screenshot`, checked by `check-image.py` |
| Linux | `linux/host.c`: `--kind xlib`, `xcb` or `wayland` (xdg-shell) | `linux/run.sh <archive> <out> [kinds]` – starts Xvfb and a headless weston if there is no display | X11: the window's content from the X server (`XGetImage`, `xcb_get_image`) |
| Windows | `windows/host.c` (HWND), `windows/composition.cpp` (DirectComposition; C++ for `dcomp.h`), `windows/swapchainpanel.cpp` (a XAML `SwapChainPanel` in a XAML island; C++/WinRT with headers made by the Windows SDK's `cppwinrt.exe`, no NuGet, no app package) | `windows/run.cmd <archive> <out> ["hwnd composition swapchainpanel"]` (MSVC; after `cargo build --release -p birdokulo-map-ffi`) | `PrintWindow`, logged for information only (a flip-model swap chain may not show in it without a desktop compositor) |
| Android | `android/main.c` (NativeActivity, no Java), `AndroidManifest.xml` | `android/build-apk.sh <archive> <out> [abi]` (aapt2, no Gradle), `android/run-emulator.sh <apk> <out>` | `adb exec-out screencap`, checked by `check-image.py` |

Not run locally (no machine for it here): Linux, Windows and Android. All of them passed in CI on 2026-12-13 (*Map
packages* on main, run 49154055361; Wayland with GL skipped by design). The SwapChainPanel host (0.2.3) has not run
yet: its CI step reports without failing until it has passed once, and exits with 77 (skipped, with a warning) where
the session cannot host XAML – OPEN until then. Up to 0.2.5 it did not compile (CI on 2026-12-16: `'WindowsXamlManager':
is not a member of 'winrt::Windows::UI::Xaml::Hosting'`): `cppwinrt -in sdk` projects only the UAP platform's
contracts, and the XAML island's classes are in `Windows.UI.Xaml.Hosting.HostingContract`, a desktop extension
contract. Since 0.2.6 `run.cmd` projects the SDK's `UnionMetadata\<version>\Windows.winmd` (every contract; `sdk+`
where it is missing) – OPEN until the next CI run. It covers the system XAML panel (`Windows.UI.Xaml`, as UWP apps
use); WinUI 3's (`Microsoft.UI.Xaml`, Windows App SDK) needs the SDK's NuGet packages and runtime and is not run
(OPEN).

### Android without the Flutter package

A host that uses only the C ABI draws into an `ANativeWindow` (kind 4). Where the host owns the window in native code
– a `NativeActivity`, as `examples/hosts/android/` – it passes that window; nothing else is needed (proved in CI,
above). Where the window comes from Java or Kotlin as an `android.view.Surface` – a `SurfaceView`'s holder, a
`TextureView`'s `SurfaceTexture`, a `SurfaceProducer` – something must call the NDK's `ANativeWindow_fromSurface`,
which takes a `JNIEnv`. Three ways, all without `birdokulo_sdk` (since 0.2.4; the third since 0.3.1):

1. **The library's own JNI functions.** Every Android library of the release (`birdokulo_map_ffi-android-*.so`,
   put into `jniLibs/<abi>/libbirdokulo_map_ffi.so`) exports two JNI functions for a class
   `org.birdokulo.sdk.BirdokuloNative`. A host declares that class itself – the JVM binds the functions by its
   name – and loads the library:

   ```kotlin
   package org.birdokulo.sdk

   object BirdokuloNative {
       init { System.loadLibrary("birdokulo_map_ffi") }
       /** The Surface's ANativeWindow with a reference of its own; 0 if there is none. */
       @JvmStatic external fun windowFromSurface(surface: android.view.Surface): Long
       /** Gives back the reference windowFromSurface took; 0 is ignored. */
       @JvmStatic external fun releaseWindow(window: Long)
   }
   ```

   The `Long` is the `ANativeWindow *` to pass as `handle` to `birdokulo_map_new_for_surface(4, …)` or
   `birdokulo_map_set_surface(map, 4, …)` – through the host's own binding of the C ABI (JNA, a JNI layer of its
   own, or Dart FFI as the package does). These two functions, their class name and signatures are public and follow
   the C ABI's version ([stability](stability.md)); they are the ones the Flutter package uses
   (`packages/flutter/android/`), so the CI job *android / flutter SurfaceProducer* exercises them. Do not declare the
   class twice: with `birdokulo_sdk` in the same app, use the package's.
2. **A JNI function of the host's own** in C: `ANativeWindow *w = ANativeWindow_fromSurface(env, surface);` (header
   `<android/native_window_jni.h>`, link `-landroid`), later `ANativeWindow_release(w)`.
3. **The library's plain C functions** (ABI 1.6, since 0.3.1) – the same as the JNI functions of way 1, but without a
   fixed class name: `birdokulo_map_android_window_from_surface(env, surface)` takes the calling thread's `JNIEnv *`
   and a JNI reference (`jobject`) to the `Surface` and returns the `ANativeWindow *` with a reference of its own
   (NULL if there is none); `birdokulo_map_android_release_window(window)` gives it back. A host calls them from JNI
   code of its own with any class name, or through FFI where it holds a `JNIEnv` (Dart's `package:jni`, for
   instance), and needs neither the NDK's headers nor `-landroid`. On other platforms they exist (the header is the
   same everywhere), return NULL and do nothing. Checked: they compile for `aarch64-linux-android` and refuse null
   arguments (unit test); a host that calls them on a device: OPEN.

Either way the window's lifetime is the host's: when the surface goes (`surfaceDestroyed`, `onSurfaceCleanup`) call
`birdokulo_map_set_surface(map, 4, NULL, NULL)` first – the map lets the window go once the GPU is done with it –,
then release the window; when a new surface comes, pass its window with `birdokulo_map_set_surface` (ABI 1.4). A host
of this kind built with a `SurfaceView` outside Flutter has not been run (OPEN; the functions are the package's,
checked in CI on the emulator).

### Several maps on one device

`birdokulo_map_context_new()` creates adapter, device and queue once; `birdokulo_map_new_in(context, …)` and
`_new_for_surface(context, …)` make maps on it. Maps keep the device alive, so the context may be freed before
them. A lost device is reported to every map of the context. Since 0.2.3 the maps of a context share the shadow map
(4096² depth, 64 MB; every frame draws it anew before reading it, and maps on one queue draw one after the other);
each map still has its own pipelines, glyph atlas (16 MB on the GPU and a CPU copy), multisampled attachments and
tile cache (sharing pipelines and the glyph atlas is OPEN). `birdokulo_map_memory` does not count the shared shadow
map in a context's maps.

**On the web**, `WebContext.create()` gives one WebGPU device to every map made with `WebMap.create_in`, and
`WebContext.create_webgl()` (0.2.3) one WebGL 2 context. A WebGL 2 context belongs to one canvas, its resources
cannot be used in another, and browsers keep only about 16 alive (Chromium: "Too many active WebGL contexts. Oldest
context will be lost."). So a WebGL 2 `WebContext` draws into a hidden `OffscreenCanvas` of its own: a map sizes it
to itself, draws its frame there and copies it at once into its own canvas, which gets a `2d` context instead of a
WebGL one (`drawImage`). `set_copy_mode("bitmap")` hands the frame over instead (`transferToImageBitmap` into a
`bitmaprenderer` context): less memory, slower with many maps (measured below). N maps then use one GL context, one
device and one shadow map. Maps of different sizes resize the hidden canvas between them (OPEN: what that costs –
measured only with maps of one size). In TypeScript the option `shareDevice` does this: one WebGPU device, or –
where the browser has no WebGPU, or with `forceWebgl` – one WebGL 2 context.

**Context loss:** wgpu does not notice a lost WebGL 2 context (the calls on it then do nothing), so the binding
listens for `webglcontextlost` – on the hidden canvas of a shared context, on the map's canvas otherwise – and the
map reports `device-lost` from then on (`error()`, `render()` throws; `WebContext.error()` too). The context is not
restored: make new maps (in a new `WebContext`). The SDK draws a frame on the event, so an idle map sends its `error`
event at once, and makes a new shared context for maps created after the loss. `WebContext.canvas()` gives the
hidden canvas (to watch it, or to test with `WEBGL_lose_context`). Checked in the browser pane: a lost shared
context stopped all four maps of the page with `device-lost`, a map made afterwards drew in a new context; 17 more
WebGL contexts on the page evicted the shared one (the oldest) the same way.

**Measured** natively (M1 Max, 1200 × 800 at ratio 2, ignored test `v12::tests::further_map_cost`, each mode in its
own process, six further maps): on devices of their own a map took a median of 34.5–35.6 ms to create and draw its
first frame, in one context 27.0–27.6 ms; resident memory grew by 37.5 and 37.3–37.4 MB per map – the device is
cheap on Metal, the per-map resources (64 MB shadow map, 16 MB glyph atlas, multisampled attachments, by
`birdokulo_map_memory` 4) are not. With the shared shadow map (0.2.3; the machine busier, load from other jobs) one
context grew by 41.5–41.6 MB per map, devices of their own by 41.7 MB: the process's resident size does not show the
shadow map on Metal, the browser's GPU process does (below).

On the web: the Solid example's `?bench&maps=N` (`examples/solid/src/bench.ts`, the WASM module used directly) makes N
maps in a grid of the browser pane of the desktop app (800 × 600 CSS pixels at ratio 2; M1 Max; Berlin at zoom 15.5,
tilted 45°, theme cigno with shadows), loads their tiles, draws 60–120 page frames back to back (each map turned a
degree each) and waits for the GPU at the end by reading one frame back. *Page frame*: time for one frame of every
map; *GPU process*: growth of the footprint of the browser's GPU process (`footprint`, settled, against an empty page
of about 280 MB; the GPU process is shared by the whole app, so ±50 MB); *fixed*: the maps' `memory()` (attachments,
atlas, shadow map where it is their own). 2026-12-13:

| Maps | Mode | Create a map (median) | Page frame | GPU process | Fixed (engine) |
|---|---|---|---|---|---|
| 4 (511 × 383) | WebGPU, own devices | 30 ms | 7.4 ms | – | 480 MB |
| 4 | WebGPU, shared | 18 ms | 6.8 ms | – | 224 MB |
| 4 | WebGL 2, own contexts | 120 ms | 7.7 ms | – | 480 MB |
| 4 | WebGL 2, shared, `draw` | 77–150 ms | 8.8–9.0 ms | – | 224 MB |
| 4 | WebGL 2, shared, `bitmap` | 81–115 ms | 8.8–9.0 ms | – | 224 MB |
| 20 (203 × 191) | WebGPU, own devices | 33–69 ms | 15.1–15.5 ms | +2 250 MB | 2 019 MB |
| 20 | WebGPU, shared | 19–21 ms | 14.7–15.5 ms | +770 MB | 739 MB |
| 20 | WebGL 2, own contexts | 114–132 ms | 13.7–16.1 ms, **4 maps lost** | +2 220 MB | 2 019 MB |
| 20 | WebGL 2, shared, `draw` | 86–123 ms | 20.7–21.2 ms | +1 110 MB | 739 MB |
| 20 | WebGL 2, shared, `bitmap` | 99–104 ms | 36.8–37.0 ms | +840 MB | 739 MB |

With 20 maps on contexts of their own the browser drops the oldest four (their frames are not drawn, so that page
frame is cheaper); shared, all 20 draw, at about half the GPU memory, and a map costs about 1.05 ms of a page frame
instead of 0.7–0.8 ms (the copy, and no overlap between maps on one context). `drawImage` beat handing over an
`ImageBitmap` by 16 ms per page frame at 20 maps (the hidden canvas needs a new drawing buffer after every
`transferToImageBitmap`) and tied at 4, so it is the default. Creating a WebGL 2 map stays slow shared (its own
pipelines are compiled for each map; sharing them is OPEN). Through the SDK (`?maps=20&share&gl`, the Grid page,
every map turned each frame) the 20 maps drew at a median of 32 ms per page frame, their `render()` calls taking
16.7 ms together. Removing maps frees their resources: freeing 19 of 20 shared WebGL maps dropped the GPU process by
490 MB within a second, losing the context by the rest (to the empty page's level).

### Gestures without an SDK

The SDKs' gestures are engine calls; a host without an SDK makes the same calls (logical pixels, degrees):

- **Drag:** `pan(dx, dy)` with the pointer's movement since the last event – the ground under the pointer follows it.
- **Wheel and pinch:** `zoom_around(delta, x, y)`; the point under (x, y) stays. A pinch from distance d₀ to d:
  `delta = log₂(d / d₀)` around the midpoint; the SDKs take a wheel's `delta = −Δy / 300`, a double tap `+1`.
- **Twist and tilt:** `rotate_tilt(Δbearing, Δpitch)` turns around the centre, `rotate_tilt_around(Δbearing,
  Δpitch, x, y)` around a point, which stays where it is. Two fingers turning by Δα radians: `Δbearing = −Δα · 180/π`;
  two fingers moving up together by Δy₁, Δy₂: `Δpitch = −(Δy₁ + Δy₂) / 4`; a mouse drag with the secondary button:
  `rotate_tilt(0.3 · Δx, −0.3 · Δy)`.
- **Inertia:** `fling(vx, vy)` with the pointer's velocity when it was lifted (px/s; the TypeScript SDK measures it
  over the last 100 ms). The velocity decays as v(t) = v₀ · e^(−t/τ) with τ = 250 ms, so the map moves on by
  v₀ · τ · (1 − e^(−t/τ)) – at most v₀ · τ (a release at 1000 px/s glides 250 px) – and stops below 8 px/s.
  The SDKs leave it off by default (TypeScript and Flutter option `inertia`).

### Animated flights

`ease_to(lon, lat, zoom, pitch, bearing, duration_ms)` and `fit_bounds_animated(west, south, east, north, padding,
duration_ms)` move the camera over time (`duration_ms` 0: at once; negative: from the distance). The progress t (0 to
1) is eased in and out, `k = 4t³` for t < ½, else `1 − (2 − 2t)³ / 2`; pitch goes linearly in k, bearing the shorter
way round. A move of more than 1.5 viewport sizes (at the lower of the two zooms) flies along van Wijk and Nuij's
arc ("Smooth and efficient zooming and panning", 2003; ρ = 1.42): it zooms out and in again so that the view moves at
a steady perceived speed; its automatic duration is 1000 · S / 1.2 ms (S the arc's length), at most 4 s; an eased
move takes 500 ms. Any direct move of the camera (`set_view`, `pan`, `zoom_around`, `set_orientation`,
`fit_bounds` …) and `cancel_animation` stop it; `is_animating` says whether one runs – or labels fade (see "Labels"),
so a host that draws on demand keeps drawing –, and the view revision grows with every step.

**Whether the camera stands still** (since 0.3.1, C ABI 1.6): `is_moving` is true while a flight or a fling moves
the camera, and false while only labels fade – the signal for a host that waits for the camera to stop (to load data
for the view, say) without waiting for the fade. Direct moves take effect at once: a host knows its own gestures, and
the view revision counts every move. C ABI `birdokulo_map_is_moving`, WASM `is_moving`, TypeScript `isMoving()`,
Flutter `MapEngine.isMoving`.

Natively each frame (`render`, `present`) advances animations by the monotonic clock; on the web by the page's clock
(`Date.now()`); `needs_redraw` stays true while one runs. A host with a clock of its own (a game loop, a test) calls
`tick(dt_ms)` instead – from then on frames no longer advance animations by themselves.

### Memory

`set_limits(cache_tiles, cache_mb, max_tiles)`: tiles kept in the cache (default 400, at least 16), megabytes the
loaded tiles may take (default: no limit; the least recently drawn go first), tiles drawn at once (default 160,
16–1024). 0 keeps a default. `birdokulo_map_memory(map, what)`: 0 tiles loaded, 1 known empty, 2 being fetched, 3
bytes of the loaded tiles, 4 bytes of the fixed part (attachments, shadow map, glyph atlas, buffers), 5–7 the
limits in effect, 8 the library's buffers for the host – estimates from buffer sizes, not what the driver reserves.
`trim_memory(level)` gives memory back on the platform's warning: 1 drops the tiles the last frame did not draw, 2
every tile (fetched again when needed) and the host buffers; it returns the bytes freed.

### Screenshots

`birdokulo_map_screenshot_png(map, &len)` draws the current view again into a texture of its own, reads it back and
encodes a PNG (RGBA, 8 bit, Sub filter, zlib by `kernoid-codec`) in the engine – also for surface maps. On the web
`map.capture()` starts the read-back and `await capture.png()` gives the bytes (WebGL 2 is polled every few
milliseconds); TypeScript `screenshot()` returns a `Blob`, Flutter `screenshotPng()` the bytes.

## View: projection, fit, zoom range, 2D

- **Projection:** `Map::project(&[lon, lat, …])` → `[x, y, …]` in logical pixels from the top left, at the ground's
  height where the loaded tiles have terrain (times the exaggeration), NaN for a point behind the camera;
  `Map::unproject` the way back onto the ground (NaN above the horizon). Many points per call, so a host can place a
  few hundred markers, a route or a popup of its own without a round trip per point. C ABI
  `birdokulo_map_project(map, lon_lat, n, out)` (`out` may be the input; `birdokulo_map_points(map, n)` lends a
  buffer), wasm `project(Float64Array)`, TypeScript `map.project([...])`, Flutter `engine.project([(lon, lat)])` and
  `MapViewState.project` (Offsets).
- **When to project again:** `Map::view_revision()` grows with every change of the view – centre, zoom, pitch,
  bearing, size, 2D, terrain, and the ground's height under the centre as terrain tiles arrive. TypeScript: the
  `viewchange` event (and `onViewChange`) after a frame that shows another view; Flutter: `onViewChange` and the
  `viewChanges` stream of `MapViewState`.
- **Fit a box:** `Map::fit_bounds(west, south, east, north, padding)` centres the box and picks the largest zoom at
  which its corners lie inside the view less `padding` – at the current pitch and bearing, so a tilted, turned map
  fits too; returns the zoom (within the zoom range).
- **Zoom range:** `Map::set_zoom_range(min, max)` within 0 to 22 (default 2 to 19, as before 0.2); the camera never
  leaves it. Above 19 the z14 tiles are overzoomed further – not measured (OPEN).
- **2D:** `Map::set_2d(true)` – footprints, flat terrain, straight down with north up, `set_orientation` ignored;
  `false` frees the camera and restores 3D. The SDKs leave out the turning and tilting gestures and (Flutter) the
  compass buttons in 2D. Hosts that only want flat buildings keep `set_footprints`.

## When the GPU cannot draw

The engine needs WebGPU or WebGL 2 in a browser and Metal, Vulkan, DX12 or GL natively, with at least the limits of
WebGL 2 (`required_limits`). Where that is missing it does not fall back to something slower; it says why, as a
value:

| Kind | Code | Meaning | What a host should do |
|---|---|---|---|
| `no-adapter` | 1 | no GPU adapter (or WebGPU and WebGL 2 both unavailable) | show something else |
| `limits` | 2 | the adapter offers less than needed; the message names the limit | show something else |
| `device` | 3 | the adapter would not create a device | show something else |
| `device-lost` | 4 | the device was lost while the map ran (driver reset, GPU process crash) | create the map again, or show something else |
| `frame` | 5 | a frame could not be drawn or read back | nothing: the next frame tries again |

Rust `MapError` (`code()`, `kind()`, `is_permanent()`), C ABI codes (above), wasm a JavaScript `Error` named
`BirdokuloMapError` with `kind`, `code`, `permanent`; TypeScript `MapError` (`create` throws it; the `error` event
and `onError` for a lost device); Flutter `MapError` (`MapEngine.create` throws it; `MapView.onError` for both,
instead of a status line – tile errors go to `onTileError`).

**Fallback:** a permanent error means this device will not draw the map. Show what fits the app: raster tiles or a
static image drawn by the server (`serve --raster`, "Raster images" below), a list of the places, or a link to
another map.

**Software rasterisers (0.2.3, C ABI 1.4):** a machine without a usable GPU may still have a software rasteriser –
Mesa's lavapipe (Vulkan) or llvmpipe (GL) on Linux, WARP on Windows, SwiftShader or llvmpipe behind WebGL 2 in a
browser without GPU access. The map draws there, correctly but slowly (a full frame takes tens of milliseconds or
more; OPEN: measured per device). The engine does not decide for the host; it says what it draws on and lets the host
ask for software:

- `birdokulo_map_adapter_type(map)` and `birdokulo_map_context_adapter_type(context)`: 0 other or unknown,
  1 integrated GPU, 2 discrete GPU, 3 virtual GPU, **4 CPU** (a software rasteriser); WASM `WebMap.adapterType()`,
  Flutter `MapEngine.adapterType`. A host that sees 4 may switch to server-drawn raster tiles (a raster layer of
  `/raster/{z}/{x}/{y}.png`, "Host layers") or keep the vector map with fewer frames.
- `birdokulo_map_context_new_software()`: a context on wgpu's fallback adapter (`force_fallback_adapter`) even where a
  GPU is there – for a host that prefers software to a GPU it distrusts (a blocklisted driver) or for tests. Maps are
  made in it with `birdokulo_map_new_in` or `_new_for_surface` (the surface must be one the fallback adapter can
  present to). NULL with code 1 where there is no fallback adapter – on Apple platforms always ("metal had no
  fallback adapters").
- Without a GPU adapter wgpu still picks a software rasteriser on its own where it is the only device (lavapipe on a
  Linux machine without a GPU), as before: `adapter_type` then says 4.

Not in the engine: an automatic switch to raster tiles or to the fallback adapter (the host knows whether a slow map
or a server's tiles suit it), and a software context on the web (a browser chooses its adapter itself). Checked on
macOS (Metal: no fallback adapter, the test is skipped); the fallback path on Linux and Windows is proven only by CI
(`cargo test` of `birdokulo-map-ffi` on the Linux runner, which has no GPU; which skips without Mesa;
since 0.3.0 the lavapipe job of `map.yml` runs it with `BIRDOKULO_REQUIRE_SOFTWARE=1`, where it must find the software
adapter – passed on its first run, 2026-12-17, on 8dbea67).

## Attribution and meta.json

Every source has a stable id, a licence (SPDX id where there is one) and a link (`format::SOURCE_INFO`,
`format::OPENSTREETMAP`):

| Id | Licence | Source |
|---|---|---|
| `osm` | `ODbL-1.0` | © OpenStreetMap contributors – always |
| `osm-water-polygons` | `ODbL-1.0` | © OpenStreetMap contributors – the sea from osmdata.openstreetmap.de's water polygons (`--water`, 0.2.2) |
| `lod2-<state>` (`by`, `bw`, `be`, `bb`, `hb`, `hh`, `he`, `mv`, `ni`, `nw`, `rp`, `sl`, `sn`, `st`, `sh`, `th`) | `CC-BY-4.0`, `DL-DE-BY-2.0` or `DL-DE-ZERO-2.0` per state (Hessen: empty, OPEN) | the state's LoD2 buildings |
| `terrain-bkg-dgm200` | `DL-DE-BY-2.0` | © GeoBasis-DE / BKG, DGM200 |

`Map::sources()` lists what the last frame showed, OpenStreetMap first – C ABI `birdokulo_map_sources(map)` (lines
`id\tlicence\turl\ttext`), wasm `sources()` (objects), TypeScript `map.sources()` (`Source[]`), Flutter
`engine.sources` and `MapView.sources` (`MapSource`). Show each `text`, linked to its `url`. The text form
(`attribution()`) stays.

`birdokulo-map-prep build` writes, since 0.2, `"data_date"` – the OSM extract's replication timestamp from its
header, ISO 8601 in UTC, `null` if the extract has none – and `"sources"` as objects `{id, licence, url, text}`
(before 0.2: texts, no longer read – prepare such a tile set again). The engine reads them with `set_meta`: `TileSetMeta::data_date`,
C ABI `birdokulo_map_meta_text(map, 0|1)` (date; source lines), wasm `data_date()`, `meta_sources()`, TypeScript
`dataDate()`, `metaSources()`, Flutter `dataDate`, `metaSources`.

Since 0.3.1 it also writes how the set was built: `"generator"` (`{"name": "birdokulo-map-prep", "version": …}`),
`"built"` (UTC) and `"args"` – every option of `build` as it applied, defaults included, paths as their last component
only ([building the data](build-data.md#what-a-build-records)). They come after the top-level `"version"` (the tile
format); the engine does not read them.

## Content Security Policy (web)

The TypeScript SDK runs under a strict policy without inline scripts or styles and without `unsafe-eval`. It needs:

```
script-src 'self' 'wasm-unsafe-eval'; connect-src 'self' <tile server>
```

`'wasm-unsafe-eval'` lets the browser compile the WebAssembly core (without it: `CompileError … violates the following
Content Security policy directive`, checked 2026-12-12); `connect-src` covers fetching the core (it lies beside
the package's JavaScript) and the tiles or archive. Nothing else: no workers, no inline styles (the canvas is sized
through the CSSOM, which a policy does not restrict), no fonts or images from elsewhere. `packages/ts/examples/csp`
serves a page with `default-src 'none'` plus the above and reports whether anything was blocked; CI opens it in
headless Chrome.

## Tile format (`.bmt`, version 8)

Tiles are `z/x/y` in Web Mercator (XYZ, y down), zoom 0 to 14; above 14 the client overzooms the z14 tiles. A tile
holds what the GPU draws, already prepared: the client copies byte ranges into buffers without touching a vertex.

All numbers little-endian; every section starts on a 4-byte boundary.

| Offset | Size | Field |
|---|---|---|
| 0 | 4 | magic `BMT1` (`FGT1` before 2026-12-12, no longer read) |
| 4 | 2 | version (`8`) |
| 6 | 1 | z |
| 7 | 1 | bytes per index: 2 (`u16`, when all three vertex counts are ≤ 65 536) or 4 (`u32`) |
| 8 | 4 | x |
| 12 | 4 | y |
| 16 | 4 | flags: sources the tile's content needs named (bits 0–15: LoD2 of the states, bit 16: terrain; `SOURCES`) |
| 20 | 4 × 9 | counts: fill vertices, fill indices, line vertices, line indices, building vertices, building indices, labels, line labels, terrain samples per side (0 or 17) |
| 56 | … | the sections in that order, each padded to 4 |

Clients put the version from `meta.json` into tile URLs (`?v=8`), so a browser cache never hands them tiles of an
older format.

**Format versions:** an engine reads only the format it writes (`format::VERSION`, `format::reads_version`); after a
format change, tile sets are prepared again ([stability](stability.md): no backward compatibility before 1.0). Any
other version is refused with the one read named – `tile format version 9 is not supported (this engine reads 8)` –
and so is an archive whose tiles are of another version.

**Line classes added in 0.2.1 (format stays 8):** an engine of 0.2.1 or later accepts any line class of the line
range 16–47 in a line vertex (`format::is_line_class`) and draws one it has no style for not at all (its style slot
is empty), instead of refusing the tile. The preparation writes such classes only when asked
(`build --utilities`, `--overlay`, see "Utility lines and overlays"): 31 `power_line`, 32 `power_minor_line`,
33 `pipeline`, 34 `parcel`, 35 `overlay` (`format::ADDED_LINE_CLASSES`; not variants of `Class` yet). An engine of
0.2.0 refuses tiles with them (`tile has an unknown class 31`), so serve such a set only to engines of 0.2.1 or later
– under a path of its own, see "Serving several formats". Everything else 0.2.1 adds (the sea, road numbers,
context extracts) uses classes 0.2.0 knows.
Formats before 8 (1: no buildings, 36-byte header; 2: 12-byte building vertices with normals; 3: a class byte instead
of colours, no line labels; 4: 48-byte header, no line labels; 5: 52-byte header, no terrain; 6: no building colours
from the data; 7: other fill classes) are refused.

**Compression:** every tile is stored zlib-compressed (`format::compress`, by `kernoid-codec`);
`format::decompress` takes compressed or raw tiles (raw ones start with `BMT1`, which is never a zlib header) and
refuses more than 64 MiB of output (`MAX_TILE_LEN`), so a hostile tile cannot exhaust memory. The renderer's
`tile_loaded` decompresses before parsing; hosts pass the bytes as fetched.

- **Coordinates** are tile-local, `0..4096` (`EXTENT`), `i16`, so geometry may reach outside the tile (lines carry a
  buffer of 192 units so joins at the edge are right; the client clips each tile to its square with a scissor).
- **Fill vertex** (8 bytes): `x: i16, y: i16, class: u16, reserved: u16`. Fills are triangulated (by cutting off ears, as earcut does).
- **Line vertex** (8 bytes): `x: i16, y: i16, ex: i8, ey: i8, class: u8, reserved: u8`. Every point of a line is
  stored twice, with the extrusion vector (miter, clamped to 2, × 63) pointing to either side; the vertex shader
  moves it by half the line width in **pixels**, so widths stay constant while zooming. Two triangles per segment.
- **Building vertex** (8 bytes): `x: i16, y: i16, height: u16` (decimetres above the ground), `class: u8` (the
  building's use, 8–15, see Class), `colour: u8` – 0 = none, 2–217 a 6×6×6 RGB cube, 218–253 36 greys
  (`format::palette_index` picks the nearest of both for `building:colour`), others refused. Walls and roof have
  one colour, the style's for the class; the shader mixes a data colour in by the theme's `buildings.data_colours`
  (default 0 since format 7: one colour per use reads calmer than mapped roof colours);
  `Map::set_data_colours(0..1)` overrides it until the next theme. Vertices are shared by the faces that
  meet in them (an extruded footprint of n points has 2n vertices: the top ones carry the roof too); the fragment
  shader takes each face's normal from the screen-space derivatives of the position, turns it towards the camera,
  and draws faces that look up (normal z > 0.35) in the roof colour. Version 2 stored a normal per
  vertex and so needed separate vertices per face: about 2.9× the bytes. Only in z14 tiles (the highest level,
  overzoomed above it); a building lies wholly in the tile of its centre, not clipped.
- **Label** (12 bytes + name, padded to 4): `x: i16, y: i16, class: u8, name length: u8, icon: u8, min zoom: u8,
  rank: u32`, then the UTF-8 name (at most 255 bytes, cut at a character boundary). `min zoom` is in tenths of a
  zoom level (0: from the tile's own level on); `rank` is the population for places, else larger first within a
  class. Icons: 0 none, 1 railway station, 2 subway/light rail station or halt, 3 bus or tram stop, 4 school, 5
  hospital, 6 pharmacy, 7 town hall, 8 church (christian place of worship), 9 other place of worship, 10 museum,
  11 park, 12 food and drink (restaurant, fast food, pub, bar, beer garden), 13 café, 14 shop (supermarket,
  department store, mall), 15 hotel (hostel, guest house), 16 culture (theatre, cinema, concert hall, arts centre,
  library, gallery), 17 sight (attraction, viewpoint, zoo, castle, monument), 18 university or college, 19 sport
  (sports centre, stadium, swimming pool), 20 police (format 8); the client draws them itself.
- **Line label** (8 bytes + points + name, padded to 4): `class: u8, name length: u8, min zoom: u8, rank: u8,
  point count: u16, reserved: u16`, then `point count` × (`x: i16, y: i16`), then the UTF-8 name. The line is
  clipped to the tile plus a buffer of 1024 units (`LINE_LABEL_BUFFER`), so a name may run past the tile's edge;
  the client places a name only where its middle lies inside the tile. At most 4096 points.
- **Terrain grid** (`TerrainGrid`; 4 + 580 bytes): `base: i32` (decimetres), then 17 × 17 `u16` decimetres above
  it, row by row (row 0 at `y = 0`); sample `(i, j)` lies at tile units `(i, j) · 256`, the edges included, so
  neighbouring tiles share their edge samples. Each cell is split by its diagonal from top left to bottom right;
  the height is linear in each of the two triangles (`TerrainGrid::at`, and the same in the shader). A tile without
  a grid is flat (height 0).
- **Class** (in fill, line, label and building vertices) indexes the client's style table: fills 0–7 (0
  residential, 1 industrial – also commercial, retail, railway land, garages –, 2 grass – meadows, greens,
  allotments, heath, golf –, 3 park – gardens, playgrounds, cemeteries –, 4 forest, 5 pitch – tracks, sports
  centres, stadiums –, 6 pedestrian – pedestrian areas, squares, market places –, 7 water; format 8: land use
  first, water last, so a park's pond shows), buildings 8–15 by use (8 unknown, 9 residential, 10 commercial,
  11 industrial, 12 public, 13 religious, 14 transport, 15 outbuildings), lines 16–47 (16 stream, 17 canal,
  18 river, 19 coastline, 20 state and 21 country boundary, 22 rail, 23 path – footways, paths, cycleways,
  pedestrian streets, steps (not tracks and bridleways: too much data for what they show); in z14 tiles –, 24 service road, 25 minor … 30 motorway), labels 48–63 (point labels 48–58: state, city, town, village,
  suburb, hamlet, station, point of interest, house number, water name, area name; line labels 59 street name,
  60 waterway name). Classes are drawn in their numeric order within each kind.
- `meta.json` next to the tiles: format, version, tile URL template, min/max zoom, bounds (degrees, from all line
  points – the country border alone covers only part of a state's extract), attribution, the data's date and
  sources (since 0.2, see "Attribution and meta.json"), the label language, tile count, size and per-zoom statistics.
  The engine reads it (`Map::set_meta`; C ABI `birdokulo_map_set_meta`, wasm `set_meta` – both SDKs pass it on):
  `bounds` (tiles outside are never requested), `data_date`, `sources`; the host reads `maxzoom` to create the map.

`TileView::parse` validates the header, every count against the length, every index against its vertex count and
every class, so a broken or hostile tile is refused, not drawn.

### Level of detail

A class enters the tiles at its minimum zoom (`Class::min_zoom`); state labels leave after z7.

| z | added |
|---|---|
| 0 | coastline, country border |
| 4 | state borders, state labels (to z7), cities |
| 5 | motorways |
| 6 | water areas, rivers, trunk roads |
| 7 | towns |
| 8 | forest, primary roads |
| 9 | secondary roads, residential areas |
| 10 | tertiary roads, canals, railways, villages |
| 11 | suburbs; road links (`*_link`) |
| 12 | minor roads (residential, unclassified, service …) |
| 13 | streams, hamlets |

**Labels** (`crates/birdokulo-map-prep/src/labels.rs`; shown from the zoom in the table, in the tiles from the integer level below
it, at most 14):

| Label | shown from | from OSM |
|---|---|---|
| railway station | 10 (DB category 1–2), 12 (3–4), 12.5 (unknown), 13 (5–7) | `railway=station` |
| subway, light rail station, halt | 14 | `railway=station` + `station=subway/light_rail` (or `subway=yes`, `light_rail=yes`) without `train=yes`; `railway=halt` |
| river, canal, stream names (along the line) | 12, 13, 15 | `waterway=river/canal/stream` + `name` |
| lake and pond names | 10–16 by area (≈ 50 × 50 px) | `natural=water` (not `water=river/canal/stream/ditch/drain`), ways and multipolygons |
| street names (along the line) | trunk, primary 13; secondary 13.5; tertiary 14; residential, unclassified, living street 15; pedestrian street 16 | `highway=*` + `name` (motorways left out) |
| hospital | 14 | `amenity=hospital` |
| town hall, museum | 15 | `amenity=townhall`, `tourism=museum` |
| park | 13–16 by area | `leisure=park` |
| school, place of worship | 15.5 | `amenity=school`, `amenity=place_of_worship` (`religion=christian`: church symbol) |
| square, pedestrian area | 15–17 by area (nodes 16) | `place=square`, `highway=pedestrian` + `area=yes` |
| pharmacy, bus and tram stop | 16.5 | `amenity=pharmacy`, `highway=bus_stop`, `railway=tram_stop` |
| house number | 17 | `addr:housenumber` on nodes and closed ways (up to 15 bytes) |
| road number (0.2.1, along the line, street name class) | motorway 9; federal road 11 | `highway=motorway` + `ref` (`A 100`); `highway=trunk/primary/secondary` + the parts of `ref` starting with `B` (`B 1`) |

Every label but house numbers needs a `name`. Areas (closed ways, multipolygons) are labelled at their centroid,
or – when that lies outside, as in a U-shaped lake – in the middle of the widest stretch inside on the horizontal
line through it. Ways with the same name, class and zoom that share end nodes are joined before tiling (a street
split at every crossing becomes one line). A building's house number goes to the middle of two nodes half the
outline apart (no full centroid: Germany has 17 million numbered building ways, and every node would need its
position).

Per zoom, the preparation simplifies with Douglas–Peucker (0.5 px; 1 unit at z14), drops areas under 16 px² and
lines under 2 px (except at z14), merges ways of the same class that share end nodes (5.1 million ways →
1.7 million lines), and assembles multipolygons from their rings.

## Preparation (`birdokulo-map-prep`)

Three parallel passes over the PBF (`birdokulo_sources::pbf` + rayon): relations (multipolygons, boundaries), ways
(classified, with the node ids they need), nodes (positions of only those nodes, and places). Then per zoom, from
the top down, every feature is simplified, clipped by recursive halving (Liang–Barsky for lines,
Sutherland–Hodgman for rings), quantised, triangulated or extruded and written. The output directory must be empty
or hold an earlier build (`meta.json`).

**Label language (`--lang de`):** labels take `name:<lang>` where a feature has it and `name` (the local name)
where not – places, streets, waters, areas, points of interest alike. Without `--lang`, `name`. `meta.json` names
the language (`"lang"`). One tile set has one language; a map in two languages is two tile sets (switching per
label at runtime: OPEN).

**Memory (0.2.2):** points of lines and areas are kept as packed 32-bit fixed-point pairs (8 bytes), the ways'
node lists as zig-zag varints of their differences in one buffer per pass, the needed node ids as 32-bit low parts
with a table of the high parts; each zoom level is built in column strips (`--strips`, default 8 at the highest
level, half as many one level below …) so only one strip's pieces are in memory at a time; buildings are read in
bands of longitude (`--building-bands`). The log names what is in memory after reading (`in memory: …`). For
Germany see "Split maps for Germany" under Measurements.

**Memory (0.2.6):** the blocks of the extract are decoded in parallel in chunks of 256 and handed on in the order of
the file, so a pass never holds the parts of all blocks, and the reading is deterministic (the same extract gives the
same tiles, byte for byte). Lines are joined on their node ids before the node pass; the needed node ids are kept
delta-coded in blocks of 64, the node positions delta-coded by rank in blocks of 64 (Germany: 187 M positions in
953 MB instead of 1.5 GB); the points of lines, areas and label lines as zig-zag varints of their differences
(`geom::Points`, about 4 bytes a point, with their least and greatest x, so that a strip skips what it does not
reach without decoding it). Every zoom level is built in `--strips` strips: halving them level by level made z11 and
z12 the peak of the whole build. Germany: see "Memory of the preparation, 0.2.6".

**Memory (0.3.0):** the points of lines, areas and label lines (the encoding of 0.2.6) go to a temporary file in the
output directory, `points.tmp` (Germany: 1.0 GB), written in pieces of 4 MB and read back by position through a
window of 16 KB per thread; only a 24-byte header per feature stays in memory (Germany: 0.97 GB of headers). The file
is removed at the end of the build, and a leftover one (a killed build) at the start of the next build into the same
directory. The node lists of the member ways, the joined lines and the named lines and areas sit in shared buffers
instead of one allocation per way, a list's place in them takes 12 bytes, the house numbers on ways are delta-coded
in blocks and renumbered in place, and a house number takes 16 bytes (texts of more than 7 bytes – 7 935 in Germany –
beside the list). The tiles are the same as 0.2.6's, byte for byte. Germany: see "Memory of the preparation, 0.3.0".

`birdokulo-map-prep serve` is a small std-only HTTP server for these files (only `meta.json` and `digits/digits/digits.bmt`
are served, CORS `*`, keep-alive). Any static web server works too.

### Buildings (`--buildings`, `--buildings-bbox`, `--building-bands`, `--lod2-by`)

A stage of its own, after the other layers are written and their memory is given back: it adds the buildings to
the z14 tiles (reading each tile back with `Tile::decode`, or creating it).

- **Memory in strips:** one pass collects the building multipolygons and a histogram of node longitudes (0.01°).
  The longitude range is then cut into `--building-bands` strips (default 8) with equal numbers of nodes. Per
  strip: one pass keeps the nodes of the strip plus 0.03° on either side (`id` and fixed-point degrees, 16 bytes
  each, sorted), one pass over the ways resolves building ways and multipolygon members; a building belongs to the
  strip of its centre. Memory is bounded by the largest strip, not by the country; the price is two passes per
  strip. A building reaching more than 0.03° (about 2 km) past its strip's edge is lost (none expected).
- **Outlines and parts (Simple 3D Buildings):** a feature with `building:part=*` is a part – also when it carries
  `building=*` as well (the Humboldt Forum, the Altes Museum); one with only `building=*` is an outline. Both come
  from closed ways and from `type=multipolygon` relations (outer rings with their inner rings). An outline whose
  parts (by their centres) cover at least half of its area is left out: the parts carry the shape (domes and
  towers at their own `min_height`). `type=building` relations only group outline and parts; their members are
  read as they are.
- **Heights:** `height` (and `min_height`), else (`building:levels` + `roof:levels`) × 3 m (and
  `building:min_level`), else by type (garage, shed … 3 m; house, detached … 7 m; otherwise 9 m). Units: metres,
  km, feet (`40 ft`, `40'`, `12'6"`); others are refused. A part without height or levels takes the explicit height
  of an outline that contains it (else the type default). Footprints under 4 m² are skipped.
- **Roofs** (`roofs.rs`, `roof:shape`, `roof:height`/`roof:levels`, `roof:orientation`, `roof:direction`):
  skillion, gabled, hipped, half-hipped, gambrel, mansard and round are the lowest of a few planes over the
  footprint's oriented bounding box (round: tangent planes), so they work on any footprint: the footprint is clipped
  per plane (Sutherland–Hodgman) and each region triangulated; walls get extra points where the lowest
  plane changes. Pyramidal and cone are fans to the centroid, dome and onion rings drawn in towards it.
  `building:shape=sphere` is an ellipsoid between `min_height` and `height` (the Fernsehturm's ball),
  `building:shape=cone|pyramid` makes the whole part roof. Without `roof:height`: dome = radius, onion = 1.5 ×,
  cone = 2 × radius, round = half the width, others 0.7 × half the width; at most 0.6 of the total height.
  Footprints with holes keep a flat roof. Colour from `building:colour` (`#rgb`, `#rrggbb`, about 25 names).
  **Use** (`buildings::use_of`): from `building=*` (or `building:part=*`) – `house`, `apartments` … residential,
  `retail`, `office`, `hotel` … commercial, `industrial`, `warehouse` … industrial, `school`, `hospital`,
  `civic` … public, `church`, `mosque` … religious, `train_station`, `parking` … transport, `garage`, `shed`, `barn`
  … outbuildings; for `building=yes` from what is mapped on the building (`amenity`, `shop`, `office`,
  `tourism=hotel`, `craft`); else unknown.
- **Ways past their strip:** an incomplete building way whose found nodes lie mostly in the strip is noted; after
  all strips one more pass over ways and nodes resolves these (`past their strip` in the log); `incomplete` counts
  truly missing nodes only.
- **LoD2** (`--lod2 <state>=<path>`, repeatable; `--lod2-by <path>` = `--lod2 by=<path>`): CityGML 1.0 as all
  states but Saarland publish it (checked on one sample per state, 2026-12-11: bw, by, be, bb, hb,
  hh, he, mv, ni, nw, rp, sn, st, sh; th on 2026-12-14, 5,926 buildings in one tile, none skipped; all `gml:posList` in `gml:LinearRing`, no `gml:pos`). A path is a file or a
  directory searched for `.gml`, `.xml` and `.zip` files; files without buildings (empty tiles) are skipped.
  ZIPs are read in place (`zip.rs`: stored or deflated entries, CRC-32 checked, at most 4 GiB per entry, ZIP64
  sizes and end records – Hessen marks even 2 GB entries so –, no encryption; names only compared, never used as
  paths); a ZIP inside a ZIP (Bremen) is read as one unit. A `.zip` that is no ZIP (Sachsen's server answered 20
  of 4,938 tiles with an HTML page and status 200) is left out with a warning; a damaged ZIP stops the run. The
  index is built before the main stage, so a bad document fails in seconds.
  **Per band, not all at once:** the models of all of Germany would need over 100 GB (about 2.3 KB per building,
  measured on Bremen, Berlin and Hamburg: 1.36 M buildings, 3.2 GB peak). So the preparation first indexes every
  document – the longitudes of its `gml:Envelope` (the first 64 KiB of each document, also inside ZIPs); without
  an envelope of the whole document (Sachsen) ±0.1° around its first coordinates; without either, the centres of
  its buildings after reading it all – and the building stage then reads, per band of longitude, only the
  documents reaching into it and keeps the buildings whose centre lies in the band. Documents across a band edge
  are read twice. **Streamed (0.2.3):** a document is read in pieces of 1 MiB, one `bldg:Building` at a time (ZIP
  entries through a decoder that checks size and CRC-32 at the end), and only the models whose centre lies in the
  band are kept – a document's text is never in memory whole (a municipality of Hessen is over 2 GB of CityGML).
  A plain tag scanner reads each `bldg:Building` with its `RoofSurface`,
  `WallSurface` and `GroundSurface` polygons (`gml:posList`, exterior and interior rings), those of its
  `bldg:BuildingPart`s included. The zone comes from the first `srsName` naming one (AdV URN
  `ETRS89_UTM32*DE_DHHN2016_NH`, `EPSG::25833`, Sachsen's OGC compound URN) – never from the coordinates, whose
  digits can look like an EPSG code. Each state has its own source bit and attribution in `SOURCES` (wording per
  state still to be checked against the states' terms, years missing – OPEN). Saarland publishes INSPIRE
  `bu-core3d` (GML 3.2, EPSG:7423) and sells the CityGML; Thüringen's downloads were off from 2026-11-20 to 2026-12-14.
  `birdokulo-map-prep lod2-check --lod2 …` only reads and counts. UTM → lon/lat with the Krüger series on GRS80 (zone 32 or 33 from `srsName`); checked against PROJ (`cs2cs`,
  7 points in zones 32 and 33, within 1e-8°, test `utm_inverse`).
  Each surface gets its Newell normal and is triangulated in the plane of its two largest axes; roofs
  are turned to face up, walls away from the building's centre. Heights are relative to the lowest ground surface;
  on terrain see below. Where a LoD2 building exists, every OSM building with a point inside its footprint is
  dropped (grid index; three points inside the OSM outline – `geom::interior_points`, the middle of the widest
  stretch on lines at 30, 50 and 70 % of its height – not its centre, which for an L-shaped outline or a block with
  a courtyard lies outside it and left such buildings standing inside the LoD2 blocks), and the tile gets the flag
  of the source. **Use** of a LoD2 building: from its first `bldg:function`, an ALKIS code `<type>_<function>`
  (`lod2::function`): type 31001 (buildings) by function – 1000–1399 residential, 2000–2099 and 2310 commercial,
  2100–2299, 2320 and 2500–2699 industrial, 2463/2464 and 2700–2799 outbuildings, 2400–2499 and 3090–3099
  transport, 3040–3049 religious, other 3000–3299 public; 51009 outbuildings, 53001 transport; 9998 (not
  specified, frequent in Bayern and Sachsen) and anything else unknown – then the use of the largest OSM building
  the model replaces, if known. The ranges follow the ALKIS feature catalogue; checked only against sample files
  (OPEN: the full code list). LoD2 has only walls on the ground footprint and
  planar roofs, so where OSM's parts show more, the model is left out and the OSM buildings stay: a part with
  `building:shape=sphere` (Berlin's Fernsehturm, a thick LoD2 shaft without its ball), or – on a slender model, at
  least 3× as high as its footprint is wide – a part floating ≥ 3 m above ground and 1.5–16× the footprint's area
  (Stuttgart's TV tower and Frauenkopf tower, Berlin's Funkturm and Carillon, water towers; baskets measure 1.8–11×).
  Every model covering such a part gives way (Berlin splits the Funkturm into base and shaft). Berlin + Brandenburg:
  12 models, Stuttgart: 2. Without the slenderness test the floating-part rule caught 359 ordinary houses with small
  overhangs; without the upper bound, a stair tower under the Stuttgart stadium roof.
- **Budget:** at most 250 000 triangles per tile, largest buildings first.
- `--buildings-bbox west,south,east,north` (repeatable) restricts the buildings to boxes (quick tests): OpenStreetMap
  buildings by their nodes, LoD2 models by their centre (since 0.2.3; before, every LoD2 model of the states given
  was kept). LoD2 documents whose extent (longitudes and latitudes of their envelope) misses every box are not read.

### Terrain (`--terrain`)

- `terrain.rs` reads a GeoTIFF elevation model in ETRS89 / UTM (one band, Float32, no or LZW compression, strips;
  a small LZW decoder, no new dependency) and gives the height at a point (bilinear; UTM forward by Krüger's
  series, checked against the PROJ points). BKG DGM200 (200 m, bare earth, dl-de/by-2.0): read in 0.3 s;
  Zugspitze 2 887 m (true 2 962 m – the 200 m grid smooths peaks), Brocken 1 134 m, Berlin 36 m.
  `birdokulo-map-prep terrain-check --terrain … --at lon,lat`.
- `build --terrain <tif>`: every tile of every level gets its 17 × 17 grid (samples further apart than two cells
  of the model average up to 5 × 5 points around them, so low levels do not alias; samples without data take the
  mean of their neighbours, ring by ring: the terrain continues flat over the sea and across the border). Tiles
  inside the data's bounds that hold nothing else are written for their terrain alone, so the ground has no holes.
  The tiles get source bit 16 (`Terrain: © GeoBasis-DE / BKG (2026), dl-de/by-2-0`; the BKG asks for the year of
  the last download).
- **Fills and lines are cut along the grid where it matters.** The client lifts each vertex onto the terrain, so a
  long segment or a large triangle would cut through a hill or float over a valley. A line gets a point where
  the terrain under it departs from the straight segment by more than the tolerance (at the grid's edges and
  diagonals, the worst first, recursively); a triangle is cut by a quadtree over the grid's cells, each block
  halved only where the terrain under it departs from a plane by more than the tolerance, down to the two
  triangles of a cell, where it is exactly planar. Tolerance: about a pixel at the largest scale the tile is drawn
  at, at least 1 m; 1 m at the highest level. The client lifts fills and lines 0.3 % of the way towards the
  camera, which covers that.
- **Buildings stand on the terrain** with level roofs: the client adds the terrain height under each vertex, so the
  preparation raises every vertex above the ground by the difference to the highest ground under the building
  (`buildings::stand_on`); walls reach down to the ground on every side.
- `--buildings-bbox west,south,east,north` (repeatable) restricts the buildings to boxes (quick tests).

### Sea (0.2.1)

The sea is a water area (fill class 7, from z0), assembled from the extract's `natural=coastline` ways
(`crates/birdokulo-map-prep/src/sea.rs`; `--no-sea` leaves it out):

1. **Join** the ways end to start in their own direction (OSM: land on the left). Closed rings are islands
   (anticlockwise on the map) or water enclosed by land (clockwise); the rest are open chains.
2. **Bridge gaps** of up to about 2 km where a chain ends nearer to the start of another than to the edge of the
   box: an extract cut along a winding polygon leaves out short pieces of the coast (the Germany extract near
   Świnoujście: 6 gaps).
3. **Close along the box** of the data (the bounds in `meta.json`): each chain, walked backwards (sea on its left),
   goes from its end straight to the nearest edge of the box, along the box anticlockwise to where the next chain
   comes in, and so on until the ring closes. Islands become holes of the sea around them.

4. **Check:** the ways out to the edge and in from it must pair up along the box (leave, enter, leave, …). If
   they do not, the polygons would cross themselves and the sea is **left out** with a warning (the coastline is
   still drawn, as in 0.2.0); `--sea-guess` draws it anyway.

**Limits.** The assembly needs the coast to be cut along a box. An extract cut along a box (`osmium extract -b`)
works: the North and Baltic Sea box 7.5–14.6° E, 53.3–55.1° N cut from `germany-latest.osm.pbf` gives 6 open
chains, 6 gaps bridged, 199 islands, 2 sea polygons in 10 ms. Checked visually (cigno, z7–z15): Kiel and its fjord,
Rügen and the Bodden, Sylt and the Hindenburgdamm, the Elbe from Hamburg to Cuxhaven, the Wadden Sea with the East
Frisian islands, Usedom. Even there an end cut inside the box (the Flensburg Fjord at the Danish border, the
Szczecin Lagoon at the Polish one) goes straight to the nearest edge, so a little land beyond the border can come
out as sea or the other way round; the sea ends at the box's edge (a straight line at low zoom levels); tidal flats
are sea, as OSM's coastline runs along the dikes. The log names every cut (`coast cut: lon,lat → lon,lat`).

**Germany's own extract** (`germany-latest.osm.pbf`, cut by Geofabrik along the border) cuts the coast in the
Dollart, at the Danish border on land and at sea, and in the Szczecin Lagoon: 4 open chains whose ends do not pair
up along the box (3), so the assembly leaves the sea out (checked 2026-12-12: with `--sea-guess` the North Sea came
out as wedges from the Dollart to the box's corner). For such extracts, use water polygons (`--water`, 0.2.2).

### Sea from water polygons (`--water`, 0.2.2)

`--water <path>` takes the sea from OpenStreetMap's coastline as it is processed for the whole world by
osmdata.openstreetmap.de – `water-polygons-split-4326.zip` (WGS 84, split into cells of at most 1°; ODbL 1.0,
© OpenStreetMap contributors; `https://osmdata.openstreetmap.de/data/water-polygons.html`) – instead of assembling
the extract's coastline. `<path>` is the unpacked directory (or its `water_polygons.shp`):

```sh
curl -fLO https://osmdata.openstreetmap.de/download/water-polygons-split-4326.zip
unzip water-polygons-split-4326.zip 'water-polygons-split-4326/water_polygons.shp' -d water
birdokulo-map-prep build --input germany-latest.osm.pbf --out de-base --buildings --water water
```

- The polygons that reach into the extract's box are clipped to it and drawn as sea (fill class 7) from z0, small
  pieces included (they join seamlessly at the cell edges). The coastline assembly is skipped; the coastline ways
  are still drawn. `--water` and `--no-sea` exclude each other.
- `meta.json` names the source (`osm-water-polygons`, `ODbL-1.0`, "© OpenStreetMap contributors").
- The reader (`crates/birdokulo-map-prep/src/water.rs`, no new dependency) reads only what this file uses: ESRI
  shapefile polygons (type 5). The file is treated as untrusted data – every length is checked against the record
  and the file before anything is read or allocated (a record at most 256 MiB), coordinates must be finite degrees
  in range, and a broken record stops the run with its number. Records whose box lies outside the extract are
  skipped by seeking. The `.dbf` and other files of the ZIP are not read.
- Measured (2026-12-13, M1 Max): the file of 2026-12-11 (ZIP 910 844 316 bytes, `water_polygons.shp`
  1 284 678 000 bytes, 53 326 records); for Germany's box 53 records reach in – 53 polygons with 248 484 points,
  read and clipped in 2.5–3.6 s. Checked visually at z6.6–z9.5: the North Sea with the East Frisian islands and the
  Dollart, the Flensburg Fjord, the Baltic Sea with Rügen and Usedom, the Szczecin Lagoon on both sides of the
  border – no wedges, the sea ends straight at the box's edge (55.1° N, 15.0° E).
- **Neighbours (0.2.2, D-7):** the water polygons are global, so the sea beyond the border (Dutch, Danish, Polish
  waters inside the box) is right; the neighbours' **land** stays empty unless `--context` adds it (below). The
  polygons do not hold lakes or rivers – those come from the extracts.

### Context extracts (`--context`, 0.2.1)

`--context <pbf>` (repeatable) adds a coarse picture of the neighbours around the main extract: land and sea (their
coastlines join the sea assembly), water areas, rivers and canals, forest, motorways, trunk and primary roads,
railways, country and state borders, cities, towns and villages – up to `--context-max-zoom` (default 10), no labels
but place names, no buildings. **What the main extract has is left out by OSM id** (ways, relations, nodes), not
cut geometrically: an extract's boundary polygon is not in the PBF (only its box), and the overlap of two Geofabrik
extracts holds the same objects. Above the context's zoom only the main extract is drawn. The bounds in `meta.json`
grow to cover the context (clients request nothing outside them).

Tested with a Berlin box cut from `brandenburg-latest.osm.pbf` as the main extract and Brandenburg as the context
(`osmium extract -b 13.25,52.42,13.55,52.6`; 2026-12-12): 3 246 lines, 74 354 areas, 1 956 places added in 6 s, peak
RSS 394 MB; at z8.6 Brandenburg's roads, forests, lakes and towns surround Berlin, without it the map ends at the box.
With `--water`, a context extract's coastline is not assembled either – the water polygons are the sea for the main
extract and every context alike; with `--context` the bounds grow, and so does the clipped sea.
**Neighbours of Germany (measured 2026-12-14):** Geofabrik's extracts of the nine neighbours, cut to a band around
Germany, add 2½ minutes, 1.4 GB of peak memory and 100 MB to the base of Germany (822 s, 9.2 GB, 7,700 MB with them;
674 s, 7.8 GB, 7,600 MB without); since 0.2.6 (2026-12-16) under a minute and 0.3 GB (777 s, 5.6 GB with them; 739 s,
5.3 GB without). Sizes, commands and the numbers: [building the
data](build-data.md#neighbouring-countries---context).

### Utility lines and overlays (`--utilities`, `--overlay`, 0.2.1)

- `--utilities`: `power=line` (class 31 `power_line`, from z12), `power=minor_line` (32 `power_minor_line`, z14),
  `man_made=pipeline` (33 `pipeline`, z13, above and below ground alike – `location=*` is not read).
- `--overlay <file.geojson>:<class>` (repeatable): the lines of a GeoJSON file (RFC 7946, WGS 84; FeatureCollection,
  Feature or geometry; polygons as their outlines, points left out) in class `parcel` (34) or `overlay` (35) – or
  one of the utility classes – in the z14 tiles. Meant for parcels: the cadastre is per state (ALKIS, mostly
  published as WFS or as downloads per municipality under the states' own terms); a real import is OPEN, tested
  with a synthetic file of two parcels. The whole file is read into memory.

The classes are not styled by the built-in themes of this release: until a theme names them they are not drawn
(see "Format versions"). Entries a theme needs (`classes` in `crates/birdokulo-map/themes/*.json`, and the names in
`theme.rs`/`style.schema.json`): `power_line`, `power_minor_line`, `pipeline`, `parcel`, `overlay`.

### Archive (`.bmap`, `birdokulo-map-prep pack`)

One file for a whole tile set, read with HTTP range requests from any static host (like PMTiles, simpler):

| Offset | Size | Field |
|---|---|---|
| 0 | 4 | magic `BMA1` (`FGA1` before 2026-12-12, no longer read) |
| 4 | 2 | archive version (`1`) |
| 6 | 2 | tile format version |
| 8 | 8 + 4 | root directory: offset, length |
| 20 | 8 + 8 | tiles, distinct tiles |
| 36 | 1 | leaf zoom (8) |
| 40 | 8 + 4 | `meta.json`: offset, length |

Then the root directory, the leaf directories, `meta.json`, and the tile data. A directory entry is 20 bytes:
key `u64` (bit 63 leaf, z from bit 58, x from bit 29, y), offset `u64`, length `u32`, sorted by key. The root holds
the tiles up to the leaf zoom and one leaf entry per z8 tile that has tiles below it; a leaf directory holds those
tiles. Identical tiles are stored once (128-bit hash, both entries point to the same bytes). A client reads the
first 128 KiB (`FIRST_FETCH`: header and root), then per tile at most one leaf directory and the tile itself.
`format::archive::Archive` does the lookups and no I/O; wasm (`ArchiveIndex`) and the C ABI (`birdokulo_archive_*`)
expose it, so the web demo (`?archive=<url>`) and later the Flutter plugin only fetch byte ranges.
An archive whose tile format the engine does not read is refused when it is opened, with the range named.
`birdokulo-map-prep serve --archive file.bmap` serves the tiles from an archive and the archive itself as
`/archive.bmap` with range requests.

## Split maps: base and 3D add-on (0.2.2)

A map can come in two tile sets: a **2D base** – roads, areas, the sea, labels, house numbers and OpenStreetMap
buildings, no terrain – and a **3D add-on** laid over it – the terrain grid and the buildings standing on it (LoD2
models where there are, OpenStreetMap buildings elsewhere). The base alone is a complete map (flat ground, OSM
buildings extruded); with the add-on it is the full 3D map. Built separately, each step needs less memory than the
full build, the base can be shipped (and updated) without the much larger 3D data, and clients that only show a flat
map never fetch it.

**No change of the tile or archive format:** an add-on is an ordinary tile set of format 8 (and archive `BMA1`);
only its `meta.json` says `"layer": "3d"`. `birdokulo-map-prep build` writes `"layer"` since 0.2.2: `"base"` (no
terrain, no LoD2), `"3d"` (an add-on) or `"full"` (terrain or LoD2 in one set, as before). The engine refuses a
`"3d"` set as the base (`set_meta`) and any other set as an add-on.

**Building them:**

```sh
birdokulo-map-prep build --input germany-latest.osm.pbf --out de-base --buildings --water water
birdokulo-map-prep build --input germany-latest.osm.pbf --out de-3d --addon-of de-base \
  --terrain dgm200_utm32s.tif --buildings --lod2 be=lod2/be/files …
birdokulo-map-prep pack --dir de-base --out de-base.bmap
birdokulo-map-prep pack --dir de-3d --out de-3d.bmap
```

`--addon-of <base dir or its meta.json>` builds an add-on: it takes the base's bounds and highest zoom, reads only
what the add-on needs from the extract (building ways and relations in bands, no roads, areas or labels), and
writes per tile the terrain grid (with `--terrain`) and the buildings (with `--buildings`, `--buildings-bbox`,
`--lod2…`; on the terrain when there is one). It needs `--terrain` or buildings; `--overlay`, `--context`, `--water`
and `--utilities` belong to the base and are refused. The add-on should be built from the same extract as the base
(a different `data_date` is warned about).

**In the engine** (`crates/birdokulo-map/src/addons.rs`): for each base tile it requests, the engine also asks for
the same tile of every add-on that covers it (its bounds and zoom range). A tile is put together once the base tile
and its add-on tiles have arrived or are known to be missing: the add-on's terrain grid replaces the flat ground and
the base's fills and lines are laid on it – cut along the grid as the preparation does for a full set
(`birdokulo_map_format::drape`, shared with `birdokulo-map-prep`), with a tolerance of about half a pixel at that
zoom; the add-on's buildings replace the base's where the add-on tile has buildings (and in every tile of its highest
level); labels and everything else come from the base. Adding or removing an add-on fetches the visible tiles again.
Exposed 1:1:

| Rust (`Map`) | C ABI 1.3 | WASM (`WebMap`) |
|---|---|---|
| `add_addon(meta_json)` → id | `birdokulo_map_addon_add(map, json, len)` → id, 0 on error (`birdokulo_map_meta_text(map, 2)` says why) | `addon_add(json)` |
| `remove_addon(id)` | `birdokulo_map_addon_remove` | `addon_remove` |
| `addon_requests()` → (add-on, tile) | `birdokulo_map_addon_requests` → n, then n × (add-on, z, x, y) | `addon_requests()` |
| `addon_loaded(id, tile, bytes)` | `birdokulo_map_addon_loaded` (bytes in the staging buffer) | `addon_loaded` |
| `addon_missing(id, tile)` | `birdokulo_map_addon_missing` | `addon_missing` |

A host answers `addon_requests` like `requests` – every request, with the tile or as missing, or the base tile
waits. The SDKs do it: TypeScript `map.addAddon({ tiles: "/tiles-3d" })` or `addAddon({ archive: "de-3d.bmap" })`
and `removeAddon(id)`; Flutter `MapView(addonArchivePaths: [...])` and `MapEngine.addAddon`, `removeAddon`,
`addonRequests`, `addonLoaded`, `addonMissing`. The snapshot example takes an add-on directory in
`BIRDOKULO_ADDON`. The ABI version is 1.3 (the five functions are new; nothing changed).

**Cost on the client:** putting a tile together decodes both tiles, drapes the base's fills and lines and encodes
the result again before it is uploaded. Berlin-Mitte at z16, tilted (7 tiles, M1 Max, 2026-12-13): 71 ms to read
and upload the base alone, 319 ms with the add-on (907 246 triangles instead of 451 049 – terrain and LoD2
buildings). Checked visually against the full set of 0.2.1 (screenshots below, "Split maps for Germany").

**Brandenburg test** (2026-12-13, M1 Max, `brandenburg-latest.osm.pbf`, buildings for 13.3–13.45° E,
52.48–52.55° N, LoD2 of Berlin): base with `--water` 21 515 tiles, 228.7 MB, 66 s, peak footprint 855 MB; add-on
with DGM200 and LoD2 34 432 tiles, 137.2 MB, 75 s (641 813 LoD2 buildings replacing 42 386 OSM ones).

## Serving tile sets (0.2.1)

`birdokulo-map-prep serve` serves tile directories and archives (`--dir`, `--archive`, both repeatable): `meta.json`,
`z/x/y.bmt`, an archive also whole as `archive.bmap` (range requests), CORS open. Any static web server or CDN can
serve the same files; what follows is what this server adds.

### Serving several formats

An engine reads only its own tile format. So that apps that stay on an older engine for months (store apps) keep
their map after the server moves on, a server can serve **one set per format**, each under `/v<format>/`:

```bash
birdokulo-map-prep serve --archive v8=de-2026-12.bmap --archive v9=de-2027-01.bmap
```

- `/v8/meta.json`, `/v8/14/8800/5373.bmt`, `/v8/archive.bmap` – format 8; `/v9/…` – format 9.
- Paths without a version stay: they serve the set given without `v<n>=` (at most one), else the one of the
  highest format. Every set is also reachable under its own `/v<format>/`. A set whose files hold another format
  than its `v<n>=` says is refused at start.
- **Clients put their engine's format into the path:** the tile URL is `<server>/v<format::VERSION>/{z}/{x}/{y}.bmt`
  (or `…/archive.bmap`); the format is a constant of the engine they ship (`birdokulo_map::format::VERSION`, the
  `version` in `meta.json`). A client that gets 404 on `/v<n>/meta.json` knows its format is no longer served.
- **How long an old format is served (proposal):** at least until the next minor release after the format changed,
  and as long as apps in stores that need it are in use – the operator decides (they know their apps' versions).
  Preparing an old format means running the preparation of the release that writes it on the same OSM data.

### Switching tile sets without downtime

1. **Write beside:** build or copy the new set next to the old one on the same file system (`de.bmap.new`, or a new
   directory).
2. **Rename over:** `mv de.bmap.new de.bmap` (atomic on one file system). `serve` notices the replaced file within a
   second (size, modification time or inode changed), opens it, checks its format against `v<n>=`, and serves it;
   requests under way finish with the file they started with (on Unix the old file stays readable until closed).
   A file that cannot be read yet is tried again a second later; the old one keeps being served. A directory is read
   per request; its tag follows its `meta.json` – replace the directory with a rename (or a symlink switched with
   `ln -sfn`), since `serve` keeps the path as given.
3. **Version mark:** `meta.json`'s `data_date` (the OSM extract's timestamp) names the data; the build time is
   `total_seconds` beside it. A host compares `data_date` to know a new set is live.

No signal is needed (no `SIGHUP`: the standard library has no portable signal handling without `unsafe` or another
dependency; watching the file does the same and also works on Windows).

**Cache headers:**

| Path | `Cache-Control` | `ETag` |
|---|---|---|
| `meta.json` | `no-cache` (revalidated on every use: it carries `data_date`) | the set's tag + `meta` |
| tiles `z/x/y.bmt` | `public, max-age=<--max-age>` (default 3600 s) | the set's tag + the tile's place in the archive (identical tiles share it) |
| `archive.bmap` (ranges) | `no-cache` | the set's tag; `If-Match` with another tag → `412`, so a client reading an archive never mixes two files |
| raster images | `public, max-age=<--max-age>` | the set's tag + the view |

The tag changes when the set is replaced, so `If-None-Match` gives `304 Not Modified` until then and a full answer
after. A cached tile may still be up to `max-age` old after a switch: for an exact cut, clients add `data_date` to
their tile URLs as a cache key (`?v=8&d=<data_date>`; the server ignores the query), or the operator lowers
`--max-age`. Behind a CDN, purge or let `max-age` run out.

### Raster images (`serve --raster`, feature `raster`)

For clients that cannot draw the map (no WebGPU or WebGL 2, a permanent `MapError`): the server draws PNGs with the
same engine, offscreen as `examples/snapshot.rs` does.

```bash
cargo build --release -p birdokulo-map-prep --features raster
target/release/birdokulo-map-prep serve --archive de.bmap --raster
```

- `/raster/{z}/{x}/{y}.png` – a 256-pixel XYZ tile (Web Mercator, as other raster maps); `…@2x.png` 512 pixels;
  `/raster/512/{z}/{x}/{y}.png` (and `@2x`) a 512-pixel tile of the same area one level more detailed.
- `/static?lon=&lat=&zoom=&w=&h=&ratio=&theme=` – one image of a view (logical pixels; at most 2048 physical pixels
  a side; ratio 1–4).
- `theme=cigno|korvo|amtlich` on both, or a theme of one's own (below); the set of the engine's own format is drawn
  (`/v8/raster/…` too). An unknown theme is answered with 400 and the list of names.
- **Themes of one's own (0.3.1):** `--style <file.json>` or `--style <name>=<file.json>` (repeatable) – the same style
  JSON an app gives the engine's `add_style` ("Styles of one's own" above), e.g. a corporate design in the browser
  and in the raster images alike. The server reads every file at start through the engine's style library, so it
  checks exactly as `add_style` does: the file needs an `id` that is not a built-in one, `extends` may name a built-in
  theme or a style given **before** it on the command line, and any error (with its JSON path) stops the server
  before it opens an adapter. A style is served as `theme=<its id>`, or as `theme=<name>` with `<name>=`; names are
  1–64 letters, digits, `-` or `_` (an id with other characters needs a name), and names and ids are unique. The log
  lists the themes (`raster images: themes cigno, korvo, amtlich, …`). Images are cached under the theme's name.
  The files are read once: **restart the server to change a style** (it has no `SIGHUP` handler, see "Switching tile
  sets without downtime"; images of the old style stay in clients' caches up to `--max-age`).

  ```bash
  birdokulo-map-prep serve --archive de.bmap --raster --style brand=brand.json --style brand-dark.json
  curl -o tile.png 'http://127.0.0.1:18098/raster/15/17603/10746.png?theme=brand'
  ```

  Tested by `draws_with_an_own_style` (`raster.rs`: a style with magenta background and water drawn through the
  server's answer differs from cigno and shows its colour; 32.9 % magenta pixels on Metal, M1 Max, 2026-12-18; in CI
  on lavapipe with `BIRDOKULO_RASTER_TILES`, OPEN until it runs) and by `scripts/raster-check.sh` (a tile with
  `theme=brand`; a broken style must stop the server).
- One drawing thread. **Metatiles (0.2.3):** a tile is drawn together with its neighbours – 2 × 2 tiles in one image
  with a margin of 64 pixels around it – and the image is cut into its four tiles, which are all cached. Labels are
  placed once for the metatile, so a label across an edge inside it is whole and the same in both tiles; at a
  metatile's edge the margin keeps labels from being cut off by the image, and each metatile places its own labels
  (the same, unless another label competes for the place on one side only). A metatile shrinks to one tile where it
  would exceed the adapter's largest texture (a 512-pixel `@2x` tile on an adapter with WebGL 2's 2048) and at z0.
  Images are cached in memory (`--raster-cache-mb`, default 256), keyed by the set's tag. A tile asked for while its
  metatile is being drawn waits for it and is then taken from the cache.
- **Cost of metatiles:** one image of 640 × 640 pixels (with margin) instead of one of 384 × 384 per tile – 2.8 × the
  pixels for the first tile, 0.7 × per tile once all four are used (a map client asks for the neighbours anyway), and
  four PNGs encoded instead of one. Memory: the offscreen target is 640 × 640 × 4 bytes (1.6 MB; `@2x` 6.5 MB).
  Measured 2026-12-13 (M1 Max, Metal, the 0.2.2 base set of Germany, 8 × 8 z15 tiles of Berlin asked for row by row,
  0.2.2 and 0.2.3 one after the other; the machine shared with other jobs, load average 130–560, so the numbers are
  rough): 256 px – 0.2.2 drew 64 tiles, median 11.1 ms, 1 052 ms in all; 0.2.3 drew 16 metatiles, median 46.7 ms,
  936 ms in all (the other 48 tiles from the cache). `@2x` – 30.6 ms × 64 = 2 100 ms against 117.5 ms × 16 =
  2 074 ms. So the same work for a whole area, but the first tile of a metatile waits about four times as long.
- **Test (0.2.3):** `neighbours_share_their_edge` (`raster.rs`) draws the synthetic town's z16 tiles 35152 and 35153
  (one metatile) and 35154 (the next) on a real adapter: the 32-pixel strips on both sides of the shared edge equal
  one image of both tiles, whichever tile is drawn first; across the metatile edge (Hauptstraße's label crosses it)
  it prints the share of pixels in the 64-pixel overlap that differ – 0.00 % on Metal (M1 Max, 2026-12-13). It runs
  in CI on lavapipe (job *headless drawing (lavapipe)* in `map.yml`, `BIRDOKULO_RASTER_TILES`); without the tile set
  or an adapter it is skipped. `scripts/raster-check.sh` checks that the neighbour of a tile comes from the cache.
- **Without a GPU** the server takes wgpu's fallback adapter (`force_fallback_adapter`): a software rasteriser such
  as lavapipe (Vulkan) or llvmpipe (GL) on Linux, WARP on Windows; `--raster-software` forces it. On a Linux server
  without a GPU install Mesa's Vulkan drivers (Debian/Ubuntu: `mesa-vulkan-drivers`): lavapipe is then the only
  Vulkan device, and the server finds it either way. The log names the adapter (`raster images: drawn on …`).
  On macOS with Metal (M1 Max) there is no fallback adapter: `--raster-software` fails with "metal had no fallback
  adapters" (checked 2026-12-13).
- **Checked in CI (0.2.2):** the job *headless drawing (lavapipe)* in `map.yml` runs `scripts/raster-check.sh`:
  `serve --raster` on Ubuntu with lavapipe, once as found and once with `--raster-software`; each must name its
  adapter and answer a 256- and a 512-pixel PNG tile and a `static` image of the synthetic town (PNG signature,
  more than 2 000 bytes). Locally (macOS, Metal) the script passes for the first run and fails, as expected, for
  the second; lavapipe passes (llvmpipe, Vulkan; checked in the run of 2026-12-16). Render times on a CPU
  (lavapipe, two CPUs): [Operation](operation.md), "Raster images without a GPU", "Speed" (0.3.1).
- **Release programs:** `birdokulo-map-prep` is built with the feature on macOS (arm64) and Windows (x64), where the
  GPU drivers are part of the system (`binaries.yml`, 0.2.2). The static musl programs for Linux stay without it:
  wgpu loads the Vulkan or GL driver at run time with `dlopen`, which a static musl program cannot do. **Since 0.2.3**
  Linux has glibc programs with the feature as well (`…-x86_64-unknown-linux-gnu`, `…-aarch64-unknown-linux-gnu`),
  built on Ubuntu 22.04: glibc 2.35 or later, no shared library beyond glibc's (both checked in `binaries.yml`);
  `cargo binstall` takes them on glibc systems. CI downloads them and serves raster images on lavapipe with nothing
  else installed (job `raster-programs` in `ci.yml`, `scripts/raster-check.sh` with the program as its third
  argument), and the release builds a container image of them with Mesa
  (`ghcr.io/birdokulo/birdokulo-map-prep:<version>`, `packaging/Containerfile.raster`). Running them on a VM without
  a GPU – packages per distribution, a systemd unit, the image: [Operation](operation.md), "Raster images without a
  GPU". Proven by CI (job `raster-programs`, x64 and arm64, passed; no Linux here).
- Render time per image, `Server-Timing` header (M1 Max, Metal, Germany set with LoD2 and terrain, machine shared
  with other jobs, load average 36–53; tile reading and PNG encoding included, 64 distinct tiles each): 256 px z9
  median 9.9 ms (p90 14.5), z13 12.3 ms (p90 16.3), z15 11.9 ms (p90 37.5); `@2x` z15 29.1 ms (p90 45.0), z16
  19.6 ms (p90 23.6); the first image after start about 1 s (glyphs, first tiles); from the cache 0 ms. A
  1600 × 1000 `static` image (z15, korvo, ratio 2) 291 ms on first use of that ratio.

## Renderer (`birdokulo-map`)

- wgpu 30; MSAA 4×; premultiplied alpha; non-sRGB target (colours are written as given); depth buffer
  (`Depth32Float`, also on WebGL 2).
- **Camera:** centre, zoom (within a range the host sets, see "View: projection, fit, zoom range, 2D"), pitch (0–60°) and bearing; perspective with the camera 1.5 viewport heights above the
  centre (vertical field of view 36.9°, as in other web maps). Each tile has a matrix from its own units (x, y in
  `0..4096`, height in metres) straight to clip space, computed in `f64` relative to the camera, so precision holds
  at z18; metres become pixels with the Mercator scale at the tile's latitude.
- **Visible tiles:** the screen's footprint on the ground (a quadrilateral, cut below the horizon) is walked as a
  quadtree; a tile gets the full zoom level up to 1.5 × the camera's distance away, one level less per doubling
  beyond, at most 160 tiles. Pan and zoom intersect the pointer's ray with the ground, so the point under the
  pointer stays there when tilted; labels and the marker are projected the same way.
- Per frame: the ground of every tile (one shared mesh of 16 × 16 cells and a skirt around the edge, lifted onto
  the tile's terrain grid in the vertex shader, depth test and write), then fills of every tile, then line casings
  of every tile, then lines (depth test against the ground, so hills hide what lies behind them, but no depth
  write: drawn in this order – so roads in one tile never lie under fills of the next), then buildings (depth test
  and write), then their outlines, then text and marker; before all that, the buildings' depth as the light sees
  it (the shadow map). Lines are widened on the ground (true width at the centre of the screen). Each tile
  is cut to its square in the fragment shader (a parent standing in for a loading child is cut to the child's
  square and draws no buildings).
- **Buildings** appear from z14.8 and grow to full height by z15.3. One colour per building by its use (walls and
  roof alike); light: half-Lambert from the north-west (0.62–1.0), roofs +8 % (sky), walls darker towards their
  foot (0.7 at the ground, full from 8 m) so that rows of houses keep their depth. In 2D (`set_footprints`) they
  are flat footprints in their colour, unlit, with their outlines, and the terrain is flat.
- **Outlines** (theme `buildings.edges`, `edge_color`): when a tile is uploaded, `edges::outline` sorts the edges of
  its building triangles and keeps those where two faces meet at more than 28° (eaves, a wall's corners, a ridge,
  the joint of two houses in a row) and free edges, but not the foot of a wall or a wall's diagonal; they are drawn
  as 1-pixel lines over the building vertices (a `u32` index buffer of their own), pulled 0.1 % towards the camera,
  in the edge colour with the theme's strength, faded in between 0.35 and 0.9 pixels per metre (about z15 to
  z16.5). Facets of round towers (16 or more) stay smooth. 14.5 ms for a dense z14 tile (Prenzlauer Berg, 155 k
  triangles, 96 k edges; native release, M1 Max; `outline_time`, ignored by default).
- **Shadows** (theme `buildings.shadows`: darkness 0–1): a 4096² depth map (less where the device allows less;
  WebGL 2 guarantees 2048) of the buildings seen from the light (north-west, as the shading), orthographic, over
  the visible ground around the middle of the screen – at most 1.5 km from it, at least 150 m – plus 400 m for tall
  buildings; each tile has a second matrix into it (`light`, computed in `f64` like the camera's). The ground, fills,
  lines and building faces turned towards the light look it up with four filtered comparisons (16 texels; soft
  edges), half a metre out of the surface so that nothing shadows itself, and fade it out towards the rim of the
  box. Faces turned away from the light are dark already and get no second shadow. No shadows in 2D. Costs on an
  M1 Max at 3570 × 1956: about 0.5–1 ms GPU.
- **Lit windows** (theme `buildings.windows`: share 0–1, `window_color`): drawn on walls in the fragment shader –
  storeys every 3.2 m from 1 m up, a window every 2.8 m along the wall, lit or not by a hash of storey, bay and
  wall, more in shops and offices (1.3 ×), fewer in factories (0.3 ×) and churches, none in sheds; unlit ones a
  little darker than the wall; edges smoothed over a pixel; faded in between 0.7 and 1.6 pixels per metre (about
  z16 to z17). No built-in theme lights them (there was a night theme on 2026-12-12, taken out the same day); a
  style of one's own can: `"buildings": {"windows": 0.38, "window_color": "#ffd98c"}`.
  The attribution grows by the sources of the drawn tiles while buildings are shown (`attribution()`, FFI
  `birdokulo_map_attribution_now`, wasm `attribution_now`).
- **Terrain:** each tile's grid goes to the GPU as a uniform (17 × 17 `f32`, dynamic offset); the shader's
  `terrain(p)` is the same triangle interpolation as `TerrainGrid::at`. `Map::set_terrain(0..10)` sets the
  exaggeration (0 flat, 1 true heights, the default; FFI `birdokulo_map_set_terrain`, wasm `set_terrain`, Flutter
  `setTerrain`, web demo `?terrain=`, Flutter demo `BIRDOKULO_DEMO_TERRAIN`). The camera looks at the ground under the
  centre (its height from the loaded tile of the highest level, `Map::ground_height`); labels are projected onto
  the terrain. Hillshade: per pixel on the ground and the fills, light from the north-west, slopes steepened ×3
  for the shading only, strength from the theme (`terrain.hillshade`: cigno 0.5, dark 0.6, amtlich 0.3).
  The source is named while the exaggeration is above 0.
- Style table: a uniform of 64 entries (colour, casing colour, width in pixels) recomputed per zoom from the
  current theme (`style.rs`, `theme.rs`; see "Styles and themes") – changing the look needs no new tiles.
- Labels: glyph atlas from the embedded Noto Sans (fontdue; red = coverage, green = halo), greedy placement on the
  CPU (`labels.rs`), see "Labels" below.
- Tiles: LRU cache of 400 GPU tiles, 12 requests in flight, nearest to the centre first; while a tile loads, its
  nearest loaded parent is drawn instead.
- WebAssembly: WebGPU where the browser has it, WebGL 2 otherwise (`?gl` forces it).

## Styles and themes

The whole look of the map is data: a **style** (JSON) gives every feature class its colour, casing, widths by zoom,
visibility and zoom range, labels their size, colour, halo and capitals, the point symbols their colours, plus the
background and the search marker.
Three themes are built in (`crates/birdokulo-map/themes/`, embedded with `include_str!`): **cigno** (`cigno`,
the default), **korvo** (`korvo`) and **amtlich**.
Switching costs one table upload: no tile is fetched again.

**Easy customisation:** a style may `extend` a built-in theme – or a style of one's own added before (since 0.2) –
and change only what it names. Groups change many
classes at once; groups apply in the order written, then single classes. Example – the light theme with blue
motorways, no forest and dark label halos:

```json
{
  "birdokulo_style": 1,
  "name": "my map",
  "extends": "cigno",
  "groups": { "labels": { "halo": "#00000080", "color": "#ffffff" } },
  "classes": {
    "motorway": { "color": "#3d6b8c", "casing": "#24465e" },
    "forest": { "visible": false }
  }
}
```

**Format, version 1** (JSON Schema for editors: `crates/birdokulo-map/themes/style.schema.json`; the engine's checks in
`theme.rs` are authoritative):

| Key | Value |
|---|---|
| `birdokulo_style` | `1` (required) |
| `id`, `name`, `description` | strings (default id `custom`, name = id) |
| `extends` | id of a built-in theme or of a style added before (`add_style`; chains up to 4 deep, not itself); without it the style must give `background` and a `color` for every class |
| `pair` | `{ "light": id, "dark": id }` – the light and the dark member of a family (both required; not inherited through `extends`). `set_appearance(dark)` switches to the member for the platform's appearance. cigno and korvo are a pair. |
| `background` | colour |
| `marker` | `{ "color", "halo" }` |
| `buildings` | `{ "data_colours": 0…1, "edges": 0…1, "edge_color", "shadows": 0…1, "windows": 0…1, "window_color" }` – `data_colours`: mix of the colour mapped in the data (`building:colour`, tile format v7) into the theme's building colours (0 = theme colours only, the default); `edges`: strength of the outlines in `edge_color` (default 0, black); `shadows`: darkness of building shadows (default 0); `windows`: share of lit windows in `window_color` (default 0, `#ffd98c`) |
| `groups` | `fills`, `buildings`, `lines`, `roads` (minor…motorway), `water` (stream, canal, river), `labels` → properties as for their classes |
| `classes` | class name → properties |
| `symbols` | colours of the point symbols of stations and points of interest (since 0.2.4): `{ "groups": { group → symbol properties }, "icons": { symbol → symbol properties } }` – see "Symbol colours" below |

Properties by kind of class:

| Kind (classes) | Properties |
|---|---|
| fills (`residential`, `industrial`, `grass`, `park`, `forest`, `pitch`, `pedestrian`, `water`) | `color`, `visible`, `min_zoom`, `max_zoom` |
| buildings by use (`building`, `building_residential`, `building_commercial`, `building_industrial`, `building_public`, `building_religious`, `building_transport`, `building_outbuilding`) | same as fills; walls and roof in one colour, lit in the shader |
| lines (`stream`, `canal`, `river`, `coastline`, `boundary_state`, `boundary_country`, `rail`, `path`, `service`, `minor`, `tertiary`, `secondary`, `primary`, `trunk`, `motorway`) | `color`, `casing`, `width`, `casing_width`, `dash`, `visible`, `min_zoom`, `max_zoom` |
| labels (`state`, `city`, `town`, `village`, `suburb`, `hamlet`, `station`, `poi`, `house_number`, `water_name`, `area_name`, `road_name`, `waterway_name`) | `color`, `halo`, `size` (4–64 logical px), `caps`, `italic`, `visible`, `min_zoom`, `max_zoom` |

- **Colours:** `#rgb`, `#rrggbb` or `#rrggbbaa` (sRGB, straight alpha).
- **Colours by zoom** (since 0.2.3): `color` (every kind) and `casing` (lines) also take stops,
  `[[zoom, "#rrggbb"], …]` – at most 16, zooms 0–24 strictly increasing, interpolated linearly in sRGB (alpha
  included), constant outside. The colour is looked up with the widths whenever the zoom changes, so it costs
  nothing per frame. Example – a forest that darkens as one zooms in: `"forest": {"color": [[12, "#dff0b6"], [23,
  "#9ab66d"]]}`.
- **Italic labels** (since 0.2.3): `"italic": true` slants a label's glyphs by about 12° (the angle of Noto Sans
  Italic). Only the upright Noto Sans is embedded, so this is an oblique drawn from it (the quads are sheared, the
  glyphs are the same), not a true italic; it works for point labels and names along lines.
- **Widths:** `[[zoom, px], …]`, at most 16 stops, zooms 0–24 strictly increasing, widths 0–256 logical pixels;
  exponential between stops (linear where one end is 0), constant outside. `casing_width` is the casing beyond the
  line on each side.
- **Dashes** (since 0.2.1): `dash: [on, off]` in logical pixels (each 0–256, both > 0; `[]` or `[0, 0]` solid). The
  distance along each line is computed when a tile is loaded (no format change) and the gaps are cut from the line
  in the shader; the casing stays continuous, so a white railway on a black casing reads as alternating black and
  white. The pattern scales with the
  fractional zoom and restarts at tile edges (a joint can show a short dash; OPEN).
- **Zoom range:** a class is shown while `visible` and `min_zoom ≤ zoom < max_zoom` (defaults 0 and 24). A style can
  only narrow what the tiles hold: each class is in the tiles from its own level of detail (`Class::min_zoom`), and
  buildings rise from z14.8 whatever the style says. A hidden building class is drawn transparent (it still writes
  depth; harmless today, since LoD2 and OSM buildings do not overlap).
- **Symbol colours** (since 0.2.4): `symbols.icons` names single symbols – `station`, `halt`, `stop`, `school`,
  `hospital`, `pharmacy`, `town_hall`, `church`, `worship`, `museum`, `park`, `food`, `cafe`, `shop`, `hotel`,
  `culture`, `attraction`, `university`, `sport`, `police`; `symbols.groups` colours several at once – `all`,
  `transport` (station, halt, stop), `food_and_drink` (food, cafe), `shopping` (shop), `stays` (hotel),
  `culture_and_sights` (museum, culture, attraction), `education` (school, university), `health` (hospital,
  pharmacy), `nature_and_sport` (park, sport), `public_services` (town hall, police), `places_of_worship` (church,
  worship). Groups apply in that order (`all` first), whatever order they are written in, then single symbols.
  Properties: `background` (the disc or square; a colour or colour stops by zoom), `color` (the symbol drawn on it,
  white unless set; colour or stops) and `halo` (around the background; a colour – without it the halo of the name's
  label class, as before). Sizes and shapes are not part of themes. What a style leaves out keeps the colours of the
  theme it extends, and a theme without `extends` starts from the built-in colours (those of cigno), so styles
  written before 0.2.4 draw as they did. Example – one corporate colour for every symbol, transport in another:
  `"symbols": {"groups": {"all": {"background": "#004b87"}, "transport": {"background": "#e30613"}}}`.
- **Validation** (styles are untrusted): at most 256 KiB, JSON nesting 32, duplicate and unknown keys refused (so a
  typo is an error, not a silent default), every number range-checked, the first problem reported with its place –
  `classes.rail.width[1]: zooms must increase from stop to stop`, or `JSON syntax error at line 3, column 14: …`. No
  panics (a mutation test feeds 2 000 mangled styles). The JSON reader is the engine's own (`json.rs`, no serde).

**API:** Rust `Theme::builtin(id)`, `Theme::from_json(text)`, `Theme::builtin_json(id)` (a starting point),
`Map::set_theme(theme)`, `Map::theme()` (`id()`, `name()`, `background()`, `is_dark()` as a hint for the host's
controls). C ABI: `birdokulo_map_themes()` (lines of `id\tname`), `birdokulo_map_set_theme(map, id)`,
`birdokulo_map_load_theme(map, json, len)` + `birdokulo_map_theme_error(map)`, `birdokulo_map_theme_info(map, 0|1)`
(background `0xRRGGBBAA`, dark), `birdokulo_map_theme_text(map, 0|1)` (id, name), `birdokulo_map_theme_json(id)`.
The theme logic lives in Rust only; C ABI and wasm expose the same operations, so a future Flutter plugin and
TypeScript SDK stay thin wrappers, and the demos only draw the switcher. wasm: `WebMap.theme_ids()`, `theme_names()`, `theme_json(id)`, `set_theme(id)`,
`load_theme(json)` (throws the reason), `theme()` → `[id, name, "#rrggbb", "dark"|"light"]`. Snapshot:
`BIRDOKULO_THEME=<id or file.json>`. Demos: a theme menu (web: plus a local style file, `?theme=<id>`; Flutter: plus
pasted JSON, `BIRDOKULO_THEME=<id or path>`); their own controls follow the theme's background.

**Styles of one's own, and light and dark (since 0.2):** `Map::add_style(json)` adds a style with an `id` to the
map's library (at most 64; the same id replaces, a built-in id is refused) without switching to it; later styles may
`extend` it and `set_theme_id(id)` switches to it. A style names its light and dark member with `pair`;
`Map::set_appearance(dark)` switches to the member that fits (a member without a pair of its own keeps its family's),
so an app follows the system's appearance with one call. C ABI: `birdokulo_map_add_style(map, json, len)` (error:
`birdokulo_map_theme_error`), `birdokulo_map_set_appearance(map, dark)` (1 changed, 0 not, −1 unknown id),
`birdokulo_map_theme_text(map, 2|3)` (the pair's light and dark id); `birdokulo_map_set_theme` and `_load_theme` know
the added styles. wasm `add_style`, `set_appearance`, `theme()` with the pair; TypeScript `addStyle`,
`setAppearance`; Flutter `addStyle`, `setAppearance`, `themePair`.

**The palettes, and why:**

- *cigno* – warm paper (`#f4f2ee`), fresher green and blue than before (2026-12-12), roads warm by
  importance; buildings by use in pale, close tones (sand residential, lilac commercial, cool grey industrial,
  ochre public, rose religious, blue-grey transport), so that a district reads by its use without a patchwork.
- *korvo* – night blue slate (`#1a1f27`, since 2026-12-12; before near-black `#16181b`), still one accent,
  no glow, neon or gradients (symbols: see below): minor roads in lighter blue-greys than the ground so streets read at z16, major roads
  in one muted amber that deepens with rank (motorway `#b07d34`), water a dark blue with lighter linework,
  buildings by use in muted mid tones a little lighter than the ground (slate residential, violet commercial,
  grey-teal public, mauve religious). Same widths as cigno (it extends it).
- Symbols (0.2.4): cigno keeps the colours the engine had in code. korvo lightens and mutes them (station
  `#6f9bd1`, hospital `#d9736f`, food `#d9935e`, …) and draws the symbol in its ground colour `#1a1f27` instead of
  white: the built-in colours are dark and saturated (station `#1f3a5f`) and sank into the night ground, while white
  on a lighter disc would glow – the categories keep their hues. amtlich: see below.
- In cigno and korvo (2026-12-12): parks, grass, pitches in greens of their own, pedestrian areas and squares a
  little lighter than the ground, industrial land a cool grey, footways as thin light lines from z15; outlines and
  shadows (cigno 0.3 / 0.22, korvo 0.18 / 0.4; amtlich outlines 0.15, no shadows).
- *amtlich* (reworked in 0.2.3) – after the official German web map, basemap.de Web Vektor in its colour style
  (`bm_web_col`): cream paper, lilac settlement areas that turn a cool grey for industry from z14.5, grey buildings
  with public ones in red-brown, forest that darkens with the zoom, water pale blue with light blue linework, roads
  by their official rank (motorways blue, federal roads orange-yellow, state roads yellow, district and municipal
  roads white, all with grey casings), boundaries as lilac bands with a dashed violet line, railways as plain grey
  lines, labels in dark grey on cream halos with water, area and hamlet names in italic and water names blue. The
  values are taken from the published style (see below); the theme is our own, written for this engine.

**amtlich and the official maps** (researched 2026-12-13). The theme follows the AdV's web map **basemap.de Web
Vektor**, the official topographic web map of the German federal and state surveying offices; where it and the
printed topographic map (DTK25) differ, the web map wins, because it is made for screens and the zoom levels this
engine shows. Colours and widths are facts read from the published style files and written into our own theme; no
style file, sprite, font or symbol was copied.

Sources:

| Source | What it gave | Terms |
|---|---|---|
| [basemap.de Web Vektor, style `bm_web_col.json`](https://sgx.geodatenzentrum.de/gdz_basemapde_vektor/styles/bm_web_col.json) (style version 6.0.0; also `bm_web_gry.json`, `bm_web_top.json`), read 2026-12-13 | every colour, width, dash and font below | basemap.de products under CC BY 4.0, alternatively dl-de/by-2-0 (["Nutzungsbedingungen und Quellenvermerk basemap.de"](https://sgx.geodatenzentrum.de/public/gdz/lizenz/deu/nutzungsbedingungen_basemapde.pdf)); whether the style file itself carries terms of its own is not stated there – **OPEN**. We take values (facts), not the file. |
| ["Dokumentation basemap.de Web Vektor"](https://sg.geodatenzentrum.de/web_public/gdz/dokumentation/deu/basemap.de_web_vektor.pdf) (BKG, as of 2025-03-03) | the three styles: colour (`bm_web_col`, no relief), grey (`bm_web_gry`), relief (`bm_web_top`, hillshade and contours) | as above |
| ["Farbcodetabelle der DTK25 rgb"](https://vermka-rheinhessen-nahe.rlp.de/fileadmin/lvermgeo/testdaten/weitere/Farbcodetabelle_DTK25_rgb.pdf) (LVermGeo Rheinland-Pfalz) | the colour layers of the printed DTK25, for comparison (table below) | public document of a state survey office; only colour values cited |

Zoom levels: the style is written for MapLibre, whose zoom levels count 512-pixel tiles; this engine counts 256
(`WORLD_PIXELS`), so **basemap.de's zoom z is our z + 1** and every stop below was shifted by one. MapLibre dash
lengths are multiples of the line width; ours are pixels, so they were multiplied out at a typical width.

| Feature | basemap.de (`bm_web_col`, its zooms) | amtlich |
|---|---|---|
| background, farmland | `rgb(255,253,238)` | `#fffdee` |
| settlement (`Siedlung`) | `rgb(238,221,255)` at z9 → `rgb(242,236,249)` at z13; from z14 `rgb(242,236,249)` | `residential` the same ramp, z10 → z14 |
| industry and commerce | `rgb(214,210,219)` from z14 (below: settlement) | `industrial` settlement colours, `#d6d2db` from z14.5 |
| grassland, cemeteries | `rgb(223,240,182)` | `grass` `#dff0b6` |
| sport, leisure, recreation | `rgb(230,247,210)` | `park`, `pitch` `#e6f7d2` |
| forest (`Wald`) | `rgb(223,240,182)` at z11 → `rgb(154,182,109)` at z22, fading in z6–8 | `forest` the same ramp (z12 → z23, 30 % at z7) |
| pedestrian zone | `rgb(182,223,210)` (squares `Platz`: white) | `pedestrian` `#b6dfd2` – our class holds both; the pedestrian zone's colour won |
| water areas / water lines | `rgb(210,232,250)` / `rgb(170,204,255)`, line widths by the river's width class | `water` `#d2e8fa`; `stream`, `canal`, `river`, `coastline` `#aaccff`, widths from the 3 m, 12 m and 200 m classes |
| buildings | not public `rgb(168,168,168)`, public `rgb(232,179,158)`; 3D the same at 0.8 opacity | `#a8a8a8`; `building_public`, `building_religious` `#e8b39e` (which of our uses count as public is our mapping; transport stays grey – **OPEN**) |
| motorway | fill `rgb(89,143,236)`, casing `rgb(153,153,153)`; per carriageway 5 px at z14 → 33 px at z20 | `motorway` `#598fec` on `#999999`, the same widths |
| federal road (`Bundesstraße`) | `rgb(255,203,79)` on `rgb(153,153,153)`, 4.5 px at z14 | `primary`, `trunk` `#ffcb4f` (in OpenStreetMap federal roads are mostly `primary`, some `trunk`) |
| state road (`Landes-/Staatsstraße`) | `rgb(255,243,105)` on grey | `secondary` `#fff369` |
| district and municipal roads | white on grey; casing `rgb(202,194,249)` below z12 | `tertiary`, `minor`, `service` white, casing `#cac2f9` → `#999999` at z12–13 |
| footways | grey `rgb(153,153,153)` dashed `[4, 2]` × width, 1 → 4 px | `path` `#999999`, `[6, 3]`, no casing |
| railways | `rgb(102,102,102)` (`rgb(127,127,127)` at low zoom), 1 → 4 px, solid; S-Bahn green, U-Bahn blue, tram red | `rail` `#7f7f7f` → `#666666`, solid, no casing (one rail class: no S-Bahn, U-Bahn or tram colours) |
| boundaries | all levels `rgb(203,159,230)`, solid; state 2 → 9 px, Land 1 → 7 px, Kreis, Gemeinde narrower | the band as casing `#cb9fe6` of the same total width; on it a dashed line in the DTK's violet `#9900ff` (country `[12, 4]`, state `[6, 3]`, dashes our own). The tiles hold only levels 2 and 4 – no Kreis or Gemeinde boundaries (**OPEN**, map data) |
| power lines, pipelines | `rgb(188,111,78)` at 50 %, 1.2 px | `#bc6f4e80`, 1.2 px |
| parcels | not in basemap.de | `#999999`, thin – our own (the cadastre's own catalogue, ALKIS, not checked – **OPEN**) |
| place labels | `rgb(51,51,51)`, Roboto Bold, halo `rgb(255,253,238)` 2 px; districts `rgb(102,102,102)` Roboto Medium | `#333333` on `#fffdee`; `suburb` `#666666`; sizes per class (ours are fixed per class, basemap.de's grow with zoom and population) |
| hamlets (`Wohnplatz`) | Roboto Italic | `hamlet` italic |
| water names | `rgb(68,170,255)`, Noto Sans Italic | `water_name`, `waterway_name` `#44aaff`, italic |
| names of areas, public buildings | `rgb(51,51,51)`, Noto Sans Italic | `area_name`, `poi` italic |
| street names | `rgb(51,51,51)`, Noto Sans ExtraCondensed Light 13 px, white halo | `road_name` 12 px (regular width), halo `#ffffff` |
| states | `rgb(153,0,204)`, Noto Sans Regular | `state` `#9900cc`, no capitals |
| house numbers (`Hauskoordinate`) | black, halo `rgb(201,201,201)` | `house_number` `#000000` on `#c9c9c9` |
| hillshade | none in `bm_web_col` (in `bm_web_top`) | 0.3 where the tiles carry terrain (as before) |

**Fonts:** basemap.de uses Roboto (Regular, Medium, Bold, Italic, Medium Italic) for places and Noto Sans (Regular,
Bold, Italic, ExtraCondensed Light) for everything else, served as glyph files. This engine embeds one face, Noto
Sans Regular, and loads nothing; italic is a slanted oblique of it (`italic`), bold and condensed are not available
– **OPEN** (would need more embedded faces).

The printed **DTK25**, for comparison (layer colours of the state survey office of Rhineland-Palatinate, source
above): black railways and lettering `#000000`; brown road casings, paths, power lines `#660000`; contours
`#cc6666`; water linework and lettering `#0080ff`, water areas `#bfffff`; administrative boundaries `#9900ff`;
buildings `#666666`, public buildings and high-rises `#ff0000`; settlement `#ff99b3`, industry `#cccccc`; farmland
`#ffffe6`; forest `#bff280`; meadows `#e6ffcc`; parks and sport `#99ffb3`; motorways and federal roads `#ffb300`;
state roads `#ffff00`. A DTK-like style of one's own can be written with `extends: "amtlich"` and these colours.

**What still differs from basemap.de** (compared by eye with renders of Berlin, a rural area in the Uckermark, the
Rhine at the Loreley, the Oder border at Frankfurt (Oder), the Frankfurt airport motorways, tilted 3D of Berlin
Mitte; screenshots are not checked in):

- labels: no bold, medium or condensed faces; sizes fixed per class instead of growing with zoom and population;
  no road shields (basemap.de: white bold numbers on blue for motorways, on yellow for federal roads; here the
  numbers run along the line like street names); street-name halos are white, not in the road's colour.
- one class each for railways and boundaries of a level: no S-Bahn, U-Bahn or tram colours, no Kreis or Gemeinde
  boundaries; boundaries are dashed here, solid bands in basemap.de.
- no outlines around lakes and rivers drawn as areas (basemap.de draws them 2–3 px in the line colour);
  `coastline` only.
- no motorway centre line, ramps in the motorway's colour (basemap.de: the same blue), no bridges, tunnels,
  embankments, dams, contour lines, spot heights, area symbols or point symbols of its own. The engine's point
  symbols (stations, museums, …) therefore have no official model: since 0.2.4 amtlich gives them muted colours of
  our own choosing that sit with the palette above (station `#4d6fa3`, a darker shade of the motorway blue's family;
  hospital `#b85c58`; parks `#7a9a5c` near the forest green; places of worship `#8a8a8a`, the grey of buildings;
  culture `#b0708f`; symbols white) – not taken from basemap.de or the DTK.
- buildings: light and outlines (0.15) in 3D, none in basemap.de; buildings rise from z14.8 here, from z16 (our
  z17) there.
- whether basemap.de's look is "the" official look is a choice: the printed DTK series differ (above).

## Labels

Per frame, the labels of the drawn tiles (not of parents standing in) are collected, filtered by their minimum zoom
and the layers the host shows (`set_label_mask`: 1 places, 2 street names, 4 water names, 8 stations and points of
interest, 16 house numbers, 32 stations alone; default 63, all), sorted by priority and placed greedily; a grid of 48-pixel cells indexes the boxes
already taken, so a test costs a few boxes, not all of them.

**Stations alone** (since 0.3.1): bit 32 shows railway stations and halts (subway and light rail too) without the
other points of interest – bus and tram stops are points of interest. A station shows where bit 8 or bit 32 is set,
so a mask without 32 shows exactly what it showed before; `8 | …` keeps stations with the points of interest, `32 |
…` without 8 shows stations and no other points of interest. The default became 63 (all; before, 31 – the same
labels). The terminal's labels in cells use the same layers.

- **Priority:** city, state, town, station, village, suburb, waterway name, street name, hamlet, lake name, point of
  interest, area name, house number; within a class by population or rank (streets: trunk before primary before
  … residential; points of interest: hospital, town hall, museum, school, place of worship, pharmacy, park, stop).
- **Points:** names centred on their point; stations and points of interest have their symbol at the point and the
  name to its right, else to its left, else neither. The same name of the same class is not placed twice within 80
  logical pixels (a station tagged both as a node and as an area).
- **Symbols** are drawn into the glyph atlas from simple shapes (disc or rounded square, and a train, an "H" as on
  German stop signs, a house, a cross, a building with a tower, a church cross, a temple front, a tree, fork and
  knife, a cup, a bag, a bed, a note, a star, a mortarboard, a ball, a shield) with 4 × 4 samples per pixel – no
  icon font, nothing loaded. Background in the symbol's colour with a halo, the symbol on it. The colours come from
  the theme (`symbols`, since 0.2.4; "Styles and themes"); built in, and kept by cigno, by category: transport blue,
  food and drink orange, shopping amber, stays indigo, culture, museums and sights pink, education brown, health
  red, nature and sport green, police dark blue, symbols white.
- **Along lines:** the tile's line is projected to the screen (so names follow the road also when the map is tilted
  or turned); anchors are spread along it every 320 logical pixels, fixed in tile units for the integer zoom
  level, so names do not wander while panning; a tile places only anchors inside its own square. Each glyph sits
  on the line at its arc length, turned to the line's direction; the line is walked backwards where it runs to the
  left, so text is never upside down. A name is left out where neighbouring glyphs turn by more than 0.55 rad or
  the whole name by more than 1.3 rad, where it does not fit on the line, or where a glyph box is taken. The same
  name is not repeated within 180 logical pixels (dual carriageways, the neighbour tile's copy).
- **Hidden by buildings and hills** (since 0.2.1; on by default, `set_label_occlusion(false)` turns it off): when
  the map is tilted (pitch > 1°), each point label and each anchor of a line label is tested before it is placed: a
  ray from the label (lifted onto the ground's height and, where it stands on a building, onto its roof) towards the
  camera is marched in 48 steps (6 m first, then 12 % longer each, up to the tallest building, 400 m) against the
  terrain grid and a 96 × 96 grid of roof heights per tile (built when a tile is loaded from its building triangles);
  a label whose ray hits something is left out. Measured (Berlin Mitte z16.5, pitch 60°, bearing 20°, 1600 × 1000 at
  ratio 2, M1 Max, snapshot): 63 labels left out (63 placed instead of 74), label placement 1.20–1.25 ms with the test
  against 1.09–1.31 ms without (≈ 0.1–0.2 ms, within noise); `birdokulo_map_stat` 8/9 report both per frame.
  Labels hidden so are left out; since 0.2.6 they fade out (below).
- **Fading** (since 0.2.6; `set_label_fade(ms)`, default 200 ms, 0 as before): placement still starts afresh every
  frame, but each placed label has a key – its class, its name and its place in the world (to about 2 m, so the
  same label from tiles of different levels keeps it) – and an opacity that follows it across frames. A label that
  is placed fades in from where it was (new ones from nothing); one that is no longer placed – pushed out by
  another, hidden, out of the view, its tile gone – fades out, drawn from the last frame's quads, moved with its
  anchor (not laid out again) and without taking room from others. Text and halo fade together. Time passes as
  for every animation: with the frames, or with `tick` where the host ticks; while labels fade the map counts as
  animating (`is_animating`, `needs_redraw`), so hosts that draw on demand keep drawing until it settles. A jump
  (`set_view`, `fit_bounds`, a resize, `set_2d`) and the first frame show the labels at once, so snapshots, raster
  tiles and screenshots after `set_view` are as before; an animated move (`ease_to`, `fit_bounds_animated`, a
  fling) fades. The cost: one hash per placed label and a copy of the fading ones' quads (a few hundred vertices);
  not measured separately, within the noise of label placement (OPEN). Street names along lines change their
  anchors at integer zoom levels (see "Along lines"), so there they cross-fade. Since 0.3.0 the host's labels
  (`layer_set_labels`, "Host layers") and the marker fade too, by the same setting and the same step: the marker
  is one more label (moved to another place it jumps, set or removed it fades); host labels keep fading states of
  their own per stage, keyed by layer, feature and text, and are drawn while they fade out from their last quads,
  moved with their point. With 400 host label candidates this adds about 0.05–0.1 ms per frame (the `layers`
  example, not clustered, z11.5: CPU part 1.13–1.23 ms before, 1.22–1.33 ms after – medians of five runs each).
- **Style:** size, colour (by zoom, since 0.2.3), halo, capitals, italic (since 0.2.3) and zoom range per class
  from the theme (`Theme::label`); the symbols' background, symbol and halo colours (by zoom, since 0.2.4) from the
  theme too (`Theme::symbol`), and the marker takes the theme's colours.

### Labels in cells

For a host that writes names as text into character cells – the [terminal](tui.md) – the engine places the same
labels on a grid of cells (since 0.3.0; `cell_labels::place`, `MapState::place_cell_labels`; GPU-free, in the
`MapState` without the feature `gpu`). The cells are the camera's physical pixels (`pixel_aspect` their height over
their width). The same layers (`set_label_mask`), classes, zoom levels and order (priority, then population or rank)
as above; but a name takes whole cells and collisions are cells taken:

- each name keeps one free cell either side; places and points below zoom 10 a row above and below and two cells
  either side, so a country's towns do not crowd; a name that would touch one placed is left out, as is the same
  name within 3 rows and 16 columns of a placed one, and a name on the marker's cell (or the host's markers,
  `keep_clear`);
- points: the name centred on its point, or the symbol on the point and the name two cells to its right;
- along lines: the longest segment whose middle lies in the tile and that holds the name with a cell either side –
  in a row where it runs within 20° of level (on the screen, with the aspect), else a character per column (per row
  where steeper), a step down at each; where none holds it, the line's curve, a character at each cell step, read
  left to right, each next to the last; names with wide characters only in a row;
- the host says how many cells a text takes (`width`: a terminal may draw characters of ambiguous East Asian width
  two cells wide), and gets each name's cells, whether it stands in a row, the theme's colour and halo of its class,
  and its symbol and the symbol's cell; it draws characters, halo and symbol itself.

Nothing fades in cells, and labels hidden behind buildings or hills are not tested (the terminal map is flat).
Taken over in 0.3.0 from the terminal's own placement, which it replaces; its frames came out the same. Not in the C
ABI or WASM (OPEN whether a host of either draws in cells).

## Host layers

An app draws its own data on the map – points, lines, polygons with holes, raster tiles – without building tiles:
the engine takes plain arrays, cuts and triangulates them, clusters points, places their labels among the map's own
and answers which feature is under a finger. Everything lives in `birdokulo-map` (`src/layers/`); the C ABI, wasm and
both SDKs pass it on 1:1. Each layer is its own source with an id the engine assigns (from 1).

**Input** (GeoArrow-like: flat arrays and offsets, no GeoJSON parser in the engine):

- points: `ids[n]` (`u64`), `lon_lat[2n]` (degrees), `tokens[n]` (`u32`, or none: all 0);
- lines: `offsets[n + 1]` from 0 into the points – line `i` is points `offsets[i]..offsets[i + 1]`;
- polygons: `polygon_offsets[n + 1]` into rings, `ring_offsets[r + 1]` into points; the first ring of a polygon is
  its outline, the others are holes (filled even-odd; a closing point is optional).

Setting features replaces those with the same ids; a feature of several parts (a multipolygon) is several features
with the same id – it is hit, selected and removed as one. Tokens are the host's classes (a status, a kind): they
pick a colour from the layer's table and, for points, a symbol, so changing the colours or symbols never needs the
data again. Limits: 65 536 tokens; labels at most 64 characters.

**Drawing.** Features are bucketed by z10 tiles (by the centre of their box) in f32 tile units – no precision loss
at any zoom –, polygons triangulated as in the tiles. Lines and outlines are segments widened on the screen (so their
width is in pixels at every pitch). Points are discs, rings or symbols drawn as quads of a fixed pixel size; since
0.2.6 they are bucketed by z10 tiles too, written into buffers of their own (again when the points, their look, the
symbols or the terrain change) and projected in the vertex shader – a frame does no work per point on the CPU.
Since 0.3.0 the same holds for clusters: at a level a layer clusters at, its points and clusters are bucketed by
z10 tiles (again when the level changes), written into buffers of their own with the clusters' counts as glyphs of
the map's atlas in a second buffer (again when the look, the symbols, the terrain, the pixel ratio or the atlas
change), and projected in the vertex shader (`vs_layer_glyph` for the counts, laid out and rounded to pixels as on
the CPU before); the counts of a layer are drawn after all its discs. Only points with labels are projected on the
CPU each frame – their labels take part in the collision grid of the map's labels, which lives on the CPU (at a
cluster level only the level's single points with labels). Everything is lifted onto the terrain (heights looked up
on the CPU per vertex, again when terrain tiles arrive); in 3D lines and polygons are draped (see "Depth").
Order, from below:

| Stage | Where | What |
|---|---|---|
| ground | after the map's lines, before buildings | rasters, polygons, lines (3D buildings cover them) |
| points | after buildings, before the map's labels | point layers |
| top | after the map's labels | every layer with `above_labels` |

Within a stage the layers' order applies (`layer_set_order`; later is on top), within a layer the input order (points
drawn from buckets: within each z10 tile; since 0.2.6; at a cluster level in the level's order within each z10
tile, the counts above every disc; since 0.3.0).

**Depth** (since 0.2.6): in 3D (terrain shown) host layers test the depth of the ground and the buildings without
writing it, so hills hide what lies behind them. For the test every point of a feature is moved towards the camera
along its ray – by 60 m (`DEPTH_LIFT_METRES`) plus 0.3 % of its distance –, so that features lying on the ground
win against the ground mesh, and buildings near a point (the house a shop is in, the houses along a street) do not
hide it, while hills and buildings farther in front do. A cluster's count is tested at its point's depth; a host
label is left out where the map's label test (see "Labels", hidden by buildings and hills) finds its point hidden.
`"depth_test": false` in a layer's style draws it over everything of its stage, as before 0.2.6. In 2D (`set_2d`),
with flat footprints (`set_footprints`) and with the terrain turned off (`set_terrain(0)`) nothing is tested: every
host layer is drawn over the ground and the footprints, whatever its style says (since 0.3.1; 0.2.6 to 0.3.0 tested
points, lines, polygons and rasters in 2D too, so points over a footprint were hidden at high zoom). Checked headless
by the test `points_over_footprints_are_drawn_in_2d` (a point over a footprint at z18 in 2D, on the machine's GPU
where it has one: Metal on macOS) and `depth_is_tested_only_in_3d` (the decision, without a GPU). Checked on Metal with the `layers` example over the Wetterstein (with the 3D add-on for Germany, pitch 80°):
points and lines behind the ridges are hidden, the others unchanged. WebGPU and WebGL 2 in the browser, in 3D and
in 2D: OPEN (no automated browser check; open the web example with a point layer, once with `?gl`).

**Draped on the terrain** (since 0.3.0): in 3D, a bucket of lines or polygons with any vertex on terrain is cut
along the terrain's grid – the cells of the 17 × 17 grid of the map's highest level (14: about 94 m in Germany)
and their diagonals, as the terrain is triangulated, which hold the grids of every coarser level too – where the
ground departs from the straight edge or the flat triangle by more than 2 m (`DRAPE_TOLERANCE_METRES`): a segment
gets the points where it crosses the grid, the worst first, recursively (as the preparation cuts the map's own
lines, "Terrain"); a triangle is clipped into the cells it covers and kept whole where no corner of a piece departs
from its plane by more than that. A feature larger than 256 cells is cut along a coarser grid (a power of two of
the finest; a polygon of a country does not turn into millions of triangles). The cut ends of a line are not
lengthened by the shader (a translucent line does not overlap itself there). The draped bucket is made when first
drawn in 3D and again when terrain tiles arrive; picking uses it. 2D and ground without terrain are unchanged (the
buckets as before). Measured (`layers` example over the Wetterstein, z13, pitch 60°, bearing 200°, the 3D add-on,
25 000 polygons, 200 lines, 50 000 points clustered; three runs each, 2026-12-16): the bucket's 138 400 triangles
became 343 539, its 174 116 segments 187 041; the first frame 167–191 ms before, 220–263 ms after; GPU 2.95–3.01 ms
before, 3.26–3.28 ms after; CPU part per frame 0.74–0.82 ms before, 0.58–0.64 ms after (medians; the clusters on
the GPU, see "Drawing"); a pick 3.2–4.0 ms before, 3.3–4.4 ms after. Long lines and a large ring across the
Höllental (`BIRDOKULO_LONG=1`) now follow the ground; before they ran straight through the ridges.

**Style** – a JSON object; keys left out keep their value, unknown keys are refused with their path:

| Key | Value | Default |
|---|---|---|
| `visible`, `min_zoom`, `max_zoom` | bool, zoom levels | `true`, 0, 24 |
| `above_labels` | draw over the map's labels | `false` |
| `depth_test` | in 3D, hidden by hills (and by buildings more than 60 m in front; see "Depth"; since 0.2.6) | `true` |
| `color`, `colors` | colour; colours by token (`#rgb`, `#rrggbb`, `#rrggbbaa`) | `#2563eb`, none |
| `opacity` | polygon fill, raster image | 1 |
| `width`, `radius` | line width, point radius in logical pixels: a number or `[[zoom, px], …]` | 2, 5 |
| `stroke`, `stroke_width` | outline of polygons and points | `#ffffff`, 1 |
| `selected` | `{color, stroke, width, radius}` of the selected features | amber, 4, 7 |
| `symbol`, `symbols` | a symbol id for all points, per token (`null`: a disc) | none |
| `anchor`, `symbol_scale` | `center` or `bottom` (pins); scale | `center`, 1 |
| `cluster` | `true`, `false`/`null`, or `{radius, max_zoom, shape: disc\|ring, color, text, size}` | off; 50 px, z14, disc, 26 px |
| `label` | `{size, color, halo, priority: over\|under, min_zoom}` | 12 px, `under` |

`layer_set_colors` sets the token table as numbers (`0xRRGGBBAA`) without JSON; `layer_select` replaces the
selection; `layer_set_visible` is the same as `{"visible": …}`.

**Clusters** (per point layer): greedy, like supercluster – for each level from `max_zoom` down, each point or cluster not
taken yet (in input order) gathers the untaken ones within `radius` pixels; drawn as a disc or ring with the count. A cluster's
expansion zoom is the level at which it splits; `cluster_leaves` lists its points. Rebuilt when the points change
(also after `layer_move_point`).

**Symbols** (per map, by id): an image (RGBA with straight alpha, a pixel ratio, at most 256 × 256) or a shape –
circle, square, triangle, diamond, pin, star, cross – with fill, outline and size, drawn with 4 × 4 samples. A shape
whose fill has alpha 0 is tinted per feature: its fill takes the feature's colour, its outline the layer's stroke.
They live in an atlas of their own (1024², repacked when full or when the pixel ratio changes). Fixed pixel size,
anchored at the centre or the bottom.

**Labels of host points** (`layer_set_labels`) take part in the map's collision grid. Priority `over`: they are placed
before the map's labels, which make room; `under` (default): after them, so they only fill gaps. They never collide
with the host's own symbols (OPEN: that needs every point's box on the screen on the CPU, which the points'
projection on the GPU avoids). At most 400 host label candidates per frame (the first visible ones in drawing
order). Since 0.3.0 they fade in and out as the map's labels (`set_label_fade`; see "Labels", fading).

**Hit testing** – `pick(x, y, radius, max_leaves)` in logical pixels: every visible feature of the host's layers whose
drawn shape lies within `radius`, topmost first (stage, then layer order, then input order backwards). Points by their
drawn disc or symbol, lines by distance to the drawn segments, polygons by containment (holes excluded) or distance
to their outline. It works on the projected shapes, so pitch, bearing and terrain are taken into account. A cluster
is one hit with its id, count, expansion zoom and up to `max_leaves` point ids. Measured: 0.3–3 ms with 50 000 points
and 25 000 polygons loaded (below).

**Raster layers**: XYZ tiles the host fetches. `raster_add(min_level, max_level)`; after each frame
`raster_requests()` names the tiles to fetch (12 at a time per layer); the host answers with
`raster_loaded(layer, z, x, y, rgba, width, height)` – **raw RGBA, straight alpha, rows from the top** (a decoded
PNG; the engine premultiplies it), at most 4096 a side – or `raster_missing`. The engine decodes no image formats.
Until a tile arrives an ancestor (up to 6 levels up) stands in; 256 tiles are kept. Opacity, zoom range and order
come from the style. The TypeScript SDK fetches and decodes tiles itself from a URL template or a function.

**A point the user drags**: `layer_move_point(layer, id, lon, lat)` moves one point in O(1) (a cluster layer is
re-clustered) – best in a small layer of its own, moved on every pointer event. Several markers are a point layer
with symbols.

**Scale**: `metres_per_pixel()` – metres per logical pixel at the centre of the view, across the screen.

**C ABI** (1.2, `birdokulo_map.h`): `birdokulo_map_layer_add(map, kind)` (0 points, 1 lines, 2 polygons, 3 raster)
→ id, `_layer_remove`, `_layer_set_order`, `_layer_info` (kind, count, position), `_layer_set_points`,
`_layer_set_lines`, `_layer_set_polygons`, `_layer_remove_features`, `_layer_clear`, `_layer_set_style(json, len)`,
`_layer_set_colors`, `_layer_select`, `_layer_set_visible`, `_layer_set_labels` (UTF-8 bytes and offsets),
`_layer_move_point`, `_layer_error` (why the last call returned -1), `_layer_buffer(map, words)` (a buffer the
library lends, for hosts without an allocator); `birdokulo_map_cluster_expansion_zoom`, `_cluster_leaves`;
`birdokulo_map_symbol_add_image`, `_symbol_add_shape`, `_symbol_remove`; `birdokulo_map_raster_add`,
`_raster_requests` (`n, then layer, z, x, y` each), `_raster_loaded`, `_raster_missing`; `birdokulo_map_pick` → count,
`birdokulo_map_pick_result` → 7 numbers per hit (layer, id, kind 0 point/1 line/2 polygon/3 cluster, count, expansion
zoom or `UINT64_MAX`, index and number of its leaf ids, which follow the table); `birdokulo_map_metres_per_pixel`.
Input arrays are copied. wasm: the same names on `WebMap` with typed arrays; TypeScript: `addLayer`, `setPoints`,
`setLines`, `setPolygons`, `setLayerStyle`, `setLayerColors`, `select`, `setLabels`, `movePoint`, `addShapeSymbol`,
`addImageSymbol`, `addRasterLayer(urlTemplate | fn)`, `pick`, `metresPerPixel`; Flutter: the same on `MapEngine`
(extension `MapLayers`), the app answers `rasterRequests()` itself.

**Recipe** (TypeScript; the Solid example does this with `?layers`):

```ts
const sites = map.addLayer("points", {
  colors: ["#dc2626", "#16a34a"],
  cluster: { radius: 50, max_zoom: 15 },
  symbols: [null, 1],
  anchor: "bottom",
});
map.addShapeSymbol(1, "pin", 22); // transparent fill: takes each point's colour
map.setPoints(sites, ids, lonLat, status); // status 0 or 1 per point
map.setLabels(sites, ids, names);
canvas.addEventListener("click", (e) => {
  const [hit] = map.pick(e.offsetX, e.offsetY, 6, 10);
  if (hit?.kind === "cluster") map.setView(lon, lat, hit.expansion_zoom!);
  else if (hit) map.select(hit.layer, [hit.id]);
});
```

**Measured** (M1 Max, Metal, 1200 × 800 at ratio 2, Berlin, `cargo run --release -p birdokulo-map --example layers`
with 25 000 polygons – every fifth with a hole –, 200 lines, 50 000 points, 2 000 labels; 2026-12-12):

| | Frame (draw + read back) | CPU | GPU |
|---|---|---|---|
| no host data, z11.5 | 8.1 ms | 0.46 ms | 1.5 ms |
| clustered, z11.5 | 5.3–6.5 ms | 0.5–1.4 ms | 3–4 ms |
| not clustered, z11.5 | 16 ms | 7–9 ms | 6–7 ms |
| z16.3, pitch 55, bearing 30, with a raster layer | 9.5 ms | 2.4 ms | 2.0 ms |

Handing over all of it: 11–12 ms; the first frame (bucketing, triangulation, clusters, upload): 105–146 ms against
31 ms without host data; a pick 1.7–3 ms (44 or 165 hits). 50 000 points drawn unclustered cost about 8 ms of CPU
per frame (projection on the CPU) – smooth with clustering, borderline without. Since 0.2.6 they are projected on the
GPU (see "Drawing"): the same benchmark on 2026-12-16 (same machine, best of five runs each, old and new build in
turn on a heavily loaded machine – the absolute numbers are higher than above, compare within a row):

| | CPU before (0.2.5) | CPU after (0.2.6) | Frame before | Frame after |
|---|---|---|---|---|
| not clustered, z11.5 | 3.7–5.1 ms | 1.5–1.8 ms | 15–19 ms | 10–16 ms |
| clustered, z11.5 (still on the CPU) | 0.73–0.81 ms | 0.72–0.75 ms | 5.9–6.9 ms | 6.0–7.6 ms |
| not clustered, z16.3, pitch 55, bearing 30 | 2.5–2.6 ms | 1.5–1.7 ms | 8.4–11.9 ms | 7.6–8.3 ms |

The GPU part did not grow measurably (its numbers vary by a factor of two between runs here). In the
browser pane (WebGPU and WebGL 2) the Solid example with 5 000 points and 300 polygons ran and picked (0.3–0.9 ms).

Clusters on the GPU (0.3.0), the same example on 2026-12-16 (same machine, loaded by other jobs; 100 frames per
run, five runs of the old and the new build in turn; the CPU part per frame, median and best of each run):

| | Before (0.2.6) | After (0.3.0) |
|---|---|---|
| clustered, z11.5 | median 0.85–0.93 ms, best 0.62–0.72 ms | median 0.83–1.00 ms, best 0.67–0.71 ms |
| clustered, z13, 500 000 points | median 1.25–1.37 ms, best 1.02–1.11 ms | median 1.26–1.42 ms, best 0.90–1.00 ms |
| clustered, z13, pitch 60, terrain (Wetterstein, 3 runs) | median 0.74–0.82 ms | median 0.58–0.64 ms |

Without terrain clusters cost little on the CPU before (tens to a few thousand nodes per level): no difference
within the noise; the work per frame no longer grows with a level's nodes. In 3D the CPU no longer
checks and projects every node with its height each frame. The drawing differs from 0.2.6 in a few count labels by a
pixel (the GPU projects in f32 what the CPU projected in f64, rounding to a pixel can fall the other way).

## Measurements

Preparation, Germany (`germany-latest.osm.pbf`, 2026-12), M1 Max (10 cores):

| Step | Time |
|---|---|
| pass 1 (relations) | 15.3 s |
| pass 2 (ways) | 11.7 s |
| pass 3 (nodes: 83.6 million positions, 91 639 places) | 17.9 s |
| merging and assembly (5 087 173 ways → 1 657 358 lines; 1 864 020 areas) | ≈ 14 s |
| tiles z0–14 | ≈ 19 s |
| **total** | **79 s** (93 s wall clock including the build), peak RSS 6.9 GB |

Output: 212 769 tiles, **3.58 GB** uncompressed (z5: 4 tiles, 0.25 MB; z8: 16.7 MB; z10: 132 MB; z12: 569 MB;
z13: 917 MB; z14: 158 326 tiles, 1.64 GB). The peak memory was above the 4 GB of a target server (0.2.6: 5.3 GB peak
footprint for the base of Germany with buildings). 0.3.0: 2.8 GB peak RSS on Linux, 4.2 GB peak footprint on
macOS ("Memory of the preparation, 0.3.0"); a run on a server with 4 GB itself is **OPEN**.

Frame time (GPU draw plus readback, headless, median):

| View | Size | Frame | Triangles |
|---|---|---|---|
| Germany z5.6 | 1200×1400 | 0.83 ms | – |
| Germany z6 | @2× | 1.00 ms | – |
| Brandenburg z9 | – | 1.03 ms | 143 k |
| Berlin z11 | 1200×900 @2× | 0.91 ms | 97 k, 50 labels |
| Berlin z15.5 | – | 0.72 ms | – |

CPU time per frame 0.1–0.2 ms. In the browser (WebGPU, browser pane, 800×600): 0.5 ms at Alexanderplatz, 3.7 ms on
the Germany overview; WebGL 2 via ANGLE: about 20 ms on the first frames (OPEN: measured with a readback-style
timer, not with GPU timestamps). Flutter (macOS): engine 1.2–2.3 ms, copy into a Flutter image 6.5–11 ms. Wasm
module: 5.6 MB (2.1 MB gzip).

### 3D (2026-12-11)

Preparation, Germany with buildings in two boxes (Berlin Mitte 13.35–13.45 E / 52.49–52.54 N, Ottobrunn
11.62–11.71 E / 48.04–48.09 N) and the LoD2 file `696_5326.gml` (2 × 2 km, 30 MB): building passes 10.7 s + 13.4 s,
46 983 OSM buildings, 2 044 LoD2 buildings (0 skipped), which replace 1 336 OSM buildings; total 106 s (125 s wall
clock), **peak RSS 6.5 GB** (no more than before: only nodes inside the boxes are kept). The same box over Berlin
Mitte alone, from the Brandenburg extract: 10 391 buildings, 7 s, 688 MB.

Frame time (headless, draw plus readback, median of 30, M1 Max):

| View | Size | Frame | CPU | Triangles |
|---|---|---|---|---|
| Berlin Mitte z16, straight down | 1200×800 @2× | 1.77 ms | 0.59 ms | 73 k |
| Berlin Mitte z16, pitch 55°, bearing 330° | 1200×800 | 2.20 ms | 0.73 ms | 307 k |
| Berlin Mitte, same | 2048×1536 @2× | 4.34 ms | 0.53 ms | 307 k |
| Ottobrunn z16.3, pitch 55°, LoD2 | 1200×800 | 1.97 ms | 0.60 ms | 298 k |
| Ottobrunn z17.6, pitch 60°, LoD2 | 1200×800 | 1.68 ms | 0.56 ms | 130 k |

Browser pane (1024×768 @2×), time of `render()` in JavaScript while turning: WebGPU 0.2–0.6 ms, WebGL 2 (ANGLE
Metal) 0.5 ms; GPU time is not measured there (OPEN: timestamp queries). Flutter (macOS, release): engine
2.2–2.9 ms, copy into a Flutter image 14–21 ms at about 1600×1200 (0.2.2; the copy dominated). Since 0.2.3 the
frame goes to Flutter as an IOSurface texture: 5.2–5.7 ms per frame against 11.3–11.5 ms for the RGBA path, measured
the same way at 1600 × 1200 (see "Flutter without a copy").

### Buildings for all of Germany (2026-12-11)

`build --buildings --lod2-by 696_5326.gml` on `germany-latest.osm.pbf` (M1 Max, 8 bands):

- **Time:** 404 s in all (424 s wall clock, of which `/usr/bin/time` user 2 311 s); the building stage 310 s –
  pass 1 12.6 s, then 36–39 s per band (about 58 M nodes each).
- **Memory:** peak RSS **6.8 GB** (`/usr/bin/time -l`); sampled every 2 s: 5.7 GB in the main stage, 6.2 GB in
  the building stage. The building stage frees the main stage's data first, so the peak does not add up.
  More bands lower the building stage's peak (two passes more per band).
- **Output:** 39 895 290 buildings from ways, **31 154 from multipolygon relations** (28 603 relations; these were
  all missing before, together with every feature tagged both `building` and `building:part`), 420 807 parts,
  118 366 outlines left out because parts cover them, 2 044 LoD2 buildings replacing 1 340 OSM ones;
  **39 808 782 drawn**, 0 over the per-tile budget, 15 149 incomplete (a member way or node missing from the
  extract or outside the band's margin). Tiles: 212 817 files, **10.9 GB** (was 3.6 GB without buildings; +7.3 GB
  in 138 565 z14 tiles, about 183 bytes per building).

Frame time with these tiles, pitch 55°, z15.5 (headless 1600×1000 @2×, draw plus readback, median of 30):

| View | Headless | Triangles | Flutter engine | Browser `render()` WebGPU / WebGL 2 |
|---|---|---|---|---|
| Berlin Mitte | 1.64 ms | 420 k | 3.6 ms | 0.2 / 0.6 ms (575 k) |
| Essen | 1.56 ms | 379 k | 3.0 ms | 0.4 ms (510 k) |
| München Altstadt | 1.70 ms | 424 k | 3.7 ms | 0.3 / 0.5 ms (478 k) |
| Museumsinsel z16.6 | 1.33 ms | 231 k | 2.5 ms | 0.9 ms |

The browser figure is CPU time in JavaScript while turning (the pane was hidden, so frame rates are throttled and
GPU time is not seen); Flutter adds 8–14 ms to copy the frame into an image.

### Roofs, colours, compression (2026-12-11)

Brandenburg extract with the buildings of central Berlin (`--buildings-bbox 13.36,52.50,13.44,52.535`, M-series Mac):
13 346 buildings drawn, 1 532 with a roof shape, 150 resolved past their strip, 0 incomplete; buildings +2.7 MB
compressed (+5.5 MB before), the whole set 201.7 → 113.0 MB, 23 s, 667 MB peak. `pack`: 21 175 tiles in 0.6 s,
directories 0.4 MB. Snapshot of the Fernsehturm (native, Metal): frame 2.1 ms, GPU 0.48 ms. Web demo from the archive
(`?archive=`, WebGPU): 0.9 ms CPU per frame, 239 k triangles; first view after 4 range requests (start, `meta.json`,
leaf directory, tiles).

### Labels (2026-12-11)

Preparation of `germany-latest.osm.pbf` with labels (M1 Max; buildings only in two boxes, Berlin Mitte and München
Altstadt; the machine was shared with other jobs – load average 50–70 – so times are rough):

| | without labels (`a88592d`) | with labels |
|---|---|---|
| time (wall clock; of it the building boxes ≈ 240 s) | 376 s | 344 s |
| without buildings: reading + tiles | 77 s + ≈ 30 s | 70 s + ≈ 25 s |
| peak RSS | 6.5 GB | **10.1 GB** |
| node positions | 83.6 M | 118.5 M |
| tiles | 212 769, 3 591 MB | 213 373, **4 269 MB** (+678 MB, +19 %) |
| z12 / z13 / z14 | 569 / 918 / 1 640 MB | 573 / 935 / 2 296 MB |

Labels: 3.8 M named ways joined into 1.70 M named lines, 609 694 point labels (stations, points of interest, named
areas), **20.9 M house numbers** (16.9 M on building ways, the rest on nodes); collected in the existing passes in
3.3 s. Nearly all the growth is in z14 (house numbers and street names; +656 MB). The peak memory grows by 3.6 GB:
35 M more node positions (two per numbered building) and the house numbers themselves (24 bytes each; they go into
their tiles by index, not as pieces, which saved about 1 GB; 16 bytes each since 0.3.0). An 8 GB runner could no
longer prepare Germany; since 0.2.6 the base peaks at 5.3 GB footprint, 6.1 GB RSS ("Memory of the preparation,
0.2.6"), since 0.3.0 at 4.2 GB footprint, 2.8 GB RSS on Linux ("Memory of the preparation, 0.3.0").

Brandenburg with a box of buildings over Berlin Mitte: 205 → 241 MB of tiles, peak RSS 722 → 958 MB, 24 → 20 s.

Frame time (headless, 1200×800 @2×, draw plus readback, median of 30; same machine under load, so absolute values
are about twice those above – compare the columns, not with other tables):

| View | without labels | with labels | labels placed |
|---|---|---|---|
| Berlin z11 | 4.2 ms (CPU 2.4) | 4.5 ms (CPU 2.7) | 45 → 48 |
| Berlin z13 | 2.1 ms (CPU 0.3) | 3.3 ms (CPU 0.7) | 6 → 23 |
| Berlin Mitte z15 | 2.8 ms (CPU 0.3) | 4.2 ms (CPU 0.9) | 2 → 37 |
| Berlin Mitte z16, pitch 55°, bearing 330° | 3.4 ms (CPU 1.0) | 4.7 ms (CPU 1.0) | 2 → 41 |
| Berlin Mitte z17 | 2.3 ms (CPU 0.5) | 4.0 ms (CPU 1.3) | 1 → 43 |
| München Altstadt z16 | 3.6 ms (CPU 0.7) | 5.3 ms (CPU 1.2) | 2 → 41 |
| München Altstadt z16, pitch 55° | 5.1 ms (CPU 0.9) | 6.3 ms (CPU 1.4) | 2 → 46 |

Placement costs 0.4–0.9 ms of CPU per frame (every frame places again; caching the projected lines between frames
is OPEN). Flutter (macOS, release): engine 6.9 ms on the first frame with labels at Berlin Mitte z16.5 (CPU 4.2 ms:
glyphs and symbols are rasterised on first use), copy into a Flutter image 13 ms. Web: the wasm module and the
demo build; not measured in a browser (OPEN).

### Terrain (2026-12-11)

Brandenburg with the buildings of Berlin Mitte and `--terrain` (BKG DGM200), Apple M1 Max: 34 694 tiles (10 116 of
them terrain only), 175.0 MB (without terrain 131.4 MB; z14 66 → 102 MB, mostly fills cut along the grid in hilly
moraine land – cutting at every cell edge instead of where the ground bends gave 449 MB), 29 s, peak RSS 0.97 GB;
archive 175.7 MB. GPU per frame: 0.93 ms at the Fernsehturm (z16.3, pitch 50, 237 k triangles), 2.6 ms in the browser
(WebGPU) over the hills east of Müllrose (z13.2, pitch 60, exaggeration 3). CPU times of this run are not comparable:
the machine ran at a load average of about 40.

### Germany with LoD2 and terrain (2026-12-11)

`build --buildings --building-bands 32 --terrain dgm200 --lod2 <state>=…` for the 14 states with CityGML (bw, by,
be, bb, hb, hh, he, mv, ni, nw, rp, sn, st, sh) on `germany-latest.osm.pbf`, M1 Max, the machine shared with other
jobs (load average 25–45). Downloads not complete: Niedersachsen 28 993 of 37 928 files, Nordrhein-Westfalen
10 402 of 35 022, Rheinland-Pfalz 4 979 of 5 266; Sachsen without the 20 HTML pages; Thüringen and Saarland none.

- **Time:** 1 800 s in all (user 12 341 s): LoD2 index 33.6 s (142 812 documents), reading 100 s, building stage
  1 647 s – 32 bands of 34–85 s, of it reading the band's LoD2 13–33 s.
- **Memory:** peak RSS **14.9 GB**; about 2.3 KB per LoD2 building in memory, so the band's models (1.3–2.0 M)
  take 3–5 GB.
- **Output:** **47 175 430 LoD2 buildings**, which replace 27 815 883 OSM buildings; 59 163 273 buildings drawn,
  4 380 left out by the per-tile budget; 215 238 tiles, **10.6 GB** (z12 352 MB, z13 681 MB, z14 9.1 GB; the
  building stage +7.6 GB – about as much as with OSM buildings alone, since LoD2 meshes replace extruded outlines
  and roofs). `pack`: one archive of 10 633 MB (directories 4.3 MB) in 15.8 s, 116 MB peak.

Frame time, pitch 55°, z15.5 (Museumsinsel z16.6), headless 1600×1000 @2×, median of 30 (machine under load):

| View | Triangles | Frame / CPU / GPU, flat | Frame / CPU / GPU, terrain ×1 |
|---|---|---|---|
| Berlin Mitte | 761 k | 3.27 / 1.31 / 1.37 ms | 2.41 / 1.22 / 0.64 ms |
| Museumsinsel z16.6 | 651 k | 1.83 / 0.89 / 0.28 ms | 1.92 / 0.96 / 0.42 ms |
| Essen | 617 k | 3.21 / 1.87 / 0.45 ms | 3.79 / 2.09 / 0.60 ms |
| München Altstadt | 1 332 k | 4.29 / 2.17 / 0.73 ms | 3.99 / 2.13 / 0.96 ms |

**Complete data, same day (late):** all files of the 14 states (ni 37 928, nw 35 022, rp 5 266, sn 4 938 – the 20
pages were "Bad Gateway" answers, fetched again; every GML ends with its closing tag, every ZIP passes its CRC
check), with the tower rule above. Output to `.local/data/map/de` beside the repository, archive `de.bmap`:

- **Time:** 1 931 s (user 13 464 s): LoD2 index 38.3 s (171 868 documents), reading 104 s, building stage 1 779 s.
- **Memory:** peak RSS **16.7 GB** (footprint 13.9 GB).
- **Output:** **54 944 418 LoD2 buildings**, which replace 32 925 305 OSM buildings; 118 models give way to OSM
  towers; 61 822 721 buildings drawn, 4 380 left out by the per-tile budget; 215 238 tiles, **11.15 GB**. `pack`:
  11 155 MB in 19.3 s.
- **macOS app** on this archive (release, about 1600×1200): Berlin Mitte z15.9 pitch 50 engine 5.3 ms (GPU 1.5 ms,
  651 k triangles), München Altstadt z16.2 pitch 55 5.9 ms (GPU 2.3 ms, 1 084 k), Stuttgart TV tower from a search
  5.0 ms (GPU 1.3 ms); the copy into a Flutter image adds 10–17 ms.

**Format 7, 2026-12-12** (buildings by use, OSM outlines tested at interior points): same inputs and command.
2 100 s (user 13 516 s), building stage 1 943 s; peak RSS 17.2 GB (footprint 11.3 GB); 54 944 418 LoD2 buildings
now replace **34 228 679** OSM buildings (1.3 M more: the slabs that stood inside LoD2 blocks), 173 models give way
to OSM towers, 60 519 432 buildings drawn, 4 240 over budget; 215 238 tiles, `pack` 10 978 MB in 20.2 s. The macOS
app: Berlin Mitte z16.3 pitch 55 engine 4.1 ms (GPU 4.3 ms on a busy machine), München Altstadt z16.4 5.0 ms
(GPU 3.4 ms, 891 k triangles), Essen 5.6 ms (GPU 1.3 ms). Screenshots in `.local/data/map/screenshots/`.

**Format 8, 2026-12-12 (late)** (new fills, paths and service roads, more points of interest; outlines, shadows
and windows are the client's): same inputs and command. 2 092 s, peak RSS 19.2 GB (footprint 17.0 GB; +2 GB for
the new areas and ways); buildings unchanged (54 944 418 LoD2, 60 519 432 drawn); 215 441 tiles, `pack`
**12 671 MB** in 20.7 s (+1.7 GB: footways and service roads in z14 tiles, the new fills; tracks left out). The
macOS app (3570 × 1956, outlines and shadows on): München Altstadt z16.4 pitch 55 GPU 5.9 ms (1 422 k triangles),
Hamburg z16.3 korvo GPU 4.4 ms, Köln z16.6 pitch 60 with lit windows (the night theme of that day) GPU 7.4 ms (1 268 k), Berlin Mitte z16.2
GPU 6.7 ms. Web demo checked in WebGPU and WebGL 2 (the Claude desktop app's browser pane, M1 Max; on the Berlin test set): shadows, outlines, windows, footways.

### 2D base map for Germany (2026-12-12)

Variant (a): `build --input germany-latest.osm.pbf --out de-2d --buildings --building-bands 16` – OSM only, no LoD2,
no terrain; M1 Max, `/usr/bin/time -l`, the machine shared with other jobs (load average 25–55), RSS sampled every
2 s besides.

| Run | Time | Peak RSS | Peak footprint | Output |
|---|---|---|---|---|
| 0.2.0 code | 990 s (user 4 596 s) | 17.6 GB | 17.1 GB | 213 696 tiles, 7 578 MB |
| 0.2.1, first run (sea still guessed) | 983 s | **11.9 GB** | 13.0 GB | 243 172 tiles, 7 597 MB |
| 0.2.1, final | 761 s (user 4 529 s) | 15.4 GB | **13.5 GB** | 213 715 tiles, 7 593 MB; `pack` 7 597 MB in 15.7 s |

Reading 85–123 s (pass 3 with 187 M node positions about 30 s), z0–z14 without buildings 56 s (z14 159 080 tiles,
2.27 GB), buildings 16 bands 613–842 s (39.8 M drawn, +3.67 GB). The node positions are now written straight into
a packed table (8 bytes per needed node) instead of a list of (index, position) pairs, and the ways' node lists
are moved, not copied – that lowered the peak footprint by about 4 GB. RSS varies between runs by more than that
(macOS keeps freed pages while there is no pressure); the footprint is the steadier number. The peaks are while
the node positions and labels are read (about 13 GB sampled) and when z14 is written (11–14 GB) – all lines,
areas and labels of Germany are in memory together then; the building bands stay at 5–7 GB.

**8 GB was not reached here (0.2.2: see "Split maps for Germany"; 0.2.3: "Memory of the preparation, 0.2.3"; reached
in 0.2.6: "Memory of the preparation, 0.2.6").** More `--building-bands` lower only the building stage, which is below 8 GB already.
What would: writing z14 (and z13) in column strips instead of all pieces at once, and keeping way node lists on
disk between passes (both in `crates/birdokulo-map-prep`, not done). The tile set itself is unchanged by this:
`.local/data/map/de-2d` and `de-2d.bmap` beside the repository. The 3D variant (b) was not built again; its last
measurement is above (1 931 s, 16.7 GB, 11.15 GB).

### Split maps for Germany (2026-12-13)

Base and 3D add-on (see "Split maps: base and 3D add-on") from `germany-latest.osm.pbf` (data of 2026-12-09), M1 Max,
`/usr/bin/time -l` (peak memory footprint; RSS sampled every 2 s besides). Base: `build --buildings
--building-bands 16 --water water`; the rows show the memory work of 0.2.2 step by step (same output each time:
257 286 tiles, 7 599.8 MB).

| Base run | Time | Peak RSS | Peak footprint |
|---|---|---|---|
| 0.2.1 code with `--water` | 1 284 s | 13.6 GB | 13.9 GB |
| packed points, column strips, compact way node lists | 823 s | 10.7 GB | 9.8 GB |
| node id list allocated once | 689 s | 11.0 GB | 9.0 GB |
| line joining streamed, `--strips 16` (a map of lists for the ends) | 825 s | 11.8 GB | 11.6 GB |
| **final:** compact node ids, one buffer for the ways' node lists, sorted end list | 1 407 s (beside the add-on build) | 9.4 GB | **8.8 GB** |

The final base: `pack` 7 605.0 MB in 30 s (`.local/data/map/de-0.2.2-base.bmap` beside the repository).
Reading takes 82–118 s; the peak is at its end, while the lines and areas are resolved: the node positions
(187 M, 8 bytes each), the node ids (4 bytes each) and the features built from them (about 3.1 GB) are in memory
together. Writing z0–z14 stays below 6.5 GB RSS (strips), the building bands below 7.7 GB. The footprint varies between runs by
1–2 GB (the fourth row; macOS keeps freed pages while there is no pressure), so single runs are a rough guide.
Reading alone (`--max-zoom 10`): 10.3 GB before the last three steps, 9.4 GB with compact node ids, 9.2 GB with
point lists allocated at their size, 8.9 GB with one buffer for the node lists.

**8 GB was not reached for the base in 0.2.2:** 8.8 GB (8.2 GiB); 0.2.3 and 0.2.6 below. What would get there: keeping the house numbers and
named lines of the way pass in buffers too (20.9 M house numbers), resolving areas and lines in batches and freeing
each batch's node lists, or writing the node positions to a file and mapping it (`mmap` needs `unsafe`, not allowed
outside `-map-ffi`).

**3D add-on:** `build --addon-of de-0.2.2-base --terrain dgm200_utm32s.tif --buildings --lod2 <state>=… ` for the
14 states with LoD2 here (bb, be, bw, by, hb, he, hh, mv, ni, nw, rp, sh, sn, st), DGM200. With
`--building-bands 32` a band holds about 2 M LoD2 buildings and the RSS reached 26 GB (run stopped after 14 bands);
the LoD2 models, not OSM, set the memory of the add-on. With `--building-bands 128` (2026-12-13, beside other builds for its first 25 minutes): 6 212 s (user 34 229 s),
peak RSS 19.8 GB, **peak footprint 16.8 GB**; 210 031 tiles, 7 951.9 MB (`pack` 7 956.1 MB in 15 s,
`.local/data/map/de-0.2.2-3d.bmap`); 54.9 M LoD2 buildings replacing 34.2 M OSM ones, 60.5 M drawn, 2 772 tiles over
budget (the full build of 0.2, `de`: 54.9 M, 34.2 M, 60.5 M, 4 240 over budget). The RSS rises by 10–15 GB while a band's LoD2 documents
are read (about 2 000 per band, several MB of CityGML each) and falls again band by band. This run used the code
before the last change, which keeps a LoD2 model's surfaces in one 32-bit block: measured on all of
Nordrhein-Westfalen in one band (11.9 M LoD2 buildings) that lowers the peak footprint from 39.3 to 28.1 GB; the
Germany add-on with it alone was not measured (OPEN): 0.2.3 streams the documents as well, measured below.

**Snapshots** (`.local/data/map/screenshots/2026-12-13-0.2.2-*`, cigno, 1200 × 800): the base alone, base with
add-on, and the full set of 0.2 (`de`) at Berlin-Mitte z14 flat, Berlin-Mitte z16 tilted (55°), München z16 tilted,
and the Alps near Garmisch z11 tilted (60°). Base with add-on and the full set look the same – buildings, roofs,
terrain and the draped roads and areas; the differences are labels (the extract is newer than the full set's and
placement differs slightly). Triangles drawn, base + add-on / full set: Berlin tilted 905 625 / 905 609, München
1 401 064 / 1 400 868, Berlin flat 286 607 / 286 761, Alps 137 271 / 137 278. Tiles read, merged and uploaded:
202 / 223 ms, 310 / 337 ms, 576 / 725 ms, 66 / 26 ms. The base alone (flat, OSM buildings): Berlin tilted 450 958
triangles in 73 ms.

### Memory of the preparation, 0.2.3 (2026-12-13)

The same inputs as "Split maps for Germany" (`germany-latest.osm.pbf` of 2026-12-09, water polygons, DGM200, the LoD2
models of 14 states), the same commands; M1 Max, `/usr/bin/time -l`, the machine shared with other jobs (load
average 30–270). Output as in 0.2.2 (the line joining was never deterministic: its count varies by a few hundred
lines between runs of either version).

| Run | Time | Peak RSS | Peak footprint |
|---|---|---|---|
| 0.2.2, final (above) | 1 407 s | 9.4 GB | 8.8 GB |
| labels first, inputs dropped once used, lists shrunk | 1 039 s | 8.1 GB | 8.5 GB |
| + node lists by position, node id list dropped, packed label lines | 753 s | 9.4 GB | 8.3 GB |
| + node lists rewritten in place | 801 s | 9.1 GB | 8.7 GB |
| **final:** + node ids collected by ranges – `--building-bands 16` | 665 s, 692 s | 8.8 GB, 8.7 GB | **8.5 GB, 8.0 GB** |
| **final** – `--building-bands 32` | 1 101 s, 1 105 s | 8.6 GB, 8.7 GB | **7.7 GB, 7.7 GB** |

Reading alone (`--max-zoom 10 --water`): 8.8 GB before, **7.3 GB** with the final code. The peak now sits either at
the end of reading or in the building bands (RSS rising band by band to 8.5 GB, then falling: freed memory the
allocator keeps), so the runs differ by half a gigabyte; 32 bands (29 s each) bring both runs to 7.7 GB for about
7 minutes more. Output unchanged: 257 286 tiles, 7 599.8 MB, `pack` 7 605.0 MB in 27 s
(`.local/data/map/de-0.2.3-base.bmap` beside the repository).

**3D add-on** (the 14 states' LoD2, DGM200, `--building-bands 128`, built with the streamed LoD2 before the last two
reading changes): 6 133 s (user 35 809 s), peak RSS 3.2 GB, **peak footprint 1.8 GB** (0.2.2: 16.8 GB); 210 031
tiles, 7 951.9 MB (`pack` 7 956.1 MB in 19 s, `.local/data/map/de-0.2.3-3d.bmap`); 54 917 194 LoD2 buildings
replacing 34 210 007 OSM ones, 60 512 411 drawn, 2 772 over budget – the same counts as 0.2.2. A band reads 900–2 800
LoD2 documents (5–50 s) and the extract twice, and takes 34–107 s, 47 s on average. Fewer bands, now that memory
allows, and bands by the LoD2 documents' density would make it faster (not measured, OPEN).

### Memory of the preparation, 0.3.0 (2026-12-16)

The runs of "Memory of the preparation, 0.2.6" again: the base of Germany (`germany-latest.osm.pbf` of 2026-12-09,
`--buildings --building-bands 16 --water`), alone and with the nine neighbours' bands as context. macOS: Apple M1
Max, 10 cores, 64 GB, `/usr/bin/time -l`, the machine shared with other builds (load average 50–240, so the times
are long). Linux: the same build for aarch64-linux (glibc), run in a virtual machine with 6 cores and 12 GB on that
host (`time -v`, the extract and the water polygons copied in). GB here, and in the goal of 4 GB, are 10⁹ bytes as the
tools print them (4.2 GB = 3.9 GiB):

| Run | Time | Peak footprint | Peak RSS | Tiles | Size |
|---|---|---|---|---|---|
| 0.2.6, macOS (2026-12-16) | 739 s | 5.3 GB | 6.1 GB | 257 286 | 7 599.4 MB |
| **0.3.0, macOS** | 1 138 s | **4.2 GB** | 4.7 GB | 257 286 | 7 599.4 MB |
| **0.3.0, Linux** | 1 151 s | – | **2.8 GB** | 257 286 | 7 599.4 MB |
| 0.2.6, nine neighbours, macOS | 777 s | 5.6 GB | 6.6 GB | 319 804 | 7 699.1 MB |
| **0.3.0, nine neighbours, macOS** | 928 s | **4.9 GB** | 7.0 GB | 319 804 | 7 699.1 MB |
| **0.3.0, nine neighbours, Linux** | 3 396 s | – | **3.2 GB** | 319 804 | 7 699.1 MB |

The tiles of both macOS runs are those of 0.2.6, byte for byte (the SHA-256 of every tile, by path). Linux gives other
bytes for some building tiles than macOS – 0.2.6 did the same (Brandenburg with buildings: 0.2.6 and 0.3.0 agree on
Linux, and agree on macOS; without buildings Linux and macOS agree): which floating-point function differs between
the two systems' maths libraries is **OPEN**.

**Footprint and RSS.** On Linux (glibc gives large freed blocks back to the system at once) the peak RSS was 2.8 GB
while reading (the ways' node lists, 187 million node ids and positions, the headers of the features), 2.5 GB in the
zoom levels and 2.1 GB in the building bands; with the nine neighbours 3.0 GB while reading and 3.2 GB at the peak,
in the zoom levels (that run took 57 min: the host was busy with other builds). On macOS the footprint adds what the allocator keeps of freed memory
for reuse, and how much depends on the timing of the threads. The reading peaked at 4.0 GB footprint in the base run
above and at 3.2 GB in the run with context; the zoom levels reached 3.5 GB and 2.8 GB. The building bands, whose code
0.3.0 did not change, reached 3.7 GB (base) and 4.7 GB (context) in bands 7–8 of these runs, where 0.2.6's runs and
an earlier 0.3.0 run stayed below 2.5 GB; that earlier run, of the state before the last change (house numbers of
24 bytes), peaked at 3.5 GB footprint and 4.4 GB RSS in 648 s on a quieter machine. Why the bands vary that much is
**OPEN**. macOS's RSS also counts pages freed but not yet taken back by the system (it takes them when memory runs
short): in the building bands RSS was up to 2.2 GB above the footprint, which is why it says little on macOS.
So on Linux the base of Germany needs about 3 GB besides the system (3.2 GB with the neighbours); on a machine with 4 GB it should fit, page
cache aside (the extract is read several times, through the page cache, which the system gives up under
pressure) – a run on a machine with 4 GB itself is **OPEN**. 8 GB is comfortable. Disk: the tiles (7.6 GB)
plus `points.tmp` (1.0 GB, 1.3 GB with the neighbours) while the build runs.

The steps, measured on macOS without buildings (`--water`, reading and z0–14: everything but the building bands;
257 286 tiles, 3 928.2 MB each time; at every step the tiles of Brandenburg were those of 0.2.6, byte for byte):

| State | Time | Peak footprint | Peak RSS |
|---|---|---|---|
| points in a file, read one feature at a time; member ways and joined lines in shared buffers | 191 s | 4.2 GB | 4.6 GB |
| … read through a window of 16 KB (system time 441 s → 94 s) and house numbers on ways delta-coded | 148 s | 3.7 GB | 4.1 GB |
| … spans of 12 bytes | 159 s | 5.4 GB | 5.7 GB |
| … one buffer for the batches of node ids, 256 MB instead of 512 MB | 157 s | 3.6 GB | 4.0 GB |
| … named lines and areas in shared buffers | 160 s | 3.5 GB | 3.9 GB |

The jump at "spans of 12 bytes" was not the spans: it came while the node ids were collected, in batches of up to
512 MB, each in a buffer of its own a little larger than the one before – freed buffers that macOS's allocator kept,
1.7 GB more than in the run before. With one buffer for all batches, of 256 MB, it has not come back. Tried and left: mimalloc (0.1.52) as the
global allocator – 4.1 GB footprint and 5.7 GB RSS within the first 74 s, more than the system's allocator; starting
with `MallocLargeCache=0` (an undocumented setting of macOS's allocator) – 0.2.6 code: 3.9 GB footprint, 4.6 GB RSS,
1 087 s, not used because it is undocumented; `--strips 16` – the peak is in the reading, not in the zoom levels.

### Memory of the preparation, 0.2.6 (2026-12-16)

The base of Germany as in 0.2.3 (`germany-latest.osm.pbf` of 2026-12-09, water polygons, `--buildings
--building-bands 16 --water`), and with the nine neighbours' bands as context (extracts of 2026-12-14, [building
the data](build-data.md#neighbouring-countries---context)); Apple M1 Max, 10 cores, 64 GB, `/usr/bin/time -l`, the
machine shared with other jobs (load average 20–100):

| Run | Time | Peak footprint | Peak RSS | Tiles | Size |
|---|---|---|---|---|---|
| 0.2.5 code, this machine on this day | 1 326 s | 7.6 GB | 8.5 GB | 257 286 | 7 599.8 MB |
| **0.2.6** | 739 s | **5.3 GB** | **6.1 GB** | 257 286 | 7 599.4 MB |
| 0.2.4, nine neighbours (2026-12-14) | 822 s | 9.2 GB | 9.3 GB | 319 804 | 7 700 MB |
| **0.2.6, nine neighbours** | 777 s | **5.6 GB** | **6.6 GB** | 319 804 | 7 699.1 MB |

`pack` of the 0.2.6 base: 7 604.5 MB in 26 s, 0.15 GB. What the reading holds, live (a counting allocator in a
build for measuring only, `--max-zoom 11`), before → after: the way pass 5.2 → 3.5 GB, joining lines 6.1 → 3.3 GB,
the node ids 4.5 → 3.1 GB, the node pass 4.4 GB, resolving the lines 5.3 → 3.7 GB; at the end of reading 2.3 GB are
in use and stay so through the zoom levels (2.4–2.6 GB). The rest of the peaks is memory the allocator holds for
reuse: macOS's allocator keeps up to about 2.4 GB of freed large blocks (`vmmap --summary`: "Malloc Large (empty)"),
counted in the footprint. Starting with `MallocLargeCache=0` (an undocumented setting of macOS's allocator) cut the
footprint at z8 from 5.3 GB to 2.9 GB, and the highest sampled footprint to 4.7 GB, in one run to z12 (an earlier
state of the 0.2.6 code); whether that matters on a machine with 8 GB,
where the system reclaims such memory under pressure, is **OPEN**.

Output: the same tile count per level and the same sizes within 0.1 MB a level; tiles differ only where lines were
joined in another order – 0.2.5 joined them in an order that varied between runs (7 813 881 to 7 814 003 lines in
three runs; 0.2.6: 7 812 937 every time). Two 0.2.6 runs of Brandenburg gave byte-identical tiles (only the timings in
`meta.json` differ).

What changed (`crates/birdokulo-map-prep`): after the node positions are read, every node list names its nodes by
their place in the table of positions, and the list of node ids (4 bytes a node, about 750 MB for Germany) is given
back before the geometry is resolved; the labels are resolved first, then the multipolygons, then the tagged ways,
each input dropped once used; lists grown block by block are shrunk after the way pass; named lines keep packed
32-bit positions; and the LoD2 documents are streamed (see "Buildings"): a band's documents no longer sit in memory
as text, so the LoD2 models no longer set the add-on's peak.

**Snapshots** (`.local/data/map/screenshots/2026-12-13-0.2.3-data-*`, cigno, 1200 × 800, the views of 0.2.2):
the base alone and base with add-on at Berlin-Mitte z14 flat, Berlin-Mitte z16 tilted (55°), München z16
tilted, the Alps near Garmisch z11 tilted (60°), beside the same views of 0.2.2 (`…-ref-0.2.2-*`). They look the
same; triangles drawn, base + add-on 0.2.3 / 0.2.2: Berlin flat 406 688 / 406 694, Berlin tilted 829 896 / 829 980,
München 1 392 482 / 1 392 568, Alps 555 044 / 555 194 (the small differences are the line joining and label
placement).

**Noticed in 0.2.2, fixed in 0.2.3:** `--buildings-bbox` limited the OSM buildings, not the LoD2 models – an add-on
built for a box with `--lod2 nw=…` held all of Nordrhein-Westfalen's LoD2 buildings. Now the models are kept by their
centre, and documents outside every box are not read.

## OPEN / next

- **LoD2 everywhere, next steps:** Thüringen (downloads back 2026-12-14, fetched; not yet built into a map) and Saarland (INSPIRE GML 3.2 via
  WFS only – a reader of its own); towers that OSM models without parts still show the LoD2
  shaft. (Black roofs in Essen from `roof:colour` are gone with format 7: roofs take the building's colour.)
- **Landmarks (concept, not started):** hand-made models of a few dozen landmarks (Fernsehturm, Brandenburger
  Tor, Kölner Dom, Frauenkirche …) in place of their LoD2 or OSM buildings: a small glTF per landmark under a free
  licence (CC BY or CC0; own work or from Wikimedia Commons/Sketchfab with a checked licence – OPEN which), keyed
  by OSM id or `wikidata`, simplified to a few thousand triangles, baked into the z14 tile as an ordinary building
  mesh with a class and colours of its own (textures later). Until then OSM's `building:part` detail is used where
  it is better than LoD2 (towers with a sphere).
- **3D, next steps:** textures; cascaded shadows (one map today: coarse texels when far is visible);
  ambient occlusion on the ground beside walls (screen space, needs a depth/normal pass); roofs on
  footprints with holes; a smoother LOD for buildings below z15 (today: nothing below z14.8); the seam where LoD2
  and OSM buildings meet (a LoD2 building replaces only OSM buildings whose centre lies inside it).
- **More layers:** cadastre (parcels), land values (Bodenrichtwerte), utility lines.
- **Labels, next steps:** motorway refs (`A 100`) and road shields; labels hidden behind 3D buildings (today all
  labels are drawn on top); names on two lines for long names of areas; `addr:interpolation` lines; fading
  labels in and out instead of switching; text along a line is sampled at fractional positions (slightly softer
  than straight text); more kinds of points of interest (format 8 added food, cafés, shops, hotels, culture,
  sights, universities, sport, police) and choice of layers in the demos' UI (today `?labels=` and `BIRDOKULO_DEMO_LABELS`).
- **Sea:** since 0.2.2 from water polygons (`--water`) or the coastline assembly; the maritime boundary is
  skipped. **Neighbour data (OPEN):** the neighbours' land around Germany needs their extracts as `--context`
  (not downloaded; memory and time with them not measured).
- **Packaging:** the macOS app reads the archive from disk (since 2026-12-11); a file picker to choose another
  archive (with a security-scoped bookmark instead of the build-time read exception), a proper app name and icon, and
  notarisation for other Macs are OPEN. The Germany set with LoD2 and terrain is 12.7 GB – too large to ship whole: a download by
  region, or the LoD2 buildings as a layer of their own, is OPEN.
- **GPU time in the browser:** measured with timestamp queries where the adapter offers them (native: yes, 0.48 ms
  for the Berlin snapshot); the browser pane used for the checks offers none, so the web demo shows no GPU time
  there (OPEN: Chrome with timestamp queries enabled).
- **Terrain, next steps:** a finer model than DGM200 (the states' DGM1/DGM5 at high zoom; Copernicus GLO-30 is a
  surface model, not bare earth) and terrain beyond Germany (neighbouring countries are flat continuations of the
  border today); the marker sits at the height of the centre's
  ground; hillshade on a flat map (exaggeration 0 turns it off); skirts hide cracks between levels, but a coarse
  parent next to a fine child still shows a step on steep slopes.
- **Seams** between tiles at high zoom for some water areas (visible on the Spree at z15).
- **Styles, next steps:** dash–dot patterns and dashes continuous across tile edges, symbol sizes and shapes in themes (colours since 0.2.4), per-class opacity of
  buildings that also stops their depth writes, loading a style from a URL in the web demo (deliberately not: only files
  read locally), a file picker in the Flutter demo (the sandboxed app takes pasted JSON). amtlich follows
  basemap.de's published style (0.2.3); the AdV's symbol catalogues themselves (ATKIS SK, GeoInfoDok) were not read
  (OPEN), nor what that would need beyond the theme: more embedded faces (bold, condensed), road shields, labels
  sized by population, more line classes (S-Bahn, Kreis and Gemeinde boundaries), outlines of water areas.
- **Flutter:** zero-copy texture; Windows/Linux builds of the example (the native libraries are built in CI, the
  example is not run there).
- **Raster fallback:** the server draws raster tiles (`serve --raster`, metatiles since 0.2.3); the engine reports
  a software adapter and offers a software context (C ABI 1.4) but switches to raster tiles only when the host does.
  OPEN: render times on a CPU, labels placed across
  metatile edges by one rule (today each metatile places its own).
- **Memory of the preparation** (0.3.0: base 2.8 GB peak RSS on Linux, 4.2 GB peak footprint on macOS, 4.9 GB with context; add-on
  1.8 GB; see "Memory of the preparation, 0.3.0"; a run on a machine with 4 GB itself: OPEN; the footprint on macOS
  varies by what the allocator keeps) and incremental updates (OSM diffs).
- **Dependency age:** one exception to the 14-day rule: `pin-project-lite` 0.2.19 (2026-12-02, via
  `futures-util` ← `js-sys` ← wgpu), because 0.2.16–0.2.18 are yanked. Re-run `check-age.py` after 2026-12-16.
- **Geocoder ranking** (observed, not part of the engine): since 0.2 "Potsdam" finds the city first. While typing
  (`complete`), a district that merely starts with the word can still come before the place itself – "Hamm" gives
  Bochum (district Hamme) first (2026-12-12). Landmarks are not searchable: "Fernsehturm Stuttgart" finds nothing,
  its address (Jahnstraße 120) does.
