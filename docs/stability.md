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
| The geo file (`.birdogeo`, since 0.4) and the GeoJSON of `--objects` | [spec § 7.4](spec.md#74-the-geo-file), [§ 7.5](spec.md#75-objects-of-ones-own) |
| The map's C ABI | `crates/birdokulo-map-ffi/include/birdokulo_map.h`, with its ABI version ([map](map.md)) |
| The map's JNI functions on Android: `windowFromSurface`, `releaseWindow` of `org.birdokulo.sdk.BirdokuloNative` (since 0.2.4) | [map](map.md#android-without-the-flutter-package); versioned with the C ABI |
| The map's WASM module: the exports of `birdokulo_map_wasm.js` (release assets, also in `@birdokulo/sdk`) | `birdokulo_map_wasm.d.ts`, with the same ABI version ([map](map.md#using-the-wasm-module-directly)) |
| The release's asset names (`SHA256SUMS`, native libraries, XCFramework, WASM module, programs, licences) | [map](map.md), [getting the data](data.md), "Verifying release files" below |
| The map's tile format (`.bmt`), archive (`.bmap`) and style (`birdokulo_style`) | [map](map.md) |
| The SDKs: `birdokulo_sdk` (Flutter), `@birdokulo/sdk` (npm) | their READMEs and types |

Everything else – the Rust crates' APIs below the command line and the HTTP API, the web app, the terminal
interface's keys – may change in any release.

## Rules before 1.0

- **A breaking change only in a minor release** (0.2 → 0.3), never in a patch release (0.2.0 → 0.2.1). Each is named
  in the [changelog](https://birdokulo.dev/changelog.html) with what to do.
- **No backward compatibility before 1.0:** a release may change the HTTP API, the C ABI, the SDKs and the file
  formats; what changed and what to do is in the changelog. Clients ignore fields they do not know; a field that may
  be empty is always there, `null` where empty.
- **File formats – only the current one:** a release reads the files it writes and refuses others with a message
  that names the version it reads; data is built again for it. 0.2.0: index layout 2; 0.2.1: index layout 3 (reverse
  geocoding and named places); tile format 8 (0.2.2: unchanged; `meta.json` gains `"layer"`).
- **C ABI:** `birdokulo_map_abi_version()` gives major and minor (0.2.0: 1.1, 0.2.1: 1.2, 0.2.2: 1.3, 0.2.3: 1.4, 0.2.6: 1.5, 0.3.1: 1.6). The major rises
  with every change that breaks a host built against an older header; adding a function raises the minor. A host checks it once
  at start – the Flutter package refuses a library with another major or an older minor.
- **JNI functions on Android** (since 0.2.4): part of the C ABI's version – a change to their class name or
  signatures raises its major, a new one its minor. Since 0.3.1 (1.6) the same as plain C functions
  (`birdokulo_map_android_window_from_surface`, `_release_window`), for hosts with a class name of their own.
- **WASM module:** a public interface of its own since 0.2.1, for hosts that load it without the TypeScript SDK. Its
  `abi_version()` returns the same number as the C ABI's (`major << 16 | minor`), and the same rules hold: the major
  rises when an export changes or goes, the minor when one is added – the module and the C ABI expose the engine 1:1,
  so they move together. Only what `birdokulo_map_wasm.d.ts` declares is public; wasm-bindgen's internals in the
  `.js` file (names starting with `__wbg`, `__wbindgen`) are not. The module and its `.js` file belong together –
  use both from the same release.
- **SDKs:** follow birdokulo's version; a breaking change in them only in a minor release, as above.
- **New visible behaviour of the map engine comes as an option first** (decided by the maintainer, 2026-12-18): until
  1.0, a change a host or its users would see in the map – how it draws, places or fades labels, handles gestures,
  moves the camera, lays out what a host added – is introduced as an option that is **off by default**, in any
  release; it becomes the default only in a **later minor release**, announced in "For hosts" of the release that
  adds the option and of the one that turns it on. A host that wants it early turns it on; one that does nothing sees
  no change within a minor release. Fixes of what was plainly wrong (a crash, a label drawn in the wrong place) are no
  new behaviour and come at once; they are named in "For hosts" all the same.
- **"For hosts" in every release:** each release's notes have a section "For hosts" – what an app embedding the map
  or a server operator sees change, even where no interface breaks: new options and their defaults, defaults that
  change, behaviour that differs, formats a host must rebuild data for, what to do. "Nothing changes for hosts." where
  nothing does ([changelog](https://birdokulo.dev/changelog.html), how sections are written).

From 1.0 on: [semantic versioning](https://semver.org/) for everything listed above.

## How long the file formats stay valid

Decided by the maintainer, 2026-12-18; the geo file 2026-12-23.

The formats of 0.3 are **tile format 8** (`.bmt`, `.bmap`; since 0.2.0) and **index layout 3** (`.birdokulo`; since
0.2.1). For them and their successors before 1.0:

- **Not before 2027-04-01:** tile format 8 and index layout 3 do not change before 2027-04-01 – at the earliest in the
  first minor release after that date.
- **The geo file** (`.birdogeo`, layout 1, new in 0.4) follows the same rules, the date included: it does not change
  before 2027-04-01 (decided by the maintainer, 2026-12-23).
- **Only in a minor release, announced one minor release ahead:** a new tile format or index layout comes only in a
  minor release (0.x.0), and "For hosts" of the minor release before it says that it will come and what it changes.
  So a host always has at least one minor release's time between the notice and the change.
- **Old tile formats stay servable:** `birdokulo-map-prep serve` serves every earlier tile format under
  `/v<format>/` (it reads only `version` from `meta.json`, [map](map.md#serving-several-formats)) – kept until 1.0
  at least. An operator keeps serving the previous format for **at least 6 months** after the release that changed
  it, for apps in stores that still ship the older engine; the project's own monthly tile sets (`map-YYYY-MM`) are
  built in the previous format too for those 6 months, with the last release that writes it.
- **Index files are rebuilt, not converted:** a server reads only its own layout (rule above), so a new layout means
  building the index again with the new release – the same commands, [building the data](build-data.md). The
  metadata beside each index (`<index>.meta.json`, 0.3.1) names the program and options that built it.
- **From 1.0:** a format change is a major release.

## The way to 1.0

**(rough plan, OPEN: maintainer)** – derived from the [spec](spec.md) (§ 1 order of work, § 11 open points) and the
open points of the [changelog](https://birdokulo.dev/changelog.html); no dates.

1. **Interfaces settled:** the HTTP API `/api/v1`, the command line, the C ABI and WASM exports, the SDKs, the tile
   format and the index layout reviewed once more and frozen – what 1.0 keeps under semantic versioning.
2. **Data the project publishes:** the licence question for index files decided (spec § 11, legal review OPEN), the
   workflows *Data* and *Map data* run and published regularly, their time and memory on hosted runners known.
3. **Platforms tested where they run:** Windows (reads at positions, renaming over an open file, the SwapChainPanel
   host), Android hosts, real devices with 4 and 8 GB – each OPEN today.
4. **Germany complete:** the open states' house coordinates read and fetched, the paid or account-bound ones
   (Bayern, Brandenburg, Schleswig-Holstein) documented end to end; the quality targets of spec § 9 met.
5. **Then 1.0**, with semantic versioning for everything under "What is public".

## Verifying release files

Every release asset is listed in `SHA256SUMS` (`sha256sum -c SHA256SUMS --ignore-missing`) and has a build
provenance attestation: signed by GitHub Actions with the release run's identity (Sigstore; no long-lived key
exists), it says which workflow built the file from which commit. With the GitHub CLI:

```sh
gh attestation verify birdokulo-0.2.1-x86_64-unknown-linux-musl.tar.gz --repo birdokulo/birdokulo
gh attestation verify oci://ghcr.io/birdokulo/birdokulo:0.2.1 --repo birdokulo/birdokulo
```

Since 0.2.1 (written in `release.yml`; the GitHub API lists an attestation for the 0.2.5 archives, checked
2026-12-16); 0.2.0 and earlier have
`SHA256SUMS` only. The npm package has npm's own provenance; crates.io and pub.dev have none of this kind.

## Releases

- **Software:** when something is ready – no fixed rhythm. Every crate, both SDKs and the ready-to-run binaries
  share one version.
- **Data:** index files by hand (workflow *Data*, started by a maintainer), as a draft release that a maintainer
  publishes ([getting the data](data.md)) – **not run for now**: no index files are published until it is settled
  which sources a release may pass on (OPEN; decided 2026-12-13).
- **Map tiles:** the 2D base map of Germany and its 3D add-on every month (workflow *Map data*, on the 4th, since
  0.3.1; also by hand), as a **draft** release `map-YYYY-MM` that a maintainer reads and publishes
  ([map](map.md#ready-made-tile-sets)). The tiles hold OpenStreetMap data (and the BKG's terrain in the add-on): a
  published set is under the ODbL 1.0 ([building the data](build-data.md#published-tile-sets)). First run: OPEN.
- **Test data:** a small set of Berlin (2D base map and index), `testdata-berlin-YYYY-MM`, for tests only – a fixed
  snapshot, not updated on a schedule ([building the data](build-data.md#test-data-berlin)).
- **Security fixes:** at once, as a patch release. Before 1.0 only the latest release gets them
  ([security policy](https://github.com/birdokulo/.github/blob/main/SECURITY.md)).
