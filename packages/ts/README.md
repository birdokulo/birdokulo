# @birdokulo/sdk

The birdokulo SDK for the web. For now it is the map (a client for the birdokulo API follows): the Rust core as WebAssembly (WebGPU, with WebGL 2 where there is none) and
`BirdokuloMap`, a framework-free class that puts a map into an element, fetches tiles from a tile server or one archive
(`.bmap`, HTTP range requests) and handles mouse, wheel and touch.

```ts
import { BirdokuloMap } from "@birdokulo/sdk";

const map = await BirdokuloMap.create(document.getElementById("map")!, { archive: "/de.bmap", view: { lon: 13.4, lat: 52.52, zoom: 15 } });
map.setTheme("korvo");
```

Status: prototype, not published (`private`). Build the core first: `pnpm wasm` (needs `wasm-bindgen-cli` 0.2.130).
MIT. Design, tile format and themes: [docs/map.md](../../docs/map.md). An example with SolidJS, search and a theme menu
is in [examples/solid](examples/solid/).
