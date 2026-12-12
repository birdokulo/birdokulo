#!/bin/sh
# SPDX-License-Identifier: MIT
# Builds the package as it goes to npm: the TypeScript as JavaScript with its types into dist/, the WASM core and its
# bindings (src/pkg, from `pnpm wasm`) beside it, and the licence text as LICENSE. dist/ and LICENSE are not tracked.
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
cp ../../LICENSES/MIT.txt LICENSE
