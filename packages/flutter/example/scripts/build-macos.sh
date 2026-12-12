#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Builds the Flutter app for macOS (Apple Silicon) – the package's build hook builds the Rust engine with cargo and
# Flutter bundles it (Contents/Frameworks) –, writes the app's settings (Contents/Resources/birdokulo.json: the tile archive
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

# Flutter from a writable shadow of the SDK where the Nix store's is read-only (scripts/flutter-sdk.sh).
. "$app_dir/scripts/flutter-sdk.sh"

(cd "$app_dir" && "$flutter_bin" build macos "--$mode")
config="$(tr '[:lower:]' '[:upper:]' <<< "${mode:0:1}")${mode:1}"
bundle="$app_dir/build/macos/Build/Products/$config/birdokulo_map_demo.app"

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

for framework in "$bundle"/Contents/Frameworks/*.framework; do codesign --force --sign - "$framework"; done
codesign --force --sign - --entitlements "$entitlements" "$bundle"
echo "$bundle"
