// SPDX-License-Identifier: MIT
// Where tiles come from: a tile server (`birdokulo-map-prep serve`: `meta.json` and `z/x/y.bmt`) or one tile archive
// (`.bmap`) read with HTTP range requests – the engine's `ArchiveIndex` says which byte ranges to read.
import { ArchiveIndex } from "./pkg/birdokulo_map_wasm.js";

/** What a tile set says about itself (`meta.json`). */
export interface TileMeta {
  /** The tile format version; it goes into tile URLs, so that a browser never keeps tiles of an older format. */
  version?: number;
  maxzoom?: number;
  /** West, south, east, north in degrees. */
  bounds?: number[];
  /** When the data was taken (ISO 8601; the OpenStreetMap extract's timestamp), from tile sets of 0.2 on. */
  data_date?: string | null;
  /** The sources the tile set holds (objects with an `id`, from 0.2 on; texts before). */
  sources?: unknown[];
  /** Which part of a split map the set is (0.2.2): `base`, `3d` (an add-on, `BirdokuloMap.addAddon`) or `full`. */
  layer?: string;
}

export interface TileSource {
  meta(): Promise<TileMeta>;
  /** The tile's bytes, or null if there is none. */
  tile(z: number, x: number, y: number, version: number): Promise<Uint8Array | null>;
}

/** A tile server: `meta.json` and `z/x/y.bmt` below `base`. */
export function serverSource(base: string): TileSource {
  const root = base.replace(/\/+$/, "");
  return {
    meta: () => fetch(`${root}/meta.json`).then((r) => r.json() as Promise<TileMeta>),
    tile: async (z, x, y, version) => {
      const r = await fetch(`${root}/${z}/${x}/${y}.bmt?v=${version}`);
      return r.ok ? new Uint8Array(await r.arrayBuffer()) : null;
    },
  };
}

/** One archive file, read with range requests. The engine (WASM) must be loaded first. */
export function archiveSource(url: string): TileSource {
  const range = async (offset: number, len: number) => {
    const r = await fetch(url, { headers: { Range: `bytes=${offset}-${offset + len - 1}` } });
    if (r.status !== 206) throw new Error(`range request: HTTP ${r.status}`);
    return new Uint8Array(await r.arrayBuffer());
  };
  let index: Promise<ArchiveIndex> | undefined;
  const open = () => (index ??= range(0, ArchiveIndex.first_fetch()).then((start) => new ArchiveIndex(start)));
  const directories = new Map<number, Promise<void>>();
  return {
    meta: async () => {
      const a = await open();
      const [offset, len] = a.meta();
      return JSON.parse(new TextDecoder().decode(await range(offset, len))) as TileMeta;
    },
    tile: async (z, x, y) => {
      const a = await open();
      for (;;) {
        const [kind, offset, len] = a.lookup(z, x, y);
        if (kind === 0) return range(offset, len);
        if (kind === 2) return null;
        let pending = directories.get(offset);
        if (!pending) {
          pending = range(offset, len).then((bytes) => a.add_directory(offset, bytes));
          directories.set(offset, pending);
        }
        await pending;
      }
    },
  };
}
