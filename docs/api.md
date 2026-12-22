---
title: API
nav_order: 2
---

# The API

birdokulo serves its API on the device itself: `birdokulo serve` listens on `http://127.0.0.1:18095`, the web
app at `/`, the API under `/api/v1`. Requests and answers are JSON; an error is `{"error": "…"}` with a fitting
status.

The full description in OpenAPI is [`api/openapi.json`](https://github.com/birdokulo/birdokulo/blob/main/api/openapi.json)
– generated from the code by `birdokulo openapi`, and checked by CI to match it. A running server gives the same at
`/api/v1/openapi.json`.

| Method | Path | What |
|---|---|---|
| GET | `/api/v1/search?q=…&limit=5` | forward geocoding of free text: the best results first ([spec § 6](spec.md#6-api)) |
| GET | `/api/v1/search/structured?street=…&housenumber=…&postcode=…&place=…` | the same with fields instead of free text; a street or a place is needed |
| GET | `/api/v1/reverse?lat=…&lon=…&limit=5&radius=1000` | reverse geocoding: the addresses nearest to a point, the nearest first, each with `distance` in metres; `radius` 1 to 10,000 m ([spec § 5.7](spec.md#57-reverse-geocoding)) |
| GET | `/api/v1/locate?lat=…&lon=…` | what lies at and around any point: postcode, municipality, county, state, protected areas, the nearest address, street and objects ([spec § 5.8](spec.md#58-what-lies-at-a-point); since 0.4) |
| POST | `/api/v1/batch` | up to 10,000 texts and points in one call (since 0.4) |
| GET | `/api/v1/health` | `{"status":"ok"}` once the data is loaded – for a proxy or service manager ([operation](operation.md)) |
| GET | `/api/v1/data` | version, files, each source with the date of its data, attribution and addresses, and the addresses per state |
| GET | `/api/v1/openapi.json` | this description |

Both searches take:

| Parameter | What |
|---|---|
| `limit` | how many results at most, 1 to 50 (default 5) |
| `lat`, `lon` | a point: among equally good answers the closer comes first – for streets of the same name |
| `bbox` | `west,south,east,north` in degrees: only answers inside |
| `complete=true` | free text only: search as you type – the last word may be unfinished ([spec § 5.5](spec.md#55-search-as-you-type)) |

Free text also finds **named places** – shops, sights, offices, stations from OpenStreetMap (`Fernsehturm Stuttgart`,
`Apotheke am Markt, Musterstadt`): quality `name`, with `name`, `category` (`tourism=attraction`) and the address where
they have one; among those of the same name the prominent first – a station before a restaurant called like it
([spec § 5.6](spec.md#56-named-places)).

A result names the address, its coordinate (WGS 84), its `quality` – what a client should check –, a `score`, its
`sources`, and where known the `municipality_key` (in Germany the *Amtlicher Gemeindeschlüssel*), the `state`
(ISO 3166-2, `DE-BE`) and the `country` (`DE`). A place answer in Germany has a `state` wherever any of its
addresses has a municipality key – where they lie in several municipalities, the state of most of them, and no
`municipality_key` ([spec § 6](spec.md#6-api)); `null` only for places that OpenStreetMap alone knows outside the
municipal boundaries in the data (in a sample of 842 place names of Germany, 2026-12-18: two, both across the border). A block of house numbers asked for (`7-9`) is in `range` as `from`,
`to` and `step` (2: every second number, the same side; 1: every number or letter); a street asked for by a
former name ("Trammplatz 2, Hannover", OpenStreetMap's `old_name`) is answered with today's address and the name
asked for in `former_name` ([spec § 5.3](spec.md#53-matching); since 0.3.1, with an index built by 0.3.1) – `housenumbers` names those
found, `missing` those asked for and not found ([spec § 4](spec.md#4-house-numbers)). Every field is always there, `null` where empty; new fields may come,
none goes ([stability](stability.md)).

The server logs no queries and connects nowhere. To serve others, put a reverse proxy with TLS in front
([operation](operation.md)).

Every result carries `attribution`: what the licences of its sources ask a client to show with it – for
example `© OpenStreetMap contributors, ODbL 1.0`. Show it wherever the result is shown.

## What lies at a point

`/api/v1/reverse` answers "which address is near?", `/api/v1/locate` "where is this?" – for any point, building or not.
It needs a server with a geo file ([building the data](build-data.md#the-geo-file)):

```sh
curl 'http://127.0.0.1:18095/api/v1/locate?lat=47.5456&lon=12.9725&include=areas'
```

```json
{
  "lat": 47.5456, "lon": 12.9725,
  "label": "83471 Schönau am Königssee, Landkreis Berchtesgadener Land, Bayern",
  "areas": {
    "postcode": "83471", "district": null, "borough": null,
    "municipality": "Schönau am Königssee", "municipality_key": "09172132",
    "county": "Landkreis Berchtesgadener Land", "county_key": "09172",
    "region": "Oberbayern", "state": "DE-BY", "state_name": "Bayern", "country": "DE", "country_name": "Deutschland",
    "protected": [{"name": "Nationalpark Berchtesgaden", "kind": "national_park", "title": "Nationalpark"}]
  },
  "in_building": null, "address": null, "address_of_building": false, "road": null, "objects": [],
  "attribution": ["© OpenStreetMap contributors, ODbL 1.0"]
}
```

| Parameter | What |
|---|---|
| `include` | `areas`, `address`, `road`, `objects`, separated by commas; all by default. `areas` alone is the fastest |
| `category` | only objects of these categories: `tourism`, `natural=peak`, several with commas |
| `limit`, `radius` | of the objects: 0 to 50 (default 5), 1 to 10,000 m (default 1,000) |

Many at once – an item that cannot be answered carries its `error`, the others are answered:

```sh
curl http://127.0.0.1:18095/api/v1/batch -H 'content-type: application/json' -d '{
  "items": [{"q": "Bismarckstraße 27, 50672 Köln"}, {"lat": 47.5456, "lon": 12.9725}], "include": "areas" }'
```

Free text also takes **coordinates** (`52.5200, 13.4050`, `52°31'12"N 13°24'18"E`, `33U 391779 5820072`), and with a geo
file **counties, states, postcodes and national parks** (quality `area`, with `bbox`), **crossings**
(`Friedrichstraße / Unter den Linden, Berlin`) and **motorway kilometres** (`A9 km 120`) –
[spec § 5.9](spec.md#59-queries-that-are-no-address). Every result then has its `county` and `county_key`, and a missing
postcode is filled from the postcode areas (`postcode_from_area: true`).

## Shaped like Photon

For clients of [Photon](https://github.com/komoot/photon), birdokulo answers two endpoints in Photon's form (0.2.1),
so that switching is a change of the base URL. They are not part of `/api/v1` and not in the OpenAPI description;
`/api` is that path alone (with or without a trailing slash) – `/api/v1/…` stays the API above.

| Method | Path | Takes |
|---|---|---|
| GET | `/api?q=…` | `q`, `limit` (default 15; clamped to 1 to 50), `lat`/`lon` (a focus), `bbox=minLon,minLat,maxLon,maxLat` |
| GET | `/reverse?lat=…&lon=…` | `lat`, `lon`, `limit` (default 1; clamped to 1 to 50), `radius` in **kilometres** (default 1; 0 to 5,000 taken, looked at up to 10) |
| GET | `/status` | nothing; answers `{"status": "Ok", "import_date": …, "version": …, "git_commit": "unknown"}` (0.2.3) |

The defaults are Photon's, read in its source on 2026-12-13 (`master`): `RequestBase` gives 15 results unless told,
`ReverseRequest` one result within a radius of 1; `limit` is clamped, not refused, between 1 and the server's
`-max-results`/`-max-reverse-results`, 50 by default (`ApiServerConfig`); the documentation takes a radius of 0 to
5,000 km. Since 0.2.2 – before, both endpoints gave 5 results.

Every other parameter – `lang`, `osm_tag`, `layer`, `zoom`, `location_bias_scale` … – is accepted and ignored. The
answer is a GeoJSON `FeatureCollection`: per result a `Feature` with a `Point` (longitude, latitude) and these
`properties`, each left out where empty:

| Property | From |
|---|---|
| `type` | `house` for an address (also a block or an interpolated number) and a named place, `street`, `city` for a place, `district` for a district found by its name |
| `name` | a named place's name; for `street` the street, for `city`/`district` the place or district |
| `street`, `housenumber` | the address; a block as `7-9`, a list as `72, 74` |
| `postcode`, `city`, `district` | the address's postcode, place and district |
| `state` | the state's German name (`Nordrhein-Westfalen`), from the municipality key |
| `country`, `countrycode` | `Deutschland`, `DE`, from the municipality key |
| `osm_key`, `osm_value` | a named place's category (`tourism`, `attraction`); not for addresses and streets |
| `quality`, `score`, `sources`, `attribution` | birdokulo's own, as in a search result – show `attribution` with the result |
| `distance` | reverse only: metres from the point |

**Errors** are Photon's since 0.2.2: status 400 and `{"message": "…"}` (Photon's `GeoJsonFormatter.formatError`), with
Photon's words where it has them (`Missing parameter 'lat'.`, `Invalid value for 'lon' parameter.`); since 0.2.3 also
for a missing `q` (`q parameter is required when no include categories are specified`) and a wrong `bbox` (`Invalid
number of supplied coordinates for parameter 'bbox', …`, `Invalid bounds for parameter 'bbox', …`), read in Photon's
source on 2026-12-13 (`SimpleSearchRequestFactory`, `BoundingBoxParamConverter`). Photon writes the message as its
exception's `toString()`, which may put the Java class name before it (OPEN: read in the code, not seen from a server);
birdokulo answers the words alone. A number that is no number is refused in Photon by its web framework, in words not
read (OPEN); birdokulo answers `Invalid value for '…' parameter.`

**`/status`** (0.2.3) as Photon's `StatusRequestHandler`: `status` `Ok`, `import_date` the date of the OpenStreetMap
data where the index file has one (`2026-12-11T00:00:00Z`), else empty; `version` birdokulo's; no commit.

**`type`** takes Photon's values (its `AddressType`: `house`, `street`, `locality`, `district`, `city`, `county`,
`state`, `country`, `other`); birdokulo answers four of them. A named place is `house`, as Photon calls objects of
address rank 29 and 30, which named places mostly are in Nominatim's data Photon imports – Photon picks the type by
that rank alone (`AddressType.fromRank`: 26–28 `street`, 22–25 `locality`, 17–21 `district`, 13–16 `city`; read
2026-12-13). **OPEN**: an area such as a park may have a lower rank in Nominatim's data.

What differs from Photon: no `osm_id`, `osm_type`, `extent`, `county`, `locality` or `extra`; `osm_key`/`osm_value`
only for named places; names in German whatever `lang` says; a parameter Photon does not know is ignored, where Photon
answers 400 ("Unknown query parameter"); a reverse radius beyond 10 km is looked at up to 10 km, and one outside 0 to
5,000 km is refused (Photon's documentation gives that range, its code was not seen to check it – 2026-12-13); birdokulo's own
`quality`, `score`, `sources`, `attribution` and `distance` are added. **OPEN**: not run against a Photon server of the
same version – the comparison is with its source and documentation.

## Shaped like Nominatim

For clients of [Nominatim](https://nominatim.org), birdokulo answers two endpoints in Nominatim's form (0.2.2) under
the prefix `/nominatim` – Nominatim's own `/reverse` is the path of Photon's above: a client switches by setting its
base URL to `…/nominatim`. They are in the OpenAPI description.

| Method | Path | Takes |
|---|---|---|
| GET | `/nominatim/search?q=…` | `q`, or the structured fields `amenity`, `street` (`7 Musterstraße` or `Musterstraße 7`), `city`, `postalcode` (`county`, `state`, `country` accepted, not compared) – not both; `format`; `limit` (default 10, clamped to 1 to 50); `addressdetails` (default 0); `viewbox=x1,y1,x2,y2` with `bounded=1` a filter, without it a focus on its centre; `countrycodes=de` |
| GET | `/nominatim/reverse?lat=…&lon=…` | `lat`, `lon`, `format`, `addressdetails` (default 1); `zoom` and others accepted and ignored |
| GET | `/nominatim/status` | `format`: `text` (default) answers `OK`; `json` `{"status": 0, "message": "OK", "data_updated": …, "software_version": …}` (0.2.3) |

`format` is `json`, `jsonv2` or `geojson`, by default `jsonv2`. A search answers an array of places; reverse one
place, the nearest address within 10 km, or `{"error": "Unable to geocode"}` with status 200 where there is none. With
`geojson` both answer a `FeatureCollection` whose features carry a `Point`, a `bbox` and the fields below as
`properties`, without `lat`, `lon` and `boundingbox`.

| Field | What |
|---|---|
| `place_id` | a number for the answer: the same for the same answer from the same index file, not stable across index files – as Nominatim's, no identifier to keep |
| `licence` | the attribution of the answer's sources, joined by `; ` – show it with the result |
| `lat`, `lon` | as strings, seven decimals |
| `class` (`json`), `category` (`jsonv2`, `geojson`) | a named place's OpenStreetMap key (`railway`); `place` for an address and a district, `highway` for a street, `boundary` for a place |
| `type` | a named place's value (`station`); `house`, `road`, `suburb`, `administrative` |
| `place_rank` | 30 an address or named place, 26 a street, 20 a district, 16 a place – in every format since 0.2.3, as Nominatim's code writes it |
| `addresstype`, `name` | `house`, `road`, `suburb`, `city` or the named place's key; its name (empty for a house) |
| `importance` | birdokulo's `score` (0 to 1) – not Nominatim's importance |
| `display_name` | name, house number, street, district, place, state, postcode, country |
| `address` | `house_number`, `road`, `suburb`, `city`, `postcode`, `state`, `ISO3166-2-lvl4`, `country`, `country_code`; a named place under its key (`"railway": "Leipzig Hauptbahnhof"`) |
| `boundingbox` | south, north, west, east as strings – the point itself |
| `quality`, `distance` | birdokulo's own: the quality of the answer; reverse: metres from the point |

Errors: status 400 and `{"error": {"code": 400, "message": "…"}}` – Nominatim's `_format_error`, 400 the default
status of its `raise_error` (read in its source 2026-12-13). `q` with a structured field is refused in Nominatim's
words (`Structured query parameters(amenity, street, city, county, state, postalcode, country) cannot be used together
with 'q' parameter.`).

What differs from Nominatim: no `osm_type`, `osm_id`, `icon`, `extratags`, `namedetails` or polygons; no `xml` and no
`geocodejson`, and the default format is `jsonv2` for reverse too (Nominatim's is `xml`); the bounding box is the point,
not the object's extent; reverse ignores `zoom` and always answers an address (a house), at most 10 km away;
`importance` is birdokulo's score; the `licence` names the answer's sources, not OpenStreetMap alone; names in German.
Taken from Nominatim's documentation (Search, Reverse, Output; 2026-12-13): the parameters, `jsonv2` as the default of
a search, the order of `boundingbox`. Read in Nominatim's source (`src/nominatim_api/v1/`: `server_glue.py`,
`format.py`, `format_json.py`; `master`, 2026-12-13), where it differs from the documentation: the largest `limit` is
50, not 40 (`max(1, min(50, …))`, clamped); `json` and `jsonv2` differ only in `class`/`category` – both carry
`place_rank`, `addresstype` and `name`; the error body above; nothing found in reverse is `{"error":"Unable to
geocode"}` with status 200 in every JSON format; `/status` as above (`status` 0 and `message` `OK` from its
`StatusResult`). **OPEN:** not checked against a running Nominatim.
