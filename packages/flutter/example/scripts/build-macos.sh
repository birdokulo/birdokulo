#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Builds the Rust engine as a dynamic library and the Flutter app for macOS (Apple Silicon), puts the library into
# the app bundle (Contents/Frameworks), writes the app's settings (Contents/Resources/birdokulo.json: the tile archive
# and the geocoder) and signs it all ad hoc – for this machine, not for distribution.
#
# The app stays in the sandbox; it may read the archive's folder (a read-only exception in the entitlements made
# here, so no local path ends up in the repository) and connect to the geocoder.
#
#   packages/flutter/example/scripts/build-macos.sh [debug|release] [archive.bmap] [geocoder URL]
#
# Defaults: release, .local/data/map/de.bmap beside the repository, http://127.0.0.1:18095 (`birdokulo
# serve`). Needs cargo and flutter on PATH (e.g. via nix shell).
set -euo pipefail
mode="${1:-release}"
app_dir="$(cd "$(dirname "$0")/.." && pwd)"
root="$(cd "$app_dir/../../.." && pwd)"
archive="${2:-$root/../.local/data/map/de.bmap}"
geocoder="${3:-http://127.0.0.1:18095}"
archive_dir="$(cd "$(dirname "$archive")" && pwd)"
archive="$archive_dir/$(basename "$archive")"

# A Flutter from the Nix store is read-only, and with macOS 27 as the deployment target Xcode builds for arm64 only,
# so Flutter thins its framework in place – which fails on a read-only file. Then build with a shadow SDK: links to
# the original, with a writable copy of the macOS engine artifacts (made once, under .local/tools/ beside the repo).
flutter_root="${FLUTTER_ROOT:-$(flutter --version --machine 2>/dev/null |
  python3 -I -c 'import json, sys; print(json.load(sys.stdin)["flutterRoot"])')}"
flutter_bin=flutter
if [ ! -w "$flutter_root/bin/cache/artifacts/engine" ]; then
  shadow="$root/../.local/tools/flutter-sdk-$(basename "$flutter_root")"
  shadow_dir() { # source, target, then the path to descend into; links everything else
    local src="$1" dst="$2" e n
    shift 2
    mkdir -p "$dst"
    for e in "$src"/* "$src"/.[!.]*; do
      [ -e "$e" ] || [ -L "$e" ] || continue
      n="$(basename "$e")"
      if [ $# -gt 0 ] && [ "$n" = "$1" ]; then
        shadow_dir "$e" "$dst/$n" "${@:2}"
      elif [ $# -eq 0 ] && [[ "$n" == darwin-x64* ]]; then
        # A real copy: links into the store become files and folders, a framework's own (relative) links stay.
        cp -R "$e/" "$dst/$n"
        chmod -R u+w "$dst/$n"
        local more=1 l t
        while [ "$more" = 1 ]; do
          more=0
          while IFS= read -r -d '' l; do
            t="$(readlink "$l")"
            [[ "$t" == /* ]] || continue
            rm "$l"
            if [ -d "$t" ]; then cp -R "$t/" "$l"; else cp "$t" "$l"; fi
            chmod -R u+w "$l"
            more=1
          done < <(find "$dst/$n" -type l -print0)
        done
        chmod -R u+w "$dst/$n"
      else
        ln -s "$e" "$dst/$n"
      fi
    done
  }
  [ -d "$shadow" ] || shadow_dir "$flutter_root" "$shadow" bin cache artifacts engine
  export FLUTTER_ROOT="$shadow"
  flutter_bin="$shadow/bin/flutter"
fi

(cd "$root" && cargo build --release -p birdokulo-map-ffi)
(cd "$app_dir" && "$flutter_bin" build macos "--$mode")
config="$(tr '[:lower:]' '[:upper:]' <<< "${mode:0:1}")${mode:1}"
bundle="$app_dir/build/macos/Build/Products/$config/birdokulo_map_demo.app"
mkdir -p "$bundle/Contents/Frameworks"
cp "$root/target/release/libbirdokulo_map_ffi.dylib" "$bundle/Contents/Frameworks/"
install_name_tool -id @rpath/libbirdokulo_map_ffi.dylib "$bundle/Contents/Frameworks/libbirdokulo_map_ffi.dylib"

# Apple Silicon only: thin every universal binary to arm64 (Flutter's own thinning, ARCHS = arm64, fails with
# Xcode 27's lipo).
find "$bundle/Contents" -type f -perm -u+x -print0 | while IFS= read -r -d '' f; do
  if lipo -info "$f" 2>/dev/null | grep -q "^Architectures in the fat file"; then
    lipo -thin arm64 "$f" -output "$f.arm64" && mv "$f.arm64" "$f"
  fi
done

# Settings, JSON-escaped by Python (paths may hold quotes or backslashes).
python3 -I -c 'import json, sys; json.dump({"archive": sys.argv[1], "geocoder": sys.argv[2]}, open(sys.argv[3], "w"), indent=2)' \
  "$archive" "$geocoder" "$bundle/Contents/Resources/birdokulo.json"

# Entitlements: the project's, plus read access to the archive's folder.
entitlements="$app_dir/build/macos/birdokulo-$mode.entitlements"
if [ "$mode" = release ]; then source_entitlements=Release; else source_entitlements=DebugProfile; fi
cp "$app_dir/macos/Runner/$source_entitlements.entitlements" "$entitlements"
/usr/libexec/PlistBuddy \
  -c "Add :com.apple.security.temporary-exception.files.absolute-path.read-only array" \
  -c "Add :com.apple.security.temporary-exception.files.absolute-path.read-only:0 string $archive_dir/" \
  "$entitlements"

codesign --force --sign - "$bundle/Contents/Frameworks/libbirdokulo_map_ffi.dylib"
codesign --force --sign - --entitlements "$entitlements" "$bundle"
echo "$bundle"
