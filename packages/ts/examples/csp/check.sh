#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-or-later
# Opens the CSP test page in headless Chrome (WebGL 2 on SwiftShader; WebGPU is rarely there headless) and fails
# unless it passes. Needs `pnpm wasm && pnpm build` first, node, and google-chrome (or $CHROME).
set -eu
here="$(cd "$(dirname "$0")" && pwd)"
chrome="${CHROME:-google-chrome}"
port=8771
node "$here/serve.mjs" --port "$port" &
server=$!
trap 'kill "$server"' EXIT
sleep 1
dom="$("$chrome" --headless=new --no-sandbox --use-angle=swiftshader --enable-unsafe-swiftshader \
  --virtual-time-budget=30000 --dump-dom "http://127.0.0.1:$port/?gl")"
echo "$dom" | sed -n '/<pre id="result">/,/<\/pre>/p'
echo "$dom" | grep -q '"pass": true'
