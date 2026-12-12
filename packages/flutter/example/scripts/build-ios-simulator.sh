#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Builds the app for the iOS simulator (Apple Silicon) – the package's build hook builds the Rust engine with cargo
# (rustup target add aarch64-apple-ios-sim) – and prints the app's path. The simulator shares the Mac's network: the
# app reaches the tile server and the geocoder on 127.0.0.1 (defaults 18098 and 18095), others via --dart-define:
#
#   packages/flutter/example/scripts/build-ios-simulator.sh [debug|release] [--dart-define=BIRDOKULO_TILES=… …]
#
# Needs cargo, flutter and Xcode with the iOS simulator (e.g. via nix shell nixpkgs#flutter nixpkgs#rustup).
set -euo pipefail
mode="${1:-debug}"
shift || true
app_dir="$(cd "$(dirname "$0")/.." && pwd)"
root="$(cd "$app_dir/../../.." && pwd)"
. "$app_dir/scripts/flutter-sdk.sh"

(cd "$app_dir" && "$flutter_bin" build ios --simulator "--$mode" "$@")
config="$(tr '[:lower:]' '[:upper:]' <<< "${mode:0:1}")${mode:1}"
echo "$app_dir/build/ios/iphonesimulator/Runner.app"
