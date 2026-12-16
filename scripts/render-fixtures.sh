#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-or-later
# Draws fixed views of the synthetic town in tests/fixtures/map/musterstadt.osm without a window (the snapshot example
# of birdokulo-map) – the images the headless check in map.yml compares with tests/fixtures/map/reference/.
#   scripts/render-fixtures.sh <out dir>
# Needs osmium (osmium-tool: OSM XML → PBF) and cargo; draws with whatever GPU adapter wgpu finds – in CI Mesa's
# lavapipe (Vulkan on the CPU). Pictures from another adapter (Metal, a real GPU) differ in their anti-aliasing and
# are no references.
set -eu
root="$(cd "$(dirname "$0")/.." && pwd)"
out="$1"
mkdir -p "$out"
out="$(cd "$out" && pwd)"
cd "$root"

osmium cat --overwrite tests/fixtures/map/musterstadt.osm -o "$out/musterstadt.osm.pbf"
cargo build --release --locked -p birdokulo-map-prep
cargo build --release --locked -p birdokulo-map --example snapshot
rm -rf "$out/tiles"
target/release/birdokulo-map-prep build --input "$out/musterstadt.osm.pbf" --out "$out/tiles" --buildings

# name lon lat zoom pitch bearing theme – 512 × 384 pixels at ratio 1, the marker off.
while read -r name lon lat zoom pitch bearing theme; do
  BIRDOKULO_PITCH="$pitch" BIRDOKULO_BEARING="$bearing" BIRDOKULO_THEME="$theme" \
    target/release/examples/snapshot "$out/tiles" "$lon" "$lat" "$zoom" 512 384 1 "$out/$name.png"
done <<'EOF'
2d-cigno 13.1025 52.1000 15 0 0 cigno
3d-cigno 13.1018 52.0992 16.5 55 30 cigno
2d-korvo 13.1025 52.1000 15 0 0 korvo
2d-amtlich 13.1025 52.1000 14 0 0 amtlich
3d-korvo 13.1018 52.0992 16.5 55 30 korvo
3d-amtlich 13.1018 52.0992 16.5 55 30 amtlich
EOF
ls -l "$out"/*.png
