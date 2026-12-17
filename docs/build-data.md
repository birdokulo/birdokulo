---
title: Building the data
nav_order: 7
---

# Building the data yourself

**The project publishes no data for now** – no index files for the geocoder and no tile sets for the map. You
download the sources and build both yourself; this page takes you from nothing to

- **(a)** an index file for the geocoder – Germany, one state, or Berlin and Brandenburg – and
- **(b)** a map of Germany – the 2D base with the sea, and the optional 3D add-on with terrain and 3D buildings – or of
  a smaller area.

Later the project will publish index files of its own, once the licence question (combining OpenStreetMap's ODbL with
the states' licences in one file, [spec § 11](spec.md); the assessment so far:
[sources](sources.md#publishing-index-files-the-licences-and-the-odbl)) is settled. The workflows *Data* and *Map
data* (`.github/workflows/data.yml`, `map-data.yml`) can build the same files, but they run only by hand and only into
a draft release that nobody publishes until then.

Every number on this page was measured on one machine – an Apple M1 Max laptop (10 cores, 64 GB, SSD), macOS,
`/usr/bin/time -l` (*peak footprint* is the memory the system charges the process at its worst, *peak RSS* what was
resident) – on 2026-12-13 unless it says otherwise. Other machines differ; **estimate** marks numbers that were not
measured, **OPEN** what is not known. This page is no legal advice: read each source's terms before you use or pass on
what you build from it.

Contents: [What you need](#what-you-need) · [The sources](#the-sources) · [(a) The geocoder's index
file](#a-the-geocoders-index-file) · [(b) The map](#b-the-map) · [House coordinates by
state](#official-house-coordinates-by-state) · [Updating every month](#updating-every-month) ·
[Troubleshooting](#troubleshooting)

## What you need

**Programs:**

```sh
cargo install birdokulo            # build, index, serve (or a ready-made program from the release)
cargo install birdokulo-map-prep   # the map: build, pack, serve
```

Besides: `curl`, `unzip`, `md5sum` (macOS: `md5 -r`) and `sha256sum` (macOS: `shasum -a 256`). For a smaller area
than a Geofabrik extract you also need [osmium](https://osmcode.org/osmium-tool/) (`osmium extract`; packaged by most
distributions, `brew install osmium-tool`, or `nix shell nixpkgs#osmium-tool`).

**Machine, per step (measured, Germany):**

| Step | Time | Peak memory | Disk it writes |
|---|---|---|---|
| Geocoder: index of Germany, OpenStreetMap only | 11 min (`build` 8.5 min, `index` 2.5 min) | 6.8 GB | 1.7 GB intermediate + 1.1 GB index |
| Geocoder: Berlin + Brandenburg, official + OSM | 65 s (`build` 48 s, `index` 16 s) | 540 MB | 213 MB intermediate + 71 MB index |
| Map: 2D base of Germany (`--water`) | 11–19 min (16 bands; measured 2026-12-16 on a busy machine) | **2.8 GB** RSS on Linux; 4.2 GB footprint on macOS | 7.7 GB tiles (+ 1.0 GB temporary) + 7.6 GB archive |
| Map: 3D add-on of Germany (DGM200, LoD2 of 14 states) | 1 h 42 min | **1.8 GB** footprint | 7.9 GB tiles + 8.0 GB archive |
| Map: base + add-on of Brandenburg | 74 s + 210 s | 1.0 GB, 1.2 GB | 465 MB + 529 MB tiles, 438 MB + 443 MB archives |

Inputs on disk: the Germany extract 4.9 GB, the water polygons 0.9 GB (1.3 GB unpacked), DGM200 35 MB, the LoD2 models
of 14 states 668 GB (as downloaded; ZIPs are read in place); base and add-on take 15.6 GB as tiles and as many
again as archives (the tile directories can go once packed). So the whole map of Germany with all LoD2 needs about
**700 GB** of disk; without LoD2 about **40 GB**.

## The sources

What each source is, where it comes from, under which terms, and how big and how fresh it is (checked 2026-12-13 on
the pages named; sizes from the server's `Content-Length`).

| Source | Get it from | Licence, attribution | Size | Updated | Checksum |
|---|---|---|---|---|---|
| OpenStreetMap, Germany | `https://download.geofabrik.de/europe/germany/germany-latest.osm.pbf` (page `download.geofabrik.de/europe/germany.html`) | ODbL 1.0, `© OpenStreetMap contributors` | 4,901,569,324 bytes | daily | `.md5` beside the file |
| OpenStreetMap, one state | `https://download.geofabrik.de/europe/germany/<state>-latest.osm.pbf` – `berlin`, `brandenburg`, `bayern`, `nordrhein-westfalen` … (Bayern, Baden-Württemberg and Nordrhein-Westfalen also by region) | as above | Berlin 100 MB, Brandenburg 298 MB | daily | `.md5` |
| Official house coordinates | per state – see [below](#official-house-coordinates-by-state) | per state | 10–90 MB a state | quarterly to yearly | mostly none |
| Sea (water polygons) | `https://osmdata.openstreetmap.de/download/water-polygons-split-4326.zip` (page `osmdata.openstreetmap.de/data/water-polygons.html`) | ODbL 1.0, `© OpenStreetMap contributors` | 911,117,364 bytes; `water_polygons.shp` 1.28 GB unpacked | daily | none published |
| Terrain: BKG DGM200 | `https://daten.gdz.bkg.bund.de/produkte/dgm/dgm200/aktuell/dgm200.utm32s.tiff.zip` (product page on `gdz.bkg.bund.de`, "DGM200") | dl-de/by-2.0, `© GeoBasis-DE / BKG (<year of download>) dl-de/by-2-0` | 35,445,014 bytes | irregularly (rebuilt from DGM1 on 2026-11-06) | `.md5` beside the file |
| 3D buildings (LoD2) | per state – see [the LoD2 table](#lod2-models-by-state) | per state | 0.5–220 GB a state | per state | per state, mostly none |

The geocoder reads OpenStreetMap and the house coordinates; the map reads OpenStreetMap, the water polygons, DGM200 and
LoD2. Each tile set and index file names its sources in its own metadata (`meta.json`, `/api/v1/data`), and clients
show the attribution from there – you do not add it by hand, but you must keep it visible.

**Fetching:**

```sh
mkdir -p data && cd data
# OpenStreetMap, checked against Geofabrik's checksum
curl -fLO https://download.geofabrik.de/europe/germany/germany-latest.osm.pbf
curl -fLO https://download.geofabrik.de/europe/germany/germany-latest.osm.pbf.md5
md5sum -c germany-latest.osm.pbf.md5          # macOS: [ "$(md5 -q germany-latest.osm.pbf)" = "$(cut -d' ' -f1 germany-latest.osm.pbf.md5)" ]
# the sea (only the shapefile is needed)
curl -fLO https://osmdata.openstreetmap.de/download/water-polygons-split-4326.zip
unzip water-polygons-split-4326.zip 'water-polygons-split-4326/water_polygons.*' -d water
shasum -a 256 water-polygons-split-4326.zip > water-polygons.sha256   # your own record: none is published
# terrain, checked against the BKG's checksum
curl -fLO https://daten.gdz.bkg.bund.de/produkte/dgm/dgm200/aktuell/dgm200.utm32s.tiff.zip
curl -fLO https://daten.gdz.bkg.bund.de/produkte/dgm/dgm200/aktuell/dgm200.utm32s.tiff.zip.md5
md5sum -c dgm200.utm32s.tiff.zip.md5
unzip dgm200.utm32s.tiff.zip -d dem           # dem/dgm200/dgm200_utm32s.tif
```

Geofabrik moved Germany's extract into the folder `europe/germany/` (2026); the old address
`europe/germany-latest.osm.pbf` redirects there. Ask politely: one download at a time, and `curl -z <file>` to fetch
only a newer file. The PBF header carries the date of the data (`osmosis_replication_timestamp`): the map copies it
into `meta.json` as `data_date`.

## (a) The geocoder's index file

One index file per source is the usual way (`birdokulo serve` takes any number of `--data` and searches them as one,
[spec § 7.2](spec.md#72-build)): OpenStreetMap for the area, and each state's house coordinates on their own – so a
new delivery of one state rebuilds only its file. Two commands per file: `build` writes the intermediate format,
`index` the index file.

### Berlin and Brandenburg

```sh
curl -fLO https://download.geofabrik.de/europe/germany/brandenburg-latest.osm.pbf   # Berlin is inside Brandenburg's extract
curl -fLO https://download.geofabrik.de/europe/germany/brandenburg-latest.osm.pbf.md5
md5sum -c brandenburg-latest.osm.pbf.md5
python3 -I scripts/fetch-official.py be be      # Berlin's house coordinates; prints be/adressen-be.txt
# Brandenburg's: see "Brandenburg" below (adressen-bb.txt)
birdokulo build --osm brandenburg-latest.osm.pbf --hk be/adressen-be.txt --hk adressen-bb.txt --out bb-be.csv
birdokulo index --data bb-be.csv --out bb-be.birdokulo --date osm=2026-12-10 --date be=2026-12-09 --date bb=2026-12-10
birdokulo serve --data bb-be.birdokulo          # http://127.0.0.1:18095
```

`--date <source>=YYYY-MM-DD` writes the date of each source's data into the file (`/api/v1/data` shows it): for
OpenStreetMap the extract's date, for a state the date of its delivery or the day you downloaded it. Source ids:
`osm`, and the state's two letters (`be`, `bb`, `bw`, `by`, `hb`, `hh`, `he`, `mv`, `ni`, `nw`, `rp`, `sl`, `sn`,
`st`, `sh`, `th`).

Measured (Berlin's file of 2026-12-09, Brandenburg's of 2026-12-10, `brandenburg-latest.osm.pbf` of 2026-12-10):
`build` 48 s, 538 MB peak footprint – 395,153 addresses of Berlin, 869,362 of Brandenburg, 1,278,230 from
OpenStreetMap and 128,841 named places – 213 MB intermediate; `index` 16 s, 382 MB, a 71 MB index file with 1,293,100
addresses in 53,144 streets.

### One state

The same with the state's extract and its house coordinates (if the state has open ones, [below](#official-house-coordinates-by-state)):

```sh
curl -fLO https://download.geofabrik.de/europe/germany/sachsen-latest.osm.pbf
python3 -I scripts/fetch-official.py sn sn       # prints the file to give --hk
birdokulo build --osm sachsen-latest.osm.pbf --out osm-sn.csv
birdokulo build --hk sn/<printed file> --out sn.csv
birdokulo index --data osm-sn.csv --out osm-sn.birdokulo --date osm=<extract date>
birdokulo index --data sn.csv --out sn.birdokulo --date sn=<date>
birdokulo serve --data osm-sn.birdokulo --data sn.birdokulo
```

Building needs about 0.3 GB of memory per million addresses (2026-12-11; Nordrhein-Westfalen, the largest state,
1.3 GB).

### Germany

```sh
birdokulo build --osm germany-latest.osm.pbf --out osm-de.csv
birdokulo index --data osm-de.csv --out osm-de.birdokulo --date osm=<extract date>
# then one file per state, as above
```

Measured (extract of 2026-12-09): `build` 508 s, peak footprint 6.8 GB – 20,696,656 addresses and 1,776,981 named
places, 234,750 skipped – a 1.7 GB intermediate; `index` 151 s, 5.7 GB, a 1.1 GB index file with 20,089,372
addresses in 1,139,196 streets. `serve` with it started in 0.5 s and held 0.3 GB after its first queries (the houses stay in the file, `--memory disk`). All in one file instead – every state's file and OpenStreetMap in one `build` and one
`index` – took about 9 GB and 10 minutes (2026-12-11); one file per source keeps each step small.

`scripts/fetch-official.py <state> <directory>` fetches the open states (`be bw hb he hh mv ni nw rp sl sn st th`) and
prints the file to give `--hk`; `--zip <file>` unpacks a download you already have instead. Brandenburg, Schleswig-
Holstein and Bayern need a person ([below](#official-house-coordinates-by-state)). Where a state's own file
is missing, OpenStreetMap answers alone ([what that means](data.md#what-is-delivered-per-state)).

## (b) The map

A map comes as a **2D base** – roads, areas, the sea, labels, house numbers and OpenStreetMap buildings, no terrain –
and an optional **3D add-on** laid over it: terrain and the buildings standing on it, LoD2 models where there are
([map: split maps](map.md#split-maps-base-and-3d-add-on-022)). Each is one tile directory, packed into one archive
(`.bmap`) to serve.

### 2D base

```sh
birdokulo-map-prep build --input germany-latest.osm.pbf --out de-base --buildings --building-bands 16 \
  --water water/water-polygons-split-4326
birdokulo-map-prep pack --dir de-base --out de-base.bmap
birdokulo-map-prep serve --archive de-base.bmap            # http://127.0.0.1:18098/meta.json
```

Labels take the name on the spot: in Lusatia "Cottbus - Chóśebuz", in North Frisia two names, near the borders the
neighbour's spelling. For German names wherever OpenStreetMap has them add `--lang de` (`name:de`, else `name`); any
other language works the same (`--lang en`). It changes only the labels – the geocoder's index is built apart.

| Option | What it does |
|---|---|
| `--buildings` | OpenStreetMap buildings, extruded, in the tiles of the highest level |
| `--building-bands 16` | buildings are read in 16 strips of longitude: less memory, two more passes over the extract each (default 8) |
| `--water <dir>` | the sea from the water polygons (a country's extract alone cannot close its coast, [map: sea](map.md#sea-from-water-polygons---water-022)) |
| `--strips 8` | each zoom level is written in 8 strips of columns (default): more, less memory |
| `--lang de` | labels in one language (`name:de`, else `name`) |
| `--max-zoom 14` | the highest level with its own tiles (default) |

Measured, Germany (extract of 2026-12-09; map-prep 0.3.0 and 0.2.6 on 2026-12-16, 0.2.3 on 2026-12-13; Linux: the
same machine, a virtual machine with 6 cores and 12 GB):

| Version, `--building-bands` | Time | Peak footprint | Peak RSS |
|---|---|---|---|
| 0.3.0, 16, Linux | 1,151 s | – | **2.8 GB** |
| 0.3.0, 16, macOS | 1,138 s | **4.2 GB** | 4.7 GB |
| 0.2.6, 16 | 739 s | 5.3 GB | 6.1 GB |
| 0.2.3, 16 (two runs) | 665 s, 692 s | 8.5 GB, 8.0 GB | 8.8 GB, 8.7 GB |
| 0.2.3, 32 (two runs) | 1,101 s, 1,105 s | 7.7 GB, 7.7 GB | 8.6 GB, 8.7 GB |

Either way 257,286 tiles, 7,600 MB, 39.8 M buildings drawn – 0.3.0 and 0.2.6 the same bytes; `pack` 26 s, 7,605 MB,
0.2 GB. On Linux 0.3.0 held 2.8 GB while reading the extract, 2.5 GB in the zoom levels and 2.1 GB in the building
bands (GB: 10⁹ bytes, as the tools print them; 2.8 GB = 2.6 GiB). On macOS the peak footprint was 4.2 GB (what the allocator keeps of freed memory varies from run to run), and RSS
is higher still, because macOS counts freed pages until it needs them. So the command above should
fit a Linux machine with 4 GB, with little to spare – not tried on one (**OPEN**); 8 GB is comfortable (a Mac with
8 GB should do too, not tried). While it runs, the build also keeps the points of the features in a temporary file in `--out`,
`points.tmp` (1.0 GB for Germany; removed at the end). Times vary with the machine's load (these runs shared it with
other builds; an earlier state of 0.3.0 took 648 s on a quieter machine). 0.2.6 needed 5.3 GB, 0.2.3 8.0–8.5 GB, 0.2.2 8.8 GB, 0.2.1
13.5 GB ([map: memory of the preparation](map.md#memory-of-the-preparation-030-2026-12-16)).

### 3D add-on

```sh
birdokulo-map-prep build --input germany-latest.osm.pbf --out de-3d --addon-of de-base \
  --terrain dem/dgm200/dgm200_utm32s.tif --buildings --building-bands 128 \
  --lod2 be=lod2/be --lod2 bb=lod2/bb --lod2 nw=lod2/nw …     # one --lod2 per state you have
birdokulo-map-prep pack --dir de-3d --out de-3d.bmap
birdokulo-map-prep serve --archive de-base.bmap            # the base; the add-on is a second set:
birdokulo-map-prep serve --archive de-3d.bmap --port 18099
```

- `--addon-of` takes the base's bounds, zoom levels and date; build both from the **same extract** (a different date is
  warned about). Without `--lod2` the add-on has terrain and OpenStreetMap buildings standing on it.
- `--lod2 <state>=<path>`: a file or a directory searched for `.gml`, `.xml` and `.zip` files (ZIPs are read in place,
  never unpacked to disk). Check a download first with `birdokulo-map-prep lod2-check --lod2 <state>=<path>` – it only
  reads and counts.
- `--building-bands 128`: the LoD2 models, not OpenStreetMap, set the add-on's memory; more bands, less memory, longer.
- `--buildings-bbox west,south,east,north` (repeatable): only the buildings – OpenStreetMap and LoD2 – inside these
  boxes; for quick tests.

Measured, Germany with DGM200 and the LoD2 models of 14 states (all but Saarland and Thüringen; 668 GB in about
152,000 files): 6,133 s (1 h 42 min, user time 9.9 h), peak footprint **1.8 GB**, peak RSS 3.2 GB; 210,031 tiles,
7,952 MB; 54.9 M LoD2 buildings replace 34.2 M OpenStreetMap ones, 60.5 M are drawn (2,772 over a tile's budget).
`pack`: 19 s, 7,956 MB, 0.1 GB. Since 0.2.3 the LoD2 documents are read as a stream, a building at a time; 0.2.2
needed 16.8 GB for the same add-on. Each of the 128 bands reads the extract twice and its LoD2 documents (5–50 s), 47 s on average; with the memory this low, fewer bands may be faster (not measured).

Clients: the TypeScript SDK `map.addAddon({ archive: "de-3d.bmap" })`, Flutter `MapView(addonArchivePaths: [...])`
([map](map.md#split-maps-base-and-3d-add-on-022)).

### A smaller map: a state, Berlin and Brandenburg, a city

Take the state's extract from Geofabrik as it is, or cut a box with osmium – a box keeps the coast closable, a city
stays small:

```sh
osmium extract -b 13.08,52.33,13.77,52.68 brandenburg-latest.osm.pbf -o berlin-box.osm.pbf   # Berlin
birdokulo-map-prep build --input brandenburg-latest.osm.pbf --out bb-base --buildings --water water/water-polygons-split-4326
birdokulo-map-prep build --input brandenburg-latest.osm.pbf --out bb-3d --addon-of bb-base \
  --terrain dem/dgm200/dgm200_utm32s.tif --buildings --lod2 be=lod2/be --lod2 bb=lod2/bb
birdokulo-map-prep pack --dir bb-base --out bb-base.bmap
birdokulo-map-prep pack --dir bb-3d --out bb-3d.bmap
```

Measured (`brandenburg-latest.osm.pbf` of 2026-12-10, which holds Berlin; the LoD2 models of Berlin and Brandenburg,
17,732 documents, 6.9 GB of ZIPs):

| Step | Time | Peak footprint | Output |
|---|---|---|---|
| `osmium extract -b 13.08,52.33,13.77,52.68` (osmium 1.19.1) | 23 s | 4.0 GB | 121 MB |
| base (`--buildings --water`) | 74 s | 1.0 GB | 21,515 tiles, 438 MB; 2.3 M OSM buildings |
| add-on (DGM200, `--lod2 be=… --lod2 bb=…`) | 210 s | 1.2 GB | 34,441 tiles, 443 MB; 3.0 M LoD2 buildings replace 1.9 M OSM ones, 3.4 M drawn |
| `pack`, each | 2–3 s | 50 MB | 438 MB, 443 MB |
| add-on with `--buildings-bbox 13.3,52.48,13.45,52.55`, Berlin's LoD2 only | 60 s | 0.2 GB | 59,485 LoD2 buildings (all of Berlin: 641,813) |

### Neighbouring countries (`--context`)

Without them the map of Germany ends at the border: the sea beyond it is there (`--water`), the neighbours' land is
empty. `--context <pbf>` (repeatable) adds a coarse picture of them – land, water, forest, main roads, railways,
borders and places, up to z10 (`--context-max-zoom`), without buildings; what the main extract already has is left
out by OpenStreetMap id ([map: context extracts](map.md#context-extracts---context-021)). The neighbours of Germany,
all under `https://download.geofabrik.de/europe/` (sizes on 2026-12-14):

| Extract | Size |
|---|---|
| `denmark-latest.osm.pbf` | 0.50 GB |
| `poland-latest.osm.pbf` | 2.13 GB |
| `czech-republic-latest.osm.pbf` | 0.96 GB |
| `austria-latest.osm.pbf` | 0.82 GB |
| `switzerland-latest.osm.pbf` | 0.55 GB |
| `france-latest.osm.pbf` (or the regions `france/alsace-latest`, `france/lorraine-latest`) | 5.13 GB |
| `luxembourg-latest.osm.pbf` | 0.05 GB |
| `belgium-latest.osm.pbf` | 0.70 GB |
| `netherlands-latest.osm.pbf` | 1.42 GB |

```sh
for c in denmark poland czech-republic austria switzerland france luxembourg belgium netherlands; do
  curl -fLO "https://download.geofabrik.de/europe/$c-latest.osm.pbf"
  curl -fLO "https://download.geofabrik.de/europe/$c-latest.osm.pbf.md5" && md5sum -c "$c-latest.osm.pbf.md5"
done
# optional, less to read: only a band around Germany (osmium-tool)
for c in denmark poland czech-republic austria switzerland france luxembourg belgium netherlands; do
  osmium extract -b 4.8,46.2,16.1,56.1 "$c-latest.osm.pbf" -o "$c-band.osm.pbf"
done
birdokulo-map-prep build --input germany-latest.osm.pbf --out de-base --buildings --building-bands 16 \
  --water water/water-polygons-split-4326 \
  $(for c in denmark poland czech-republic austria switzerland france luxembourg belgium netherlands; do
      printf -- '--context %s-band.osm.pbf ' "$c"; done)
```

The context belongs to the base, not to the 3D add-on (see Troubleshooting). Measured on 2026-12-14 (map-prep 0.2.4,
Apple M1 Max, 10 cores, 64 GB, extracts of that day): cutting the band took 12–26 s per country at about 4 GB each; the
nine bands are 4.2 GB together (France 0.56, Czechia 0.63, Austria 0.68, the Netherlands 1.05 GB). The base with them:

| Base of Germany (`--buildings --building-bands 16 --water`) | Time | Peak memory (footprint / RSS) | Tiles | Size |
|---|---|---|---|---|
| without context, 0.3.0 (2026-12-16) | 1,138 s | **4.2 / 4.7 GB**; Linux: 2.8 GB RSS | 257,286 | 7,599 MB |
| with the nine neighbours, 0.3.0 (2026-12-16) | 928 s | **4.9 / 7.0 GB**; Linux: 3.2 GB RSS | 319,804 | 7,699 MB |
| without context, 0.2.6 (2026-12-16) | 739 s | 5.3 / 6.1 GB | 257,286 | 7,599 MB |
| with the nine neighbours, 0.2.6 (2026-12-16) | 777 s | 5.6 / 6.6 GB | 319,804 | 7,699 MB |
| without context, 0.2.4 | 674 s | 7.8 / 8.8 GB | 257,286 | 7,600 MB |
| with the nine neighbours, 0.2.4 | 822 s | 9.2 / 9.3 GB | 319,804 | 7,700 MB |

The neighbours cost under a minute in 0.2.6 (reading 218 s instead of 88 s on a busy machine; 0.2.4: 119 s instead of
83 s), 0.3–0.5 GB of memory (0.2.4: 1.4 GB) and 100 MB of tiles, up to z10. The 0.3.0 runs shared the machine with
other builds (the base run more than the one with context); their tiles are 0.2.6's, byte for byte. The higher peaks
of the 0.3.0 run with context on macOS were in the building bands, which do not depend on the context
([map: memory of the preparation, 0.3.0](map.md#memory-of-the-preparation-030-2026-12-16)).

### LoD2 models by state

As downloaded for the measurements above (2026-12-11; the research behind it: [sources](sources.md#3d-building-models-lod2-by-state)).
Each state publishes its own tiles under its own licence; a state's model replaces the OpenStreetMap buildings it
covers and names the state in the tiles' attribution.

| State | Where | Licence | Files, size |
|---|---|---|---|
| Baden-Württemberg | `opengeodata.lgl-bw.de/data/lod2/LoD2_32_<E>_<N>_2_bw.zip` – the list from the portal's 2 km grid (the app selects at most 10 tiles) | dl-de/by-2.0, `Datengrundlage: LGL, www.lgl-bw.de` | 9,371 ZIPs, 16.6 GB |
| Bayern | metalink `geodaten.bayern.de/odd/a/lod2/citygml/meta/metalink/09.meta4` (SHA-256 per file inside) | CC BY 4.0, `Bayerische Vermessungsverwaltung – www.geodaten.bayern.de` | 18,297 GML, 152.8 GB |
| Berlin | ATOM `gdi.berlin.de/data/a_lod2/atom/0.atom` | dl-de/zero-2.0 | 925 ZIPs, 1.9 GB |
| Brandenburg | `data.geobasis-bb.de/geobasis/daten/3d_gebaeude/lod2_gml/` (directory listing) | dl-de/by-2.0, `GeoBasis-DE/LGB` | 19,315 ZIPs, 5.0 GB |
| Bremen | `gdi2.geo.bremen.de/inspire/download/LoD/data/LOD2_CITYGML_HB.zip`, `…_BHV.zip` | CC BY 4.0, `Landesamt GeoInformation Bremen` | 2 ZIPs (ZIPs inside), 0.5 GB |
| Hamburg | `daten-hamburg.de/opendata/3d_stadtmodell_lod2/` (from the Transparenzportal) | dl-de/by-2.0, `Freie und Hansestadt Hamburg, LGV` | 1 ZIP, 0.7 GB |
| Hessen | `gds.hessen.de` Downloadcenter, *3D-Gebäudemodelle LoD2*, per municipality (the links carry the day's date) | no conditions (portal) | 483 ZIPs, 10.6 GB |
| Mecklenburg-Vorpommern | ATOM `geodaten-mv.de/dienste/gebaeude_atom` | CC BY 4.0, `© GeoBasis-DE/M-V <year>` | 6,344 ZIPs, 1.9 GB |
| Niedersachsen | STAC `lod.stac.lgln.niedersachsen.de/collections/lod2/items` (asset `lod2-gml`) | CC BY 4.0, `© GeoBasis-DE/LGLN <year>` | 37,928 GML, 146.8 GB |
| Nordrhein-Westfalen | `opengeodata.nrw.de/produkte/geobasis/3dg/lod2_gml/lod2_gml/` (`index.json`) | without conditions (dl-de/zero: OPEN) | 35,022 GML, 219.7 GB |
| Rheinland-Pfalz | `geobasis-rlp.de/data/geb3dlo/current/gml/` (directory listing) | dl-de/by-2.0 | 5,266 GML, 65.2 GB |
| Sachsen | `geodaten.sachsen.de/batch-download-4719.html` (per district) | dl-de/by-2.0, `Quelle: GeoSN, dl-de/by-2-0` | 4,938 ZIPs, 6.8 GB (20 of them were HTML pages: skipped with a warning) |
| Sachsen-Anhalt | `geodatenportal.sachsen-anhalt.de` – the state in 4 ZIPs | dl-de/by-2.0, `© GeoBasis-DE / LVermGeo ST` | 4 ZIPs, 4.5 GB |
| Schleswig-Holstein | GeoJSON list `geodaten.schleswig-holstein.de/gaialight-sh/_apps/dladownload/single.php?file=LOD2_SH_Massendownload.geojson&id=4` (the server builds each file, 30–50 s) | CC BY 4.0, `©GeoBasis-DE/LVermGeo SH/CC BY 4.0` | 13,805 XML, 35.3 GB |
| Saarland | INSPIRE WFS only (GML 3.2 – not read); the CityGML is sold | dl-de/by-2.0 | – |
| Thüringen | `opengeodata.thueringen.de/3dgebaeude/LoD2/LoD2_32_<E>_<N>_2_TH.zip`; the list from the download client (`gaialight-th/_apps/dladownload/_ajax/overview.php?bbox[]=…&crs=EPSG:25832&type[]=geb3d`, at most 200 tiles a box) | CC BY 4.0, `© GDI-Th` | 4,390 ZIPs, 2.4 GB (2026-12-14); 2,333,275 buildings |

These are hundreds of thousands of files: fetch them with a script that resumes and keeps a log, one state after the
other, gently. The states' attribution texts in birdokulo (`birdokulo_map_format::SOURCES`) are still to be checked
against each state's terms, years included (OPEN).

## Official house coordinates by state

Checked 2026-12-13 on the pages named (no dataset was downloaded for this check). *Read* says what `birdokulo build
--hk` reads; *fetch* whether `scripts/fetch-official.py` gets it for you.

| State | Where | Licence, attribution as asked | Access | Updated, size | birdokulo |
|---|---|---|---|---|---|
| Baden-Württemberg | `https://opengeodata.lgl-bw.de/data/hk/hk_bw.zip` (product list `opengeodata.lgl-bw.de`; terms `lgl-bw.de/Produkte/Open-Data/`) | dl-de/by-2.0, `Datenquelle: LGL, www.lgl-bw.de, dl-de/by-2-0` | open; without postal fields (with them: by e-mail, for a fee) | twice a year (file of 2026-10-08), 73 MB | read, fetch |
| Bayern | LDBV, `ldbv.bayern.de/produkte/liegenschaftsinformationen/hauskoordinaten.html` | OPEN (in the contract) | **paid**: order by e-mail, fax, letter or the contact form; "Basisbetrag: 0,15 € je Objekt", "Mindestbetrag: 100,00 €", discounts in the LDBV's price list | OPEN | probably read (HK text; OPEN) |
| Berlin | ATOM `https://gdi.berlin.de/data/adressen_berlin/atom/0.atom` → `HKO_EPSG25833.zip` | dl-de/zero-2.0, no attribution required | open | feed of 2026-12-09; 10 MB | read, fetch (EPSG:25833) |
| Brandenburg | LGB GEOBROKER, product *Georeferenzierte Adresse Land Brandenburg* (`geobroker.geobasis-bb.de`, Produktsuche → Liegenschaftskataster) | dl-de/by-2.0, `© GeoBasis-DE/LGB, dl-de/by-2-0, (Daten geändert)` | free; an order on the GEOBROKER (account: see below) | half-yearly (updated 2026-09-30, published 2026-10-06); size OPEN | read |
| Bremen | `https://gdi2.geo.bremen.de/inspire/download/ALKIS_Gebaeudeadressen/data/GEBAEUDEADRESSEN_SHP_FHB.zip` (page `geo.bremen.de`, *Hausumringe und Hauskoordinaten*) | CC BY 4.0 (attribution text OPEN; birdokulo names `Landesamt GeoInformation Bremen`) | open, Shapefile (the ASCII version is sold) | yearly (file of 2026-09-28), 11 MB | read (`.shp`), fetch |
| Hamburg | Transparenzportal dataset `alkis-adressen-hamburg26` → `https://www.daten-hamburg.de/opendata/ALKIS_Adressen/ALKIS_Adressen_HH_<date>.zip` | dl-de/by-2.0, `Freie und Hansestadt Hamburg, Landesbetrieb Geoinformation und Vermessung (LGV)` | open, GML | quarterly (2026-10-02), 12 MB | read (`.gml`), fetch |
| Hessen | `gds.hessen.de` → Downloadcenter → *Liegenschaftskataster* → *Hauskoordinaten ohne Postalische Angaben (txt)* | dl-de/zero-2.0 (2026-12-11; not re-read 2026-12-13: the page needs JavaScript – OPEN) | open; the link carries the day's date | OPEN, 27 MB (2026-12-11) | read, fetch |
| Mecklenburg-Vorpommern | `https://www.geodaten-mv.de/dienste/alkis_hklight_download?index=0&dataset=b0828575-fe32-49bb-a703-d74e415a979c&file=HKlight.zip` (*HK light*) | CC BY 4.0, `© GeoBasis-DE/M-V <year>` (2026-12-11; not confirmed 2026-12-13 – OPEN) | open | twice a year (OPEN), 9 MB | read, fetch |
| Niedersachsen | INSPIRE WFS `https://www.inspire.niedersachsen.de/doorman/noauth/alkis-dls-ad` | CC BY 4.0, `LGLN (<year>) Creative Commons Namensnennung – 4.0 International (CC BY 4.0)` (capabilities) | open web service only (a file: OPEN) | OPEN | fetch (about an hour, by map tiles) |
| Nordrhein-Westfalen | `https://www.opengeodata.nrw.de/produkte/geobasis/lk/akt/gebref_txt/gebref_EPSG25832_ASCII.zip` | dl-de/zero-2.0 | open; *Gebäudereferenzen* (no postal fields) | file of 2026-10-15, 90 MB | read, fetch |
| Rheinland-Pfalz | `https://geobasis-rlp.de/data/hk/current/zip/HAUSKOORDINATEN_RP.zip` | dl-de/by-2.0, `©GeoBasis-DE / LVermGeoRP<year>, dl-de/by-2-0, www.lvermgeo.rlp.de [Daten bearbeitet]` (`geoshop.rlp.de/dl-de_by-2-0.html`) | open | file of 2026-08-26, 27 MB | read, fetch |
| Saarland | OGC API Features `https://geoportal.saarland.de/spatial-objects/416`, collection `GDI_ALKIS_Gebaeude:Hauskoordinaten` | dl-de/by-2.0, `© GeoBasis DE/LVGL-SL (<year>)` (dataset metadata; the API itself says `none`) | open web service only | weekly (metadata) | fetch (about 5 minutes) |
| Sachsen | `https://www.geodaten.sachsen.de/downloadbereich-hauskoordinaten-4172.html` → `hk_sn_ascii.zip` on `geocloud.landesvermessung.sachsen.de` | dl-de/by-2.0, `Quelle: GeoSN, dl-de/by-2-0` | open | quarterly (file of 2026-10-30), 22 MB | read, fetch |
| Sachsen-Anhalt | `https://www.lvermgeo.sachsen-anhalt.de/de/gdp-open-data.html` → `gebaeudereferenzen.zip` | dl-de/by-2.0 (text OPEN; birdokulo names `© GeoBasis-DE / LVermGeo ST`) | open; *Gebäudereferenzen* (no postal fields). Full HK-DE only on request, for a fee | 09/2026, 17 MB | read, fetch |
| Schleswig-Holstein | `https://geodaten.schleswig-holstein.de/gaialight-sh/_apps/dladownload/dl-hk_alkis.html` | CC BY 4.0, `©GeoBasis-DE/LVermGeo SH/CC BY 4.0` (with changes: `(Quelle verändert)`; `…/dladownload/lizenz.html`) | free, no account; a **download job** the server prepares | OPEN | read |
| Thüringen | `https://opengeodata.thueringen.de/hausko_umr/HK-TH.zip` (page `geoportal.thueringen.de/gdi-th/download-offene-geodaten`) | CC BY 4.0, `© GDI-Th` (2026-12-14) | open, no CAPTCHA on the file; off from 2026-11-20 to 2026-12-14 | 2026-03-26, 11 MB | read, fetch |

No state publishes a checksum for these files (checked where a `.md5` or `.sha256` beside the file would be: none);
keep your own (`sha256sum`) to know whether a new download changed.

**Brandenburg (account and order).** Open `geobroker.geobasis-bb.de`, find *Georeferenzierte Adresse Land
Brandenburg* (product search, cadastre), choose the whole state in the text format (HK-DE, EPSG:25833) and go through
the order; it costs nothing. Whether the order needs an account – the GEOBROKER offers registration and login – is
**OPEN** (2026-12-10 it did); the file is prepared and then offered for download. Ours was `adressen-bb.txt` (with a
header line, 869,362 addresses). New (2026-12-13): the LGB also serves the house coordinates through an open OGC API
(`ogc-api.geobasis-bb.de/datasets/gaz`, collection `Hauskoordinaten`, no account); birdokulo does not fetch from it
yet (OPEN).

**Schleswig-Holstein (download job).** On the page above, under *Auswahl einschränken* pick *Hauskoordinaten*, click
*Auswahl anwenden*, select the newest date (e.g. `202611_HK_aus_ALKIS_ohne_PLZ_Abgleich_UTMo32`), start the download;
the server builds the archive, then the ZIP comes. Use `adressen-sh.txt` inside (2026-12-11: 955,101 addresses).

**Bayern (payment).** Order from the LDBV and check with it whether your licence allows serving the coordinates in your
own birdokulo; without them Bayern is answered from OpenStreetMap. Its open LoD2 models carry addresses; reading
them as an address source is planned.

**Thüringen.** Back since 2026-12-14, fetched like the other open states (`scripts/fetch-official.py th`); no
postcodes in the file.

More on each state – formats, fields, what birdokulo makes of them: [getting the data](data.md) and
[sources](sources.md).

## Updating every month

OpenStreetMap changes daily, the states every few months. A monthly round:

1. **Fetch** what changed: `curl -z <file> -fLO <url>` fetches only a newer file; check Geofabrik's `.md5`. Note the
   extract's date (Geofabrik's `Last-Modified`, or `meta.json`'s `data_date` after the map build).
2. **Build beside** the files in use, under new names, on the same file system: `osm-de.birdokulo.new`,
   `de-2027-01-base/`, `de-2027-01-base.bmap`.
3. **Check** the new files: `birdokulo search --data osm-de.birdokulo.new "Unter den Linden 1, Berlin"`; for a map,
   `birdokulo-map-prep serve --archive de-2027-01-base.bmap --port 18100` and look at it.
4. **Swap without downtime:**
   - Geocoder: `mv osm-de.birdokulo.new osm-de.birdokulo` and send the server `SIGHUP` (`systemctl reload birdokulo`):
     it loads the new file while the old one answers, then swaps
     ([operation](operation.md#changing-the-data)). Never copy over the file in place.
   - Map: `mv de-2027-01-base.bmap de-base.bmap` (atomic on one file system). `birdokulo-map-prep serve` notices the
     replaced archive within a second and serves it; requests under way finish with the old file
     ([map: switching tile sets](map.md#switching-tile-sets-without-downtime)). A tile directory is swapped by a
     symlink: `ln -sfn de-2027-01-base de-base`. Clients compare `data_date` in `meta.json` to know the new set is
     live. Base and 3D add-on belong together: swap both.
5. **Keep** the previous files until the new ones have served for a while, then remove them.

The add-on depends on the OpenStreetMap extract only for its buildings; if you keep last month's LoD2 and terrain, it
still has to be rebuilt from the new extract so that base and add-on match.

## Troubleshooting

| Symptom | Cause, remedy |
|---|---|
| `md5sum: WARNING: 1 computed checksum did NOT match` | The download is incomplete or Geofabrik wrote a new file meanwhile: fetch both again. |
| `warning: the sea is left out: the ends where the extract cuts the coast … do not pair up` | The extract is cut along a border, so its coastline cannot be closed. Give `--water`, or cut a box with `osmium extract -b`. |
| `--water and --no-sea exclude each other`, `--overlay, --context, --water and --utilities belong to the base` | Options of the base given to an add-on, or contradicting ones: drop one. |
| `warning: the extract's date (…) is not the base's (…)` | Base and add-on from different extracts: rebuild the add-on from the base's extract. |
| `… is neither empty nor an earlier build` | `--out` points at a directory with other files: give a new or empty one (an earlier build is replaced). |
| `warning: … is not a ZIP file, left out` | A LoD2 server answered a tile with an HTML page (Sachsen: 20 of 4,938). Fetch that tile again; the rest builds. |
| `…: CRC mismatch` or `…: N of M bytes` | A damaged ZIP: the run stops. Fetch the file again. |
| `…: no srsName of UTM zone 32 or 33` | A LoD2 document in another reference system: not supported; leave it out. |
| The build is killed, or the machine swaps | Too little memory: more `--building-bands` (buildings, LoD2), more `--strips` (zoom levels), or a smaller area. The peaks above are the guide: 2.8 GB RSS on Linux (4.2 GB footprint on macOS) for the base of Germany, under 2 GB for the add-on. A killed build leaves `points.tmp` in `--out`; the next build into it removes it. |
| A building stage takes hours | Each band reads the extract twice: fewer bands are faster when memory allows. The LoD2 documents are read per band that they reach into. |
| `birdokulo: reload failed, the old data stays: …` | The new index file is damaged or of another layout: build it again with the same birdokulo as the server. |
| The map shows the old data after a swap | Tiles are cached up to `--max-age` (default an hour): lower it, or let clients add `data_date` to their tile URLs. |
| `GET /api/v1/data` shows no date for a source | The index was built without `--date <source>=YYYY-MM-DD`. |
| `osmium: command not found` | Install osmium-tool (above); only needed for cutting boxes. |
