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
| Thüringen | yes (off 2026-11-20 to 2026-12-14) | CC BY 4.0, `© GDI-Th` (download page, 2026-12-14) | `opengeodata.thueringen.de/hausko_umr/HK-TH.zip` (11 MB; no CAPTCHA on the file) | HK-DE text, semicolons, EPSG:25832 | no (fields empty) |

What follows for birdokulo:

- The HK-DE module (`--hk`) reads BE, BB, BW, NW, RP, SN and ST (**2026-12-10**), HE, SH and MV (**2026-12-11**):
  their open files end after 20 (RP, HE), 21 (NW, with the date in field 21), 24 (SN, SH, with postcodes) or 26
  fields; Hessen's is CSV with commas and quotes. Baden-Württemberg's file also has 292,000 buildings without an
  address under a made-up eight-digit number (quality C); they are skipped.
- `--hk` also reads Bremen's Shapefile (`.shp`/`.dbf`, HK-DE fields as attributes) and Hamburg's GML (`.gml`), told
  apart by the ending; Saarland and Niedersachsen are fetched into HK-DE by `scripts/fetch-official.py` (2026-12-11).
- Thüringen's file is read too (**2026-12-14**). Bayern (sold) is covered by OpenStreetMap alone (Germany extract, read 2026-12-11:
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

## Publishing index files: the licences and the ODbL

Whether the project may publish index files of its own that hold the official house coordinates ([spec
§ 7.3](spec.md#73-licences-of-the-data)). Read 2026-12-14 from the licence texts and from OpenStreetMap's own
assessments; the states' licences are those in the table above. This is no legal advice; a legal review is **OPEN**.

**Facts alone are free, the collection is not.** A street name, a house number or a coordinate belongs to nobody.
A database of them is protected by the maker's right (§§ 87a ff. UrhG, Directive 96/9/EC), and extracting a
substantial part counts even after it was processed or moved into another format (CJEU C-304/07, *Directmedia*). An
index with every address of a state is such a part. And it shows where it came from: the build scripts name the
sources, the coverage and the spellings are the official ones. So each state's licence decides.

**The three licences, against the ODbL:**

- **dl-de/zero-2.0** (`govdata.de/dl-de/zero-2-0`): any use, without conditions. Fits into an ODbL database.
- **dl-de/by-2.0** (`govdata.de/dl-de/by-2-0`): any use, also combining with other data into new datasets, if the
  source note names the provider, the licence and the dataset (URI), and changes are marked. The text says nothing
  about sublicensing or about downstream users; whether the note must travel with every later use is interpretation.
  A study of the state of NRW reads it as a downstream duty, and OpenStreetMap's Licensing Working Group agrees and
  asks for permission before using such data (`osmfoundation.org/wiki/Licence/Licence_Compatibility`; the study
  itself not read: OPEN). The ODbL cannot pass that duty on: a produced work (a map, an answer) needs only a notice
  that it comes from the database, not each state's note.
- **CC BY 4.0**: adapted material may carry another licence if recipients can still comply with CC BY (3(a)(4)). The
  hard point is 2(a)(5)(B), no effective technological measures on the material; the ODbL allows them if an
  unrestricted copy is offered too. The Working Group names this clause as the incompatibility and asks for a waiver
  (`blog.openstreetmap.org/2017/03/17/use-of-cc-by-data/`); the attribution it sees as courtesy rather than law. This
  holds for any ODbL database, not only OpenStreetMap.

**Per state, for one index file under the ODbL:**

| State | Licence | In an ODbL index file |
|---|---|---|
| Berlin, Nordrhein-Westfalen | dl-de/zero-2.0 | yes |
| Hessen | dl-de/zero-2.0 (free under § 18 HVGG; page not re-read 2026-12-13) | yes, once the licence is confirmed (OPEN) |
| Baden-Württemberg, Brandenburg, Hamburg, Rheinland-Pfalz, Sachsen, Sachsen-Anhalt | dl-de/by-2.0 | not without permission (downstream attribution) |
| Saarland | dl-de/by-2.0 or CC BY 4.0 (pages differ) | not without permission; licence OPEN |
| Bremen, Mecklenburg-Vorpommern, Niedersachsen, Schleswig-Holstein | CC BY 4.0 | not without a waiver (2(a)(5)(B)) |
| Thüringen | CC BY 4.0 | – (downloads off) |
| Bayern | contract, paid | no |

Permissions some states gave OpenStreetMap (listed on `wiki.openstreetmap.org/wiki/Contributors`, Germany: e.g.
Sachsen, Mecklenburg-Vorpommern, Berlin) do not extend to birdokulo. Brandenburg's terms drop the source note where
its data is only a minor part of a work; in an index for Brandenburg the house coordinates are the main part.

**What follows:**

1. An index file of OpenStreetMap with Berlin, Nordrhein-Westfalen and Hessen can be published under the ODbL.
2. **One file per source, under its own licence** – the layers of [spec § 7.2](spec.md#72-build): a state's file
   holds only its own data and is passed on under the state's licence with its note (the licences above allow
   that); OpenStreetMap's file under the ODbL. They are combined only when searched, and every answer names its
   sources (`attribution`). Whether this keeps the whole a collective database in the sense of ODbL 4.5 rather than a
   derived one: OPEN (legal review). A state's file must then take nothing from OpenStreetMap, postcodes included:
   `birdokulo build --hk` without `--osm` reads the state's file alone (the HK-DE reader uses no OpenStreetMap data),
   and a missing postcode is taken from the OpenStreetMap layer only when searched.
3. For a single file with everything: permission from each state with dl-de/by-2.0 and a waiver of 2(a)(5)(B) from
   each with CC BY 4.0 – OpenStreetMap's templates (`osmfoundation.org/wiki/Licence/Waiver_and_Permission_Templates`,
   not read) could serve as a model.

Users who build an index for themselves ([building the data](build-data.md)) are not affected by any of this; it
concerns only files the project passes on.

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
| Thüringen | yes (off 2026-11-20 to 2026-12-14) | CC BY 4.0 (since 2026-09-14), `© GDI-Th` | `opengeodata.thueringen.de/3dgebaeude/LoD2/LoD2_32_<E>_<N>_2_TH.zip`, 4,390 tiles of 2 km (listed by the download client's `_ajax/overview.php`) | CityGML 1.0, `ETRS89_UTM32*DE_DHHN2016_NH` | OPEN |

- The nationwide *LoD2-DE* of the BKG (58.6 million buildings, about 96 GB, 04-2026) is **not open**: only for
  federal and state authorities; the ZSHH sells it. State by state, 15 of 16 are open, Saarland only as INSPIRE.
- Everywhere CityGML 1.0 where a version is stated; no CityJSON. 3D Tiles exist in Bremen, Hamburg and
  Nordrhein-Westfalen.
- For the geocoder: Bayern's LoD2 is the open route to official addresses there (house coordinates are sold); the
  coordinate is then the building's centre, not an address point.


# Official addresses in Europe

Where the countries around Germany publish official addresses with a point per address, researched 2026-12-14 from the
publishers' pages, data portals, metadata and feeds (HEAD requests and a few bytes of each file's header; nothing was
ordered, no account was made, no terms were accepted). Anything not seen on an official page is **OPEN**; what only a
secondary source says is marked so. Ordered in rings around Germany: its neighbours with Switzerland and Liechtenstein,
the rest of the EU, the rest of Europe (Russia, Belarus, Turkey and Georgia are left out for now). "HVD": listed as a
high-value dataset under Implementing Regulation (EU) 2023/138 by the publisher or its national portal.

## Germany's neighbours, Switzerland, Liechtenstein

| Country | Open | Licence, attribution | Get it | Format, CRS | Point, postcodes | Size, updated |
|---|---|---|---|---|---|---|
| Netherlands – BAG (Kadaster, PDOK) | yes | CC0 1.0 | `service.pdok.nl/lv/bag/atom/downloads/bag-light.gpkg` (feed `service.pdok.nl/lv/bag/atom/bag.xml`) | GeoPackage, EPSG:28992 | per dwelling or other unit (*verblijfsobject*); postcodes | 7.83 GB (2026-12-01) |
| Belgium – BeST Address (FPS BOSA, from the three regions) | yes | CC BY 4.0; wording OPEN | `opendata.bosa.be/download/best/openaddress-be{vlg,wal,bru}.zip` | CSV, EPSG:3812 and WGS 84 | per address, box numbers; postcodes | 153 + 60 + 18 MB, weekly (2026-12-13) |
| Luxembourg – BD-Adresses (ACT) | yes | CC0 | `data.public.lu/fr/datasets/r/5cadc5b8-6a7d-4283-87bc-f9e58dd771f7` | CSV, WGS 84 and LUREF | centroid of parcel or building, not the entrance; not every address has one; postcodes | 28 MB, weekly |
| France – Base Adresse Nationale (DINUM, IGN) | yes, HVD | Licence Ouverte 2.0 (source and date of update) | `adresse.data.gouv.fr/data/ban/adresses/latest/csv/adresses-france.csv.gz` | CSV, WGS 84 | per address with the kind of position (entrance, …); postcodes | 949 MB, daily |
| Switzerland – amtliches Gebäudeadressverzeichnis (swisstopo) | yes | swisstopo OGD terms, source required: `© swisstopo` | `data.geo.admin.ch/ch.swisstopo.amtliches-gebaeudeadressverzeichnis/…_ch_2056.csv.zip` | CSV, EPSG:2056 | entrance; postcodes | 144 MB, daily |
| Liechtenstein – same directory (swisstopo) | yes | as Switzerland (whether the ATG must be named too: OPEN) | `…/amtliches-gebaeudeadressverzeichnis_li_2056.csv.zip` | CSV, EPSG:2056 | entrance; postcodes OPEN | 0.4 MB |
| Austria – Adressregister (BEV) | yes | CC BY 4.0, `© Österreichisches Adressregister, Stichtagsdaten vom TT.MM.JJJJ` | `data.bev.gv.at/download/Adressregister/Adresse_Relationale_Tabellen_Stichtagsdaten.zip` | CSV, EPSG:31254–31256 by cadastral area | per address and building; postcodes | 119 MB, twice a year (2026-10-01) |
| Czechia – RÚIAN address places (ČÚZK) | yes | CC BY 4.0, `ČÚZK, <year>` (that the terms name the CSV: OPEN) | `vdp.cuzk.gov.cz/vymenny_format/csv/<YYYYMMDD>_OB_ADR_csv.zip` | CSV per municipality, S-JTSK with positive Y/X (EPSG OPEN) | definition point; postcodes | 63 MB, monthly (2026-11-30) |
| Poland – PRG address points (GUGiK) | yes ("free for any use"; licence name, attribution OPEN) | – | `opendata.geoportal.gov.pl/prg/adresy/PRG-punkty_adresowe.zip` | GML (new schema since 2026-09-10); CRS OPEN | points; postcodes OPEN | 808 MB, ongoing (2026-12-11) |
| Denmark – DAR (DMI Kort og Grunddata, Datafordeler) | free data behind a service user | CC BY 4.0, credit "Danmarks Meteorologiske Institut, Kort og Grunddata" | Datafordeler file download – anonymous requests get 401, DAWA too; API key or OAuth from 2027-01-15 | JSON, bitemporal; CRS OPEN | postcodes; point entity OPEN | weekly |

## The rest of the EU

| Country | Open | Licence, attribution | Get it | Format, CRS | Point, postcodes | Size, updated |
|---|---|---|---|---|---|---|
| Italy – ANNCSU (Agenzia delle Entrate, ISTAT) | yes, HVD | CC BY 4.0; wording OPEN | `anncsu.open.agenziaentrate.gov.it/age-inspire/opendata/anncsu/getds.php?INDIR_ITA` (GET; HEAD is refused) | CSV, RDN2008 lon/lat | entrance, **only where the municipality entered it**: 18.4 of 27.5 million (67 %, 2026-03-31); no postcodes | 337 MB, monthly |
| Spain – CartoCiudad postal addresses (IGN, CNIG) | yes, HVD | CC BY 4.0, `CartoCiudad CC-BY 4.0 scne.es` | CNIG download centre, 52 provinces (direct URLs, login: OPEN); OGC API `api-features.idee.es/collections/address` | GeoPackage, ETRS89 | portals; postcodes | e.g. Barcelona 142 MB (11/2026) |
| Spain – Catastro INSPIRE addresses | **own licence**: use is acceptance, raw data may not be passed on, derived data may; name the DG del Catastro | – | `catastro.hacienda.gob.es/INSPIRE/Addresses/ES.SDGC.AD.atom.xml`, 7,229 municipality files (the server leaves out its intermediate certificate) | GML, EPSG:25829–25831, 32628 | points; postcodes OPEN; not the Basque Country or Navarre | about 0.8 GB (estimated), yearly |
| Spain – Navarre; Gipuzkoa; Bizkaia | yes: CC BY 4.0; credit `© Gipuzkoa Provincial Council`; credit `©Bizkaiko Foru Aldundia` (licence names OPEN) | – | Atom feeds (272 and 112 files), `b5m.gipuzkoa.eus/inspire/download/GML/ES.GFA.AD.zip` | INSPIRE GML | points | 9.5, 7.9, 10.7 MB |
| Portugal – Base Nacional de Moradas (INE) | yes, HVD | CC BY 4.0; wording OPEN | feed `inspire.ine.pt/AD/atom/downloadservice.xml` – under maintenance on 2026-12-14 | INSPIRE GML | OPEN | OPEN |
| Croatia – INSPIRE addresses (DGU) | yes, HVD | Open Licence of Croatia (name the source and date of last change) | `geoportal.dgu.hr/services/atom/INSPIRE_Addresses_(AD).zip` | GML, EPSG:3035 | points; postcodes OPEN | 90 MB, weekly |
| Slovenia – house-number addresses (GURS) | yes | CC BY 4.0 with a source note | the JGP application, after confirming its terms there (token URLs) | OPEN | OPEN | OPEN |
| Slovakia – Register adries (Ministry of the Interior) | yes, HVD | CC0 | `data.slovensko.sk/download?id=94cdfcd9-0d1a-4525-9616-3d403235ba5c`; entrances with history: `…?id=cea64b60-8c5f-4e17-afbb-3c08dfe5f112` | CSV, lon/lat ETRS89 | address point (entrances: 1.1 GB); postcodes | 163 MB, quarterly |
| Hungary – Központi Címregiszter | no open download found | – | – | – | holds a coordinate by law | OPEN |
| Latvia – VAR (VZD) | yes, HVD | CC BY 4.0; wording OPEN | `data.gov.lv/…/download/aw_eka.csv` | CSV, LKS-2020 and WGS 84 | centroid per address object; postcodes | 142 MB, daily |
| Lithuania – Adresų registras (Registrų centras) | file reachable, **licence OPEN** | – | `inspire-geoportal.lt/resources/atom/ad/data/AnnexI_Addresses.zip` | INSPIRE, CRS OPEN | OPEN | 112 MB (2026-11-11) |
| Estonia – ADS (Maa- ja Ruumiamet) | yes ("open data, no licence agreement"; credit the Board) | – | web application or SFTP (restricted abroad); direct URL OPEN | CSV, EPSG:3301 | representative point | monthly |
| Finland – Ryhti building addresses (Syke) | yes | CC BY 4.0, `Lähde: Syke Ryhti` | WFS `paikkatiedot.ymparisto.fi/geoserver/ryhti_building/wfs`, `open_address`, 100,000 per page | CSV, EPSG:3067 | per address at its building; postcodes; 3,879,424 | 2026-12-03 |
| Sweden – Belägenhetsadress (Lantmäteriet) | free, **after an account, an application and accepted terms** | CC BY 4.0, `© Lantmäteriet` with the product's name | Geotorget | GeoPackage | entrance, postcodes (OSM wiki only) | OPEN |
| Ireland – Eircode ECAF/ECAD, GeoDirectory | no – sold | – | – | – | address points with Eircode | – |
| Romania (ANCPI), Bulgaria, Greece, Cyprus, Malta | no open national download found (Romania: access limited; Greece: on application; Malta's portals refuse automated requests) | – | – | – | – | OPEN |

## The rest of Europe

| Country | Open | Licence, attribution | Get it | Format, CRS | Point, postcodes | Size, updated |
|---|---|---|---|---|---|---|
| Norway – Matrikkelen adresse (Kartverket) | yes | CC BY 4.0, `© Kartverket` | `nedlasting.geonorge.no/geonorge/Basisdata/MatrikkelenAdresse/CSV/Basisdata_0000_Norge_25833_MatrikkelenAdresse_CSV.zip` | CSV, EPSG:25833 | representative point; postcodes | 157 MB, weekly |
| Iceland – Staðfangaskrá (HMS) | yes ("no conditions apply"; licence name OPEN) | – | WFS `gis.fasteignaskra.is/geoserver/wfs`, `public:Stadfangaskra`, one request | CSV, EPSG:3057 and WGS 84 | per address; postcodes; 140,105 | live |
| Faroe Islands – house numbers (Umhvørvisstovan) | yes, own terms | "Data from the Faroese Environment Agency, Umhvørvisstovan:" with the dataset and date | ArcGIS service `gis.us.fo/arcgis/rest/services/adressur/us_adr_husanr/MapServer/0` | JSON, EPSG:5316 | points; postcodes; 26,593 | continuous |
| Great Britain – OS Open UPRN, Code-Point Open, OS Open Names | yes | OGL v3, `Contains OS data © Crown copyright and database right <year>` | `api.os.uk/downloads/v1/products/{OpenUPRN,CodePointOpen,OpenNames}/downloads?area=GB&format=CSV&redirect` | CSV, EPSG:27700 | **Open UPRN has points but no address text**; Code-Point Open one point per postcode | 621, 14, 103 MB |
| Great Britain – AddressBase; Northern Ireland – Pointer | no – licensed (Pointer £9,224) | – | – | – | full addresses | – |
| Serbia – address register (RGZ) | published on data.gov.rs; licence OPEN (the portal refuses automated requests) | – | `data.gov.rs/sr/datasets/adresni-registar/` | OPEN | points (OSM wiki) | weekly |
| Ukraine – municipal address registers | partly: about 150 datasets of about 50 communities, CC BY | – | data.gov.ua | XLSX, CSV | text; coordinates OPEN; national register (ЄДРА) OPEN | – |
| Monaco, Andorra, Albania, Bosnia and Herzegovina, Montenegro, North Macedonia, Kosovo, Moldova | no open download found (Andorra's portal out of service; Albania after login; Moldova's WFS refuses) | – | – | – | – | OPEN |

What follows for birdokulo:

- Open, complete and with a point per address, fetchable without an account: the Netherlands, Belgium, Luxembourg,
  France, Switzerland, Liechtenstein, Austria, Czechia, Poland, Slovakia, Croatia, Latvia, Finland, Norway, Iceland,
  the Faroe Islands; Italy for two thirds of its addresses. Each needs a source module of its own (format, CRS,
  house-number rules), as HK-DE has.
- Behind an account or terms: Denmark, Sweden, Slovenia, Estonia (and the Spanish Catastro's own licence) – the
  maintainer's decision. Sold: Ireland, Northern Ireland, AddressBase.
- Great Britain's open data has no address text: OpenStreetMap stays the source there, Open UPRN could only check
  positions.
- Eurostat's GISCO keeps derived copies of national INSPIRE addresses (`gisco-services.ec.europa.eu/pub/Inspire/
  ANNEX-1/Addresses/`); they are not the publishers' files and their licence is OPEN, so they are not used.
- Where no open set exists, OpenStreetMap alone, as for Bayern.

Sources (official): the publishers' pages and records named above – opendata.bosa.be; service.pdok.nl and pdok.nl;
data.public.lu; adresse.data.gouv.fr and data.gouv.fr; swisstopo.admin.ch (product page, OGD terms) and its STAC
collection; opendata.swiss; bev.gv.at and data.bev.gv.at; nahlizenidokn.cuzk.gov.cz and cuzk.gov.cz; geoportal.gov.pl;
datafordeler.dk (DAR, terms, file-download guide); anncsu.gov.it, dati.gov.it, RNDT; catastro.hacienda.gob.es
(feeds, licence), centrodedescargas.cnig.es, datos.gob.es; dados.gov.pt; data.gov.hr, geoportal.dgu.hr; e-prostor.gov.si;
data.slovensko.sk; njt.jog.gov.hu; data.gov.lv, vzd.gov.lv; inspire-geoportal.lt; geoportaal.maaruum.ee;
avoindata.suomi.fi, paikkatiedot.ymparisto.fi; lantmateriet.se; eircode.ie; kartkatalog.geonorge.no, kartverket.no;
gatt.natt.is; foroyakort.fo; docs.os.uk, ordnancesurvey.co.uk; mapshop.nidirect.gov.uk; data.gov.ua; rgz.gov.rs.
