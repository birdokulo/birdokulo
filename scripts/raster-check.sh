#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-or-later
# Checks `birdokulo-map-prep serve --raster` (feature `raster`) on whatever adapter wgpu finds – in CI Mesa's lavapipe,
# Vulkan on the CPU, without a GPU: the server must start, name its adapter, and answer a PNG tile and a static image of
# the synthetic town (tests/fixtures/map/musterstadt.osm, prepared by scripts/render-fixtures.sh), also with a style of
# one's own (`--style brand=<file>`, `theme=brand`). Then the same forced onto wgpu's fallback adapter
# (`--raster-software`).
#   scripts/raster-check.sh <tiles dir> <out dir> [program]
# Without a program it builds `birdokulo-map-prep` with cargo; with one (a release program, e.g. the glibc build of
# binaries.yml) it checks that program as it is.
set -eu
root="$(cd "$(dirname "$0")/.." && pwd)"
tiles="$(cd "$1" && pwd)"
mkdir -p "$2"
out="$(cd "$2" && pwd)"
prog="${3:-}"
if [ -n "$prog" ]; then prog="$(cd "$(dirname "$prog")" && pwd)/$(basename "$prog")"; fi
cd "$root"
if [ -z "$prog" ]; then
  cargo build --release --locked -p birdokulo-map-prep --features raster
  prog=target/release/birdokulo-map-prep
fi
"$prog" --version

# A style of one's own as an adopter writes it: a built-in theme with other colours.
printf '%s\n' '{"birdokulo_style": 1, "id": "brand", "extends": "cigno", "background": "#ffeedd",' \
  '  "classes": {"water": {"color": "#004488"}}}' > "$out/brand.json"
# A broken style stops the server at start, before it looks for an adapter.
echo '{"birdokulo_style": 1, "id": "broken", "extends": "cigno", "colour": 1}' > "$out/broken.json"
if "$prog" serve --dir "$tiles" --raster --port 18121 --style "$out/broken.json" > "$out/serve-broken.log" 2>&1; then
  echo "::error::serve --raster started with a broken style"; exit 1
fi
grep -q colour "$out/serve-broken.log" || { cat "$out/serve-broken.log"; echo "::error::no error for the style"; exit 1; }

check() { # name, extra serve arguments…
  name="$1"; shift
  port=18120
  "$prog" serve --dir "$tiles" --raster --port "$port" --style "brand=$out/brand.json" "$@" > "$out/serve-$name.log" 2>&1 &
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
  curl -fsS -o "$out/raster-$name-brand.png" "http://127.0.0.1:$port/raster/15/17576/10808.png?theme=brand"
  if cmp -s "$out/raster-$name.png" "$out/raster-$name-brand.png"; then
    echo "::error::the own style drew the same tile as cigno"; exit 1
  fi
  for f in "$out/raster-$name.png" "$out/raster-$name@2x.png" "$out/static-$name.png" "$out/raster-$name-brand.png"; do
    # The PNG signature, and more than a blank picture's few hundred bytes.
    [ "$(head -c 8 "$f" | od -An -tx1 | tr -d ' \n')" = 89504e470d0a1a0a ] \
      || { echo "::error::$f is no PNG"; exit 1; }
    size=$(wc -c < "$f")
    echo "$f: $size bytes"
    [ "$size" -gt 2000 ] || { echo "::error::$f is almost empty"; exit 1; }
  done
  grep -i '^server-timing' "$out/headers-$name.txt" || true
  # Its right neighbour shares the metatile (2 × 2 tiles drawn as one image): it comes from the cache.
  curl -fsS -D "$out/headers-$name-neighbour.txt" -o "$out/raster-$name-neighbour.png" \
    "http://127.0.0.1:$port/raster/15/17577/10808.png"
  grep -qi '^server-timing: render;dur=0.0' "$out/headers-$name-neighbour.txt" \
    || { echo "::error::the neighbour in the metatile was drawn again"; cat "$out/headers-$name-neighbour.txt"; exit 1; }
  kill "$pid"
  wait "$pid" 2>/dev/null || true
  trap - EXIT
}

check adapter
check software --raster-software
