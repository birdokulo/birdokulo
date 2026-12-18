#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Builds the Berlin test data (docs/build-data.md, "Test data"): a box around Berlin cut from Geofabrik's Germany
# extract, the 2D base map of it (one archive) and one geocoder index from it and Berlin's official house coordinates,
# with each file's metadata, a licence notice (ODbL 1.0), a README and SHA256SUMS – everything that goes into a release
# `testdata-berlin-YYYY-MM`. Only builds: publishing is a maintainer's step.
#
#   scripts/build-testdata.sh <germany-latest.osm.pbf> <HKO_EPSG25833.zip or its unpacked folder> <out dir>
#
# Environment (all optional):
#   BIRDOKULO, MAP_PREP  the programs (default: `birdokulo`, `birdokulo-map-prep` on PATH) – use the release's
#   BBOX                 west,south,east,north (default 13.08,52.33,13.77,52.68: Berlin with a margin)
#   MONTH                YYYY-MM in the file names (default: this month, UTC)
#   BE_DATE              the date of Berlin's data, YYYY-MM-DD (default: "Auslesedatum" in info-be.txt)
#
# Needs osmium-tool, unzip, and sha256sum or shasum. Only adressen-be.txt is taken from Berlin's download (and the
# date line of info-be.txt) – info-be.txt itself names a contact person and does not go into the output.
set -euo pipefail

if [ $# -ne 3 ]; then
  echo "usage: $0 <germany-latest.osm.pbf> <HKO_EPSG25833.zip or folder> <out dir>" >&2
  exit 2
fi
pbf=$1 hko=$2 out=$3
BIRDOKULO=${BIRDOKULO:-birdokulo}
MAP_PREP=${MAP_PREP:-birdokulo-map-prep}
BBOX=${BBOX:-13.08,52.33,13.77,52.68}
MONTH=${MONTH:-$(date -u +%Y-%m)}

die() { echo "build-testdata: $*" >&2; exit 1; }
for tool in osmium unzip "$BIRDOKULO" "$MAP_PREP"; do
  command -v "$tool" >/dev/null || die "$tool not found"
done
if command -v sha256sum >/dev/null; then sha256() { sha256sum "$@"; }; else sha256() { shasum -a 256 "$@"; }; fi
[ -f "$pbf" ] || die "$pbf: no such file"
[ -e "$hko" ] || die "$hko: no such file or folder"
[[ $MONTH =~ ^[0-9]{4}-[0-9]{2}$ ]] || die "MONTH=$MONTH is not YYYY-MM"
if [ -e "$out" ] && [ -n "$(ls -A "$out")" ]; then die "$out is not empty"; fi
mkdir -p "$out"

# One version for both programs: the files say which built them.
version=$("$BIRDOKULO" --version | awk '{print $2}')
map_version=$("$MAP_PREP" --version | awk '{print $2}')
[ "$version" = "$map_version" ] || die "birdokulo is $version, birdokulo-map-prep $map_version: use one release"

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
name="berlin-$MONTH"
source=$(basename "$pbf")

# 1. The box, and the extract's own date from its header.
osm_stamp=$(osmium fileinfo -g header.option.osmosis_replication_timestamp "$pbf")
[ -n "$osm_stamp" ] || die "$pbf has no replication timestamp in its header"
osm_date=${osm_stamp%%T*}
# osmium does not copy the header's timestamp into the extract: set it again, so the map's meta.json has its data_date.
osmium extract --bbox "$BBOX" --output-header "osmosis_replication_timestamp=$osm_stamp" --overwrite \
  -o "$work/$name.osm.pbf" "$pbf"

# 2. Berlin's house coordinates: adressen-be.txt, and the date of the data.
if [ -d "$hko" ]; then
  cp "$(find "$hko" -name adressen-be.txt | head -n 1)" "$work/adressen-be.txt"
  info=$(find "$hko" -name info-be.txt | head -n 1)
  be_line=$([ -n "$info" ] && sed -n 's/^Auslesedatum: *//p' "$info" || true)
else
  unzip -p "$hko" '*adressen-be.txt' > "$work/adressen-be.txt"
  be_line=$(unzip -p "$hko" '*info-be.txt' 2>/dev/null | sed -n 's/^Auslesedatum: *//p' || true)
fi
[ -s "$work/adressen-be.txt" ] || die "no adressen-be.txt in $hko"
BE_DATE=${BE_DATE:-$(printf '%s' "$be_line" | tr -d '\r' | head -c 10)}
[[ $BE_DATE =~ ^[0-9]{4}-[0-9]{2}-[0-9]{2}$ ]] || die "the date of Berlin's data is not known: set BE_DATE=YYYY-MM-DD"

# 3. The geocoder's index: official addresses first, OpenStreetMap beside them, in one file.
"$BIRDOKULO" build --hk "$work/adressen-be.txt" --osm "$work/$name.osm.pbf" --out "$work/$name.csv"
"$BIRDOKULO" index --data "$work/$name.csv" --out "$out/$name.birdokulo" --date "osm=$osm_date" --date "be=$BE_DATE"

# 4. The 2D base map (no sea: Berlin has no coast; local names, no --lang), packed into one archive.
"$MAP_PREP" build --input "$work/$name.osm.pbf" --out "$work/$name-base" --buildings
"$MAP_PREP" pack --dir "$work/$name-base" --out "$out/$name-base.bmap"
cp "$work/$name-base/meta.json" "$out/$name-base.meta.json"

# 5. The licence notice and what this is.
cat > "$out/LICENSE.txt" <<EOF
Berlin test data of birdokulo, $MONTH

This database is made available under the Open Database License:
https://opendatacommons.org/licenses/odbl/1-0/. Any rights in individual contents of the database are licensed under
the Database Contents License: https://opendatacommons.org/licenses/dbcl/1-0/.

Attribution: © OpenStreetMap contributors (https://www.openstreetmap.org/copyright).

The index also holds Berlin's official house coordinates – Geoportal Berlin / Hauskoordinaten, under the Data licence
Germany – Zero – Version 2.0 (dl-de/zero-2.0, https://www.govdata.de/dl-de/zero-2-0), which asks for no attribution;
they are credited here voluntarily.

The files: $name.birdokulo (geocoder index), $name-base.bmap (2D base map tiles), and their .meta.json.
How they were made: README.md, and scripts/build-testdata.sh of birdokulo $version
(https://github.com/birdokulo/birdokulo).
EOF

cat > "$out/README.md" <<EOF
# birdokulo test data: Berlin, $MONTH

For tests only: a fixed snapshot, not updated, no guarantee that a later birdokulo reads it (each release reads only
its own index layout and tile format – rebuild with scripts/build-testdata.sh of that release).

| File | What |
|---|---|
| \`$name.birdokulo\` | geocoder index: Berlin's official house coordinates and OpenStreetMap inside the box |
| \`$name.birdokulo.meta.json\` | its metadata: program, options, the dates of the sources' data |
| \`$name-base.bmap\` | 2D base map tiles of the box (roads, areas, labels with local names, buildings) |
| \`$name-base.meta.json\` | its metadata: bounds, data date, sources, program, options |
| \`LICENSE.txt\` | ODbL 1.0 – © OpenStreetMap contributors |
| \`SHA256SUMS\` | \`sha256sum -c SHA256SUMS\` |

Built with birdokulo $version from:

- OpenStreetMap: Geofabrik's \`$source\` of $osm_stamp, cut to the box $BBOX;
- Berlin's house coordinates (\`HKO_EPSG25833.zip\`, \`adressen-be.txt\`), data of $BE_DATE.

\`\`\`sh
osmium extract --bbox $BBOX --output-header osmosis_replication_timestamp=$osm_stamp -o $name.osm.pbf $source
birdokulo build --hk adressen-be.txt --osm $name.osm.pbf --out $name.csv
birdokulo index --data $name.csv --out $name.birdokulo --date osm=$osm_date --date be=$BE_DATE
birdokulo-map-prep build --input $name.osm.pbf --out $name-base --buildings
birdokulo-map-prep pack --dir $name-base --out $name-base.bmap
\`\`\`

Use: \`birdokulo serve --data $name.birdokulo\`, \`birdokulo-map-prep serve --archive $name-base.bmap\`.
EOF

# 6. Checksums of everything above.
(cd "$out" && sha256 -- * > "$work/SHA256SUMS" && mv "$work/SHA256SUMS" SHA256SUMS)
echo "build-testdata: $out" >&2
ls -l "$out" >&2
