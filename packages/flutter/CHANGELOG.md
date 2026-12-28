# Changelog

The changes of all of birdokulo, this package's among them: [CHANGELOG.md](https://github.com/birdokulo/birdokulo/blob/main/CHANGELOG.md).

## 0.5.0

- The licences of what others made and is in the map engine come along: Flutter's list (`showLicensePage`) shows them.

## 0.1.2

- `Geocoder`: the client of a birdokulo geocoder – `search` returns typed `Hit`s, `GeocoderException` carries the
  server's message.
- The map view keeps its buttons inside the safe area (status bar, camera).
- In the repository, the build hook links the Android library with the NDK's clang.
- The example runs on iOS and Android.

## 0.1.1

The first release on pub.dev: the map – `MapView`, `MapEngine`, `TileArchive` – with the Rust core as a native
library that the build hook brings along (macOS and iOS arm64, Android arm64, Windows x64, Linux x64 and arm64).
