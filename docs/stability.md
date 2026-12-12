---
title: Stability
nav_order: 9
---

# Stability and releases

birdokulo is before 1.0: still changing, but not by surprise. This page says what others may build on, how it may
change, and when releases come.

## What is public

| Interface | Where it is described |
|---|---|
| HTTP API under `/api/v1` | [`api/openapi.json`](https://github.com/birdokulo/birdokulo/blob/main/api/openapi.json), [API](api.md) |
| The command line: commands and options | `birdokulo --help` |
| The index file (`.birdokulo`) and the intermediate format | [spec § 7.2](spec.md#72-build) |
| The map's C ABI | `crates/birdokulo-map-ffi/include/birdokulo_map.h`, with its ABI version ([map](map.md)) |
| The map's tile format (`.bmt`), archive (`.bmap`) and style (`birdokulo_style`) | [map](map.md) |
| The SDKs: `birdokulo_sdk` (Flutter), `@birdokulo/sdk` (npm) | their READMEs and types |

Everything else – the Rust crates' APIs below the command line and the HTTP API, the web app, the terminal
interface's keys – may change in any release.

## Rules before 1.0

- **A breaking change only in a minor release** (0.2 → 0.3), never in a patch release (0.2.0 → 0.2.1). Each is named
  in the [changelog](changelog.md) with what to do.
- **HTTP `/api/v1`:** fields and parameters are added, never removed, renamed or given another meaning within `v1`;
  clients ignore fields they do not know. A field that may be empty is always there, `null` where empty. What would
  break `v1` comes as `/api/v2`, with `v1` kept for at least one more minor release.
- **File formats – the current one and the one before (N-1):** a release reads files of its own layout and of the
  layout before it, so data built for the last release keeps working while the new one is built. The index file:
  0.2 writes layout 2 and reads 1 and 2. The map's tiles: 0.2 reads format 8, as 0.1 did; from the next format
  on, the engine reads it and 8 ([map](map.md)). An older file is refused with a message that names the
  versions read.
- **C ABI:** `birdokulo_map_abi_version()` gives major and minor (0.2: 1.1). The major rises with every change that
  breaks a host built against an older header; adding a function raises the minor. A host checks it once at start –
  the Flutter package refuses a library with another major or an older minor.
- **SDKs:** follow birdokulo's version; a breaking change in them only in a minor release, as above.

From 1.0 on: [semantic versioning](https://semver.org/) for everything listed above.

## Releases

- **Software:** when something is ready – no fixed rhythm. Every crate, both SDKs and the ready-to-run binaries
  share one version.
- **Data:** index files once a month (workflow *Data*, the 2nd of each month), as a draft release that a maintainer
  publishes ([getting the data](data.md)); which sources a release may pass on: OPEN.
- **Security fixes:** at once, as a patch release. Before 1.0 only the latest release gets them
  ([security policy](https://github.com/birdokulo/.github/blob/main/SECURITY.md)).
