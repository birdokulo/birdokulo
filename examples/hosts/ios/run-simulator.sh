#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-or-later
# Builds the iOS host (main.m, the engine's static library for the simulator, the archive in the bundle) as an app
# without an Xcode project, installs it on a simulator and launches it once per surface kind (the UIView, kind 3, and
# a CAMetalLayer, kind 1). Each run passes when the app reports PASS (the frame read back from the surface is a map)
# and the simulator's own screenshot is not blank (check-image.py). Headless: simctl boots the device without opening
# Simulator.app; a device this script booted is shut down again.
#   examples/hosts/ios/run-simulator.sh <archive.bmap> [<out dir>]
# BIRDOKULO_SIMULATOR: the device (name or UDID); default the first available iPhone.
set -eu
here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../../.." && pwd)"
archive="$1"
out="${2:-$root/target/hosts/ios}"
mkdir -p "$out"
out="$(cd "$out" && pwd)"
cd "$root"

case "$(uname -m)" in
  arm64) triple=aarch64-apple-ios-sim; clang_target=arm64-apple-ios15.0-simulator ;;
  *) triple=x86_64-apple-ios; clang_target=x86_64-apple-ios15.0-simulator ;;
esac
cargo build --release --locked -p birdokulo-map-ffi --target "$triple"

app="$out/BirdokuloHost.app"
rm -rf "$app"
mkdir -p "$app"
xcrun -sdk iphonesimulator clang -target "$clang_target" -std=c99 -fobjc-arc -Wall -Werror -O2 \
  -I crates/birdokulo-map-ffi/include -I examples/hosts/common \
  examples/hosts/ios/main.m examples/hosts/common/host.c "target/$triple/release/libbirdokulo_map_ffi.a" \
  -framework UIKit -framework Metal -framework QuartzCore -framework CoreGraphics -framework Foundation \
  -framework CoreFoundation -framework IOSurface -liconv \
  -o "$app/host"
cp examples/hosts/ios/Info.plist "$app/Info.plist"
cp "$archive" "$app/musterstadt.bmap"
codesign --force --sign - "$app"

device="${BIRDOKULO_SIMULATOR:-}"
if [ -z "$device" ]; then
  device=$(xcrun simctl list devices available | sed -n 's/^ *iPhone[^(]*(\([0-9A-F-]*\)).*/\1/p' | head -n 1)
fi
[ -n "$device" ] || { echo "no simulator available"; exit 1; }
booted_here=
if ! xcrun simctl list devices booted | grep -q "$device"; then
  xcrun simctl boot "$device"
  booted_here=1
fi
cleanup() {
  xcrun simctl terminate "$device" org.birdokulo.host >/dev/null 2>&1 || true
  xcrun simctl uninstall "$device" org.birdokulo.host >/dev/null 2>&1 || true
  if [ -n "$booted_here" ]; then xcrun simctl shutdown "$device" || true; fi
}
trap cleanup EXIT
xcrun simctl bootstatus "$device" -b >/dev/null
xcrun simctl install "$device" "$app"

status=0
for kind in uiview metal-layer; do
  echo "== iOS simulator, $kind"
  xcrun simctl terminate "$device" org.birdokulo.host >/dev/null 2>&1 || true
  container=$(xcrun simctl get_app_container "$device" org.birdokulo.host data)
  log="$container/tmp/host.log"
  rm -f "$log"
  xcrun simctl launch "$device" org.birdokulo.host --kind "$kind" >/dev/null
  i=0
  while [ $i -lt 120 ] && ! grep -qE '^(PASS|FAIL)' "$log" 2>/dev/null; do
    sleep 0.5
    i=$((i + 1))
  done
  cp "$log" "$out/$kind.log" 2>/dev/null || true
  cp "$container/tmp/frame.ppm" "$out/$kind.ppm" 2>/dev/null || true
  cat "$log" 2>/dev/null || true
  if ! grep -q '^PASS' "$log" 2>/dev/null; then
    echo "FAIL: the app did not report PASS"
    status=1
    continue
  fi
  sleep 1 # let the frame reach the screen
  xcrun simctl io "$device" screenshot "$out/$kind.png" >/dev/null 2>&1
  python3 examples/hosts/check-image.py "$out/$kind.png" || status=1
done
exit $status
