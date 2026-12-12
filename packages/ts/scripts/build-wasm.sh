#!/bin/sh
# SPDX-License-Identifier: MIT
# Builds the map engine for the web and generates its JavaScript bindings into src/pkg (not tracked).
# Needs cargo with the wasm32-unknown-unknown target and wasm-bindgen-cli of the same version as the crate (0.2.130).
set -eu
here="$(cd "$(dirname "$0")/.." && pwd)"
root="$(cd "$here/../.." && pwd)"
(cd "$root" && cargo build --profile wasm --target wasm32-unknown-unknown -p birdokulo-map-wasm)
wasm-bindgen --target web --out-dir "$here/src/pkg" \
  "$root/target/wasm32-unknown-unknown/wasm/birdokulo_map_wasm.wasm"
