# birdokulo_sdk

The birdokulo SDK for Flutter: `Geocoder`, the client of a birdokulo geocoder (`birdokulo serve`), and the map.

```dart
final geocoder = Geocoder(Uri.parse('https://geo.example.org'));
final hits = await geocoder.search('Bismarckstraße 27, 50672 Köln', limit: 5);
print('${hits.first.label} ${hits.first.lat} ${hits.first.lon} ${hits.first.quality}');
```

Results come best first; a refused or failed request throws `GeocoderException` with the HTTP status and the server's
message. Show each hit's `attribution` – the sources' licences ask for it.

The map: `MapEngine` binds the Rust core's C ABI with `dart:ffi`, `TileArchive` reads a tile archive (`.bmap`) from
disk, and `MapView` is the map widget – it fetches the tiles, turns drag, scroll, pinch and twist into pan, zoom,
rotation and tilt, and has buttons for 2D/3D, north up and looking straight down.

```dart
MapView(http: HttpClient(), archivePath: '/path/to/de.bmap')
```

Install: `flutter pub add birdokulo_sdk`. The map engine is a native library (Rust, drawn with wgpu): the package's
build hook downloads the build for your platform from the
[GitHub release](https://github.com/birdokulo/birdokulo/releases) of this version and checks it against the SHA-256
the package carries – nothing else is downloaded. Platforms: macOS and iOS arm64 (device and simulator), Android
arm64, Windows x64, Linux x64 and arm64. Inside the birdokulo repository the hook builds the library with cargo
instead.

Early (0.x): the API may still change. MIT. Design, tile format and themes:
[docs/map.md](https://github.com/birdokulo/birdokulo/blob/main/docs/map.md). The example (macOS, iOS and Android, with
search and a theme menu) is in [example/](https://github.com/birdokulo/birdokulo/tree/main/packages/flutter/example).
