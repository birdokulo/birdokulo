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
- **No backward compatibility before 1.0:** a release may change the HTTP API, the C ABI, the SDKs and the file
  formats; what changed and what to do is in the changelog. Clients ignore fields they do not know; a field that may
  be empty is always there, `null` where empty.
- **File formats – only the current one:** a release reads the files it writes and refuses others with a message
  that names the version it reads; data is built again for it. 0.2.0: index layout 2; 0.2.1: index layout 3 (reverse
  geocoding and named places); tile format 8.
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
