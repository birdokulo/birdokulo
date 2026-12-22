// SPDX-License-Identifier: MIT
// The birdokulo SDK for the web: the geocoder's client (geocoder.ts) and the map engine – the Rust core (WASM, WebGPU
// with WebGL 2 as fallback) and a framework-free map class around it. Build the core first: `pnpm wasm`.
export { BirdokuloMap, type CameraTarget, type MapOptions, type MapState, type MemoryReport } from "./map.js";
export {
  type FeatureId,
  type Hit as LayerHit,
  type LayerColor,
  type LayerKind,
  type LayerSize,
  type LayerStyle,
  type RasterSource,
  rgba,
  type Shape,
} from "./layers.js";
export { MapError, type MapErrorKind, type Source } from "./errors.js";
export { archiveSource, serverSource, type TileMeta, type TileSource } from "./sources.js";
export {
  type Data,
  type Areas,
  type BatchAnswer,
  type BatchItem,
  type BatchOptions,
  type Fields,
  Geocoder,
  GeocoderError,
  type GeocoderOptions,
  type Hit,
  type LocateOptions,
  type LocatePart,
  type Located,
  type Quality,
  type ReverseOptions,
  type SearchOptions,
  type TextSearchOptions,
} from "./geocoder.js";
