// SPDX-License-Identifier: MIT
// Why the map cannot draw, typed: the engine throws a JavaScript Error named `BirdokuloMapError` with `kind`, `code`
// and `permanent`; this turns it into a class a page can test with `instanceof`.

/**
 * - `no-adapter`: no WebGPU and no WebGL 2 (or both switched off),
 * - `limits`: the GPU offers less than the engine needs (the message names the limit),
 * - `device`: the GPU would not create a device,
 * - `device-lost`: the device was lost while the map ran (the map draws nothing more; create a new one),
 * - `frame`: a frame could not be drawn (the SDK draws again by itself).
 */
export type MapErrorKind = "no-adapter" | "limits" | "device" | "device-lost" | "frame";

export class MapError extends Error {
  /** Why, as a stable name. */
  readonly kind: MapErrorKind;
  /** The same as a number, as in the C ABI: 1 no adapter … 5 frame. */
  readonly code: number;
  /**
   * This GPU will not draw the map (`no-adapter`, `limits`, `device`): show something else – a static image, a list
   * – instead of trying again.
   */
  readonly permanent: boolean;

  constructor(kind: MapErrorKind, code: number, message: string, permanent: boolean) {
    super(message);
    this.name = "MapError";
    this.kind = kind;
    this.code = code;
    this.permanent = permanent;
  }

  /** The engine's error as a `MapError`; anything else as it is. */
  static from(e: unknown): unknown {
    if (e instanceof Error && e.name === "BirdokuloMapError") {
      const o = e as Error & { kind?: MapErrorKind; code?: number; permanent?: boolean };
      return new MapError(o.kind ?? "device", o.code ?? 0, e.message, o.permanent ?? false);
    }
    return e;
  }
}

/** A source of the map's data, for the attribution: a stable id, its licence (SPDX id where there is one), a link. */
export interface Source {
  /** `osm`, `lod2-by` …, `terrain-bkg-dgm200`. */
  id: string;
  /** E.g. `ODbL-1.0`, `CC-BY-4.0`, `DL-DE-BY-2.0`; empty where the terms are still to be checked. */
  licence: string;
  /** OpenStreetMap: its copyright page; the others: the licence text. Empty where unknown. */
  url: string;
  /** What to show. */
  text: string;
}
