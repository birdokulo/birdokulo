#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-or-later
# Builds the macOS host (host.m with the engine's static library) and runs it for both Apple surface kinds of macOS –
# the NSView (kind 2) and a CAMetalLayer (kind 1) – and for IOSurfaces the host makes (ABI 1.4). Needs a logged-in desktop session (a window is shown briefly),
# Xcode's command line tools and cargo.
#   examples/hosts/macos/run.sh <archive.bmap> [<out dir>]      (examples/hosts/build-archive.sh makes the archive)
set -eu
here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../../.." && pwd)"
archive="$1"
out="${2:-$root/target/hosts/macos}"
mkdir -p "$out"
cd "$root"
cargo build --release --locked -p birdokulo-map-ffi
# The frameworks the static library needs (scripts/build-xcframework.sh), and AppKit for the window.
xcrun clang -std=c99 -fobjc-arc -Wall -Werror -O2 \
  -I crates/birdokulo-map-ffi/include -I examples/hosts/common \
  examples/hosts/macos/host.m examples/hosts/common/host.c target/release/libbirdokulo_map_ffi.a \
  -framework AppKit -framework Metal -framework QuartzCore -framework CoreGraphics -framework Foundation \
  -framework CoreFoundation -framework IOSurface -lobjc -liconv \
  -o "$out/host"
status=0
for kind in nsview metal-layer iosurface; do
  echo "== macOS, $kind"
  "$out/host" --kind "$kind" --out "$out/$kind.ppm" "$archive" || status=1
done
exit $status
