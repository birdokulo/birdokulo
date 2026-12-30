---
title: Roadmap
nav_order: 10
---

# Roadmap

What is planned towards open official geodata for Europe – the aim itself is in the
[whitepaper](https://github.com/birdokulo/whitepaper). Nothing here has a date, and nothing here is built unless it says so.
What the geocoder and the map still lack is in the [specification, § 11](spec.md#11-open); what changed, in the
[changelog](https://birdokulo.dev/changelog.html).

## Where it stands

birdokulo reads the official house coordinates of the German states that publish them openly, together with OpenStreetMap
([Sources](sources.md)). The official data of other countries is researched, not read: each
needs a source module of its own.

## What is planned as software

1. **Converters** from each national format to the [common profile](design.md) – the source modules birdokulo needs anyway,
   beginning with the countries that already offer one open file.
2. **A check** of a published dataset as a developer meets it: reachable without an account, bulk download, licence stated,
   checksums, number of addresses with coordinates, distance to OpenStreetMap. It is the survey in
   [Sources](sources.md#official-addresses-in-europe) as a tool, for publishers to run on their own data.
3. **A European demonstration** from the open national files only, with figures per country, published once the licences of the
   combination are clear ([what is known about them](sources.md#publishing-index-files-the-licences-and-the-odbl)).
4. **Feedback to the publishers:** addresses where the official data and OpenStreetMap disagree by far, collected and
   reported back.

## What is planned beyond software

1. **Show it:** the profile, the converters and the check as free software, and a yearly report "How open are Europe's
   addresses?".
2. **Talk to those who decide:** the national mapping and cadastral agencies and their association EuroGeographics; the
   Commission, which receives the Member States' reports on the high-value datasets, and the Joint Research Centre
   (**OPEN:** the right units and contacts); in Germany the AdV and the BKG.
3. **Start with willing countries** – those that already publish one open file, such as Austria, Czechia, France, the
   Netherlands or Switzerland – and extend in rings: German-speaking countries, Germany's neighbours, the Union, the rest of
   Europe.
4. **Fund it as public-interest infrastructure,** not as a contract per authority. **OPEN:** which programmes fit (for example
   NLnet / NGI Zero, the Sovereign Tech Agency) and their current calls.

Not planned: a central European database, taking over national systems, or replacing INSPIRE.
