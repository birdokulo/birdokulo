---
title: Specification
nav_order: 3
---

# Specification (draft)

Status: **draft 0** (started 2026-12-10). It describes what birdokulo is to do and how; the code follows it, and where
they differ, one of them is changed on purpose. Anything not yet decided or not yet verified is marked **OPEN**.

## 1. Goal

birdokulo is a free, self-hosted geocoder: it turns an address someone types into a place on the map (forward) and,
later, a place into an address (reverse). It is to be **technically better than Photon and Nominatim** in every
country with OpenStreetMap data, and **better in data quality for Germany**, where it combines OpenStreetMap with
the official house coordinates of the federal states.

Order of work:

1. **v0.1:** Berlin and Brandenburg – forward geocoding of addresses, official data and OpenStreetMap.
2. **Germany:** the other 14 states, soon after v0.1.
3. **Everything a geocoder needs:** search as you type (0.2, § 5.5), structured search (0.2), reverse geocoding,
   places of interest, endpoints compatible with Photon and Nominatim, an index for any country from OpenStreetMap
   alone.
4. Later and each on its own: a GIS – a base map with layers, 3D buildings, an SDK with its own map engine (§ 12) –
   and official data of other EU countries.

**Not a goal for now:** routing, map tiles, rendering (MapLibre draws the maps until the SDK can), a hosted service
for everyone.

## 2. Principles

- **Addresses are structured data, not text.** A query is parsed into its parts and checked against an index of
  places, streets and house numbers – not matched as a string in a search engine.
- **Honest answers.** Every result says how good it is (§ 5.4): an exact house, an interpolated one, or only the street.
  birdokulo never presents a guess as a match.
- **Where it comes from.** Every address carries its sources; official data and OpenStreetMap stay separate layers
  (§ 7).
- **Easy to run.** One binary and its index files; no database server, no import that takes days. A small virtual
  machine should be enough for a state or a country (target values: OPEN, § 9).
- **Measured, not claimed.** A test corpus compares birdokulo with Photon and Nominatim from the start (§ 8).
- **Everything included, no telemetry** – as every falkOSS project.

## 3. Words

| Word | Meaning |
|---|---|
| place | a city, town or municipality (*Gemeinde*); in Berlin the city itself |
| district | a part of a place (*Ortsteil*, *Bezirk*): Seegefeld in Falkensee, Mitte in Berlin |
| street | a named way within one place; the same name in two places is two streets |
| house number | number, optional suffix (§ 4) |
| address | street + house number + postcode + place (+ district) with one coordinate |
| source | where an address comes from: an official dataset or OpenStreetMap |
| reading | one way to understand a query: which words are the street, the number, the place |

## 4. House numbers

A house number is a type of its own, not a string.

- **Number:** an integer, 1 to 99 999.
- **Suffix:** letters (`12a`, `12 A` → `12a`, at most two) and/or a sub-number (`12/1`, as used in
  Baden-Württemberg). The states write sub-numbers differently – Hamburg `22-1` and `15a-1`, Brandenburg `15A/1` and
  `11A1` – birdokulo keeps them as `22/1`, `15a/1`, `11a/1` (2026-12-11). Suffixes compare case-insensitively; `12a`
  sorts after `12` and before `13`, `12a/1` between `12a` and `12b`.
- **Order:** by number, then suffix; the parity (odd/even) says the side of the street in most places (OPEN: places
  where it does not).

What someone may write, and how birdokulo reads it:

| Written | Read as |
|---|---|
| `27`, `27a`, `27 a`, `27A` | one house number |
| `7-9`, `7–9`, `7 - 9`, `7 bis 9` | a **block**: 7 to 9 on the same side – 7 and 9, and 8 if it exists |
| `72 & 74`, `72 u. 74`, `72 und 74`, `72, 74`, `72/74` | a **list**: 72 and 74 |
| `12a-c`, `12a–12c` | a block of suffixes: 12a, 12b, 12c |
| `22-1`, `15a-1` | a sub-number (Hamburg's way of writing `22/1`): the second number is smaller, so no block; `5-12` is a block unless the street has `5/12` |

A block or list is answered as one result: the house numbers found, their mean coordinate, and the quality
*block* – or *partial block* when some of them are missing (§ 5.4). Since 0.2.1 a block asked for is also in the
answer machine-readable, so that a client need not parse it: `range` with `from`, `to` and `step` – 2 where both ends
are numbers on the same side (`7-9`: the block needs 7 and 9, and takes 8 where it exists), 1 otherwise (`7-10` needs
its two ends, `12a-c` every letter); `null` for one number or a list, whose numbers `housenumbers` and `missing`
name. `72/74` is ambiguous with the fraction form
`12/1`: a second number larger than the first and of the same parity is read as a list (OPEN: verify against official
data).

## 5. Forward geocoding

### 5.1 Normalisation

Applied the same way to the index and to the query:

- lower case; `ß` → `ss`; `ä ö ü` → `ae oe ue`; other diacritics removed (`é` → `e`);
- `str.` / `str` / `strasse` at the end of a word or on its own → `strasse`; likewise `pl.` → `platz`;
- for comparing names, spaces, hyphens and full stops are left out: `Bismarckstraße`, `Bismarck-Straße`,
  `Bismarck Str.` and `bismarckstr` are the same key `bismarckstrasse`;
- the displayed names always stay as the source writes them.

### 5.2 Parsing

The query is split into tokens at spaces and commas (commas are remembered as boundaries). Then:

1. a token of five digits is a **postcode** (Germany; per-country rules later);
2. a token – or a run like `7 - 9`, `72 & 74` – that reads as a house number (§ 4) is the **house number**; if there
   are several candidates, each one gives its own readings;
3. the remaining words are split into **street** and **place** at every possible point – and at the commas first.
   `Bismarckstraße 27 Köln`, `27 Bismarckstraße Köln`, `Köln, Bismarckstraße 27` and `Bismarckstr. 27, 50672 Köln`
   all give the reading *street = Bismarckstraße, number = 27, place = Köln*.

The index is the dictionary: a reading only counts if its street exists in its place. No statistical address
parser (libpostal) is used.

### 5.3 Matching

For each reading:

1. **place:** postcode and place name (or district name) narrow down the streets; neither given → all places;
2. **street:** exact key first; otherwise tolerant to typing errors – edit distance 1 for keys up to 8 letters, 2 above;
3. **house number:** exact, else block/list members, else interpolation, else the street alone (§ 5.4).

**Former street names** (0.3.1, G-2). A street renamed is still looked for by its old name: "Trammplatz 2, Hannover"
is Platz der Menschenrechte 2. OpenStreetMap keeps the former name of a street in `old_name` on its ways (several
separated by semicolons); the source module gives each, once per street and municipality, as a named place of category
`old_name` whose name is the former name and whose street is today's name, at the way's centre (§ 7.2). The search
takes a street key typed that is the whole name of such an entry – typed exactly, in the natural readings, not while
the word is unfinished – to the streets of today's name in the same municipality and within 5 km of it, narrowed by
place and postcode as any street; the answer is today's address, with `former_name` set to the name typed, and scores
0.05 less – as a typing error, so a street that has that name today comes first. Such an entry is no answer of its
own. Not used: `old_name:*` with dates or languages, `old_addr:street` on houses, former names in official data (the
HK-DE format has no field for them, § 7.1). Germany (extract of 2026-12-10, counted with osmium 2026-12-18): 25,970
street ways with `old_name`, about 7,000 different pairs of today's and former name; a build of Hannover's centre
gave 29 former names, "Trammplatz 2, Hannover" Platz der Menschenrechte 2 (exact, 0.95). The number a build of
Germany gives, and its cost in the index: OPEN (needs a rebuild).

### 5.4 Quality

Every result carries one of:

| Quality | Meaning |
|---|---|
| `exact` | the house number exists in a source |
| `block` | every house number of a block or list exists; coordinate = their mean |
| `partial_block` | some do; the result names which |
| `interpolated` | the number does not exist, but neighbours on the same side do; coordinate between them |
| `street` | only the street was found; coordinate = mean of its addresses |
| `place` | the query is only a place or district (perhaps with a postcode); coordinate = mean of its addresses |
| `name` | a named place (§ 5.6) |
| `area` | an area found by its name, with its box (§ 5.9); reverse, with no address near: what the point lies in (§ 5.8). 0.4 |
| `point` | the query is a coordinate: that point (§ 5.9). 0.4 |
| `crossing` | the crossing of two streets (§ 5.9). 0.4 |
| `kilometre` | a kilometre of a motorway (§ 5.9). 0.4 |

Results are ranked by quality – `street` and `place` as one step, ordered by score among each other: an exact place
name scores 0.85, above a street without a house number (0.75), so "Potsdam" is the city before a street called
Potsdam in a village; with one typing error a place scores 0.74 (added 2026-12-11, 0.70 until 0.2.3; OPEN: an OSM place node or the
municipality's official centre instead of the mean of its addresses) –, then by how much of the query was used, then by typing errors, then by the size of the
place (addresses in it) – without a place, the street in the city comes before its namesake in a village. With a
**focus** (`lat`/`lon`, 0.2) the closer of two equally good answers comes before the bigger place: for namesake
streets, the one near the user. A **box** (`bbox`) keeps only answers whose coordinate lies inside. Namesakes
within one place (Berlin has several Wilhelmstraßen) stay in label order: how many houses a street has says nothing
about which one is meant (OPEN: an importance, e.g. from the road class). A score between 0 and 1 is shown, but the
quality is what a client should check.

**A place typed with an error** (0.2.4). With one typing error the exact order holds: a street typed exactly (0.75),
the place (0.74), a named place (at most 0.73), a street (0.70). A named place pays for an error in its whole name –
"Brandenburger Tro", or "Hauptbahnhf" for Berlin Hauptbahnhof – 0.05, as a street does; for an error in only a word
of a longer name 0.15, as a place does: "Potsdm" is Potsdam, not Potsdam Hauptbahnhof. A name that is itself a word of
its place's name ("Oder" of Frankfurt (Oder)) only splits the place in two, and an error in that place costs it 0.15.
Until 0.2.3 a place with an error scored 0.70 and every named place carrying its name (0.76) came first. Measured
2026-12-14 on Germany (index of 0.2.3, the 200 largest places, two misspellings each – the middle letter of the
longest word left out and changed –, 378 queries, `scripts/measure.py typos`): the place itself first in free text
345 times (0.2.3: 4), with `complete=true` 301 (0.2.3: 289), as the structured place 366 (unchanged). Most of the
rest are real names: "Kasel", "Rhene", "Heideberg" are places of their own, "Chemitz" is a shop's own spelling. With
`complete=true` a misspelled last word ranks with the completions (below) and named places in the place often still
come first (OPEN). Against 0.2.3, 7 of 4,098 queries (the 200 places in full and every start, 300 addresses with and
without a typing error, starts of 60 addresses typed) gave a different first answer: "Brehmsweg" now gives the
street rather than a school in Brehmweg, and two-letter starts such as "Am " a place one letter away instead of a
motorway.

**A word of a little-known name, or a town typed with an error** (0.4.1). A word typed exactly in a longer name (0.78
to 0.82) came before a town one typing error away: "Rostok" gave the "Rostok-Denkmal" in Wilthen. Where the query is
one typing error from a place with 10,000 addresses or more, named places found by only a part of their name, with a
prominence (§ 5.6) under 50, now score 0.01 less than that place – unless more than five names hold the word: then it
is a word people use ("Türen", "Kerzen", a first name). A name typed in full, a street typed exactly and a prominent
named place keep their rank. The thresholds are a judgement; measured in [quality](quality.md#against-the-version-before).

**A mountain by its landscape** (0.4.1). "Feldberg Schwarzwald" is the mountain, "Feldberg (Schwarzwald)" the
municipality, whose name is written so. A named place of nature (`natural=*`, `tourism=viewpoint`) with an importance of
40 or more, called like its place without the brackets, scores 0.86 – above the place – when the words in the
brackets are typed after it without brackets. "Feldberg" alone stays the place.

**A place typed with an error beside a street or a name** (0.3.1, G-1). A place typed with an error is more likely the
big place than a village one letter away. Among the answers whose place was typed with errors – in the place words,
or in the part of a named place's name that is its place's name ("Rathaus Kassl" for "Rathaus Kastl") – those in a
place less than a tenth the size (in addresses) of the biggest one found with as many errors count the error twice
(another 0.05). "Kassl Rathaus" is the town hall of Kassel, no longer "Rathaus Kastl" – the village's town hall
carries the village's name and has a Wikidata entry, which outweighed the size before; a street only the village has
is still found there. Measured 2026-12-18 on Germany (index of 0.3.0, `scripts/measure.py towns`: the 1,000 sample
addresses as "street number, place" and "street, place", and "Rathaus place", "Bahnhof place" for the 200 largest
places, each with the two misspellings of the place, counted where the query typed right finds an answer in that
place): the first answer in the place meant for 1,853 of 1,884 addresses and 1,850 of 1,886 streets (unchanged), and
626 of 686 named places (0.3.0: 619). Most of the rest are again real names ("Esens", "Rhene") or answers already
different with the place typed right ("Technisches Rathaus" against "Rathaus"); a smaller place within the size
factor stays a rival ("Rathaus Moos" for "Moers" before, now a town hall of Bochum by prominence – both wrong). The
typo measurement of places alone is unchanged (345, 301, 366 of 378).

**Whole names before completions** (0.2.1). Within one quality, an answer found by a whole name – exactly or with
typing errors – comes before one reached by completing an unfinished word (§ 5.5), whatever the score or size; and a
place found by its own name (0.85) before one found through a district of that name (0.84). In 0.2.0, "Hamm" typed as
you go gave Bochum first: its district Hamme was a completion with the same score as the city of Hamm, and the bigger
place won. A completed district is named in the answer ("Hamme, Bochum"). With `complete=true` a typing error in the last,
unfinished word ranks with the completions – the word may go on: "Mün" is one letter from "Auen" and the start of
München; "Ham" is one letter from Hamm and the start of Hamburg, and the bigger comes first. Measured 2026-12-12 on Germany (layout 2, the 200 largest places by
addresses in the intermediate format, `scripts/measure.py places`): the place itself first when typed in full 199 of
200 times (0.2.0: 195), with `complete=true` 199 of 200 (0.2.0: 191; "Hamm" → Bochum, "Mainz" → Wiesbaden, "Moers" →
Wolfsburg, "Witten" → Berlin), every start from three characters 1,067 of 1,248 (0.2.0: 243; a start is often
the start of a bigger place, and the biggest places among the keys that start like it are taken, § 5.5). The one left: "Oldenburg" gives Oldenburg (Oldb), which is called Oldenburg too and is
bigger than Oldenburg in Holstein. A village of a name before a city's district of that name – "Kreuzberg" – is the
rule's price (OPEN: whether a much bigger district should win).

Within a given place, a part of a street's name from a word on finds the street – `Rathenaustraße` for
`Walther-Rathenau-Straße` – counted as one typing error; a street type alone (`Straße`, `Weg`, …) does not.

Every result carries the **attribution** its sources' licences ask for (§ 7.3); clients show it with the result.

### 5.5 Search as you type

With `complete=true` (0.2) the last word of a query may be unfinished, as in a search box that asks with every key:

- the **start of a street** – `Bismarcks`, `Auf der ` (a space does not end a name; a comma does) – finds the streets
  whose key starts like it, counted as one typing error, so a finished name stays first;
- the **start of a place** after the street – `Bismarckstraße 27, Kö` – narrows down to the places that start like it;
  a place of exactly that name ("Düssel", a village) does not hide the longer ones (Düsseldorf); alone it gives place
  answers;
- after a house number, **digits** (1–4) are the start of a postcode: `Bismarckstraße 27, 506`.

A start completes only from three characters of its key, and only in the natural readings (§ 5.2). Bounds keep it
fast: at most 50 street keys, 1000 streets, 200 place keys after a street and 20 alone. Since 0.2.1 the place keys
are those of the biggest places among the first 4,096 that start like it, not the first 20 in key order – "Lei" is
Leipzig, "Ber" Berlin; "Sch" may still stop before the place meant, one more letter finds it. A typing error in the
unfinished word ranks with the completions, not before them: the word may go on (§ 5.4). A complete query gives the same answer with and without
`complete` (100 of 100 addresses, 2026-12-12).

Measured 2026-12-12 (Germany, 22.3 million addresses; every start from three characters of 100 random addresses
"street number, place", 2665 queries, one after another on an Apple Silicon laptop that was building at the same
time): median 3.6 ms, 95 % under 14 ms, the slowest 73 ms ("Hauptstraße 17, T": thousands of Hauptstraßen, § 9);
2 of 2665 without an answer (a place start of two characters, and "Sch" beyond 200 place keys). **Target:** 95 % under
20 ms, every query under 100 ms on such a machine.

### 5.6 Named places

Since 0.2.1 the index also holds **named places** from OpenStreetMap: nodes and ways with a `name` and a tag that
says what they are – `tourism`, `historic`, `amenity`, `shop`, `leisure`, `office`, `craft`, `healthcare` (every value
but a few rarely looked for by name: benches, waste baskets, vending machines, parking spaces, post boxes …), and
`man_made` (towers, lighthouses, mills, water towers, observatories), `railway` (stations, halts), `aeroway`
(aerodromes, terminals) and, since 0.2.3, `landuse=recreation_ground` (a large open space for the public not tagged as
a park – the Tempelhofer Feld is one) with the values named. Since 0.4 also **nature**:
`natural` (peaks, saddles, ridges, waters, bays, caves, springs, beaches, woods … – not trees), `waterway=waterfall`,
`place` for islands and named spots (*Fluren*), and `landuse=forest` – read by a build of 0.4, a file built before has none.
One outside every municipality (*gemeindefreies Gebiet*) names its county as its place. A piece of nature that
OpenStreetMap links to neither Wikidata nor Wikipedia scores 0.1 less, below a street of its name: fields, woods and
ponds are often called like streets. The set is `CATEGORIES` in `birdokulo-sources/src/osm.rs`. Where an
object has several, the first in that order names its **category** (`tourism=attraction` before `man_made=tower`).
Its place is `addr:city`, else the municipality it lies in, as for addresses (§ 7.1); its address, where it has one,
is kept with it – and the address is an address too. Since 0.2.2 also **relations**: `type=multipolygon` (a site, a
park, a large building mapped as an area) at the area-weighted centroid of its outer rings; `type=site` and
`type=public_transport` (a station's stop area) at the centroid of the rings their member ways close to, else the mean
of their members' points – a site of separate buildings lies at the mean of them. A multipolygon with a house number
and street is an address too. Limits: a relation is placed by those of its members the extract holds; a relation of
relations by its direct members only. A relation tagged like one of its own member ways – the same name and category –
is one named place since 0.2.3: the way is left out, and its address (where the relation has none) and the importance
of its tags go to the relation.

A named place is found by its whole name and by each part of it from a word on and each word of four letters or more –
"Berliner Fernsehturm" by "Fernsehturm", "Apotheke am Markt" by "Apotheke" –, with the place it lies in or without:
`Fernsehturm Stuttgart`, `Fernsehturm, Berlin`, typing errors as for streets (§ 5.3), and as you type (§ 5.5). It is
answered with the quality **`name`**, its `name`, `category`, its address fields where it has them, and its own
coordinate. It ranks in the step of streets and places (§ 5.4): its whole name 0.8, a part 0.78 – above a street
without a house number (0.75), below a place (0.85): "Berlin" is the city, not a shop called Berlin. A query with a
house number never gives a named place. One reading looks at 20,000 named places of a key at most to find those in the
place asked for, 200 without a place – since 0.2.2 the most prominent 200, as the index file holds named places in that
order. While its name is typed (§ 5.5), a named place ranks with the completions – a
shop called "Frankf" does not hide Frankfurt – and typing errors in it are looked for only once it is finished.

**Ranking among named places** (0.2.2). Many named places share a name or a part of one – "Hauptbahnhof" is a station,
a bus station, restaurants and kiosks; "Fernsehturm" a dozen towers and bars. Three rules order them:

1. **The name and the place.** A name that is the words asked for and the name of the place it lies in, in either order,
   counts as the whole name: "Leipzig Hauptbahnhof" for `Hauptbahnhof Leipzig`, "Berliner Fernsehturm" for
   `Fernsehturm Berlin`, "Frankfurt (Main) Hauptbahnhof" for `Hauptbahnhof Frankfurt` – the rest of the name starts with
   the key of its place, district or the place's short name and is at most six letters longer (`berliner`,
   `frankfurtmain`). Since 0.2.3 also when no place is asked for: "Olympiastadion Berlin" is the whole name for
   `Olympiastadion`, as much as the station "Olympiastadion" beside it, and "Berlin Hauptbahnhof" for `Hauptbahnhof` –
   prominence decides between them.
2. **Prominence**, 0 to 100: half the weight of its category, half the importance its source gives it. The category's
   weight (`category_weight` in `birdokulo-core/src/names.rs`): 90 an airport, 85 sights, museums, zoos, castles and
   monuments, 80 a station (`railway=station`) – a station a little less than a sight, since many are named after the
   sight beside them ("Brandenburger Tor"; a first try with stations at 100 put the S-Bahn station before the gate) –,
   since 0.2.3 stadiums 85 too (stations are named after them: "Olympiastadion"),
   70 universities, town halls, theatres, towers and
   lighthouses, 60 hospitals, churches, bus stations, halts, parks and recreation grounds, 50 other historic and man-made objects, schools,
   libraries, cinemas, malls, 40 other tourism, 30 other amenities and leisure, 20 restaurants, cafés, bars, shops,
   offices and healthcare, 10 crafts. The importance from OpenStreetMap (`birdokulo-sources/src/osm.rs`): a `wikidata`
   tag 40, a `wikipedia` tag 20, the area of a closed way or a relation – from
   1,000 m² 5, 1 ha 10, 10 ha 20, 1 km² 30 –, and since 0.2.3 a station's size by Deutsche Bahn's category
   (`railway:station_category` 1 30, 2 20, 3 10; 1 are the biggest main stations), at most 100. The weights are a judgement, set so that the examples below
   come right; the importance is what the data says (OPEN: a measure from use, as Nominatim's importance from
   Wikipedia's links).
3. **Score and order.** Prominence adds up to 0.04 to the score (a whole name 0.80–0.84, a part 0.78–0.82; never a
   place's 0.85), so a prominent named place found by a part of its name comes before an obscure one of exactly that
   name; a part found only in brackets loses 0.02 – "Ruhbank (Fernsehturm)" is a stop named after the tower. A typing
   error costs 0.05 in the whole name and 0.15 in a word of a longer one, at most 0.73 with an error (§ 5.4, 0.2.4). Between
   equal scores the more prominent comes first, then the closer to a focus, then the bigger place. So `Hauptbahnhof`
   alone is the main station of the most prominence and, among equals, of the biggest place: Berlin's (category 1,
   Wikidata and Wikipedia: importance 90, prominence 85, as Hamburg's – Berlin is bigger).

The importance travels in the intermediate format (column `importance`, § 7.2) and in the index file with the category
(§ 7.2); a file in the intermediate format of 0.2.1 gives every named place importance 0 – the category's weight still
counts.

Measured 2026-12-12 on Germany (OpenStreetMap extract of 2026-12-11): 1,765,821 named places read by `birdokulo
build` (1,765,800 in the index, the rest the same object twice); the index file grows from 1,000.4 MB to 1,174.2 MB
(+17 %), the addresses stay the same (22,301,098; five addresses only a named place had). Found first:
`Fernsehturm Stuttgart`, `Kölner Dom`, `Zeche Zollverein`, `Berliner Fernsehturm` (and `Fernsehturm, Berlin` second,
after a bar in it); `Hauptbahnhof Leipzig` gave the restaurant and the bus station there, not the station named
"Leipzig Hauptbahnhof", and `Fernsehturm` alone one in Wolfsburg – the ranking above (0.2.2) is the answer to that:
measured 2026-12-13 on Germany (the same extract read by 0.2.2: 1,776,981 named places read, 1,776,960 in the index –
11,160 more than in 0.2.1, mostly relations; index file 1,175.5 MB, 22,303,436 addresses, 2,338 more – multipolygons
with an address), found first: `Hauptbahnhof Leipzig` the station "Leipzig Hauptbahnhof" (the restaurant "DB Casino
Hauptbahnhof Leipzig" second), `Fernsehturm` the one in Berlin (Stuttgart's second), `Fernsehturm, Berlin` and
`Berliner Fernsehturm` the tower, not the bar in it; `Brandenburger Tor` the gate, not the S-Bahn station;
`Hauptbahnhof Frankfurt` and `Hauptbahnhof München` the stations; `Kölner Dom`, `Zeche Zollverein`, `Fernsehturm
Stuttgart`, `Schloss Neuschwanstein` as before. Still wrong then: `Olympiastadion` gave the stations of that name in
Berlin before the stadium, `Hauptbahnhof` alone a station named "Hauptbahnhof" in Frankfurt am Main, and `Tempelhofer
Feld` no park. Why, read in the extract (2026-12-13): the stadium is named "Olympiastadion Berlin" (`leisure=stadium`,
Wikidata, Wikipedia, its area) and the S-Bahn station "Olympiastadion" (`railway=station`, category 3) – the station
was the whole name, the stadium a part; the main stations are named "Berlin Hauptbahnhof", "Leipzig Hauptbahnhof",
while stations of the underground are named "Hauptbahnhof"; the Tempelhofer Feld is a multipolygon tagged
`landuse=recreation_ground`, no category of ours then. **0.2.3** (the same extract read again: 1,778,867 named places,
1,886 more – 2,195 recreation grounds, fewer relations given twice; named places of the same name, category and place
within 300 m of each other 26,066 instead of 26,323; index file 1,175.7 MB, 22,303,441 addresses), found first:
`Olympiastadion` the stadium in Berlin, then the one in Munich, then the station; `Hauptbahnhof` "Berlin
Hauptbahnhof"; `Hauptbahnhof Frankfurt`, `Hauptbahnhof München`, `Hauptbahnhof Leipzig` the main stations there;
`Tempelhofer Feld` the open space; `Fernsehturm`, `Fernsehturm, Berlin`, `Brandenburger Tor`, `Kölner Dom`, `Zeche
Zollverein`, `Schloss Neuschwanstein`, `Fernsehturm Stuttgart` as before. Search as you type with them: see § 9.

**0.4, with nature** (measured 2026-12-22, extract of 2026-12-09): 1,974,091 named places; index file 1,190.9 MB with
the same 22,303,441 addresses.

### 5.7 Reverse geocoding

`GET /api/v1/reverse?lat=…&lon=…` (0.2.1) gives the addresses nearest to a point – house level, the nearest first, at
most `radius` metres away (default 1,000, at most 10,000), `limit` of them (default 5, at most 50) – each with the
fields of a search result, quality `exact`, and `distance` in metres (haversine, to a decimetre). Named places are not
answers of a reverse search.

The **spatial index** is a grid of cells of 0.01° (1.1 km north to south, about 0.7 km east to west in Germany): per
cell, the streets with a house in it. A search looks at the cells around the point, ring by ring, and stops once it has
`limit` houses closer than anything in the next ring can be, or the ring lies beyond the radius. A street long enough
to cross cells is listed in each; a house whose coordinate the official data replaced keeps the street listed in its
old cell too (harmless: one more street looked at). An own grid rather than an R-tree crate (`rstar`): it is written
into the index file as one more key map (cell → list of streets) and read in place like the others. Germany
(2026-12-12, layout 3, addresses only): the grid adds 9.8 MB to the index file (1,000.4 MB instead of 990.6 MB);
1,000 points within about 200 m of random addresses, through HTTP one after another: median 0.87 ms, 95 % under
2.96 ms, the slowest 10.4 ms, none without an answer (`scripts/measure.py reverse`).

With a geo file (§ 7.4) a reverse search with no address within the radius answers with one result of quality `area`
at the point asked for, `distance` 0 – what the point lies in – instead of nothing (0.4); without one, or outside all
areas, the answer stays empty.

### 5.8 What lies at a point

Not every point one asks about is a building: a manhole, a summit, a stretch of forest. `GET /api/v1/locate?lat=…&lon=…`
(0.4) says of any point:

- **`areas`** – postcode, locality, borough, municipality and county with their official keys, administrative region,
  state, country, and the protected areas (national parks, nature reserves …) it lies in, computed from their boundaries,
  not taken from the nearest address. A field is `null` where the point lies in no such area: the coastal sea belongs to
  a state but to no municipality; Lake Constance to none (its borders are not agreed). A *kreisfreie Stadt* is its own
  county, Berlin and Hamburg are municipality, county and state in one. Without a geo file `areas` is `null`.
- **`address`** – the nearest address, up to 10 km away, with its distance. With a geo file that holds buildings, the
  address of the building the point lies in comes first, though a neighbour's coordinate may be closer
  (`address_of_building`); `in_building` says whether the point lies in one at all. A building without an address of its
  own gives the nearest one, and `address_of_building` false.
- **`road`** – the nearest street, road or named path up to 2 km away: name, number, OpenStreetMap's class, the distance
  to its line, the nearest point on it, and on a motorway the kilometre, estimated between its markers.
- **`objects`** – the nearest named places (§ 5.6) and the operator's own objects (§ 7.5), by `category`, `limit` and
  `radius`.

`include` chooses the parts; `include=areas` alone is the quick question. Measured 2026-12-22 on Germany (1,500 random
points in its boxes, through HTTP one after another, Apple M1 Max): areas median 0.11 ms, 95 % under 0.41 ms; everything
median 1.2 ms, 95 % under 3.3 ms (with a warm page cache 0.3 and 0.8 ms). The first question for objects after a start
takes about 0.45 s once: the grid of the named places is made then, from the index file as it is (layout 3 unchanged).
Of the 1,500 points 1,415 have a postcode, a municipality, a county, a state and a country; the other 85 lie in the
sea. Reverse search on the same points without a geo file: 355 without any answer, 288 answers without a postcode.

### 5.9 Queries that are no address

Looked for in this order (0.4):

1. **A coordinate** – decimal degrees (`52.5200, 13.4050`, `52,5200 13,4050`, `N 52.52 E 13.405`), degrees, minutes and
   seconds (`52°31'12"N 13°24'18"E`), UTM of the northern hemisphere (`33U 391779 5820072`, ETRS89/WGS 84). Two plain
   numbers need a decimal separator each: "10115 12" is none. The first answer is the point (`point`), then the
   addresses nearest to it, with their distance.
2. **A kilometre of a motorway** – `A9 km 120`, `BAB 9 Kilometer 120,5`, `km 120 A9`: `kilometre`, from OpenStreetMap's
   markers (`highway=milestone`) at most 40 m from a motorway; between two markers interpolated, `sources` then starts
   with `interpolated`. Where the markers have gaps – 14,337 markers in Germany on 2026-12-09, none on some motorways –
   the kilometres measured along the road when the geo file was built answer (§ 7.4), `interpolated` too. A
   kilometre that is neither gives no answer, not an address that looks alike: some do not exist (the count of the A 7
   jumps from 367 to 524).
3. **A crossing** – `Friedrichstraße / Unter den Linden, Berlin`, `Hauptstraße Ecke Nebenweg`, `Kreuzung A und B`:
   `crossing`, where two streets share a node in OpenStreetMap; nodes close to each other are one crossing.
   "Musterstraße 72/74" stays a list of house numbers. Dual carriageways whose lines do not meet: no answer.
4. The search of §§ 5.1–5.6, and beside it
5. **areas by name** – counties, states, regions, postcodes (`83471`), national parks and other protected areas: quality
   `area`, category `area=<kind>`, with `bbox`. The whole name scores 0.90 (above a place, 0.85), a name without its
   kind ("Kassel" for Landkreis Kassel, "Müritz") 0.835, just below the place of that name; a protected area under
   10 km² or a locality 0.74, just below a street of that name; with typing errors 0.11 less
   for each, looked for only where nothing better is found. Municipalities and localities only where the index has no
   address of them.

Every answer gets its **county** (`county`, `county_key`) from the geo file: of its municipality key, else of its
coordinate. A house or named place without a postcode – some states publish none – gets that of the postcode area its
coordinate lies in, with `postcode_from_area` true. This happens as it is asked, not when the index is built: the index
stays what its sources say, and needs no new build.

## 6. API

Under `/api/v1`, JSON, described in OpenAPI generated from the code (`api/openapi.json`).

- `GET /api/v1/search?q=…&limit=5` – forward geocoding of free text. **v0.1.** Since 0.2 also `complete=true`
  (§ 5.5), `lat`/`lon` (a focus) and `bbox=west,south,east,north` (§ 5.4).
- `GET /api/v1/search/structured?street=…&housenumber=…&postcode=…&place=…` – fields instead of free text: one
  reading, no splitting; a street or a place is needed, the postcode is five digits; `limit`, `lat`/`lon` and `bbox`
  as above. **0.2.**
- `GET /api/v1/health` – `{"status":"ok"}`: the server listens only once its data is loaded, so any answer means ready.
  **0.2.**
- `GET /api/v1/data` – the version, the files, each source with the date of its data, its attribution and its
  addresses, and the addresses per state (how many official) – what the server covers. The first call after a start
  reads every address (0.8 s for Germany); later calls answer at once. **0.2.**
- `GET /api/v1/reverse?lat=…&lon=…&limit=5&radius=1000` – reverse geocoding (§ 5.7). **0.2.1.**
- `GET /api/v1/locate?lat=…&lon=…&include=…&category=…&limit=5&radius=1000` – what lies at and around a point (§ 5.8).
  **0.4.**
- `POST /api/v1/batch` – many questions in one call, texts and points mixed: `{"items": [{"q": "…"}, {"lat": …, "lon": …}],
  "limit": 1, "include": "areas,address"}`, at most 10,000 items and 4 MB; the answers in the order asked, an item that
  cannot be answered with its `error`. Worked on by half the processors, four at most, one batch at a time, so that
  single queries keep being answered. **0.4.**
- Endpoints shaped like Photon's: `GET /api` and `GET /reverse`, GeoJSON with Photon's property names – what they
  take and what differs: [API](api.md#shaped-like-photon). **0.2.1**; Photon's defaults and errors since 0.2.2.
- Endpoints shaped like Nominatim's: `GET /nominatim/search` and `GET /nominatim/reverse` in `json`, `jsonv2` and
  `geojson` with Nominatim's property names – under a prefix, since Nominatim's `/reverse` is Photon's path; what they
  take and what differs: [API](api.md#shaped-like-nominatim). **0.2.2.**

A result:

```json
{
  "label": "Musterstraße 7–9, 12345 Musterstadt",
  "street": "Musterstraße",
  "housenumbers": ["7", "9"],
  "missing": [],
  "range": {"from": "7", "to": "9", "step": 2},
  "postcode": "12345",
  "place": "Musterstadt",
  "district": "Nord",
  "lat": 52.5,
  "lon": 13.2,
  "quality": "block",
  "score": 0.98,
  "sources": ["be", "osm"],
  "attribution": ["Geoportal Berlin / Adressen Berlin, dl-de/zero-2.0", "© OpenStreetMap contributors, ODbL 1.0"],
  "municipality_key": "11000000",
  "state": "DE-BE",
  "country": "DE"
}
```

`municipality_key` is the municipality's official key – in Germany the *Amtlicher Gemeindeschlüssel* (8 digits) –
where the found addresses share one; `state` (ISO 3166-2) and `country` (ISO 3166-1) follow from it: the first two
digits are the state's key (*Länderschlüssel*, 01 Schleswig-Holstein to 16 Thüringen). Where the data has no key
(0.2 % of the addresses of Germany, 2026-12-12 – OpenStreetMap addresses, mostly across the border, § 9), all three are `null` – nothing is
guessed. A place answer (`place`) whose addresses lie in several municipalities – OpenStreetMap gives addresses of
neighbouring municipalities the postal place (`addr:city=Kassel`), official and OpenStreetMap addresses of one city
merge – has no `municipality_key`, but the `state` and `country` of the key with the most addresses (since 0.3.1; before,
all three were `null`, F-2). Every field is always there, `null` where empty.

## 7. Data

### 7.1 Sources

| Source | Area | Licence | Get it | Status |
|---|---|---|---|---|
| official house coordinates of Berlin (*Adressen Berlin*, HK-DE format) | Berlin | dl-de/zero-2.0 | ATOM feed `gdi.berlin.de/data/adressen_berlin/atom/`, `HKO_EPSG25833.zip` (9.8 MB, 395,153 addresses, monthly) | read (`--hk`) |
| official house coordinates of Brandenburg (*Georeferenzierte Adresse*, LGB) | Brandenburg | dl-de/by-2.0, "© GeoBasis-DE/LGB" | GEOBROKER of the LGB (free account, order, download); `adressen-bb.txt` (167 MB, 869,362 addresses, half-yearly) | read (`--hk`) |
| OpenStreetMap (Geofabrik extracts) | everywhere | ODbL 1.0 | `download.geofabrik.de`: `brandenburg-latest.osm.pbf` (285 MB, includes Berlin), `germany-latest.osm.pbf` (4.9 GB) | read (`--osm`) |

Berlin's delivery (seen 2026-12-10): UTF-8, semicolon-separated, 26 fields, no header, CRLF; ETRS89/UTM 33N
(EPSG:25833); with postcode, borough and locality (*Ortsteil*); house number and addition in separate fields.
Brandenburg's (seen 2026-12-10, as of 2026-09-30): the same layout with a header line; the place is the municipality,
the district the locality, else the postal locality (the locality is empty for 45 % of the addresses). The field
"quality" (A/B/C) is not used yet; its meaning: OPEN. The nationwide product *Hauskoordinaten Deutschland* uses this
layout; that the other states deliver it so: OPEN.

OpenStreetMap: nodes and ways with `addr:housenumber` and `addr:street` (a way at the mean of its nodes);
`addr:city` is the place, `addr:suburb` (else `addr:hamlet`) the district. Where `addr:city` is missing – common in
Brandenburg – the place is the municipality the address lies in (`boundary=administrative`, `admin_level=8`; in a
city state the state). Since 0.2.2 multipolygon relations with an address too (at the centroid of their outer rings,
§ 5.6). OPEN: `addr:place` without a street, districts from boundaries.

Coordinates: UTM is converted to WGS 84 in birdokulo itself (Snyder's series, checked against PROJ to 1e-7°); ETRS89 is
taken as WGS 84 (they differ by well under a metre).

### 7.2 Build

Building the index is separate from serving it and reproducible:

1. each source is read by its own **source module** (one per state, one for OpenStreetMap) into the **intermediate
   format**: UTF-8 CSV with the header
   `source,street,housenumber,postcode,place,district,area,lon,lat,name,category,importance`, one address or named
   place per line (WGS 84); `name` and `category` (0.2.1) and `importance` (0.2.2, 0 to 100, empty for 0; § 5.6) are
   empty for an address alone, a named place (§ 5.6) may have an address too. A former street name (0.3.1, § 5.3) is
   a line with the former name in `name`, `old_name` in `category`, today's name in `street` and no house number. The headers of 0.2.0, without the last
   three, and of 0.2.1, without the last, are still read;
2. the layers are **matched**, not merged: an OpenStreetMap address that is also official is linked to it; the
   official coordinate wins where both exist. An OpenStreetMap address joins the official street of the same name in
   the same place that has the same house number within 300 m – OpenStreetMap's district is often missing or names
   the borough instead of the locality. A house number like `79/81` or `7-9` in a source adds each house (OPEN:
   rules for disagreements beyond that);
3. the **index file** is written: places → streets → house numbers, plus the keys for matching.

`birdokulo build --hk <file> --osm <extract> --out <csv>` does step 1, `birdokulo index --data <csv> --out <file>` steps
2 and 3; `birdokulo serve --data` takes index files and files in the intermediate format (built in memory), any number.

**Layers.** An index file can hold all sources or one each – one licence per file, and a source an operator gets
alone ([getting the data](data.md)) is built without rebuilding the rest. Several files are searched as one: each
answers, then per reading of the query only the places with the fewest typing errors are kept, and exact street names
where any layer has one – as one index would choose. The same address from several layers becomes one answer (same
street, place and number, at most 300 m apart; streets 2 km): the better quality wins, at equal quality the official
coordinate, sources and attribution are joined, and a missing postcode is taken from a house that exists, never from
neighbours. Measured 2026-12-11 with eight files for Germany (OpenStreetMap + seven states): 622 of 624 random
addresses answered as by the single file – the other two are the single file's mistakes (namesake places, § 11) –;
answers median 12 ms instead of 8 ms.

The index file is read in place, without parsing: street, place and postcode keys in finite-state transducers
(`fst`), streets and houses in fixed-size records, strings once; a header with the magic `BIRDO` and a layout
version; all of it checked once when opened, so that a damaged file is refused rather than read wrongly. **Layout 2**
(0.2) adds the municipality key per street and the date of each source's data (`birdokulo index --date
osm=2026-12-01`, once per source; a date it is not told it does not know). **Layout 3** (0.2.1) adds the grid for
reverse geocoding (§ 5.7) and the named places (§ 5.6): their records (name, street, house number, category,
postcode, locality, coordinate in units of 1e-7°, sources; 48 bytes each), a key map of their names, the categories,
and the localities they lie in (place, district, municipality key and their keys, with the place's size). A version
reads only its own layout ([stability](stability.md)): index files of 0.1 and 0.2.0 are built again. Germany in
layout 2: 990.6 MB, 10 MB more than in layout 1; the same answers for 600 of 600 random addresses (2026-12-12);
layout 3: 1,000.4 MB with addresses only, 1,174.2 MB with the named places (2026-12-12; § 5.6, § 5.7). **0.2.2 keeps
layout 3** and adds two conventions a reader of 0.2.1 does not know: the named places are written the most prominent
first, and a category may end in U+001F and the importance of the named places that share it – 0.2.1 would show that
in `category`, a file of 0.2.1 read by 0.2.2 ranks by the categories' weights alone. **0.3.1 keeps layout 3** and
adds the former street names (§ 5.3) as named places of category `old_name`; 0.3.0 reading such a file would answer
them as named places ("Trammplatz, Platz der Menschenrechte, Hannover"), and 0.3.1 reading a file of 0.3.0 finds no
former names. It is
written beside its target and renamed. Typing errors are found by walking the key maps
with one row of the edit-distance table per character, computed as the walk goes (since 0.2.3; before, a Levenshtein
automaton built ahead): it visits only the keys that can match, and a word of more than 63 characters is compared only
with the keys of the same first four. **Read on demand** (0.2.2, `serve --memory
disk`, the default): all of the file but the houses is read into memory when it is opened and checked; a street's
houses – 892 of Germany's 1,174 MB, 40 bytes each, a street's in a row – are read from the file with one positional
read when a search needs them, and checked as they are read; the operating system's page cache keeps them, shared and
evictable. No memory map: it needs `unsafe`, which the workspace forbids; positional reads (`pread` on Unix,
`ReadFile` with an offset on Windows) do not. `--memory full` reads the whole file into memory as before. Both give
the same answers – byte for byte on the test data and on 5,817 queries of Germany (§ 9). The file stays open, so a
new one replaces it by rename, never in place ([operation](operation.md#changing-the-data)). The layout is unchanged
(3).

### 7.3 Licences of the data

OpenStreetMap is ODbL with share-alike; official data is under dl-de/by-2.0, dl-de/zero-2.0 or CC BY 4.0, Bayern's
under contract ([per state and against the ODbL](sources.md#publishing-index-files-the-licences-and-the-odbl),
2026-12-14: only dl-de/zero-2.0 fits into one ODbL file without permission). birdokulo keeps them as **separate
layers with their source on every address** and links them only by reference, so that an index is a collective
database rather than one derived database (OPEN: legal review). Every answer and the documentation name the sources as
their licences require.

### 7.4 The geo file

What a point lies in is no address and changes on its own: it has a file of its own beside the index (0.4), so that the
index keeps its layout ([stability](stability.md)). `birdokulo geo --osm <extract> --out de.birdogeo [--buildings]
[--date YYYY-MM-DD]` writes it from OpenStreetMap; `--geo` gives it to `serve`, `search`, `reverse`, `locate`, `batch`
and `tui`. All of it is optional: without a geo file everything else answers as before.

It holds **areas** – boundaries of admin levels 2, 4, 5, 6, 8 and 9 to 11, postcode areas, and protected areas
(`boundary=national_park`, `boundary=protected_area`, `leisure=nature_reserve`) –, named or numbered **streets** as
lines, their **crossings**, the **kilometre markers** of motorways with the kilometres estimated between them, and with `--buildings` the **outlines of
buildings**. Boundaries are simplified to 5 m, streets to 2 m, buildings to 0.3 m; a line two areas share is stored
once, so that neighbours neither overlap nor leave a gap. A point closer to a boundary than that may get the
neighbour's areas. An area whose boundary is not closed in the extract is left out and counted: cut an extract larger
than the region wanted.

**Kilometres where no marker stands** (0.4.1). Between two markers up to 80 km apart whose kilometres agree with the
length of the road between them – within 250 m and one percent –, every half kilometre is measured along the
carriageway; at most three markers that do not fit are passed over. Beyond the last marker the count goes on for up to
20 km, to the end of the road or the next marker. A motorway whose markers are missing altogether gets none. Measured
2026-12-23 on Germany (extract of 2026-12-09): 30,510 kilometres estimated; of 3,000 random points on motorways 69.6 %
have a kilometre (0.4.0: 41.1 %). Accuracy: a file built with a random tenth of the markers was asked for the kilometre
at 4,000 of those left out: 3,773 answered, 99 % within 0.1 km, 9 off by more than 1 km
(some markers in the data are wrong themselves; not looked into one by one). The estimated kilometres are kept as markers of a name of their own
(`A 9 estimated`), so that layout 1 is unchanged: 0.4.0 reads the file and passes them over.

The file: magic `BIRDG`, layout 1, a table of 13 sections, each checked when opened; a damaged file is refused. Areas,
names and markers are held in memory; streets, crossings and buildings are read when a question needs them. Germany
(extract of 2026-12-09, Apple M1 Max):

| | areas and streets | with `--buildings` |
|---|---|---|
| file | 222 MB | 1,034 MB |
| build | 113 s, 2.8 GB | 275 s (another build running beside it), 10.8 GB |
| server memory beside the index | +0.12 GB | +0.12 GB |

55,023 areas, 4.5 million street lines, 2.4 million crossings, 39.1 million buildings.

### 7.5 Objects of one's own

`--objects <file.geojson>` (0.4), once per file, adds what only the operator knows – manholes, cabinets, sites – without
building anything: a GeoJSON `FeatureCollection` in WGS 84. A feature's name is its property `name`, else `title`, `ref`
or `id`; its category the property `category` (default `object`); its municipality `place` or, with a geo file, the one
it lies in. A line lies at its middle point, an area at the middle of its box. Objects are found by name like named
places (§ 5.6) and among the `objects` of a point (§ 5.8), with `own` in `sources`, all their `properties` as in the
file, and the collection's `attribution` where it has one. A feature without a name or geometry refuses the file, with
its number. They are held in memory and read again on a reload; they are never written into an index. The server shows
them to everyone who may ask it.

## 8. Quality and test corpus

- `tests/corpus/bb-be.txt`: queries for Berlin and Brandenburg – public buildings and landmarks, typical German
  spellings, reversed order, blocks, abbreviations, typing errors, districts instead of places, and streets that do
  not exist in a place. Expected answers per case: OPEN (so far reviewed by hand).
- `tests/quality/`: questions with answers known beforehand, asked by `scripts/quality.py` and in CI ([quality](quality.md); 0.4).
- `scripts/compare.py` runs a corpus against birdokulo and – once a second, as their usage policies ask – against Photon
  and Nominatim, and reports the distance between the top answers. Their answers are OpenStreetMap data and are kept
  out of the repository.
- The official house coordinates serve as the reference for measuring OpenStreetMap-only results.

First run, 2026-12-10 (35 queries, birdokulo with Berlin official + OpenStreetMap Brandenburg):

| | birdokulo | Photon | Nominatim |
|---|---|---|---|
| answer time, median | 7 ms (local) | 182 ms (public service) | 106 ms (public service) |
| top answer within 100 m of birdokulo's | – | 23 of 33 | 23 of 32 |
| top answer more than 1 km from birdokulo's | – | 1 (`Wilhelmstraße 140 Berlin`: another Wilhelmstraße) | 2 (`Bismarckstraße 27`, `Hauptstraße 1` in Berlin: other streets of the name) |

Most of the 100–400 m are where the other services answer with a building, a shop or an office rather than the
address point. birdokulo gives no answer for the two streets that do not exist in their place, and only the street
where OpenStreetMap lacks the house – it does not guess.

Since then (same day): parts of street names and ranking by place size (§ 5.4), and Brandenburg's official data –
which completes `Babelsberger Str 14-16` and finds `Marktplatz 1` in Frankfurt (Oder), missing in OpenStreetMap. All
35 cases give the expected answer (`scripts/compare.py --check`).

## 9. Operation

- One binary: `birdokulo serve --data …`, with an index file or the intermediate format.
- **Deploying is easy** (decided 2026-12-11): one binary and one index file – no database. For now (decided
  2026-12-13) the project publishes no index files or tile sets: operators build their own from the sources
  ([building the data](build-data.md)); ready index files come later, once their licence is settled (§ 7.3).
- **Minimum: a VM with 2 vCPU and 4 GB RAM** for all of Germany. Below that is not a goal. The server must stay well
  inside it – with the operating system and room to grow (reverse geocoding, the other states' official data);
  measured 2026-12-11: 1.8 GB.
- **Building index files** needs far more memory than serving them (§ 7.2) and some sources need an account; it runs
  on any machine, the index file is then copied to the server. The workflow *Data* runs by hand only and
  publishes nothing (since 0.2.3).
- Changing data: stop, swap the file, start (0.4 s for Germany) – or, since 0.2.1, swap the file and send `SIGHUP`:
  the server loads it while the old data answers and swaps them at once; a failed load keeps the old data. Both are
  held for a moment – since 0.2.2 only what each keeps in memory, 0.3 GB for Germany instead of 1.2 GB
  ([operation](operation.md#changing-the-data)).
- Measured 2026-12-10 on an Apple Silicon laptop (release build), Berlin official + OpenStreetMap Brandenburg:
  `birdokulo build` 26 s, 690 MB peak; intermediate format 115 MB; `birdokulo serve` loads 1,232,435 addresses in 52,352
  streets in 4.6 s and holds 710 MB; answers in 2–19 ms. `birdokulo index` writes a 54 MB index file in 4 s; served
  from it, birdokulo starts in 29 ms and holds 55 MB; answers in 2–13 ms (median 10 ms).
- With Brandenburg's official data too: `birdokulo build` 22 s, 750 MB peak; `birdokulo index` 6 s, 1.2 GB peak; index
  file 56 MB with 1,292,222 addresses in 53,071 streets – most official addresses of Brandenburg were in
  OpenStreetMap already and are now confirmed by both; served: 29 ms start, 57 MB, answers median 11 ms.
- Seven states (official BE, BB, BW, NW, RP, SN, ST + OpenStreetMap Brandenburg), 2026-12-10: `birdokulo build` 48 s,
  2 GB peak, 800 MB intermediate format; `birdokulo index` 46 s, 5.9 GB peak; index file 519 MB with 11,927,618
  addresses in 599,318 streets; served: 0.24 s start, 500 MB, answers 10–26 ms – typing errors through a Levenshtein
  automaton on the key maps (a scan of all keys took 80–120 ms).
- With the municipality key (2026-12-11; official BE, BB, BW, HE, NW, RP, SH, SN, ST + OpenStreetMap Germany):
  `birdokulo build` 9 min (four passes over the extract), 8.6 GB peak; `birdokulo index` 2 min, 6.9 GB peak; index file
  973 MB with 22,108,129 addresses in 1,221,670 streets. Namesake places stay apart (the two Altdorf of
  Baden-Württemberg, each with its postcode); OpenStreetMap addresses without a key: 0.3 %, almost all across the
  border.
- All 14 open official sources (2026-12-11; BE, BB, BW, HB, HE, HH, MV, NI, NW, RP, SH, SL, SN, ST – Thüringen
  offline, Bayern sold) + OpenStreetMap Germany: `birdokulo build` 12 min, 8.7 GB peak; `birdokulo index` 3.3 min, 6.8 GB
  peak; index file 981 MB with 22,297,864 addresses in 1,225,679 streets; serve: 0.5 s start, median 5.7 ms a
  query, the slowest of 30 test queries 68 ms. Berlin's delivery numbers its boroughs as municipalities; it is
  read as one (11000000) like OpenStreetMap, which joins 380,000 addresses that were kept twice before.
- A place known only to OpenStreetMap beside a namesake at least a hundred times bigger is dropped as a mistake
  (2026-12-11): the second "Hamburg" came from ten OpenStreetMap addresses in Schleswig-Holstein and Niedersachsen
  with `addr:city=Hamburg`. Namesakes of similar
  size, or with official addresses, stay.
- Less memory, the slowest query (2026-12-11, same data, Hamburg's sub-numbers now read: 22,301,098 addresses):
  - Reading OpenStreetMap keeps the coordinates of the nodes it needs in sorted arrays instead of a hash map:
    Brandenburg's extract 319 MB peak instead of 566 MB; a way's mean coordinate may differ in the seventh decimal
    (1 cm).
  - `birdokulo index` writes the file section by section instead of building it in memory: 4.9 GB peak instead of
    6.9 GB.
  - Of 643 queries (624 addresses picked from the official data, 19 street and place names alone) the slowest was "Johann-Gottlieb-Fichte-Straße
    15, Neustadt an der Weinstraße", 160 ms: its reading without a place, a 50-character key, was too long for a
    typing-error automaton, and every key of Germany was compared. Such a key is now compared only with keys of the
    same first four characters (a typing error in them is not found; since 0.2.3 only a key of more than 63
    characters), and readings that split elsewhere than at a comma
    or the house number are skipped once a natural one found the house without errors: 12 ms. Now median 1.9 ms, 95 %
    under 9.1 ms; slowest a street name alone that exists thousands of times ("Hauptstraße 1", 64 ms – each such street
    is looked at; OPEN whether to bound that).
- `birdokulo index` reads the intermediate format line by line (2026-12-11): peak for Nordrhein-Westfalen alone 1.3 GB
  instead of 2.4 GB, for OpenStreetMap Germany alone 6.1 GB instead of 9.6 GB. One file per state builds next to a
  running server at the minimum size; OpenStreetMap is built in CI.
- Typing errors: a Levenshtein automaton takes milliseconds to build – longer than searching with it – so a thread
  kept the last 32; with several layers each is built once per query, not once per layer (per layer 7–9 ms → 0.2–0.7
  ms). Since 0.2.3 no automaton is built: the key map is walked with one row of the edit-distance table per character
  (`birdokulo-core/src/typos.rs`), only the cells within the allowed errors of the diagonal – nothing to build, nothing
  to keep (below, "Memory, explained").
- All of Germany (official BE, BB, BW, NW, RP, SN, ST + OpenStreetMap Germany, 4.9 GB), 2026-12-11: `birdokulo build`
  6 min 40 s, 9.2 GB peak, 2 GB intermediate format; `birdokulo index` 2 min, 11.7 GB peak; index file 935 MB with
  21,211,383 addresses in 1,189,692 streets; served: 0.41 s start, 1.8 GB, answers 7–15 ms, 67 ms for a street name
  found everywhere ("Hauptstraße 1"). The index file was read whole into memory; since 0.2.2 its houses are read on
  demand and left to the page cache (below).
- No connection anywhere except what the operator configures; no telemetry.
- **Logs:** the server logs nothing about a query – no query text, no coordinate, no header, no client address; only
  its start line. If access logs ever come, they hold route, status and duration only. A test keeps logging crates out
  of `birdokulo-api` until then.
- **Memory, explained** (2026-12-12; Germany, layout 2, 600 random addresses "street number, place", eight at a
  time): the server starts at 0.95 GB – the index file, read whole – and grows with the first queries, then stays.
  Two causes, measured: (1) each thread keeps the last typing-error automata, and one for two errors takes megabytes:
  with 32 per thread the server reached 2.1 GB after 1,200 queries, with 8 per thread 1.6 GB at the same answer times; (2) a query that
  looks at many streets ("Hauptstraße 1" without a place) allocates for a moment, and the allocator keeps that memory
  for the next one – with one thread and a cache of one automaton it still grew by 0.5 GB. More threads than
  processors only add caches. So `serve` uses as many threads as processors, **at most 4** (`--threads` to change),
  and a thread keeps 8 automata. **Bound:** under 1.7 GB for Germany with 4 threads (measured 1.63 GB after 1,200
  queries and 2,665 typed starts) – inside the 4 GB minimum with the system and room to grow.
- **A million queries** (2026-12-12; Germany, layout 3 with named places, 1.17 GB file; 4 server threads, 4 clients;
  search, search as you type, structured search and reverse a quarter each, from 1,000 random addresses;
  `scripts/measure.py load`): resident memory 1.2 GB after the start, 1.58 GB after some 10,000 earlier
  measurement queries, then 1.81 GB at 10,000, 1.74 GB at 100,000, 1.83 GB at 1,000,000 – every 100,000 between
  1.62 and 1.86 GB, no trend: it does not grow with use. 0 errors, 783 queries a second on a machine busy with other
  work. **Bound** with named places: under 1.9 GB for Germany with 4 threads; inside 4 GB with room for a reload
  ([operation](operation.md#changing-the-data)).
- Search as you type with named places (2026-12-12, 2,617 typed starts, one after another, machine under load):
  median 5.6–5.7 ms, 95 % under 20.5–21.4 ms; without named places 4.8–5.4 ms and 15.8–19.3 ms in the same rounds,
  0.2.0 4.8–5.1 ms and 16.9–18.0 ms. The named places cost about 0.5 ms in the median; whether that holds on a quiet
  machine: **OPEN**.
- Again with 0.2.2 (2026-12-13, the same 2,617 starts, `scripts/measure.py typing`, one warm-up run each; the machine
  was **not quiet** – a load average of 28 to 68 on 10 cores from other builds, so the numbers move by more than the
  differences between them):

  | Binary | Index file | Median | 95 % under | Load average (1 min) |
  |---|---|---|---|---|
  | 0.2.1 | Germany, layout 3 with named places | 5.6 / 6.2 ms | 27.2 / 27.0 ms | 28–35 |
  | 0.2.2 | the same | 5.3 / 5.7 ms | 25.9 / 28.3 ms | 28–41 |
  | 0.2.2 | Germany 0.2.2 (ranked named places) | 5.4 ms | 31.3 ms | 42–49 |
  | 0.2.2 | Germany, addresses only | 4.3 ms | 17.4 ms | 57–60 |
  | 0.2.1 | the same | 4.9 ms | 21.0 ms | 66–69 |

  0.2.2 completes a typed name without a scan that was quadratic in its completions, and takes no more than it looks
  at; in these rounds 0.2.2 was 0.3–0.5 ms faster in the median on the same file – within the noise. The named places
  still cost about 1 ms in the median and 8–14 ms at the 95th percentile on a busy machine; the 0.5 ms are not won
  back for certain. The target of § 5.5 (95 % under 20 ms) is missed with named places on such a machine; a
  measurement on a quiet one is still **OPEN**.
- **0.2.3** (2026-12-13, the same 2,617 starts, `scripts/measure.py typing`, servers side by side, in turns – each
  round asks each once, after one warm-up run each; load average 27 to 52 on 10 cores, quieter than above but not
  quiet). The 0.2.2 file (layout 3, named places of 0.2.2) served by both binaries:

  | Binary | Median per round | 95 % under, per round |
  |---|---|---|
  | 0.2.2 | 6.4, 6.3, 7.0, 6.4 ms | 30.7, 27.2, 29.1, 25.9 ms |
  | 0.2.3 | 4.5, 4.8, 5.1, 4.7 ms | 18.7, 20.6, 21.7, 19.7 ms |
  | 0.2.3 with the 0.2.3 file | 4.6, 5.3, 5.0, 4.7 ms | 16.3, 20.5, 24.8, 17.9 ms |

  The walk for typing errors builds nothing, where 0.2.2 built an automaton of milliseconds for every new word typed;
  a second set of rounds with the walk's final form (only the band around the diagonal kept, above) against 0.2.2: median
  4.0, 4.0, 4.1, 4.7 ms against 5.3, 4.8, 5.0, 4.8 ms, 95 % 15.5, 14.7, 14.4, 24.5 ms against 23.8, 18.9, 17.6, 14.7 ms –
  faster in three rounds of four. The same answers in all. **What the named places cost**, measured in one process
  without HTTP (`crates/birdokulo-store/tests/real_data.rs`, `named_places_cost_as_you_type`: each start asked of the
  file with named places and of the one with addresses alone, in turns which first): the difference per query has a
  median of 0.00–0.05 ms in 0.2.2 and in 0.2.3, and lies between −15 and +14 ms for 90 % of the queries in both
  directions alike – the noise of the machine. The 0.5–1 ms of § 9 above were the difference between two servers
  measured one after the other, not a cost of the named places; there is none to win back. The target of § 5.5 (95 %
  under 20 ms) is met in most rounds with named places; on a quiet machine: **OPEN**.
- Answer times on the same machine and data (while it was building other code): one query after another median
  7.4 ms, 95 % under 10.6 ms, the slowest 20 ms; search as you type § 5.5.
- **Read on demand** (0.2.2, § 7.2; 2026-12-13, Germany, layout 3 with named places, 1,174 MB; Apple Silicon laptop
  with 10 cores, 64 GB, release build, the machine very busy with other work – load average 60 to 210, so absolute
  times vary by a factor of two between runs, compare within a run):
  - **Start** to the first answer of `/api/v1/health`: `--memory disk` 0.35–0.57 s with 287 MB resident;
    `--memory full` 0.45–0.65 s with 1,179 MB; 0.2.1 0.87–2.9 s with 1,178 MB. Opening checks the key maps on threads
    of their own beside the records (one after another 0.9 s).
  - **Reload on `SIGHUP`** (the same file, three times each, 13–71 queries answered meanwhile, none failed):
    `disk` 0.34–0.41 s, resident 353 MB before, 660 MB at the peak; `full` 0.46–1.25 s, 1,245 → 2,440 MB; 0.2.1
    0.88–2.2 s, 1,245 → 2,443–2,467 MB. macOS reports the peak still after the swap: freed memory stays counted until
    the system takes it back (OPEN: the same on Linux).
  - **Answer times** in the process (`crates/birdokulo-store/tests/real_data.rs`: each query on both, in turns which
    first; 1,000 random addresses, 2,617 typed starts, 1,000 reverse points within 200 m of them, 200 places): search
    median 4.2 ms on disk / 3.9 ms in memory, 95 % 21 / 25 ms; as you type 2.5 / 2.2 ms, 95 % 24 / 19 ms; reverse
    0.26 / 0.19 ms, 95 % 0.87 / 0.65 ms; places 3.9 / 3.5 ms; structured 0.01 ms both. All 5,817 answers the same. To
    group a place's streets, its answer now reads them without their houses (`street_head`); houses only for the
    sample it averages – 62 % fewer reads for the 200 places.
  - **Over HTTP** (`scripts/measure.py search|typing|reverse`, one after another, two rounds): disk search median
    9.4–10.5 ms, typing 7.2 ms, reverse 0.45–1.06 ms; full 7.0–8.0, 5.5–6.0, 0.88–0.98 ms; 0.2.1 10.5–17, 6.4–6.6,
    1.2–1.3 ms – within the noise of the busy machine. A file just written past the page cache (`F_NOCACHE`, a cold
    cache cannot be forced without root) answered alike: search 9.6 ms in the first round, 9.7 ms in the second
    (OPEN: a truly cold cache on a server's disk).
  - **Resident memory grew with queries in both** in 0.2.2: after 2,000–8,000 queries `disk` 0.8–1.2 GB, `full`
    1.6–2.1 GB – put down to the allocator then; the cause is below (0.2.3). **`disk` is the default**: a third of the
    memory at the start, a reload without twice the index, a faster start, answers within a few tenths of a
    millisecond. `full` remains for a disk too slow for random reads (OPEN: measured
    only on a laptop's SSD) and for Windows, where replacing an open file may fail (operation).
- **Why the server grew, and the fix** (0.2.3; 2026-12-13, Germany, the 0.2.2 file, `--memory disk`, 4 threads,
  `scripts/measure.py load`, the machine busy – load average 60 to 120 on 10 cores). 0.2.2: 0.28 GB after the start,
  0.96 GB after 10,000 queries, 0.86 GB after 100,000 (peak 1.1 GB). The heap then (`heap`, `vmmap` on macOS): 827 MB
  in large blocks still in use – the file's 276 MB and **27 blocks of 8, 16 and 32 MB, 566 MB**: the state tables of
  the cached typing-error automata (`fst`'s Levenshtein automaton keeps 4 KB per state, up to 10,000 states; 8 per
  thread) – and another 333 MB of freed large blocks the allocator had not yet given back, left by building them. The
  queries that look at many streets are not the cause, as far as measured: without the automata the server stays flat
  (below). Since 0.2.3 no automaton is
  built or kept (above, typing errors): 0.29 GB after the start, 0.36 GB after 10,000, **0.39 GB after 100,000,
  200,000 and 300,000** queries (0 errors; heap in use 284 MB – the file's part and small blocks); `--memory full`
  1.18 → 1.26 → 1.27 GB after 100,000. The same answers as 0.2.2 to 3,217 queries (2,617 typed starts, 300 addresses,
  300 with a typing error). **Bound:** with `disk` the part of the file held in memory (0.28 GB for Germany) and some
  0.1 GB; inside the 4 GB minimum with room for a reload and for the page cache. On Linux: OPEN (measured on macOS).
- How to run it – listen address, reverse proxy, service manager, changing data: [operation](operation.md).

## 10. Licences of birdokulo

- Core, index building and server: **AGPL-3.0-or-later** – anyone, companies included, may run birdokulo themselves.
- What is meant to be built into other people's apps – the client SDK and the plugins for web, mobile and desktop:
  **MIT**, so companies can use it in commercial apps (decided 2026-12-12): `birdokulo-map`, `birdokulo-map-format`,
  `birdokulo-map-ffi`, `birdokulo-map-wasm`, the Flutter package `birdokulo_sdk` and the TypeScript SDK
  `@birdokulo/sdk`; their examples stay AGPL-3.0-or-later. One part of `birdokulo-map-format` follows earcut (ISC).

## 11. Open

- A map in the terminal interface: specified, not built ([terminal](tui.md)).
- Official house coordinates of the other states ([sources](sources.md): open in 15 of 16, mostly without postcodes; Bayern only for a fee); the quality field (A/B/C) of HK-DE.
- Reading on demand (0.2.2, § 7.2) leaves the houses to the page cache without a memory map. Why the server grew with
  queries is found and fixed in 0.2.3 (§ 9: the cached typing-error automata). Still open: a cold page cache on a
  server's disk; Windows – reads at positions and a file renamed over an open one are tested in CI since 0.2.3, not
  yet run there ([operation](operation.md#changing-the-data)); Linux's figures for memory (measured on macOS only).
- Later, when the project publishes index files – CI build (workflow *Data*, 2026-12-11, not yet run): one job per source keeps each small; the largest is
  OpenStreetMap Germany – 5 GB extract, about 2 GB intermediate format, 1 GB index file. Whether a hosted runner's memory
  and disk suffice is checked on the first run (OPEN); how sources that need an account (Brandenburg via GEOBROKER) or
  a download job (Schleswig-Holstein) get into CI; whether release assets (2 GiB a file on GitHub) carry the index files
  or a download server of our own.
- Combining ODbL and official licences in one index file (§ 7.3): assessed 2026-12-14
  ([sources](sources.md#publishing-index-files-the-licences-and-the-odbl)) – one ODbL file with OpenStreetMap,
  Berlin, Nordrhein-Westfalen and Hessen; the other states as files of their own under their licences, or with
  their permission. Legal review, Hessen's licence and the NRW study on dl-de/by-2.0: OPEN.
- Whether parser and normalisation become MIT too, for offline apps.
- Fraction house numbers (`12/1`) vs lists (`72/74`) – check against the data.
- Target values (§ 9); index size for Berlin/Brandenburg, Germany, Europe, the planet.
- The details of Photon's and Nominatim's forms marked OPEN in [API](api.md#shaped-like-photon) – compared with their
  source code once more in 0.2.3, not run against servers of theirs.
- Ranking among namesakes in one place (road class?); closeness to a given point decides among equally good answers
  since 0.2 – whether it should also outweigh a small difference in score: OPEN.
- Search as you type: a house number as it is typed (`2` on the way to `27`), and a start of two characters.

## 12. Later: a GIS

Recorded 2026-12-11 as the direction, not yet planned in detail. Each part comes on its own, after the geocoder.

- **A base map with layers.** The same split as now: the server delivers data, the client draws it. A base map
  (OpenStreetMap, official topographic data where open) and any number of layers on top – addresses, buildings, and
  later land values (*Bodenrichtwerte*), the cadastre (parcels), and utility lines (power, water, gas, fibre, copper).
  Every layer keeps its source, licence and attribution, as addresses do now (§ 7.3); a layer whose licence is unclear
  is added by the operator, as in [getting the data](data.md).
- **3D buildings.** The states' official 3D building models in level of detail 2 (LoD2, CityGML, roof shapes) – open
  in 15 of 16 states, Saarland only as INSPIRE (research 2026-12-11: [sources](sources.md)). They also carry addresses and the municipality key
  in Bayern (a sample tile of 2026-12-11: 907 of 2,044 buildings with an address, as complete as OpenStreetMap there),
  so the same files can feed the geocoder and the map. Two steps of drawing: extruded footprints (outline and height)
  first, roof shapes later.
- **Its own map engine.** An SDK with its own rendering, an alternative to MapLibre, was in scope from the start; it
  is where 3D buildings and many layers are drawn efficiently – level of detail per zoom, tiles prepared for the GPU.
  Until it exists, MapLibre draws.
- **Built in CI, served small.** Converting CityGML and the other sources into tiles needs far more memory and disk
  than serving them; as with index files (§ 9), CI builds and the operator's VM serves. Sizes for Germany (about 50
  million buildings, estimated) and the tile format: OPEN.
- **Not for now:** editing data, routing, a hosted service for everyone.

