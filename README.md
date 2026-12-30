# birdokulo

**Free, self-hosted geocoding – official address data and OpenStreetMap, in Rust.** A [falkOSS](https://falkoss.org) project.

birdokulo finds addresses – on your own server, from data you load yourself: the states' official house coordinates
and OpenStreetMap, as separate layers. House numbers are a type of their own (blocks like `7-9`, lists like
`72 & 74`), German spellings are understood. For anyone who needs geocoding without sending every address to a third
party: administrations, companies, apps, and people who run their own services. It is early, and covers
Germany so far; the design is in the [specification](docs/spec.md) (draft).
The documentation is at [birdokulo.dev](https://birdokulo.dev/). Why birdokulo exists and what it wants to become is in the
[whitepaper](https://github.com/birdokulo/whitepaper).

## Install

```sh
cargo install birdokulo            # the geocoder: command line, terminal interface, API and web app (alias: birdo)
cargo install birdokulo-map-prep   # the map's tiles: prepare, pack, serve
```

Ready-to-run programs for macOS (Apple Silicon), Windows (x64) and Linux (x64, arm64; static) are attached to every
[release](https://github.com/birdokulo/birdokulo/releases) – with `SHA256SUMS` – and `cargo binstall birdokulo`
fetches them for you. For apps: `flutter pub add birdokulo_sdk` and `npm install @birdokulo/sdk` – the geocoder's
client and the map.

Rust 1.99 or later. Then load data and serve it. **The project publishes no index files for now:** you download the
sources and build the index file (and the map) yourself – [building the data](docs/build-data.md) takes you from
nothing to Germany or a single state, with the exact sources, commands, time and memory:

```sh
birdokulo build --hk adressen-be.txt --osm brandenburg-latest.osm.pbf --out bb-be.csv
birdokulo index --data bb-be.csv --out bb-be.birdokulo
birdokulo serve --data bb-be.birdokulo       # the API and the web app on http://127.0.0.1:18095
birdokulo tui --data bb-be.birdokulo         # or search in the terminal (--map tiles.bmap: with a map)
```

| Path | What |
|---|---|
| [crates/](crates/) | the Rust core: `birdokulo-core` (the domain), `-store`, `-service` (the one layer every interface uses), `-api` (HTTP/JSON), `-tui` (terminal), `birdokulo` (the command line) |
| [crates/](crates/) `birdokulo-map*` | the map engine: tile format, preparation and tile server, the wgpu renderer, its C ABI and WebAssembly binding – [docs/map.md](docs/map.md) |
| [packages/](packages/) | the SDKs for apps – the geocoder's client and the map: the Flutter package `birdokulo_sdk` and the TypeScript SDK `@birdokulo/sdk`, each with its example |
| [web/](web/) | the web app – Svelte and TypeScript, embedded into the binary |
| [api/](api/) | the API description in OpenAPI, generated from the code |
| [docs/](docs/) | the documentation site – Jekyll, published by GitHub Actions |

The brand kit lives in its own repository, [birdokulo/brand](https://github.com/birdokulo/brand).

## From the source

```sh
(cd web && pnpm install && pnpm build)   # the web app the binary embeds
cargo run -p birdokulo -- search "Musterstraße 7-9 Musterstadt" --data tests/fixtures/musterstadt.csv
cargo run -p birdokulo -- tui --data tests/fixtures/musterstadt.csv     # search as you type
cargo run -p birdokulo -- serve --data tests/fixtures/musterstadt.csv   # the API and the web app on http://127.0.0.1:18095
```

With real data – the sources and their licences are in [the specification](docs/spec.md#71-sources):

```sh
cargo run --release -p birdokulo -- build --hk adressen-be.txt --osm brandenburg-latest.osm.pbf --out bb-be.csv
cargo run --release -p birdokulo -- index --data bb-be.csv --out bb-be.birdokulo
cargo run --release -p birdokulo -- serve --data bb-be.birdokulo
scripts/compare.py tests/corpus/bb-be.txt --check   # the expected answers
scripts/compare.py tests/corpus/bb-be.txt           # against Photon and Nominatim, once a second
```

## The map

birdokulo draws its own map: vector tiles prepared from OpenStreetMap, the states' 3D buildings (LoD2) and an
elevation model, drawn on the client's GPU – natively through Flutter and in the browser through WebAssembly, with no
third-party tile server. A prototype; how to prepare the tiles and run the examples, the tile format, the themes and
the measurements: [docs/map.md](docs/map.md); building a map of Germany step by step (ready-made tile sets: monthly
drafts since 0.3.1, first run OPEN): [docs/build-data.md](docs/build-data.md).

```sh
cargo run --release -p birdokulo-map-prep -- build --input germany-latest.osm.pbf --out de && \
  cargo run --release -p birdokulo-map-prep -- pack --dir de --out de.bmap
cargo run --release -p birdokulo-map-prep -- serve --archive de.bmap --port 18098   # then an example, docs/map.md
```

## The name

```
birdo  (Esperanto: bird)
okulo  (Esperanto: eye)
birdokulo – a bird's eye
```

*birdokulo* is Esperanto: *birdo* (bird) and *okulo* (eye) – a bird's eye, the view from above that sees every street and every house. Say *bir-do-KU-lo*. On the command line it is `birdokulo`, with `birdo` – Esperanto for bird – as a short alias.

## Principles

- **Everything included** – one edition, every feature free; no paid tiers, licence keys or unlocks.
- **No telemetry** – only connections that are technically needed or that users start themselves.
- **In the open** – issues, plans, reviews and decisions happen in public.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). Every commit is signed off under the
[Developer Certificate of Origin](https://developercertificate.org) (`git commit -s`); there is no CLA.

## Licence

[AGPL-3.0-or-later](LICENSES/AGPL-3.0-or-later.txt), an SPDX header in every source file ([REUSE](https://reuse.software)).
What other apps embed is [MIT](LICENSES/MIT.txt): the map (`birdokulo-map`, `-map-format`, `-map-ffi`, `-map-wasm`)
and the SDKs (`packages/flutter`, `packages/ts`; their examples stay AGPL) – with one part of
`birdokulo-map-format` that follows earcut, under [ISC](LICENSES/ISC.txt) –, and
the API's description (`api/openapi.json`). The documentation's text (`docs/`) is [CC BY 4.0](LICENSES/CC-BY-4.0.txt). The
copies of the brand's artwork are under [CC BY-ND 4.0](LICENSES/CC-BY-ND-4.0.txt); the brand (name, logo, marks)
itself is not covered by any licence.

© 2026 falkOSS – Falcon Lake Open Source Software gUG (haftungsbeschränkt) i. G. and the birdokulo contributors
