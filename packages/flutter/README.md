# birdokulo_sdk

The birdokulo SDK for Flutter: `Geocoder`, the client of a birdokulo geocoder (`birdokulo serve`), and the map.

```dart
final geocoder = Geocoder(Uri.parse('https://geo.example.org'));
final hits = await geocoder.search('Bismarckstraße 27, 50672 Köln', limit: 5);
print('${hits.first.label} ${hits.first.lat} ${hits.first.lon} ${hits.first.quality}');
final near = await geocoder.reverse(52.5163, 13.3777, limit: 3, radius: 200); // the nearest addresses
final where = await geocoder.locate(47.5456, 12.9725); // any point: postcode, municipality, county, state … (server 0.4)
print(near.firstOrNull?.distance); // metres
```

Results come best first; a refused or failed request throws `GeocoderException` with the HTTP status and the server's
message. Show each hit's `attribution` – the sources' licences ask for it.

The map: `MapEngine` binds the Rust core's C ABI with `dart:ffi`, `TileArchive` reads a tile archive (`.bmap`) from
disk, and `MapView` is the map widget – it fetches the tiles, turns drag, scroll, pinch and twist into pan, zoom,
rotation and tilt, and has buttons for 2D/3D, north up and looking straight down.

```dart
MapView(
  http: HttpClient(),
  archivePath: '/path/to/de.bmap',
  // The GPU cannot draw the map: with e.permanent (no adapter, limits, device) show something else instead.
  onError: (MapError e) => showFallback(e),
)
```

Your own things on the map: `MapViewState.project` gives logical pixels for (lon, lat) points (null behind the
camera); project again on `onViewChange` or the `viewChanges` stream. `fitBounds`, `set2d` (flat, north up, no
turning or tilting – also `twoD: true`), `zoomRange`; on `MapEngine`: `setZoomRange`, `setAppearance(dark)` (the
theme's light or dark member), `addStyle`. `MapView.sources` and `MapEngine.sources` name what the map shows, each with
its licence and link, for the attribution; `MapEngine.dataDate` says how old the data is.

Install: `flutter pub add birdokulo_sdk`. The map engine is a native library (Rust, drawn with wgpu): the package's
build hook downloads the build for your platform from the
[GitHub release](https://github.com/birdokulo/birdokulo/releases) of this version and checks it against the SHA-256
the package carries – nothing else is downloaded. Platforms: macOS and iOS arm64 (device and simulator), Android
arm64, Windows x64, Linux x64 and arm64. Inside the birdokulo repository the hook builds the library with cargo
instead.

Early (0.x): the API may still change. MIT. Design, tile format and themes:
[docs/map.md](https://github.com/birdokulo/birdokulo/blob/main/docs/map.md). The example (macOS, iOS and Android, with
search and a theme menu) is in [example/](https://github.com/birdokulo/birdokulo/tree/main/packages/flutter/example).
