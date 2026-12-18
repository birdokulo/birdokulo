#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-or-later
# Measures how long `birdokulo-map-prep serve --raster` takes to draw raster tiles (docs/operation.md, "Raster images
# without a GPU", "Speed"): starts the server on a tile set, asks for a square of distinct tiles at several zoom levels
# around a point and reads the server's own `Server-Timing: render;dur=` – reading the tiles, drawing and PNG
# encoding, not the network. Tiles are drawn as metatiles of 2 × 2: one request in four draws, the other three come
# from the cache (0 ms); the time per tile is the drawing time of the square divided by its tiles.
#   scripts/raster-bench.sh <tiles dir or archive> <out dir> <lon> <lat> [program]
# Environment: ZOOMS (default "12 14 15 16"), SIDE tiles per side of the square (even; default 4), SCALES ("1" for
# 256-pixel tiles, "2" for @2x; default "1 2"), WRAP a command to run the server under (e.g. "taskset -c 0,1" to
# restrict it to two CPUs), SOFTWARE=1 to add --raster-software. Mesa's lavapipe takes LP_NUM_THREADS from the
# environment. Without a program it builds `birdokulo-map-prep` with cargo.
# Prints one line per zoom and scale, and the server's peak memory (Linux: VmHWM; elsewhere the RSS at the end).
set -eu
root="$(cd "$(dirname "$0")/.." && pwd)"
case "$1" in /*) set_path="$1" ;; *) set_path="$PWD/$1" ;; esac
mkdir -p "$2"
out="$(cd "$2" && pwd)"
lon="$3"
lat="$4"
prog="${5:-}"
if [ -n "$prog" ]; then prog="$(cd "$(dirname "$prog")" && pwd)/$(basename "$prog")"; fi
cd "$root"
if [ -z "$prog" ]; then
  cargo build --release --locked -p birdokulo-map-prep --features raster
  prog="$root/target/release/birdokulo-map-prep"
fi
zooms="${ZOOMS:-12 14 15 16}"
side="${SIDE:-4}"
scales="${SCALES:-1 2}"
if [ -d "$set_path" ]; then kind=--dir; else kind=--archive; fi
extra=""
if [ "${SOFTWARE:-}" = 1 ]; then extra=--raster-software; fi

port=18125
# shellcheck disable=SC2086 # WRAP and extra are lists of words
${WRAP:-} "$prog" serve "$kind" "$set_path" --raster --port "$port" $extra > "$out/bench-serve.log" 2>&1 &
pid=$!
trap 'kill "$pid" 2>/dev/null || true' EXIT
i=0
until curl -fs "http://127.0.0.1:$port/meta.json" > /dev/null; do
  i=$((i + 1))
  if [ "$i" -gt 120 ] || ! kill -0 "$pid" 2>/dev/null; then
    cat "$out/bench-serve.log"; echo "serve --raster did not start" >&2; exit 1
  fi
  sleep 1
done
grep 'raster images: drawn on' "$out/bench-serve.log"
echo "cpus: $(getconf _NPROCESSORS_ONLN 2>/dev/null || echo '?') online; wrap: ${WRAP:-none}; LP_NUM_THREADS=${LP_NUM_THREADS:-unset}"
uname -sm

# The first image builds the pipelines and rasterises glyphs (about a second): drawn once, outside the measurement,
# for each scale.
for scale in $scales; do
  suffix=.png
  if [ "$scale" = 2 ]; then suffix=@2x.png; fi
  curl -fsS -o /dev/null "http://127.0.0.1:$port/raster/5/17/10$suffix"
done

# Tile x and y of lon/lat at zoom z, then the square's corner – on a metatile boundary (even), so the square holds
# whole metatiles.
tile() { # z → "x y" of the square's top-left tile
  awk -v lon="$lon" -v lat="$lat" -v z="$1" -v side="$side" 'BEGIN {
    pi = atan2(0, -1); n = 2 ^ z; r = lat * pi / 180
    x = int((lon + 180) / 360 * n); y = int((1 - log(sin(r) / cos(r) + 1 / cos(r)) / pi) / 2 * n)
    x -= side / 2; y -= side / 2; x -= x % 2; y -= y % 2
    printf "%d %d\n", x, y }'
}

printf '%-6s %-5s %6s %6s %9s %9s %9s %11s\n' zoom px tiles drawn median p90 max "per tile"
for scale in $scales; do
  suffix=.png
  px=256
  if [ "$scale" = 2 ]; then suffix=@2x.png; px=512; fi
  for z in $zooms; do
    set -- $(tile "$z")
    x0=$1
    y0=$2
    : > "$out/bench-$z-$px.txt"
    j=0
    while [ "$j" -lt "$side" ]; do
      i=0
      while [ "$i" -lt "$side" ]; do
        url="http://127.0.0.1:$port/raster/$z/$((x0 + i))/$((y0 + j))$suffix"
        curl -fsS -D "$out/bench-headers.txt" -o /dev/null "$url"
        tr -d '\r' < "$out/bench-headers.txt" | sed -n 's/^[Ss]erver-[Tt]iming: render;dur=//p' >> "$out/bench-$z-$px.txt"
        i=$((i + 1))
      done
      j=$((j + 1))
    done
    # Drawn: the requests with a time above 0 (the others came from the cache).
    sort -n "$out/bench-$z-$px.txt" | awk -v z="$z" -v px="$px" '
      { n++; if ($1 > 0) { d[++m] = $1; s += $1 } }
      END {
        if (m == 0) { printf "%-6s %-5s %6d %6d %9s\n", z, px, n, 0, "-"; exit }
        med = (m % 2) ? d[(m + 1) / 2] : (d[m / 2] + d[m / 2 + 1]) / 2
        p = int(0.9 * m + 0.999); if (p < 1) p = 1
        printf "%-6s %-5s %6d %6d %7.1fms %7.1fms %7.1fms %9.1fms\n", z, px, n, m, med, d[p], d[m], s / n }'
  done
done

if [ -r "/proc/$pid/status" ]; then
  echo "peak memory: $(sed -n 's/^VmHWM:[[:space:]]*//p' "/proc/$pid/status")"
else
  echo "memory at the end (RSS): $(ps -o rss= -p "$pid" | tr -d ' ') kB"
fi
kill "$pid"
wait "$pid" 2>/dev/null || true
trap - EXIT
