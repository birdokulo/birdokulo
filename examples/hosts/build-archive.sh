#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-or-later
# The tile archive the host programs draw: the synthetic town of tests/fixtures/map/musterstadt.osm, prepared with
# buildings and packed into one file (about 6 KB).
#   examples/hosts/build-archive.sh <out dir>      → <out dir>/musterstadt.bmap
# Needs osmium (osmium-tool: OSM XML → PBF) and cargo.
set -eu
root="$(cd "$(dirname "$0")/../.." && pwd)"
mkdir -p "$1"
out="$(cd "$1" && pwd)"
cd "$root"
osmium cat --overwrite tests/fixtures/map/musterstadt.osm -o "$out/musterstadt.osm.pbf"
cargo build --release --locked -p birdokulo-map-prep
rm -rf "$out/musterstadt-tiles"
target/release/birdokulo-map-prep build --input "$out/musterstadt.osm.pbf" --out "$out/musterstadt-tiles" --buildings
target/release/birdokulo-map-prep pack --dir "$out/musterstadt-tiles" --out "$out/musterstadt.bmap"
ls -l "$out/musterstadt.bmap"
