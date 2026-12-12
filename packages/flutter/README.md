# birdokulo_sdk

The birdokulo SDK for Flutter. For now it is the map (a client for the birdokulo API follows): `MapEngine` binds the Rust core's C ABI with `dart:ffi` (no code generator, no
packages), `TileArchive` reads a tile archive (`.bmap`) from disk, and `MapView` is the map widget – it fetches the
tiles, turns drag, scroll, pinch and twist into pan, zoom, rotation and tilt, and has buttons for 2D/3D, north up and
looking straight down.

```dart
MapView(http: HttpClient(), archivePath: '/path/to/de.bmap')
```

Status: prototype, not published. **Native library (OPEN):** the package does not build the Rust library
(`crates/birdokulo-map-ffi`) yet – the example's build script does and puts it into the app. MIT. Design, tile format and
themes: [docs/map.md](../../docs/map.md). The example (macOS, with search and a theme menu) is in [example/](example/).
