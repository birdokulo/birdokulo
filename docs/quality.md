---
title: Quality
nav_order: 4.5
---

# Quality

How well does birdokulo answer? A set of questions whose answers are known beforehand says so, the same way after every
change. It is small – 97 questions – and tells whether something broke, not how good a geocoder is in general.

## The questions

`tests/quality/` holds two files: `berlin.jsonl`, answered from Berlin's OpenStreetMap extract alone, and `germany.jsonl`,
for the data of all of Germany. A question is a text and where its answer must lie, or a point and what it must lie in.
The fields are described in
[`tests/quality/README.md`](https://github.com/birdokulo/birdokulo/blob/main/tests/quality/README.md).

| Group | What it asks |
|---|---|
| `address` | a house number in a place, with and without postcode |
| `typo` | the same with typing errors |
| `place`, `name` | towns; stations, sights, institutions |
| `nature` | peaks, lakes, islands, waterfalls |
| `area` | counties, states, national parks |
| `postcode` | a postcode alone |
| `coordinate`, `crossing`, `kilometre` | a coordinate in several forms, two streets, a motorway kilometre |
| `areas` | a point: its postcode, municipality, county, state – and none where there is none, in the sea |

```sh
scripts/quality.py --set tests/quality/berlin.jsonl --data be.birdokulo --geo be.birdogeo --show
```

`--show` lists what was answered wrong. With `--baseline tests/quality/berlin-baseline.json` the script fails where a group
has fewer right answers than recorded; `.github/workflows/quality.yml` does that weekly and for changes to the search
(first run 2026-12-22, with Geofabrik's extract of that day: all 38 questions right).

## Results

Measured 2026-12-22: birdokulo 0.4.0 (OpenStreetMap of 2026-12-09; for Germany with the official
addresses), Photon and Nominatim as their public servers answered that day, one question a second. Right answers of
all asked:

| Germany | birdokulo | Photon | Nominatim |
|---|---|---|---|
| address | 7/7 | 7/7 | 6/7 |
| typo | 2/3 | 2/3 | 1/3 |
| place | 5/5 | 5/5 | 5/5 |
| nature | 10/11 | 10/11 | 10/11 |
| area | 9/9 | 9/9 | 9/9 |
| postcode | 4/4 | 4/4 | 4/4 |
| areas of a point | 16/16 | 12/15 | 14/15 |

| Berlin | birdokulo | Photon | Nominatim |
|---|---|---|---|
| address | 8/8 | 8/8 | 8/8 |
| typo | 3/3 | 3/3 | 0/3 |
| name | 5/5 | 5/5 | 5/5 |
| nature | 4/4 | 3/4 | 3/4 |
| area | 3/3 | 3/3 | 3/3 |
| postcode | 2/2 | 2/2 | 2/2 |
| areas of a point | 6/6 | 5/6 | 6/6 |

Read this with care:

- **The questions are ours**, written while the features they test were built, and birdokulo was corrected until it
  answered them. The others never had that chance. The table shows no ranking of geocoders.
- **The others answer for the whole world.** They were asked for Germany only (Nominatim by country, Photon by a box
  around it); birdokulo's Berlin index knows nothing but Berlin, so it cannot confuse the Müggelsee with another one.
- Coordinates, crossings and kilometres are left out: the others were not asked. One question of `areas` too.
- Photon's misses among the areas are points without a postcode in its answer; it answers with the nearest object, not
  with the areas.

0.4.0 answered two of its questions wrong: `Rostok` with a monument in Wilthen before Rostock, and `Feldberg
Schwarzwald` with the municipality, not the peak. Both are right since 0.4.1
([specification § 5.4](spec.md#54-quality)); the table above is 0.4.0's.

## Against the version before

New kinds of answers can push old ones aside: many fields and ponds are called like streets. 3,000 names of streets and
places taken from the data were therefore asked with the index of 0.3.0 and with the new one (2026-12-22). The first
answer stayed the same place or street (moved by 55 m at most) in all but 12; most of these were already a named place before, and in three a wood or a
peak now comes before a street ("Alte Harth"). The first try had moved about 50; since then nature that OpenStreetMap links to
neither Wikidata nor Wikipedia ranks below streets ([specification § 5.6](spec.md#56-named-places)).

The two corrections after 0.4.0 were checked the same way (2026-12-23, the same index and the same 3,000 queries): three
first answers changed, each from a business holding the word to the street called exactly that. With a typing error
in the name of the 200 largest places (`scripts/measure.py typos`, 376 queries) the place comes first 349 times, 339
before. A word of a name that is one letter from a town can now find the town: "Sagen" gives Hagen, where it gave the
"Harz-Sagen-Halle".
