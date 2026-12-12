// SPDX-License-Identifier: MIT
// The map, framework-free: the Rust engine (WASM) draws into a canvas inside the host element; this class fetches the
// tiles it asks for, turns pointer, wheel and pinch input into pan, zoom, rotation and tilt, and draws a frame only when
// something changed. Everything the map does is the engine's; this is the glue to the browser.
//
// Input: drag to pan; wheel or pinch to zoom; right-drag or Ctrl-drag to turn (sideways) and tilt (up and down); two
// fingers turn by twisting and tilt by moving up or down together; double click zooms in (with Shift out).
import init, { WebMap } from "./pkg/birdokulo_map_wasm.js";
import { archiveSource, serverSource, type TileSource } from "./sources.js";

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
  /** Label layers: bits 1 places, 2 street names, 4 water names, 8 stations and points of interest, 16 house numbers. */
  labels?: number;
  /** Terrain exaggeration: 0 flat, 1 true heights (the default). */
  terrain?: number;
  /** Called after every drawn frame, with what a page may want to show. */
  onChange?: (state: MapState) => void;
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

export class BirdokuloMap {
  readonly #host: HTMLElement;
  readonly #canvas: HTMLCanvasElement;
  readonly #map: WebMap;
  readonly #source: TileSource;
  readonly #version: number;
  readonly #onChange?: (state: MapState) => void;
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

  private constructor(host: HTMLElement, canvas: HTMLCanvasElement, map: WebMap, source: TileSource, version: number,
    onChange?: (state: MapState) => void) {
    this.#host = host;
    this.#canvas = canvas;
    this.#map = map;
    this.#source = source;
    this.#version = version;
    this.#onChange = onChange;
    this.#observer = new ResizeObserver(() => this.#resize());
    this.#observer.observe(host);
    this.#listen();
  }

  /** Puts a map into `host` (which should have a size of its own). Throws if the browser offers no GPU. */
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
    try {
      map = await WebMap.create(canvas, ratio, meta.maxzoom ?? 14, options.forceWebgl ?? false);
    } catch (e) {
      canvas.remove();
      throw e;
    }
    if (Array.isArray(meta.bounds)) map.set_bounds(meta.bounds[0], meta.bounds[1], meta.bounds[2], meta.bounds[3]);
    if (options.view) map.set_view(options.view.lon, options.view.lat, options.view.zoom ?? 15);
    map.set_orientation(options.pitch ?? 0, options.bearing ?? 0);
    if (options.labels !== undefined) map.set_label_mask(options.labels);
    if (options.terrain !== undefined) map.set_terrain(options.terrain);
    const m = new BirdokuloMap(host, canvas, map, source, meta.version ?? 0, options.onChange);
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

  setView(lon: number, lat: number, zoom: number): void {
    this.#map.set_view(lon, lat, zoom);
    this.redraw();
  }

  /** `[lon, lat, zoom, pitch, bearing]`. */
  view(): number[] {
    return Array.from(this.#map.view());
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

  /** Switches to a built-in theme by id. */
  setTheme(id: string): void {
    this.#map.set_theme(id);
    this.redraw();
  }

  /** Loads a style of one's own (JSON); throws why it is invalid. */
  loadTheme(json: string): void {
    this.#map.load_theme(json);
    this.redraw();
  }

  /** The current theme: `[id, name, background, "dark" | "light"]`. */
  theme(): string[] {
    return Array.from(this.#map.theme());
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

  /** Removes the map from the page and frees the engine. */
  destroy(): void {
    if (this.#destroyed) return;
    this.#destroyed = true;
    this.#observer.disconnect();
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
  }

  #frame(): void {
    this.#frameRequested = false;
    if (this.#destroyed) return;
    const map = this.#map;
    this.#fetchTiles();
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
      } catch {
        this.redraw();
        return;
      }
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
      this.#turning = e.pointerType === "mouse" && (e.button === 2 || e.ctrlKey);
    });
    this.#on("pointermove", (e) => {
      const before = this.#pointers.get(e.pointerId);
      if (!before) return;
      const now = this.#local(e);
      if (this.#pointers.size === 1 && this.#turning) {
        map.rotate_tilt((now.x - before.x) * 0.3, -(now.y - before.y) * 0.3);
      } else if (this.#pointers.size === 1) {
        map.pan(now.x - before.x, now.y - before.y);
      } else if (this.#pointers.size === 2) {
        const [a0, b0] = [...this.#pointers.values()];
        this.#pointers.set(e.pointerId, now);
        const [a, b] = [...this.#pointers.values()];
        const distance = Math.hypot(a.x - b.x, a.y - b.y);
        const angle = (Math.atan2(b.y - a.y, b.x - a.x) * 180) / Math.PI;
        if (this.#pinch > 0) map.zoom_around(Math.log2(distance / this.#pinch), (a.x + b.x) / 2, (a.y + b.y) / 2);
        if (this.#twist !== undefined) map.rotate_tilt(-(((angle - this.#twist + 540) % 360) - 180), 0);
        // Both fingers moving up or down together: tilt.
        const [dyA, dyB] = [a.y - a0.y, b.y - b0.y];
        if (Math.sign(dyA) === Math.sign(dyB) && Math.abs(distance - this.#pinch) < 2) {
          map.rotate_tilt(0, -(dyA + dyB) * 0.25);
        }
        this.#pinch = distance;
        this.#twist = angle;
      }
      this.#pointers.set(e.pointerId, now);
      this.redraw();
    });
    const up = (e: PointerEvent) => {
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
