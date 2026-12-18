#!/bin/sh
# SPDX-License-Identifier: MIT
# Builds the map engine for the web and generates its JavaScript bindings into src/pkg (not tracked).
# Needs cargo with the wasm32-unknown-unknown target and wasm-bindgen-cli of the same version as the crate (0.2.130).
# The module leaves out the names of its functions (1.8 MB of 6.5; docs/map.md, "Size of the WASM module"); set
# BIRDOKULO_WASM_NAMES=1 to keep them, for readable stack traces in the browser.
set -eu
names="--remove-name-section"
[ "${BIRDOKULO_WASM_NAMES:-0}" = 1 ] && names=""
here="$(cd "$(dirname "$0")/.." && pwd)"
root="$(cd "$here/../.." && pwd)"
(cd "$root" && cargo build --profile wasm --target wasm32-unknown-unknown -p birdokulo-map-wasm)
# shellcheck disable=SC2086 # $names is one flag or none
wasm-bindgen --target web $names --out-dir "$here/src/pkg" \
  "$root/target/wasm32-unknown-unknown/wasm/birdokulo_map_wasm.wasm"
