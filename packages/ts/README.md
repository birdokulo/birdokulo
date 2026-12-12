# @birdokulo/sdk

The birdokulo SDK for the web: `Geocoder`, the client of a birdokulo geocoder (`birdokulo serve`), and the map.

```ts
import { Geocoder } from "@birdokulo/sdk";

const geocoder = new Geocoder("https://geo.example.org");
const [hit] = await geocoder.search("Bismarckstraße 27, 50672 Köln", { limit: 5 });
console.log(hit.label, hit.lat, hit.lon, hit.quality); // quality: exact, block, interpolated, street, place …
```

Results come best first, typed from the API's description; a refused or failed request throws `GeocoderError` with
the HTTP status and the server's message. Show each hit's `attribution` – the sources' licences ask for it.

The map: the Rust core as WebAssembly (WebGPU, with WebGL 2 where there is none) and
`BirdokuloMap`, a framework-free class that puts a map into an element, fetches tiles from a tile server or one archive
(`.bmap`, HTTP range requests) and handles mouse, wheel and touch.

```ts
import { BirdokuloMap } from "@birdokulo/sdk";

const map = await BirdokuloMap.create(document.getElementById("map")!, { archive: "/de.bmap", view: { lon: 13.4, lat: 52.52, zoom: 15 } });
map.setTheme("korvo");
```

Install: `npm install @birdokulo/sdk` (or pnpm, yarn). The package ships the WASM core beside its JavaScript; bundlers
such as Vite pick it up as an asset. Early (0.x): the API may still change.

From the source: `pnpm wasm` builds the core (needs `wasm-bindgen-cli` 0.2.130), `pnpm build` the package (`dist/`).
MIT. Design, tile format and themes: [docs/map.md](../../docs/map.md). An example with SolidJS, search and a theme menu
is in [examples/solid](examples/solid/).
