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
| The map's JNI functions on Android: `windowFromSurface`, `releaseWindow` of `org.birdokulo.sdk.BirdokuloNative` (since 0.2.4) | [map](map.md#android-without-the-flutter-package); versioned with the C ABI |
| The map's WASM module: the exports of `birdokulo_map_wasm.js` (release assets, also in `@birdokulo/sdk`) | `birdokulo_map_wasm.d.ts`, with the same ABI version ([map](map.md#using-the-wasm-module-directly)) |
| The release's asset names (`SHA256SUMS`, native libraries, XCFramework, WASM module, programs, licences) | [map](map.md), [getting the data](data.md), "Verifying release files" below |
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

From 1.0 on: [semantic versioning](https://semver.org/) for everything listed above.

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
- **Map tiles:** the 2D base map of Germany by hand (workflow *Map data*, started by a maintainer), as a draft
  release `map-YYYY-MM` that a maintainer publishes ([map](map.md#ready-made-tile-sets)) – **not run for now**: the
  project publishes no tile sets until the licence question is settled (decided 2026-12-13).
- **Security fixes:** at once, as a patch release. Before 1.0 only the latest release gets them
  ([security policy](https://github.com/birdokulo/.github/blob/main/SECURITY.md)).
