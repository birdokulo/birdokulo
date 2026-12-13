#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-or-later
# Checks `birdokulo-map-prep serve --raster` (feature `raster`) on whatever adapter wgpu finds – in CI Mesa's lavapipe,
# Vulkan on the CPU, without a GPU: the server must start, name its adapter, and answer a PNG tile and a static image of
# the synthetic town (tests/fixtures/map/musterstadt.osm, prepared by scripts/render-fixtures.sh). Then the same
# forced onto wgpu's fallback adapter (`--raster-software`).
#   scripts/raster-check.sh <tiles dir> <out dir>
set -eu
root="$(cd "$(dirname "$0")/.." && pwd)"
tiles="$1"
out="$2"
mkdir -p "$out"
cd "$root"
cargo build --release --locked -p birdokulo-map-prep --features raster

check() { # name, extra serve arguments…
  name="$1"; shift
  port=18120
  target/release/birdokulo-map-prep serve --dir "$tiles" --raster --port "$port" "$@" > "$out/serve-$name.log" 2>&1 &
  pid=$!
  trap 'kill "$pid" 2>/dev/null || true' EXIT
  i=0
  until curl -fs "http://127.0.0.1:$port/meta.json" > /dev/null; do
    i=$((i + 1))
    if [ "$i" -gt 120 ] || ! kill -0 "$pid" 2>/dev/null; then
      cat "$out/serve-$name.log"; echo "::error::serve --raster ($name) did not start"; exit 1
    fi
    sleep 1
  done
  grep 'raster images: drawn on' "$out/serve-$name.log"
  # z15 tile of the town centre (13.1025° E, 52.1° N), 256 and 512 pixels, and a static view.
  curl -fsS -D "$out/headers-$name.txt" -o "$out/raster-$name.png" "http://127.0.0.1:$port/raster/15/17576/10808.png"
  curl -fsS -o "$out/raster-$name@2x.png" "http://127.0.0.1:$port/raster/15/17576/10808@2x.png"
  curl -fsS -o "$out/static-$name.png" \
    "http://127.0.0.1:$port/static?lon=13.1025&lat=52.1&zoom=15&w=400&h=300&ratio=1&theme=korvo"
  for f in "$out/raster-$name.png" "$out/raster-$name@2x.png" "$out/static-$name.png"; do
    # The PNG signature, and more than a blank picture's few hundred bytes.
    [ "$(head -c 8 "$f" | od -An -tx1 | tr -d ' \n')" = 89504e470d0a1a0a ] \
      || { echo "::error::$f is no PNG"; exit 1; }
    size=$(wc -c < "$f")
    echo "$f: $size bytes"
    [ "$size" -gt 2000 ] || { echo "::error::$f is almost empty"; exit 1; }
  done
  grep -i '^server-timing' "$out/headers-$name.txt" || true
  kill "$pid"
  wait "$pid" 2>/dev/null || true
  trap - EXIT
}

check adapter
check software --raster-software
