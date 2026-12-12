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
they have one ([spec § 5.6](spec.md#56-named-places)).

A result names the address, its coordinate (WGS 84), its `quality` – what a client should check –, a `score`, its
`sources`, and where known the `municipality_key` (in Germany the *Amtlicher Gemeindeschlüssel*), the `state`
(ISO 3166-2, `DE-BE`) and the `country` (`DE`). A block of house numbers asked for (`7-9`) is in `range` as `from`,
`to` and `step` (2: every second number, the same side; 1: every number or letter) – `housenumbers` names those
found, `missing` those asked for and not found ([spec § 4](spec.md#4-house-numbers)). Every field is always there, `null` where empty; new fields may come,
none goes ([stability](stability.md)).

The server logs no queries and connects nowhere. To serve others, put a reverse proxy with TLS in front
([operation](operation.md)).

Every result carries `attribution`: what the licences of its sources ask a client to show with it – for
example `© OpenStreetMap contributors, ODbL 1.0`. Show it wherever the result is shown.

## Shaped like Photon

For clients of [Photon](https://github.com/komoot/photon), birdokulo answers two endpoints in Photon's form (0.2.1),
so that switching is a change of the base URL. They are not part of `/api/v1` and not in the OpenAPI description;
`/api` is that path alone (with or without a trailing slash) – `/api/v1/…` stays the API above.

| Method | Path | Takes |
|---|---|---|
| GET | `/api?q=…` | `q`, `limit` (1 to 50, default 5), `lat`/`lon` (a focus), `bbox=minLon,minLat,maxLon,maxLat` |
| GET | `/reverse?lat=…&lon=…` | `lat`, `lon`, `limit`, `radius` in **kilometres**, as Photon has it (default 1, at most 10) |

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

What differs from Photon: no `osm_id`, `osm_type`, `extent`, `county` or `locality`; `osm_key`/`osm_value` only for
named places; names in German whatever `lang` says; errors as birdokulo's `{"error": "…"}` with status 422 (or 400 for
a missing parameter). **OPEN** – written from Photon's documentation and answers as known, not checked against a
running Photon of the same version: its default `limit` and reverse `radius`, the exact `type` values for every kind of
object, and the status and body of its errors.
