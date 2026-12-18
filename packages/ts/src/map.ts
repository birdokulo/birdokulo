// SPDX-License-Identifier: MIT
// The map, framework-free: the Rust engine (WASM) draws into a canvas inside the host element; this class fetches the
// tiles it asks for, turns pointer, wheel and pinch input into pan, zoom, rotation and tilt, and draws a frame only when
// something changed. Everything the map does is the engine's; this is the glue to the browser.
//
// Input: drag to pan; wheel or pinch to zoom; right-drag or Ctrl-drag to turn (sideways) and tilt (up and down); two
// fingers turn by twisting and tilt by moving up or down together; double click zooms in (with Shift out). In 2D
// (`set2d`) turning and tilting are left out.
//
// Events (the class is an EventTarget): `viewchange` after a frame that shows another view (project your own things
// again), `error` (a CustomEvent whose `detail` is a MapError) when the map cannot draw any more.
import init, { abi_version, WebContext, WebMap } from "./pkg/birdokulo_map_wasm.js";
import { MapError, type Source } from "./errors.js";
import { archiveSource, serverSource, type TileSource } from "./sources.js";
import {
  type FeatureId,
  type Hit,
  ids,
  imageRgba,
  type LayerColor,
  type LayerKind,
  layerKinds,
  type LayerStyle,
  type RasterSource,
  rasterTile,
  rgba,
  type Shape,
  shapes,
} from "./layers.js";

export interface MapOptions {
  /** A tile server: `meta.json` and `z/x/y.bmt` below this URL (default `/tiles`). Not used with `archive`. */
  tiles?: string;
  /** One tile archive (`.bmap`) read with HTTP range requests, instead of a tile server. */
  archive?: string;
  /** WebGL 2 even where the browser has WebGPU. */
  forceWebgl?: boolean;
  /** The first view; without it, the whole tile set. */
  view?: { lon: number; lat: number; zoom?: number };
  /** Tilt and turn of the first view, in degrees. */
  pitch?: number;
  bearing?: number;
  /**
   * Label layers: bits 1 places, 2 street names, 4 water names, 8 stations and points of interest, 16 house numbers,
   * 32 stations alone (a station shows where 8 or 32 is set; since 0.3.1). Default 63, all.
   */
  labels?: number;
  /** Terrain exaggeration: 0 flat, 1 true heights (the default). */
  terrain?: number;
  /** A flat map from the start: footprints, flat terrain, north up, no turning or tilting. */
  twoD?: boolean;
  /** The zoom levels allowed, `[min, max]` (within 0 to 22; default 2 to 19). */
  zoomRange?: [number, number];
  /** Called after every drawn frame, with what a page may want to show. */
  onChange?: (state: MapState) => void;
  /** Called after a frame that shows another view (the same as the `viewchange` event). */
  onViewChange?: (revision: number) => void;
  /** Called once when the map cannot draw any more – its GPU device was lost (the same as the `error` event). */
  onError?: (error: MapError) => void;
  /**
   * Share one GPU device with the page's other maps made with this option (less time and memory per map; see
   * docs/map.md, "Several maps on one device"): one WebGPU device, or – where the browser has no WebGPU, or with
   * `forceWebgl` – one WebGL 2 context whose maps draw into a hidden canvas and copy their frames into their own
   * (0.2.3; browsers keep only about 16 WebGL contexts alive). After the shared context is lost (`error` event, kind
   * `device-lost`), maps made from then on get a new one.
   */
  shareDevice?: boolean;
  /** Let the map glide on after a drag is released (the engine's `fling`). Off by default. */
  inertia?: boolean;
  /** Leave out labels hidden behind buildings and hills (default `true`). */
  labelOcclusion?: boolean;
  /** Milliseconds labels take to fade in and out (default 200; 0: at once). Since 0.2.6 (C ABI 1.5). */
  labelFade?: number;
}

/** Where an animated move ends; what is left out stays as it is. */
export interface CameraTarget {
  lon?: number;
  lat?: number;
  zoom?: number;
  pitch?: number;
  bearing?: number;
}

/** What the map holds (bytes are estimates from buffer sizes). */
export interface MemoryReport {
  tilesLoaded: number;
  tilesEmpty: number;
  tilesInFlight: number;
  tileBytes: number;
  fixedBytes: number;
  limits: { cacheTiles: number; cacheBytes: number; maxTiles: number };
}

export interface MapState {
  /** The graphics backend, e.g. `BrowserWebGpu` or the WebGL 2 adapter. */
  backend: string;
  /** One line of measurements: frame time, tiles, draws, triangles, labels, zoom, pitch, bearing. */
  stats: string;
  zoom: number;
  pitch: number;
  bearing: number;
  /** Buildings as flat footprints on flat terrain (2D) instead of bodies on the terrain (3D). */
  footprints: boolean;
  /** What the drawn map needs named: data sources and their licences. */
  attribution: string;
}

let ready: Promise<unknown> | undefined;
/** Loads the engine (WASM) once per page. */
const load = () => (ready ??= init());
const shared: { gpu?: Promise<WebContext | undefined>; gl?: Promise<WebContext | undefined> } = {};
/** A context of the page, made again after it was lost. */
async function reuse(kind: "gpu" | "gl", make: () => Promise<WebContext>): Promise<WebContext | undefined> {
  let context = await shared[kind];
  if (context && context.error() !== undefined) {
    context.free();
    shared[kind] = undefined;
  }
  shared[kind] ??= make().catch(() => undefined);
  context = await shared[kind];
  return context;
}
/**
 * The page's shared device: WebGPU unless `webgl`, else (or where there is no WebGPU) one WebGL 2 context; undefined
 * where neither works.
 */
const sharedContext = async (webgl: boolean): Promise<WebContext | undefined> =>
  (!webgl ? await reuse("gpu", () => WebContext.create()) : undefined) ?? reuse("gl", () => WebContext.create_webgl());

/**
 * A map in an element. Creating it throws a {@link MapError} when the GPU cannot draw it: with `permanent` set (no
 * adapter, limits too small, no device) a page should show something else instead – docs/map.md, "When the GPU
 * cannot draw".
 */
export class BirdokuloMap extends EventTarget {
  readonly #host: HTMLElement;
  readonly #canvas: HTMLCanvasElement;
  readonly #map: WebMap;
  readonly #source: TileSource;
  readonly #version: number;
  /** 3D add-ons laid over the base (0.2.2): their tile sources by the engine's id. */
  readonly #addons = new Map<number, TileSource>();
  readonly #onChange?: (state: MapState) => void;
  readonly #onViewChange?: (revision: number) => void;
  readonly #onError?: (error: MapError) => void;
  #revision = -1;
  #failed = false;
  readonly #observer: ResizeObserver;
  readonly #frameTimes: number[] = [];
  #frameRequested = false;
  #idleWaiters: (() => void)[] = [];
  #attribution = "";
  #destroyed = false;
  readonly #pointers = new Map<number, { x: number; y: number }>();
  #pinch = 0;
  #twist: number | undefined;
  #turning = false;
  readonly #listeners: [string, EventListener][] = [];
  /** Ends the watch on the WebGL 2 canvas (its own or the shared context's hidden one). */
  readonly #unwatch = new AbortController();
  readonly #inertia: boolean;
  /** Recent pointer positions of a one-finger drag (time in ms, CSS pixels), for the velocity at release. */
  #trail: { t: number; x: number; y: number }[] = [];

  private constructor(host: HTMLElement, canvas: HTMLCanvasElement, map: WebMap, source: TileSource, version: number,
    options: MapOptions) {
    super();
    this.#host = host;
    this.#canvas = canvas;
    this.#map = map;
    this.#source = source;
    this.#version = version;
    this.#onChange = options.onChange;
    this.#onViewChange = options.onViewChange;
    this.#onError = options.onError;
    this.#inertia = options.inertia ?? false;
    this.#observer = new ResizeObserver(() => this.#resize());
    this.#observer.observe(host);
    this.#listen();
  }

  /**
   * Puts a map into `host` (which should have a size of its own). Throws a {@link MapError} if the GPU cannot draw it
   * (other errors – the tile set's `meta.json` not found, say – as they are).
   */
  static async create(host: HTMLElement, options: MapOptions = {}): Promise<BirdokuloMap> {
    await load();
    const source = options.archive ? archiveSource(options.archive) : serverSource(options.tiles ?? "/tiles");
    const meta = await source.meta();
    const canvas = document.createElement("canvas");
    canvas.style.display = "block";
    canvas.style.width = "100%";
    canvas.style.height = "100%";
    host.append(canvas);
    const ratio = window.devicePixelRatio || 1;
    canvas.width = Math.max(1, Math.round(host.clientWidth * ratio));
    canvas.height = Math.max(1, Math.round(host.clientHeight * ratio));
    let map: WebMap;
    let context: WebContext | undefined;
    try {
      context = options.shareDevice ? await sharedContext(options.forceWebgl ?? false) : undefined;
      map = context
        ? WebMap.create_in(context, canvas, ratio, meta.maxzoom ?? 14)
        : await WebMap.create(canvas, ratio, meta.maxzoom ?? 14, options.forceWebgl ?? false);
    } catch (e) {
      canvas.remove();
      throw MapError.from(e);
    }
    // The engine reads meta.json itself: bounds, the data's date, its sources.
    map.set_meta(JSON.stringify(meta));
    if (options.zoomRange) map.set_zoom_range(options.zoomRange[0], options.zoomRange[1]);
    if (options.view) map.set_view(options.view.lon, options.view.lat, options.view.zoom ?? 15);
    map.set_orientation(options.pitch ?? 0, options.bearing ?? 0);
    if (options.labels !== undefined) map.set_label_mask(options.labels);
    if (options.terrain !== undefined) map.set_terrain(options.terrain);
    if (options.twoD) map.set_2d(true);
    if (options.labelOcclusion === false) map.set_label_occlusion(false);
    if (options.labelFade !== undefined) map.set_label_fade(options.labelFade);
    const m = new BirdokuloMap(host, canvas, map, source, meta.version ?? 0, options);
    // A lost WebGL 2 context shows in the next frame: draw one at once, so an idle map tells the page too.
    (context?.canvas() ?? canvas).addEventListener("webglcontextlost", () => m.redraw(),
      { signal: m.#unwatch.signal });
    m.redraw();
    return m;
  }

  /** The built-in themes: ids and display names. */
  static themes(): { id: string; name: string }[] {
    const names = WebMap.theme_names();
    return WebMap.theme_ids().map((id, i) => ({ id, name: names[i] }));
  }

  /** Moves to a place and marks it (a search hit, say). */
  showPlace(lon: number, lat: number, zoom: number): void {
    this.#map.set_view(lon, lat, zoom);
    this.#map.set_marker(lon, lat);
    this.redraw();
  }

  /** Moves the view; with `duration` (ms; negative: from the distance) animated – eased, or along a fly-to arc. */
  setView(lon: number, lat: number, zoom: number, duration?: number): void {
    if (duration === undefined) this.#map.set_view(lon, lat, zoom);
    else {
      const [, , , pitch, bearing] = this.#map.view();
      this.#map.ease_to(lon, lat, zoom, pitch, bearing, duration);
    }
    this.redraw();
  }

  /**
   * Moves the camera to `target` in `duration` ms (default: from the distance): eased, or along a fly-to arc for long
   * moves. Any direct move (a drag, `setView` without duration …) cancels it.
   */
  easeTo(target: CameraTarget, duration = -1): void {
    const [lon, lat, zoom, pitch, bearing] = this.#map.view();
    this.#map.ease_to(target.lon ?? lon, target.lat ?? lat, target.zoom ?? zoom, target.pitch ?? pitch,
      target.bearing ?? bearing, duration);
    this.redraw();
  }

  /** Stops a running flight or glide. */
  cancelAnimation(): void {
    this.#map.cancel_animation();
  }

  /** True while a flight or glide runs or labels fade: frames are still due. */
  isAnimating(): boolean {
    return this.#map.is_animating();
  }

  /**
   * True while the camera moves by itself (a flight or glide); unlike `isAnimating` false while only labels fade –
   * the camera stands still. The host's own gestures are its to know. C ABI 1.6.
   */
  isMoving(): boolean {
    return this.#map.is_moving();
  }

  /** The C ABI version of the engine module (`major << 16 | minor`), as `birdokulo_map_abi_version()` natively. */
  static async abiVersion(): Promise<number> {
    await load();
    return abi_version();
  }

  /** Cache and drawing limits: tiles kept (0: 400), megabytes for loaded tiles (0: no limit), tiles drawn (0: 160). */
  setLimits(cacheTiles: number, cacheMegabytes = 0, maxTiles = 0): void {
    this.#map.set_limits(cacheTiles, cacheMegabytes, maxTiles);
    this.redraw();
  }

  memory(): MemoryReport {
    const m = this.#map.memory();
    return {
      tilesLoaded: m[0], tilesEmpty: m[1], tilesInFlight: m[2], tileBytes: m[3], fixedBytes: m[4],
      limits: { cacheTiles: m[5], cacheBytes: m[6], maxTiles: m[7] },
    };
  }

  /** Gives memory back: 1 the tiles not on screen, 2 every tile (fetched again when needed). Returns bytes freed. */
  trimMemory(level: 1 | 2): number {
    const freed = this.#map.trim_memory(level);
    this.redraw();
    return freed;
  }

  /** The current view as a PNG image (physical pixels). */
  async screenshot(): Promise<Blob> {
    const png = await this.#map.capture().png();
    return new Blob([png as Uint8Array<ArrayBuffer>], { type: "image/png" });
  }

  /** Leave out labels hidden behind buildings and hills (`true`, the default) or draw them anyway. */
  setLabelOcclusion(on: boolean): void {
    this.#map.set_label_occlusion(on);
    this.redraw();
  }

  /**
   * Labels fade in and out over `ms` milliseconds (0: at once; default 200; C ABI 1.5) – since 0.3.0 the labels of
   * layers (`setLabels`) and the marker too. A jump (`setView` without a duration, `fitBounds`, a resize) shows them
   * at once. Returns the duration in effect.
   */
  setLabelFade(ms: number): number {
    const d = this.#map.set_label_fade(ms);
    this.redraw();
    return d;
  }

  /** `[lon, lat, zoom, pitch, bearing]`. */
  view(): number[] {
    return Array.from(this.#map.view());
  }

  /**
   * Points `[lon, lat, lon, lat, …]` (degrees) to `[x, y, …]` in CSS pixels from the map's top left, at the ground's
   * height where the loaded tiles have terrain; NaN for a point behind the camera. As the last frame drew them:
   * project again on `viewchange`.
   */
  project(lonLat: ArrayLike<number>): Float64Array {
    return this.#map.project(Float64Array.from(lonLat));
  }

  /** Points `[x, y, …]` (CSS pixels) to the ground under them, `[lon, lat, …]`; NaN above the horizon. */
  unproject(xy: ArrayLike<number>): Float64Array {
    return this.#map.unproject(Float64Array.from(xy));
  }

  /** Grows with every change of the view (centre, zoom, pitch, bearing, size, the ground's height). */
  viewRevision(): number {
    return this.#map.view_revision();
  }

  /** Shows the box (degrees) as large as it fits, `padding` CSS pixels from the edges, at the current pitch and bearing; returns the zoom. */
  fitBounds(west: number, south: number, east: number, north: number, padding = 0, duration?: number): number {
    const zoom = duration === undefined
      ? this.#map.fit_bounds(west, south, east, north, padding)
      : this.#map.fit_bounds_animated(west, south, east, north, padding, duration);
    this.redraw();
    return zoom;
  }

  /** The zoom levels allowed (within 0 to 22; default 2 to 19); returns `[min, max]` in effect. */
  setZoomRange(min: number, max: number): [number, number] {
    const [a, b] = this.#map.set_zoom_range(min, max);
    this.redraw();
    return [a, b];
  }

  zoomRange(): [number, number] {
    const [a, b] = this.#map.zoom_range();
    return [a, b];
  }

  /** 2D: footprints, flat terrain, north up, no turning or tilting (the gestures are left out); `false`: free, 3D. */
  set2d(on: boolean): void {
    this.#map.set_2d(on);
    this.redraw();
  }

  is2d(): boolean {
    return this.#map.is_2d();
  }

  /**
   * The kind of adapter the map draws on, as the C ABI's `birdokulo_map_adapter_type` (1.4): 0 other or unknown,
   * 1 integrated GPU, 2 discrete GPU, 3 virtual GPU, 4 CPU – a software rasteriser, where a page may prefer the
   * server's raster tiles (`serve --raster`). Browsers may hide it: then 0.
   */
  adapterType(): number {
    return this.#map.adapterType();
  }

  /** The sources of what the last frame showed, OpenStreetMap first – show them with their licence and link. */
  sources(): Source[] {
    return this.#map.sources() as Source[];
  }

  /** When the tile set's data was taken (ISO 8601), if its `meta.json` says. */
  dataDate(): string | undefined {
    return this.#map.data_date();
  }

  /** The sources the tile set's `meta.json` names. */
  metaSources(): Source[] {
    return this.#map.meta_sources() as Source[];
  }

  /** Tilt (0 looks straight down) and turn (0 is north up), in degrees. */
  setOrientation(pitch: number, bearing: number): void {
    this.#map.set_orientation(pitch, bearing);
    this.redraw();
  }

  /** 2D (footprints on flat terrain) or 3D; returns what is set now. */
  setFootprints(on: boolean): boolean {
    this.#map.set_footprints(on);
    this.redraw();
    return this.#map.footprints();
  }

  footprints(): boolean {
    return this.#map.footprints();
  }

  /** Switches to a built-in theme or a style added with `addStyle`, by id. */
  setTheme(id: string): void {
    this.#map.set_theme(id);
    this.redraw();
  }

  /** Loads a style of one's own (JSON; `extends` may name a style added before); throws why it is invalid. */
  loadTheme(json: string): void {
    this.#map.load_theme(json);
    this.redraw();
  }

  /** Adds a style of one's own (with an `id`) for later styles to extend and `setTheme` to find; returns its id. */
  addStyle(json: string): string {
    return this.#map.add_style(json);
  }

  /**
   * Light or dark appearance (`matchMedia("(prefers-color-scheme: dark)")`, say): switches to that member of the
   * current theme's pair. Returns whether the theme changed.
   */
  setAppearance(dark: boolean): boolean {
    const changed = this.#map.set_appearance(dark);
    if (changed) this.redraw();
    return changed;
  }

  /** The current theme: `[id, name, background, "dark" | "light", pair's light id, pair's dark id]`. */
  theme(): string[] {
    return Array.from(this.#map.theme());
  }

  // Host layers (docs/map.md, "Host layers"): the host's points, lines, polygons and raster tiles. Coordinates are
  // `[lon, lat, …]` in degrees; ids numbers or bigints; tokens pick colours and symbols per feature.

  readonly #rasters = new Map<number, RasterSource>();

  /** A new layer of points, lines or polygons; returns its id. Raster layers: `addRasterLayer`. */
  addLayer(kind: Exclude<LayerKind, "raster">, style?: LayerStyle): number {
    const layer = this.#map.layer_add(layerKinds.indexOf(kind));
    if (style) this.#map.layer_set_style(layer, JSON.stringify(style));
    return layer;
  }

  /**
   * A layer of XYZ tiles the page fetches (a URL template or a function giving an image); levels `minLevel` to
   * `maxLevel`, stretched above it. Images may come from other origins only with CORS.
   */
  addRasterLayer(source: RasterSource, options: { minLevel?: number; maxLevel?: number; style?: LayerStyle } = {}): number {
    const layer = this.#map.raster_add(options.minLevel ?? 0, options.maxLevel ?? 19);
    this.#rasters.set(layer, source);
    if (options.style) this.#map.layer_set_style(layer, JSON.stringify(options.style));
    this.redraw();
    return layer;
  }

  removeLayer(layer: number): boolean {
    this.#rasters.delete(layer);
    const removed = this.#map.layer_remove(layer);
    this.redraw();
    return removed;
  }

  /** The layers' ids in drawing order (first drawn first). */
  layers(): number[] {
    return Array.from(this.#map.layer_ids());
  }

  /** Moves a layer to `position` in the drawing order (0: drawn first). */
  setLayerOrder(layer: number, position: number): boolean {
    const moved = this.#map.layer_set_order(layer, position);
    this.redraw();
    return moved;
  }

  /** How many features a layer holds. */
  layerSize(layer: number): number {
    return this.#map.layer_len(layer);
  }

  /** Sets points; features with these ids are replaced. Throws why the input does not fit. */
  setPoints(layer: number, idList: ArrayLike<FeatureId>, lonLat: ArrayLike<number>, tokens?: ArrayLike<number>): void {
    this.#map.layer_set_points(layer, ids(idList), Float64Array.from(lonLat), Uint32Array.from(tokens ?? []));
    this.redraw();
  }

  /** Sets lines: line `i` has the points `offsets[i]` to `offsets[i + 1]` (`n + 1` offsets from 0). */
  setLines(layer: number, idList: ArrayLike<FeatureId>, offsets: ArrayLike<number>, lonLat: ArrayLike<number>,
    tokens?: ArrayLike<number>): void {
    this.#map.layer_set_lines(layer, ids(idList), Uint32Array.from(offsets), Float64Array.from(lonLat),
      Uint32Array.from(tokens ?? []));
    this.redraw();
  }

  /**
   * Sets polygons: polygon `i` has the rings `polygonOffsets[i]` to `[i + 1]`, ring `r` the points `ringOffsets[r]`
   * to `[r + 1]`; the first ring is the outline, the others are holes.
   */
  setPolygons(layer: number, idList: ArrayLike<FeatureId>, polygonOffsets: ArrayLike<number>,
    ringOffsets: ArrayLike<number>, lonLat: ArrayLike<number>, tokens?: ArrayLike<number>): void {
    this.#map.layer_set_polygons(layer, ids(idList), Uint32Array.from(polygonOffsets), Uint32Array.from(ringOffsets),
      Float64Array.from(lonLat), Uint32Array.from(tokens ?? []));
    this.redraw();
  }

  /** Removes features by id; returns how many went. */
  removeFeatures(layer: number, idList: ArrayLike<FeatureId>): number {
    const n = this.#map.layer_remove_features(layer, ids(idList));
    this.redraw();
    return n;
  }

  /** Removes every feature and label of a layer. */
  clearLayer(layer: number): void {
    this.#map.layer_clear(layer);
    this.redraw();
  }

  /** Changes a layer's look (keys left out keep their value); throws why the style is refused. */
  setLayerStyle(layer: number, style: LayerStyle): void {
    this.#map.layer_set_style(layer, JSON.stringify(style));
    this.redraw();
  }

  /** The token → colour table (CSS colours or `0xRRGGBBAA` numbers). */
  setLayerColors(layer: number, colors: (LayerColor | number)[]): void {
    this.#map.layer_set_colors(layer, Uint32Array.from(colors, (c) => (typeof c === "number" ? c : rgba(c))));
    this.redraw();
  }

  /** The selected features (replaces the selection; empty clears it). */
  select(layer: number, idList: ArrayLike<FeatureId>): void {
    this.#map.layer_select(layer, ids(idList));
    this.redraw();
  }

  setLayerVisible(layer: number, visible: boolean): void {
    this.#map.layer_set_visible(layer, visible);
    this.redraw();
  }

  /** Labels of points (an empty text removes one); they make room for or give way to the map's labels by style. */
  setLabels(layer: number, idList: ArrayLike<FeatureId>, texts: string[]): void {
    this.#map.layer_set_labels(layer, ids(idList), texts);
    this.redraw();
  }

  /** Moves one point (one the user drags, say: best in a small layer of its own); false if there is no such id. */
  movePoint(layer: number, id: FeatureId, lon: number, lat: number): boolean {
    const moved = this.#map.layer_move_point(layer, BigInt(id), lon, lat);
    this.redraw();
    return moved;
  }

  /** The zoom at which a cluster splits. */
  clusterExpansionZoom(layer: number, cluster: FeatureId): number | undefined {
    return this.#map.cluster_expansion_zoom(layer, BigInt(cluster));
  }

  /** Ids of up to `limit` points of a cluster. */
  clusterLeaves(layer: number, cluster: FeatureId, limit = 100): BigUint64Array {
    return BigUint64Array.from(this.#map.cluster_leaves(layer, BigInt(cluster), limit));
  }

  /** An image symbol (`ratio`: image pixels per CSS pixel); the same id replaces. */
  async addImageSymbol(id: number, image: ImageBitmap | ImageData | Blob, ratio = window.devicePixelRatio || 1):
    Promise<void> {
    const { rgba: pixels, width, height } = await imageRgba(image);
    this.#map.symbol_add_image(id, pixels, width, height, ratio);
    this.redraw();
  }

  /** A shape symbol, `size` CSS pixels across; a transparent fill takes each feature's colour. */
  addShapeSymbol(id: number, shape: Shape, size: number,
    options: { fill?: LayerColor; stroke?: LayerColor; strokeWidth?: number } = {}): void {
    this.#map.symbol_add_shape(id, shapes.indexOf(shape), size, rgba(options.fill ?? "#0000"),
      rgba(options.stroke ?? "#fff"), options.strokeWidth ?? 1);
    this.redraw();
  }

  removeSymbol(id: number): boolean {
    const removed = this.#map.symbol_remove(id);
    this.redraw();
    return removed;
  }

  /** Features of the host's layers at `x, y` (CSS pixels from the map's top left) within `radius`, topmost first. */
  pick(x: number, y: number, radius = 4, maxLeaves = 0): Hit[] {
    return this.#map.pick(x, y, radius, maxLeaves) as Hit[];
  }

  /** Metres per CSS pixel at the centre of the view (across the screen), for a scale bar. */
  metresPerPixel(): number {
    return this.#map.metres_per_pixel();
  }

  #fetchRasters(): void {
    const wanted = this.#map.raster_requests();
    for (let i = 0; i < wanted.length; i += 4) {
      const [layer, z, x, y] = [wanted[i], wanted[i + 1], wanted[i + 2], wanted[i + 3]];
      const source = this.#rasters.get(layer);
      const missing = () => {
        if (!this.#destroyed && this.#rasters.has(layer)) this.#map.raster_missing(layer, z, x, y);
      };
      if (!source) {
        missing();
        continue;
      }
      rasterTile(source, z, x, y)
        .then((image) => (image ? imageRgba(image) : null))
        .then((tile) => {
          if (this.#destroyed || !this.#rasters.has(layer)) return;
          if (tile) this.#map.raster_loaded(layer, z, x, y, tile.rgba, tile.width, tile.height);
          else missing();
        })
        .catch(missing)
        .finally(() => this.redraw());
    }
  }

  /** Resolves once no tile is loading and the last frame is drawn. */
  idle(): Promise<void> {
    return new Promise((resolve) => {
      this.#idleWaiters.push(resolve);
      this.redraw();
    });
  }

  /** Asks for a frame (after a change made from outside). */
  redraw(): void {
    if (!this.#frameRequested && !this.#destroyed) {
      this.#frameRequested = true;
      requestAnimationFrame(() => this.#frame());
    }
  }

  /**
   * Lays a 3D add-on over the map (0.2.2, docs/map.md "Split maps: base and 3D add-on"): a tile set with terrain and
   * buildings (`meta.json` with `"layer": "3d"`) from a tile server or one archive. Its terrain replaces the base's
   * flat ground, its buildings the base's. Returns its id; throws if it is no add-on of this engine's format.
   */
  async addAddon(where: { tiles?: string; archive?: string }): Promise<number> {
    const source = where.archive ? archiveSource(where.archive) : serverSource(where.tiles ?? "/tiles-3d");
    const meta = await source.meta();
    const id = this.#map.addon_add(JSON.stringify(meta));
    this.#addons.set(id, source);
    this.redraw();
    return id;
  }

  /** Removes an add-on; false if there is none of that id. */
  removeAddon(id: number): boolean {
    const removed = this.#map.addon_remove(id);
    this.#addons.delete(id);
    this.redraw();
    return removed;
  }

  /** Removes the map from the page and frees the engine. */
  destroy(): void {
    if (this.#destroyed) return;
    this.#destroyed = true;
    this.#observer.disconnect();
    this.#unwatch.abort();
    for (const [type, listener] of this.#listeners) this.#host.removeEventListener(type, listener);
    this.#canvas.remove();
    this.#map.free();
  }

  #fetchTiles(): void {
    const wanted = this.#map.requests();
    for (let i = 0; i < wanted.length; i += 3) {
      const [z, x, y] = [wanted[i], wanted[i + 1], wanted[i + 2]];
      this.#source
        .tile(z, x, y, this.#version)
        .then((bytes) => {
          if (this.#destroyed) return;
          if (bytes) {
            try {
              this.#map.tile_loaded(z, x, y, bytes);
            } catch (e) {
              console.warn(`tile ${z}/${x}/${y}:`, e);
            }
          } else {
            this.#map.tile_missing(z, x, y);
          }
        })
        .catch(() => {
          if (!this.#destroyed) this.#map.tile_missing(z, x, y);
        })
        .finally(() => this.redraw());
    }
    // The add-on tiles that go with them: a base tile is drawn once these are answered.
    const extra = this.#map.addon_requests();
    for (let i = 0; i < extra.length; i += 4) {
      const [a, z, x, y] = [extra[i], extra[i + 1], extra[i + 2], extra[i + 3]];
      const source = this.#addons.get(a);
      if (!source) {
        this.#map.addon_missing(a, z, x, y);
        continue;
      }
      source
        .tile(z, x, y, this.#version)
        .then((bytes) => {
          if (this.#destroyed) return;
          if (bytes) {
            try {
              this.#map.addon_loaded(a, z, x, y, bytes);
            } catch (e) {
              console.warn(`add-on ${a} tile ${z}/${x}/${y}:`, e);
            }
          } else {
            this.#map.addon_missing(a, z, x, y);
          }
        })
        .catch(() => {
          if (!this.#destroyed) this.#map.addon_missing(a, z, x, y);
        })
        .finally(() => this.redraw());
    }
  }

  /** The map cannot draw any more: tell the page once. */
  #fail(error: MapError): void {
    if (this.#failed) return;
    this.#failed = true;
    this.#onError?.(error);
    this.dispatchEvent(new CustomEvent("error", { detail: error }));
  }

  #frame(): void {
    this.#frameRequested = false;
    if (this.#destroyed || this.#failed) return;
    const map = this.#map;
    this.#fetchTiles();
    this.#fetchRasters();
    if (map.needs_redraw()) {
      const start = performance.now();
      try {
        const [tiles, , draws, triangles, labels, gpu] = map.render();
        this.#frameTimes.push(performance.now() - start);
        if (this.#frameTimes.length > 60) this.#frameTimes.shift();
        const median = [...this.#frameTimes].sort((a, b) => a - b)[this.#frameTimes.length >> 1];
        const [, , zoom, pitch, bearing] = map.view();
        this.#attribution = map.attribution_now();
        this.#onChange?.({
          backend: map.backend(),
          stats:
            `${map.backend()} · frame ${median.toFixed(1)} ms (median of ${this.#frameTimes.length})` +
            `${Number.isNaN(gpu) ? "" : ` · GPU ${gpu.toFixed(2)} ms`} · ${tiles} tiles · ${draws} draws · ` +
            `${Math.round(triangles / 1000)}k triangles · ${labels} labels · z ${zoom.toFixed(1)} · ` +
            `pitch ${pitch.toFixed(0)}° · bearing ${bearing.toFixed(0)}°`,
          zoom,
          pitch,
          bearing,
          footprints: map.footprints(),
          attribution: this.#attribution,
        });
        const revision = map.view_revision();
        if (revision !== this.#revision) {
          this.#revision = revision;
          this.#onViewChange?.(revision);
          this.dispatchEvent(new Event("viewchange"));
        }
      } catch (e) {
        const error = MapError.from(e);
        if (error instanceof MapError && error.kind !== "frame") {
          this.#fail(error);
          return;
        }
        this.redraw();
        return;
      }
    }
    // A device lost between frames shows only here.
    const lost = MapError.from(map.error());
    if (lost instanceof MapError) {
      this.#fail(lost);
      return;
    }
    if (map.needs_redraw()) this.redraw();
    else if (!map.loading()) {
      const waiters = this.#idleWaiters;
      this.#idleWaiters = [];
      waiters.forEach((w) => w());
    }
  }

  #resize(): void {
    if (this.#destroyed) return;
    const ratio = window.devicePixelRatio || 1;
    const w = Math.max(1, Math.round(this.#host.clientWidth * ratio));
    const h = Math.max(1, Math.round(this.#host.clientHeight * ratio));
    if (this.#canvas.width !== w || this.#canvas.height !== h) {
      this.#canvas.width = w;
      this.#canvas.height = h;
      this.#map.resize(w, h, ratio);
      this.redraw();
    }
  }

  #local(e: { clientX: number; clientY: number }): { x: number; y: number } {
    const r = this.#host.getBoundingClientRect();
    return { x: e.clientX - r.left, y: e.clientY - r.top };
  }

  #on<K extends keyof HTMLElementEventMap>(type: K, listener: (e: HTMLElementEventMap[K]) => void,
    options?: AddEventListenerOptions): void {
    this.#host.addEventListener(type, listener, options);
    this.#listeners.push([type, listener as EventListener]);
  }

  #listen(): void {
    const map = this.#map;
    this.#on("pointerdown", (e) => {
      // Only on the map itself: buttons a page puts over it keep their clicks.
      if (e.target !== this.#canvas) return;
      this.#host.setPointerCapture(e.pointerId);
      this.#pointers.set(e.pointerId, this.#local(e));
      this.#trail = [];
      this.#turning = e.pointerType === "mouse" && (e.button === 2 || e.ctrlKey);
    });
    this.#on("pointermove", (e) => {
      const before = this.#pointers.get(e.pointerId);
      if (!before) return;
      const now = this.#local(e);
      const flat = map.is_2d();
      if (this.#pointers.size === 1 && this.#turning && !flat) {
        map.rotate_tilt((now.x - before.x) * 0.3, -(now.y - before.y) * 0.3);
      } else if (this.#pointers.size === 1) {
        map.pan(now.x - before.x, now.y - before.y);
        this.#trail.push({ t: performance.now(), x: now.x, y: now.y });
        if (this.#trail.length > 8) this.#trail.shift();
      } else if (this.#pointers.size === 2) {
        const [a0, b0] = [...this.#pointers.values()];
        this.#pointers.set(e.pointerId, now);
        const [a, b] = [...this.#pointers.values()];
        const distance = Math.hypot(a.x - b.x, a.y - b.y);
        const angle = (Math.atan2(b.y - a.y, b.x - a.x) * 180) / Math.PI;
        if (this.#pinch > 0) map.zoom_around(Math.log2(distance / this.#pinch), (a.x + b.x) / 2, (a.y + b.y) / 2);
        if (this.#twist !== undefined && !flat) map.rotate_tilt(-(((angle - this.#twist + 540) % 360) - 180), 0);
        // Both fingers moving up or down together: tilt.
        const [dyA, dyB] = [a.y - a0.y, b.y - b0.y];
        if (!flat && Math.sign(dyA) === Math.sign(dyB) && Math.abs(distance - this.#pinch) < 2) {
          map.rotate_tilt(0, -(dyA + dyB) * 0.25);
        }
        this.#pinch = distance;
        this.#twist = angle;
      }
      this.#pointers.set(e.pointerId, now);
      this.redraw();
    });
    const up = (e: PointerEvent) => {
      // A one-finger drag let go while moving: glide on (the engine's fling; velocity over the last 100 ms).
      if (this.#inertia && e.type === "pointerup" && this.#pointers.size === 1 && !this.#turning) {
        const now = performance.now();
        const recent = this.#trail.filter((p) => now - p.t < 100);
        if (recent.length >= 2) {
          const [a, b] = [recent[0], recent[recent.length - 1]];
          const dt = (b.t - a.t) / 1000;
          if (dt > 0) {
            map.fling((b.x - a.x) / dt, (b.y - a.y) / dt);
            this.redraw();
          }
        }
      }
      this.#trail = [];
      this.#pointers.delete(e.pointerId);
      this.#pinch = 0;
      this.#twist = undefined;
      this.#turning = false;
    };
    this.#on("pointerup", up);
    this.#on("pointercancel", up);
    this.#on(
      "wheel",
      (e) => {
        if (e.target !== this.#canvas) return;
        e.preventDefault();
        const p = this.#local(e);
        const scale = e.deltaMode === 1 ? 40 : 1;
        // Pinch on a trackpad arrives as a wheel event with ctrlKey.
        map.zoom_around((-e.deltaY * scale) / (e.ctrlKey ? 100 : 300), p.x, p.y);
        this.redraw();
      },
      { passive: false },
    );
    this.#on("dblclick", (e) => {
      if (e.target !== this.#canvas) return;
      const p = this.#local(e);
      map.zoom_around(e.shiftKey ? -1 : 1, p.x, p.y);
      this.redraw();
    });
    this.#on("contextmenu", (e) => {
      if (e.target === this.#canvas) e.preventDefault();
    });
  }
}
