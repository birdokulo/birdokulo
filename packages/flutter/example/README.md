# birdokulo_sdk example

An app built on `birdokulo_sdk` for macOS, iOS and Android: the map, search with the birdokulo geocoder
(`birdokulo serve`) and a theme menu. Build and run it, its settings and demo switches:
[docs/map.md](../../../docs/map.md#build-and-run), "Flutter".

```sh
scripts/build-macos.sh                 # macOS
scripts/build-ios-simulator.sh         # the iOS simulator (rustup target add aarch64-apple-ios-sim)
flutter run -d <android device>        # Android 13+, arm64 (rustup target add aarch64-linux-android)
```

On iOS and Android the settings go in as `--dart-define=BIRDOKULO_TILES=…` (and `BIRDOKULO_GEOCODER`,
`BIRDOKULO_ARCHIVE`); the defaults reach the tile server and the geocoder on the development machine – the Android
emulator knows it as `10.0.2.2`. Plain HTTP is allowed only to these local addresses.

AGPL-3.0-or-later.
