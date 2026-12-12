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

Every result carries `attribution`: what the licences of its sources ask a client to show with it – for
example `© OpenStreetMap contributors, ODbL 1.0`. Show it wherever the result is shown.
