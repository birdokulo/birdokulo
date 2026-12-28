#!/bin/sh
# SPDX-License-Identifier: MIT
# Builds the package as it goes to npm: the TypeScript as JavaScript with its types into dist/, the WASM core and its
# bindings (src/pkg, from `pnpm wasm`) beside it, the licence text, with its copyright line, as LICENSE, and the texts of
# what others made and is in the core (scripts/licenses.py) as THIRD_PARTY_LICENSES.txt. None of the three is tracked.
set -eu
here="$(cd "$(dirname "$0")/.." && pwd)"
cd "$here"
if [ ! -f src/pkg/birdokulo_map_wasm_bg.wasm ]; then
  echo "src/pkg is missing: run \`pnpm wasm\` first" >&2
  exit 1
fi
rm -rf dist
tsc -p tsconfig.build.json
cp -R src/pkg dist/pkg
cp ../flutter/licenses/engine.txt THIRD_PARTY_LICENSES.txt
sed 's/Copyright (c) <year> <copyright holders>/Copyright (c) 2026 falkOSS – Falcon Lake Open Source Software gUG (haftungsbeschränkt) i. G. and the birdokulo contributors/' ../../LICENSES/MIT.txt > LICENSE
