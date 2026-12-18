---
title: Getting the data
nav_order: 5
---

# Getting the data

birdokulo answers from **index files**: one per source – OpenStreetMap for all of Germany, and the official house
coordinates (*Hauskoordinaten*) of each state. `birdokulo serve` takes any number of them and searches them together
(spec § 7.2):

```bash
birdokulo serve --data osm-de.birdokulo --data nw.birdokulo --data bb.birdokulo
```

**For now you build every index file yourself:** the project publishes no index files until the licence question is
settled (decided 2026-12-13); later it will publish index files of its own. The step-by-step guide – sources,
commands, time, memory, monthly updates, and [a fixed build](build-data.md#a-fixed-build-of-the-index-reproducible)
of the files the project uses – is [building the data](build-data.md). For tests there is a small Berlin index with
its map ([test data](build-data.md#test-data-berlin)); map tiles of Germany come monthly
([published tile sets](build-data.md#published-tile-sets)).

There are two kinds of source:

- **Open download.** The licence allows passing the data on and the file can be downloaded without an account;
  `scripts/fetch-official.py` fetches it for you. These are the sources the project plans to ship once it publishes
  (*shipped* below).
- **Get it yourself.** The data needs an account, an order, a CAPTCHA or payment, or its terms are not clear enough
  for birdokulo to pass it on. You get the file from the state yourself, under your own terms of use, and build its
  index file with two commands (below). No other index file has to be rebuilt.

No data is ever kept in a git repository: the files are large and change every few weeks. The sources stay with the
states.

This page is no legal advice. Read the terms of each source before you use it; an answer from birdokulo names its
sources as their licences ask (spec § 7.3). Details and links: [sources](sources.md). As of 2026-12-11.

## By state

**Status** says whether birdokulo reads the source today. *Planned* means a reader for that format is still missing;
until then the state is covered by OpenStreetMap alone.

| State | Licence | Kind | Status |
|---|---|---|---|
| Germany – OpenStreetMap | ODbL 1.0 | shipped | read |
| Baden-Württemberg | dl-de/by-2.0 | shipped | read |
| Berlin | dl-de/zero-2.0 | shipped | read |
| Nordrhein-Westfalen | dl-de/zero-2.0 | shipped | read |
| Rheinland-Pfalz | dl-de/by-2.0 | shipped | read |
| Sachsen | dl-de/by-2.0 | shipped | read |
| Sachsen-Anhalt | dl-de/by-2.0 | shipped | read |
| Bremen | CC BY 4.0 | shipped | read (Shapefile) |
| Hamburg | dl-de/by-2.0 | shipped | read (GML) |
| Mecklenburg-Vorpommern | CC BY 4.0 | shipped | read (HK-DE "light") |
| Niedersachsen | CC BY 4.0 (metadata: no conditions) | shipped (web service, fetched by map tiles) | read |
| Saarland | CC BY 4.0 or dl-de/by-2.0 – OPEN | shipped (web service) | read |
| Hessen | dl-de/zero-2.0 | shipped (the link carries the day's date; CI asks the portal for it) | read |
| Brandenburg | dl-de/by-2.0 | yourself: free account | read |
| Schleswig-Holstein | CC BY 4.0 | yourself: download job (CI: OPEN) | read |
| Thüringen | CC BY 4.0, `© GDI-Th` | shipped (downloads back since 2026-12-14, no CAPTCHA on the file) | read |
| Bayern | house coordinates sold; 3D buildings (LoD2) with addresses open, CC BY 4.0 | yourself: order and pay, or LoD2 | HK: probably read; LoD2: planned |

Which sources birdokulo passes on is a decision of falkOSS; until it is made, *shipped* is the plan, not a promise
(OPEN: legal review of combining the licences, spec § 11).

### What is delivered, per state

What an index file of birdokulo holds for each state, and why (as of 2026-12-12). A server says the same for the data it
serves: `GET /api/v1/data` lists per state its addresses, how many have an official coordinate, its sources and
`kind` – `official` where the state's house coordinates are loaded, `osm` where OpenStreetMap is all.

| State | Official house coordinates in birdokulo's index files | Why |
|---|---|---|
| Baden-Württemberg, Berlin, Bremen, Hamburg, Hessen, Mecklenburg-Vorpommern, Niedersachsen, Nordrhein-Westfalen, Rheinland-Pfalz, Saarland, Sachsen, Sachsen-Anhalt, Thüringen | yes, beside OpenStreetMap | open licence, downloadable without an account; CI fetches them (*What CI fetches*, below) |
| Brandenburg | only if you get them yourself; otherwise OpenStreetMap only | a free account at the LGB is needed; how CI could get them: **OPEN** |
| Schleswig-Holstein | only if you get them yourself; otherwise OpenStreetMap only | a download job on the state's portal; CI does not run it yet: **OPEN** |
| Bayern | no – OpenStreetMap only | the state sells its house coordinates (0.15 € a house, at least 100 €); its open 3D buildings carry addresses, a reader for them is planned |

Two things are still to be decided, so *yes* above is the plan, not a promise: whether combining OpenStreetMap (ODbL)
with the official licences in one release is sound (**OPEN**, legal review, spec § 7.3), and which sources falkOSS
passes on at all. Until then the project publishes no index files (decided 2026-12-13): the workflow *Data* runs by
hand only, into a draft release, and the table says what an index file **you build** holds
([building the data](build-data.md)).

**What `quality` means where OpenStreetMap is all** (Bayern, and Brandenburg or Schleswig-Holstein without
their own files):

- `exact` – OpenStreetMap has an object with that house number: a node, or a building whose coordinate is the mean
  of its outline. Nothing official confirms it; `sources` is `["osm"]`. The coordinate is where a mapper put it –
  usually on or in the building, not the official house coordinate. How far apart the two are where both exist:
  median 4.0 m, 95 % within 10.4 m (below).
- `interpolated` – the number is not in OpenStreetMap; the coordinate lies between its neighbours on the same side.
  Where houses are missing, this comes more often than with official data.
- `street` with the number in `missing` – OpenStreetMap has the street but neither the house nor neighbours on both
  sides of it.
- `place`, the municipality key, the state – as elsewhere: the municipality comes from OpenStreetMap's boundaries.

**Former street names** (0.3.1) come from OpenStreetMap only: its `old_name` on a street's ways leads a query by the old
name to today's street, wherever the street's houses come from ([spec § 5.3](spec.md#53-matching)). The official
house coordinates (HK-DE) have no field for former names. With one index file per source, only the OpenStreetMap
layer knows them: a street whose houses are official is then found by its former name only where OpenStreetMap has
its houses too (OPEN: measured).

How complete OpenStreetMap is can be seen where both exist (Germany, 2026-12-12, `/api/v1/data`): of all addresses
of a state, OpenStreetMap had 70.5 % in Schleswig-Holstein, 72.2 % in Sachsen-Anhalt, 82–84 % in Bremen,
Baden-Württemberg and Niedersachsen, 90–96 % in the others. For Bayern (2,445,082 addresses from OpenStreetMap) there
is no official count to compare with (**OPEN**); expect a similar range – one address in ten to one in four answered as
`interpolated` or `street` instead of `exact`. Thüringen: OpenStreetMap had 449,055, the official file (2026-12-14)
623,757 – about 72 % by count; the share as `/api/v1/data` measures it is **OPEN** (not yet built together).

**How far OpenStreetMap's address points lie from the official ones** (2026-12-13, `scripts/measure.py offset`): for
every official address that OpenStreetMap has too – the same municipality key, street key and house number, once in
OpenStreetMap; blocks and lists left out – the distance between the two points. Official data as of 2026-12-11 (14
states), OpenStreetMap Germany of 2026-12-11 (as read by birdokulo 0.2.1: a node, or the mean of a building's outline).

| State | Matched of official | Median | 95 % within | 99 % within | Within 10 m | Beyond 100 m |
|---|---|---|---|---|---|---|
| Baden-Württemberg | 2,525,298 of 3,093,304 | 3.8 m | 10.3 m | 33 m | 94.7 % | 0.52 % |
| Berlin | 321,089 of 395,153 | 0.9 m | 7.9 m | 26 m | 96.6 % | 0.35 % |
| Brandenburg | 784,074 of 869,342 | 3.4 m | 10.0 m | 26 m | 95.0 % | 0.14 % |
| Bremen | 136,463 of 176,374 | 4.1 m | 10.4 m | 26 m | 94.5 % | 0.10 % |
| Hamburg | 258,913 of 284,248 | 3.9 m | 10.5 m | 23 m | 94.3 % | 0.03 % |
| Hessen | 1,491,419 of 1,630,666 | 4.3 m | 10.4 m | 21 m | 94.4 % | 0.04 % |
| Mecklenburg-Vorpommern | 452,899 of 519,207 | 3.3 m | 11.2 m | 29 m | 93.8 % | 0.17 % |
| Niedersachsen | 2,196,163 of 2,645,900 | 4.4 m | 11.4 m | 24 m | 93.0 % | 0.07 % |
| Nordrhein-Westfalen | 4,219,972 of 4,512,726 | 3.9 m | 9.3 m | 19 m | 95.9 % | 0.04 % |
| Rheinland-Pfalz | 1,280,437 of 1,403,564 | 4.3 m | 9.9 m | 19 m | 95.1 % | 0.04 % |
| Saarland | 311,200 of 334,910 | 4.3 m | 9.5 m | 20 m | 95.8 % | 0.07 % |
| Sachsen | 909,155 of 991,190 | 4.4 m | 13.0 m | 30 m | 91.4 % | 0.10 % |
| Sachsen-Anhalt | 470,384 of 664,763 | 4.2 m | 12.4 m | 30 m | 92.3 % | 0.15 % |
| Schleswig-Holstein | 645,545 of 955,089 | 4.1 m | 12.7 m | 32 m | 92.1 % | 0.15 % |
| **All 14** | **16,003,011 of 18,476,436** | **4.0 m** | **10.4 m** | **24 m** | **94.5 %** | **0.15 %** |

So an `exact` answer from OpenStreetMap alone lies, in nineteen of twenty cases, within about 10 m of where the
state puts the house. Berlin's are much closer (median 0.9 m); whether OpenStreetMap took them from the official
data there is **OPEN**. About one in 700 is more than 100 m off – a wrong number or street in one of the two, or a
large site, are the likely causes, not checked one by one (**OPEN**). "Matched" is not how complete OpenStreetMap is
(above): a street written differently in the two, or a district instead of the municipality, is no match here. Bayern
has no official data to compare with, Thüringen's is not compared yet (2026-12-14); that their OpenStreetMap points are as close is likely, not
measured (**OPEN**).

### What CI fetches

The workflow *Data* (`.github/workflows/data.yml`, by hand only since 0.2.3 – no data is published for now) builds
one index file per shipped source with the birdokulo of the same commit and puts them, with `SHA256SUMS`, into a **draft** release; a maintainer
publishes it once the sources to ship are decided. A state whose job fails is left out and named in the notes.

Each index file carries the **date of its data**, shown by a server at `/api/v1/data` and in the release notes: for
OpenStreetMap the day Geofabrik wrote the extract (its `Last-Modified`); for an official source the day CI fetched
it – the states do not say in a machine-readable way how old a delivery is, so that is the date birdokulo can vouch
for (the delivery's own date often stands in its file name, see the table). Building yourself, give it with
`birdokulo index --date <source>=YYYY-MM-DD`; without, the file has no date.

`scripts/fetch-official.py <state> <directory>` (Python standard library) gets a state's file and prints the one to
give `--hk`; with `--zip <file>` it unpacks a download you already have. Its addresses, 2026-12-11:

| State | Address | Read as |
|---|---|---|
| Berlin | `gdi.berlin.de/data/adressen_berlin/atom/HKO_EPSG25833.zip` | `adressen-be.txt` |
| Baden-Württemberg | `opengeodata.lgl-bw.de/data/hk/hk_bw.zip` (73 MB) | `adressen-bw.txt` |
| Bremen | `gdi2.geo.bremen.de/inspire/download/ALKIS_Gebaeudeadressen/data/GEBAEUDEADRESSEN_SHP_FHB.zip` (11 MB, a ZIP in a ZIP) | `AX_GeoreferenzierteGebaeudeadresse.shp` |
| Hamburg | `daten-hamburg.de/opendata/ALKIS_Adressen/ALKIS_Adressen_HH_<date>.zip` (12 MB, quarterly); the newest from the Transparenzportal's search API | `Adressen.gml` |
| Hessen | the download centre's link of the day, from its list `gds.hessen.de/INTERSHOP/rest/WFS/HLBG-Geodaten-Site/-/downloadcenter?path=…` (27 MB) | the `.txt` inside |
| Mecklenburg-Vorpommern | `geodaten-mv.de/dienste/alkis_hklight_download?index=0&dataset=b0828575-fe32-49bb-a703-d74e415a979c&file=HKlight.zip` (9 MB) | `HKlight_EPSG25833_<date>.txt` |
| Niedersachsen | INSPIRE WFS `www.inspire.niedersachsen.de/doorman/noauth/alkis-dls-ad`; it ignores paging, so 10 km map tiles with the names resolved in each answer (about an hour) | written as `hk-ni.txt` (HK-DE) |
| Nordrhein-Westfalen | `opengeodata.nrw.de/produkte/geobasis/lk/akt/gebref_txt/gebref_EPSG25832_ASCII.zip` (90 MB) | `gebref.txt` |
| Rheinland-Pfalz | `geobasis-rlp.de/data/hk/current/zip/HAUSKOORDINATEN_RP.zip` (25 MB) | `HAUSKOORDINATEN_RP_hk.csv` |
| Saarland | OGC API Features `geoportal.saarland.de/spatial-objects/416`, 2,500 a page (135 pages, about 5 minutes) | written as `hk-sl.txt` (HK-DE) |
| Sachsen | `geocloud.landesvermessung.sachsen.de/public.php/dav/files/B3HnXbDDgAkw69a/hk_sn_ascii.zip` (20 MB) | `hk_sn_adressen_<date>.txt` |
| Sachsen-Anhalt | `lvermgeo.sachsen-anhalt.de/datei/anzeigen/id/258997,501/gebaeudereferenzen.zip` (17 MB) | `Gebaeudereferenzen_adressen-st_<month>_<year>.txt` |
| OpenStreetMap | `download.geofabrik.de/europe/germany-latest.osm.pbf` (4.9 GB) with its `.md5` | `--osm` |

Brandenburg (account) and Schleswig-Holstein (download job) are not fetched by CI yet (OPEN).

## Get it yourself

### Building an index file

For a file in the HK-DE text format (all states marked *read* above):

```bash
birdokulo build --hk adressen-bb.txt --out bb.csv
birdokulo index --data bb.csv --out bb.birdokulo
```

Then add `--data bb.birdokulo` to `birdokulo serve`. Building needs about 0.3 GB of memory per million addresses –
Nordrhein-Westfalen, the biggest state, 1.3 GB (2026-12-11) – so it fits next to a running server on a VM with 4 GB.
You can also build on any other machine and copy the file over.

A laptop can build everything into **one** index file instead – all sources, OpenStreetMap included, in one
`birdokulo build` and one `birdokulo index` (Germany: about 9 GB of memory and 10 minutes on an Apple Silicon laptop,
2026-12-11; the index step since then 4.9 GB). Serve that file alone; one file or many answer nearly alike (spec § 7.2).

### Brandenburg

1. Open the GEOBROKER of the Landesvermessung und Geobasisinformation Brandenburg (LGB) and create a free account.
2. Order the product *Georeferenzierte Adresse Land Brandenburg* (product search → cadastre; checked 2026-12-13 on
   the GEOBROKER's product page) for all of Brandenburg in the text format (HK-DE, EPSG:25833). The order costs
   nothing. The exact menu path of the order is **OPEN** – to be written down at the next order.
3. When the LGB has prepared the file, download and unpack it; ours was called `adressen-bb.txt` and started with a
   header line.
4. Build it as above. Attribution, which birdokulo adds by itself: `© GeoBasis-DE/LGB, dl-de/by-2-0 (Daten geändert)`.

### Hessen

The Hessische Verwaltung für Bodenmanagement und Geoinformation (HVBG) publishes the house coordinates without postal
fields under dl-de/zero-2.0, no account needed:

1. Open `gds.hessen.de`, go to *Downloadcenter*, click *Liegenschaftskataster*.
2. Choose *Hauskoordinaten ohne Postalische Angaben (txt)* and click *Datei herunterladen* (ZIP, about 27 MB).
3. Unpack it; the file is called like `Hauskoordinaten ohne Postalische Angaben-2026-01.txt` (CSV with commas and
   quotes, UTM 32; read 2026-12-11: 1,630,800 addresses).
4. Build it as above.

The download link carries the day's date; a script gets it from the portal's list
(`gds.hessen.de/INTERSHOP/rest/WFS/HLBG-Geodaten-Site/-/downloadcenter?path=…`). That is how the birdokulo CI can ship
Hessen.

### Schleswig-Holstein

The Landesamt für Vermessung und Geoinformation (LVermGeo SH) offers *Hauskoordinaten aus ALKIS ohne PLZ-Abgleich*
under CC BY 4.0, no account needed:

1. Open `geodaten.schleswig-holstein.de/gaialight-sh/_apps/dladownload/dl-hk_alkis.html`.
2. Under *Auswahl einschränken* pick the type *Hauskoordinaten*, click *Auswahl anwenden*.
3. Select the newest date (e.g. `202611_HK_aus_ALKIS_ohne_PLZ_Abgleich_UTMo32`) and start the download; the server
   builds the archive, then the ZIP comes.
4. Unpack it; use `adressen-sh.txt` (read 2026-12-11: 955,101 addresses, with postcodes from the cadastre – not
   matched with Deutsche Post). Build it as above. Attribution, added by birdokulo:
   `© GeoBasis-DE/LVermGeo SH/CC BY 4.0 (Quelle verändert)`.

### Thüringen

The Geoportal Thüringen offers *Hauskoordinaten* under `geoportal.thueringen.de/gdi-th/download-offene-geodaten`:
one ZIP, `https://opengeodata.thueringen.de/hausko_umr/HK-TH.zip` (11 MB, as of 2026-03-26), with `adressen-th.txt` –
HK-DE with semicolons and a byte-order mark, UTM 32, 624,960 house coordinates, the postal fields empty. CC BY 4.0,
attribution `© GDI-Th`. The downloads were off from 2026-11-20 (security warnings of the BSI) and are back since
2026-12-14; the file itself needs no CAPTCHA, so CI fetches it (`scripts/fetch-official.py th`). Read 2026-12-14:
624,958 addresses (one house number without a usable number skipped in the index, `1023/GA`), Frauenplan 1 in Weimar
and Anger 1 in Erfurt where they belong.

### Bayern

Bayern publishes much of its geodata free under CC BY 4.0 (`geodaten.bayern.de/opengeodata`), but not its house
coordinates: the open list (seen 2026-12-11) has *Hausumringe* (building outlines, without addresses) and parts of
ALKIS (parcels, land use, administrative areas), not *Hauskoordinaten*. The Landesamt für Digitalisierung, Breitband
und Vermessung (LDBV) sells the house coordinates (HK-BY: "Basisbetrag: 0,15 € je Objekt, Mindestbetrag: 100,00 €",
`ldbv.bayern.de/produkte/liegenschaftsinformationen/hauskoordinaten.html`; discounts in its price list – the price
for the whole state is **OPEN**). If you buy them, check with the LDBV whether your licence allows serving them in
your own birdokulo. The file comes as ASCII text in UTM 32/33 and probably builds as above (OPEN). Without it, Bayern is
covered by OpenStreetMap.

## Updating

The states update their files every few weeks to months; OpenStreetMap changes daily. Repeat the steps and swap the
index file ([building the data: updating every month](build-data.md#updating-every-month)): move it
over the old one and send the server `SIGHUP` (0.2.1; it loads the new file while the old one answers), or stop the
server, replace the file, start it again (under a second) – [operation](operation.md#changing-the-data).
