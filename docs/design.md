---
title: A profile for official data
nav_order: 4.2
---

# A delivery profile for official addresses

**A proposal, not implemented.** Why Europe's official geodata should arrive in one form is said in the
[whitepaper](https://github.com/birdokulo/whitepaper); how it arrives today, country by country, in
[Sources](sources.md#official-addresses-in-europe). This page writes down what the common form could look like. What is
undecided is marked **OPEN**.

INSPIRE's data specifications are complete and complex: GML application schemas that few application developers read. This
profile is deliberately small, a common denominator that every national dataset can be turned into automatically. It does
not replace INSPIRE; it is a simple view of the same data, and stays within what Implementing Regulation (EU) 2023/138 asks for
(CC BY 4.0 or freer, machine-readable, an API and a bulk download, the most up-to-date version).

birdokulo does not deliver or read this profile today. Its own [intermediate format](spec.md#72-build) is close to it – one
address per line, UTF-8 CSV with a fixed header –, but keeps the house number in one field, uses WGS 84 and carries neither the
national identifier nor the kind of the point nor the date of a record.

## What the law asks

Read on EUR-Lex on 2026-12-14:

- [Directive (EU) 2019/1024](https://eur-lex.europa.eu/legal-content/EN/TXT/HTML/?uri=CELEX:32019L1024), Article 14(1): high-value
  datasets are free of charge, machine-readable, provided through APIs and as a bulk download where relevant. Bodies that must earn
  their costs could be exempted from "free of charge" for at most two years after the implementing act entered into force
  (Article 14(5)) – until February 2025.
- [Implementing Regulation (EU) 2023/138](https://eur-lex.europa.eu/legal-content/EN/TXT/HTML/?uri=CELEX:32023R0138) names them
  and applies since 9 June 2024. Its geospatial category includes *Addresses* and *Buildings* as INSPIRE defines them, with
  the key attributes used below (Annex, 1.2). Member States report on it two years after entry into force and every two years
  after, on request (Article 5).

## Files

One file per country (or per region where a country is organised so), as GeoParquet or as CSV with a fixed header, UTF-8,
coordinates in ETRS89 longitude and latitude (EPSG:4258), beside the national projection where useful. **OPEN:** GeoParquet or
CSV first, and whether both.

## Addresses

The key attributes of the regulation, nothing more mandatory:

| Field | Content |
|---|---|
| `id` | the national persistent identifier |
| `lon`, `lat` | the address point |
| `position` | what the point is: `entrance`, `building`, `parcel`, `postal`, `interpolated` |
| `number`, `addition` | the house number split as the register keeps it (`7`, `a`; ranges such as `7-9` kept) |
| `street` | the thoroughfare name; further languages in `street:<lang>` |
| `postcode` | where the register has it |
| `place`, `municipality`, `municipality_code` | the administrative units, with the national code |
| `updated` | date of the last change of the record |

## Buildings

A footprint, the number of floors and the use, as the regulation asks, plus a link to a 3D model where one exists (CityGML or
CityJSON, by tile). Three-dimensional models are not part of the regulation's list.

## Streets

The axis of each named street with its identifier, where a register keeps it. **OPEN:** which countries do.

## Catalogue

One JSON document per publisher at a stable URL: for every file its URL, size, SHA-256, date of the data, licence (an SPDX
identifier) and attribution text, and the date of the next planned update. STAC, which Switzerland already uses, or an INSPIRE
ATOM feed can carry the same; the profile names the fields, not the container. **OPEN:** which of the two to recommend.

## Rules of delivery

- No account, no CAPTCHA, no JavaScript needed to find a file.
- The same URL for "the latest", and dated URLs for each release.
- HTTP range requests and checksums, so that mirrors and incremental updates work.
- Changes are announced in the catalogue.

## Who looks after it

The profile is meant to be free for anyone to implement. **OPEN:** where it is maintained once others use it.
