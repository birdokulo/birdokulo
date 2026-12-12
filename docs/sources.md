---
title: Sources
nav_order: 4
---

# Official house coordinates by state

The research behind [getting the data](data.md), which says what to do with it.

Where each German state publishes its official house coordinates (*Hauskoordinaten*), researched 2026-12-10 from the
states' own pages, feeds and metadata – no data was downloaded except Berlin's and Brandenburg's. Anything not seen on
an official page is **OPEN**. The nationwide product *Hauskoordinaten Deutschland* (HK-DE, ZSHH at the LDBV Bayern;
23.1 million addresses, 04-2026) is **not** open data: the BKG gives it to federal and state authorities only, everyone
else buys it from the ZSHH. The open route is state by state, and almost every free variant leaves out the postal
fields (postcode, postal place) of Deutsche Post – postcodes then come from OpenStreetMap.

| State | Open | Licence, attribution | Get it | Format, CRS | Postcodes |
|---|---|---|---|---|---|
| Berlin | yes | dl-de/zero-2.0 | ATOM `gdi.berlin.de/data/adressen_berlin/atom/` | HK-DE, EPSG:25833 | yes |
| Brandenburg | yes | dl-de/by-2.0, `© GeoBasis-DE/LGB` | GEOBROKER (free account, order) | HK-DE with header, EPSG:25833 | yes |
| Baden-Württemberg | yes, without postal data | dl-de/by-2.0, `Datenquelle: LGL, www.lgl-bw.de, dl-de/by-2-0` | `opengeodata.lgl-bw.de/data/hk/hk_bw.zip` (73 MB) | HK-DE text, UTM | no |
| Bayern | **no** – HK-BY €0.15 per object, at least €100, discounts in the price list (whole state: OPEN); open data (CC BY 4.0) has building outlines without addresses | – | order from the LDBV | HK-BY text, UTM 32/33 | OPEN |
| Bremen | yes, with postcodes | CC BY 4.0, `Landesamt GeoInformation Bremen` | `gdi2.geo.bremen.de/inspire/download/ALKIS_Gebaeudeadressen/data/GEBAEUDEADRESSEN_SHP_FHB.zip` (11 MB) | Shapefile, EPSG:25832 | no |
| Hamburg | yes | dl-de/by-2.0, `Freie und Hansestadt Hamburg, LGV` | `daten-hamburg.de/opendata/ALKIS_Adressen/` (12 MB) or INSPIRE WFS | GML, EPSG:25832 | yes |
| Hessen | yes, without postal data | dl-de/zero-2.0 | HVBG Downloadcenter (gds.hessen.de); dated link from its list | CSV (commas, quotes), EPSG:25832 | no |
| Mecklenburg-Vorpommern | yes ("HK light") | CC BY 4.0, `© GeoBasis-DE/M-V <year>` | ATOM `geodaten-mv.de/dienste/alkis_hklight_atom` | CSV, EPSG:25833 | no |
| Niedersachsen | INSPIRE only; HK-DE sold | CC BY 4.0, `LGLN (<year>) CC BY 4.0` (service metadata: no conditions) | INSPIRE WFS `www.inspire.niedersachsen.de/doorman/noauth/alkis-dls-ad` (2,645,904 addresses; no paging – by map tiles) | GML, EPSG:25832 | no |
| Nordrhein-Westfalen | yes | dl-de/zero-2.0 | `opengeodata.nrw.de/produkte/geobasis/lk/akt/gebref_txt/gebref_EPSG25832_ASCII.zip` (90 MB) | HK-DE-like, 21 fields, EPSG:25832 | no |
| Rheinland-Pfalz | yes, without postal data | dl-de/by-2.0, `©GeoBasis-DE / LVermGeoRP<year>, dl-de/by-2-0, www.lvermgeo.rlp.de` | `geobasis-rlp.de/data/hk/current/zip/HAUSKOORDINATEN_RP.zip` (25 MB) | OPEN, EPSG:25832 | no |
| Saarland | yes, API only | CC BY 4.0 or dl-de/by-2.0 (pages differ), `© GeoBasis DE/LVGL-SL (<year>)` | OGC API Features `geoportal.saarland.de/spatial-objects/416` (335,623; 334,910 with a house number) | GeoJSON, HK-DE fields, UTM 32 with zone prefix | yes |
| Sachsen | yes | dl-de/by-2.0, `Quelle: GeoSN, dl-de/by-2-0` | `geocloud.landesvermessung.sachsen.de/…/hk_sn_ascii.zip` (20 MB; anonymous access OPEN) | HK-DE text, CRS OPEN | OPEN |
| Sachsen-Anhalt | yes ("Gebäudereferenzen"), without postal data | dl-de/by-2.0, `© GeoBasis-DE / LVermGeo ST` | `lvermgeo.sachsen-anhalt.de/datei/anzeigen/id/258997,501/gebaeudereferenzen.zip` (17 MB) | HK-DE, fields 21–25 empty, UTM 32/33 | no |
| Schleswig-Holstein | yes, postcodes not matched with the Post | CC BY 4.0, `©GeoBasis-DE/LVermGeo SH/CC BY 4.0` | download client `geodaten.schleswig-holstein.de/gaialight-sh/_apps/dladownload/dl-hk_alkis.html` (job, no static URL) or INSPIRE WFS | UTF-8 text, EPSG:25832 | from the cadastre |
| Thüringen | yes; downloads off since 2026-11-20 | CC BY 4.0, `© GDI-Th` (metadata 2026-11-03) | Geoportal Thüringen, "Download offene Geodaten" (behind a CAPTCHA) | ASCII, EPSG:25832 | no |

What follows for birdokulo:

- The HK-DE module (`--hk`) reads BE, BB, BW, NW, RP, SN and ST (**2026-12-10**), HE, SH and MV (**2026-12-11**):
  their open files end after 20 (RP, HE), 21 (NW, with the date in field 21), 24 (SN, SH, with postcodes) or 26
  fields; Hessen's is CSV with commas and quotes. Baden-Württemberg's file also has 292,000 buildings without an
  address under a made-up eight-digit number (quality C); they are skipped.
- `--hk` also reads Bremen's Shapefile (`.shp`/`.dbf`, HK-DE fields as attributes) and Hamburg's GML (`.gml`), told
  apart by the ending; Saarland and Niedersachsen are fetched into HK-DE by `scripts/fetch-official.py` (2026-12-11).
- Thüringen (downloads off) and Bayern (sold) are covered by OpenStreetMap alone (Germany extract, read 2026-12-11:
  20.7 million addresses); there birdokulo answers as Photon and Nominatim do.
- Bayern has no open house coordinates: OpenStreetMap only there, unless the data is bought (price for the state and
  whether its licence allows serving it: OPEN). The earlier figure of €27,000 for the state was not found on any LDBV
  page (checked 2026-12-11) and is withdrawn. OPEN: whether the free 3D building models (LoD2) carry addresses.
- Every attribution goes into `birdokulo-core::attribution` before its source is served.
- Without the Post's fields, postcodes come from OpenStreetMap: per house where it has one, otherwise OPEN (postcode
  areas).

Sources (official): AdV product page `adv-online.de/de/produkte/hauskoordinaten-deutschland-hk-de`; BKG
`gdz.bkg.bund.de` (HK-DE, terms of use); ZSHH `ldbv.bayern.de/vermessung/zshh/hk-de.html`; the states' pages and
metadata named in the table, and the GDI-DE catalogue `gdk.gdi-de.org`.

# 3D building models (LoD2) by state

For the later map with 3D buildings (spec § 12), and in Bayern as a source of addresses. Researched 2026-12-11 from
the states' pages, directory listings, feeds and the BKG; no data downloaded except one Bayern tile. *Addresses*
follows the BKG's LoD2-DE info sheet (`sg.geodatenzentrum.de/web_public/gdz/dokumentation/deu/lod2-de_info.pdf`)
unless a state page says it itself (marked "page"); whether each state's own download carries the same attributes is
**OPEN** except where checked. The BKG lists the 8-digit municipality key for every building in every state.

| State | Open | Licence, attribution | Get it | Format, CRS, tiles, size | Addresses |
|---|---|---|---|---|---|
| Baden-Württemberg | yes | dl-de/by-2.0, `Datengrundlage: LGL, www.lgl-bw.de` | `opengeodata.lgl-bw.de` (app, ≤ 10 tiles a selection); WFS | CityGML 1.0, EPSG:25832, 2 km, 1–12 MB a tile | yes |
| Bayern | yes | CC BY 4.0, `Bayerische Vermessungsverwaltung – www.geodaten.bayern.de` | `geodaten.bayern.de/opengeodata` (tiles, polygon, whole state) | CityGML 1.0, EPSG:25832, 2 km, 10–100 MB a tile, 9.8 million objects, weekly | yes – **checked** in one tile, with municipality key |
| Berlin | yes | dl-de/zero-2.0 | ATOM `gdi.berlin.de/data/a_lod2/atom/` (925 tiles) | GML, EPSG:25833, 1 km | no |
| Brandenburg | yes | dl-de/by-2.0, `GeoBasis-DE/LGB` | `data.geobasis-bb.de/geobasis/daten/3d_gebaeude/lod2_gml/` | GML, EPSG:25833, 1 km, 19,315 files, 4.8 GB | no |
| Bremen | yes | CC BY 4.0, `Landesamt GeoInformation Bremen` | `gdi2.geo.bremen.de/inspire/download/LoD/data/LOD2_CITYGML_HB.zip` (403 MB), `…_BHV.zip` (78 MB) | CityGML, EPSG:25832 | yes |
| Hamburg | yes | dl-de/by-2.0, `Freie und Hansestadt Hamburg, LGV` | `daten-hamburg.de/opendata/3d_stadtmodell_lod2/` (one file, 660 MB) | CityGML 1.0, EPSG:25832 | yes |
| Hessen | yes | no conditions (wording of the portal) | `gds.hessen.de` Downloadcenter; WFS | CityGML 1.0, UTM 32 | no; municipality key yes (page) |
| Mecklenburg-Vorpommern | yes | CC BY 4.0, `© GeoBasis-DE/M-V <year>` | ATOM `geodaten-mv.de/dienste/gebaeude_atom` (6,344 tiles) | CityGML, EPSG:25833, 2 km | no |
| Niedersachsen | yes | CC BY 4.0, `© GeoBasis-DE/LGLN <year>` | `ni-lgln-opengeodata.hub.arcgis.com`; STAC `lod.stac.lgln.niedersachsen.de` | CityGML 1.0, EPSG:25832, 1 km | yes |
| Nordrhein-Westfalen | yes | without conditions (dl-de/zero: OPEN) | `opengeodata.nrw.de/produkte/geobasis/3dg/lod2_gml/`; 3D Tiles `ogc-api.nrw.de/3dg/v1` | CityGML, EPSG:25832, 1 km, 35,022 files, about 220 GB unpacked | yes (page), municipality key (page) |
| Rheinland-Pfalz | yes | dl-de/by-2.0, as its house coordinates | `geobasis-rlp.de/data/geb3dlo/current/gml/` | GML, EPSG:25832, 2 km, 5,266 tiles, about 62 GB | yes |
| Saarland | **partly** | INSPIRE version dl-de/by-2.0; the AdV CityGML is sold | INSPIRE WFS `geoportal.saarland.de/gdi-sl/inspirewfs_Gebaeude_3D_LoD2` | INSPIRE GML 3.2.1, not CityGML | no |
| Sachsen | yes | dl-de/by-2.0, `Quelle: GeoSN, dl-de/by-2-0` | `geodaten.sachsen.de` (map app, per district or municipality) | CityGML, 2 km, CRS OPEN | no |
| Sachsen-Anhalt | yes | dl-de/by-2.0 (attribution text OPEN) | `geodatenportal.sachsen-anhalt.de` – whole state in 4 ZIPs, about 4.5 GB | CityGML, UTM 32 | yes (page), municipality key (page) |
| Schleswig-Holstein | yes | CC BY 4.0, `©GeoBasis-DE/LVermGeo SH/CC BY 4.0` | `geodaten.schleswig-holstein.de/…/dl-lod2.html`; GeoJSON list of 13,805 tiles | CityGML, EPSG:25832, 1 km | yes |
| Thüringen | yes, **downloads off since 2026-11-20** | CC BY 4.0 (since 2026-09-14), `© GDI-Th` | `geoportal.thueringen.de` → Download Offene Geodaten | OPEN | yes |

- The nationwide *LoD2-DE* of the BKG (58.6 million buildings, about 96 GB, 04-2026) is **not open**: only for
  federal and state authorities; the ZSHH sells it. State by state, 15 of 16 are open, Saarland only as INSPIRE.
- Everywhere CityGML 1.0 where a version is stated; no CityJSON. 3D Tiles exist in Bremen, Hamburg and
  Nordrhein-Westfalen.
- For the geocoder: Bayern's LoD2 is the open route to official addresses there (house coordinates are sold); the
  coordinate is then the building's centre, not an address point.

