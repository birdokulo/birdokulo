#!/bin/sh
# SPDX-License-Identifier: MIT
# The map engine's C ABI as a static XCFramework for Apple platforms: BirdokuloMap.xcframework, zipped as
# BirdokuloMap.xcframework.zip – static libraries (crate-type `staticlib` of crates/birdokulo-map-ffi), the header and a
# module map (`import BirdokuloMap` in Swift; it links the system frameworks the engine needs). Slices:
#   ios-arm64                     iPhone and iPad
#   ios-arm64_x86_64-simulator    the simulator on Apple silicon and Intel Macs
#   macos-arm64_x86_64            macOS, universal
# Needs macOS with Xcode (xcodebuild, lipo, ditto) and cargo with the five Rust targets (rustup target add …).
#   scripts/build-xcframework.sh [<out dir>]      default: target/xcframework
set -eu
root="$(cd "$(dirname "$0")/.." && pwd)"
out="${1:-$root/target/xcframework}"
mkdir -p "$out"
out="$(cd "$out" && pwd)"
lib=libbirdokulo_map_ffi.a
cd "$root"
target="${CARGO_TARGET_DIR:-target}"

for triple in aarch64-apple-ios aarch64-apple-ios-sim x86_64-apple-ios aarch64-apple-darwin x86_64-apple-darwin; do
  cargo build --release --locked -p birdokulo-map-ffi --target "$triple"
done

work="$out/work"
rm -rf "$work" "$out/BirdokuloMap.xcframework" "$out/BirdokuloMap.xcframework.zip"
mkdir -p "$work/headers" "$work/ios" "$work/ios-simulator" "$work/macos"
cp crates/birdokulo-map-ffi/include/birdokulo_map.h "$work/headers/"
# What the static library needs besides libSystem (`cargo rustc … --print native-static-libs`, 2026-12-12): Swift
# and Clang modules link it by themselves; without modules, add them to the app's linker flags.
cat > "$work/headers/module.modulemap" <<'EOF'
module BirdokuloMap {
    header "birdokulo_map.h"
    link framework "Metal"
    link framework "QuartzCore"
    link framework "CoreGraphics"
    link framework "Foundation"
    link framework "CoreFoundation"
    link framework "IOSurface"
    link "objc"
    link "iconv"
    export *
}
EOF
cp "$target/aarch64-apple-ios/release/$lib" "$work/ios/$lib"
lipo -create -output "$work/ios-simulator/$lib" \
  "$target/aarch64-apple-ios-sim/release/$lib" "$target/x86_64-apple-ios/release/$lib"
lipo -create -output "$work/macos/$lib" \
  "$target/aarch64-apple-darwin/release/$lib" "$target/x86_64-apple-darwin/release/$lib"

xcodebuild -create-xcframework \
  -library "$work/ios/$lib" -headers "$work/headers" \
  -library "$work/ios-simulator/$lib" -headers "$work/headers" \
  -library "$work/macos/$lib" -headers "$work/headers" \
  -output "$out/BirdokuloMap.xcframework"
# ditto keeps what a framework needs (and what Swift Package Manager's binaryTarget expects): the folder at the top.
(cd "$out" && ditto -c -k --sequesterRsrc --keepParent BirdokuloMap.xcframework BirdokuloMap.xcframework.zip)
rm -rf "$work"
echo "$out/BirdokuloMap.xcframework.zip"
