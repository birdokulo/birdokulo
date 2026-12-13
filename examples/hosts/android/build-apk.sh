#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-or-later
# Builds the Android host as an APK without Gradle: the engine's shared library and libhost.so (main.c) with the NDK's
# clang, the manifest and the archive (as an uncompressed asset) with aapt2, aligned and signed with a throwaway debug
# key. Default ABI x86_64 (the emulator on a CI runner); arm64-v8a for a phone.
#   examples/hosts/android/build-apk.sh <archive.bmap> <out dir> [x86_64|arm64-v8a]      → <out dir>/host.apk
# Needs ANDROID_HOME (platform and build tools), the NDK (ANDROID_NDK_LATEST_HOME or ANDROID_NDK_HOME), keytool,
# zip and cargo with the Rust target.
set -eu
here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../../.." && pwd)"
archive="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
mkdir -p "$2"
out="$(cd "$2" && pwd)"
abi="${3:-x86_64}"
api=26
case "$abi" in
  x86_64) triple=x86_64-linux-android; clang=x86_64-linux-android$api-clang ;;
  arm64-v8a) triple=aarch64-linux-android; clang=aarch64-linux-android$api-clang ;;
  *) echo "unknown ABI $abi"; exit 2 ;;
esac
ndk="${ANDROID_NDK_LATEST_HOME:-${ANDROID_NDK_HOME:?the NDK}}"
host_tag="$(ls "$ndk/toolchains/llvm/prebuilt" | head -n 1)"
bin="$ndk/toolchains/llvm/prebuilt/$host_tag/bin"
platform="$(ls -d "$ANDROID_HOME"/platforms/android-* | sort -V | tail -n 1)"
tools="$(ls -d "$ANDROID_HOME"/build-tools/* | sort -V | tail -n 1)"
cd "$root"

# The engine, linked by the NDK (16 KB pages for 64-bit targets come from .cargo/config.toml).
upper=$(echo "$triple" | tr 'a-z-' 'A-Z_')
lower=$(echo "$triple" | tr '-' '_')
env "CARGO_TARGET_${upper}_LINKER=$bin/$clang" "CC_${lower}=$bin/$clang" "AR_${lower}=$bin/llvm-ar" \
  cargo build --release --locked -p birdokulo-map-ffi --target "$triple"

stage="$out/stage"
rm -rf "$stage"
mkdir -p "$stage/lib/$abi" "$stage/assets"
cp "target/$triple/release/libbirdokulo_map_ffi.so" "$stage/lib/$abi/"
"$bin/$clang" -std=gnu99 -Wall -Wextra -Werror -O2 -fPIC -shared \
  -I crates/birdokulo-map-ffi/include -I examples/hosts/common \
  examples/hosts/android/main.c examples/hosts/common/host.c \
  -L "$stage/lib/$abi" -lbirdokulo_map_ffi -landroid -llog \
  -Wl,-z,max-page-size=16384 -Wl,-soname,libhost.so \
  -o "$stage/lib/$abi/libhost.so"
cp "$archive" "$stage/assets/musterstadt.bmap"

"$tools/aapt2" link -o "$out/unsigned.apk" --manifest examples/hosts/android/AndroidManifest.xml \
  -I "$platform/android.jar" -A "$stage/assets" -0 bmap --min-sdk-version $api --target-sdk-version 34
(cd "$stage" && zip -q -r "$out/unsigned.apk" lib)
"$tools/zipalign" -f 4 "$out/unsigned.apk" "$out/aligned.apk"
[ -f "$out/debug.keystore" ] || keytool -genkeypair -keystore "$out/debug.keystore" -storepass android \
  -keypass android -alias debug -dname CN=debug -keyalg RSA -keysize 2048 -validity 365 >/dev/null 2>&1
"$tools/apksigner" sign --ks "$out/debug.keystore" --ks-pass pass:android --out "$out/host.apk" "$out/aligned.apk"
rm -f "$out/unsigned.apk" "$out/aligned.apk"
ls -l "$out/host.apk"
