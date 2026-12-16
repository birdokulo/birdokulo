// SPDX-License-Identifier: MIT
// Types of the host layers (docs/map.md, "Host layers"): the host's own points, lines, polygons and raster tiles,
// drawn, clustered and hit-tested by the engine. The methods are on `BirdokuloMap`; this file holds what they take
// and give, and the glue that turns a raster tile (a URL or an image) into the raw RGBA the engine reads.

/** What a layer holds. */
export type LayerKind = "points" | "lines" | "polygons" | "raster";

/** The shapes a symbol can have (`BirdokuloMap.addShapeSymbol`). */
export type Shape = "circle" | "square" | "triangle" | "diamond" | "pin" | "star" | "cross";

export const layerKinds: LayerKind[] = ["points", "lines", "polygons", "raster"];
export const shapes: Shape[] = ["circle", "square", "triangle", "diamond", "pin", "star", "cross"];

/** A feature id: a number (an integer below 2^53) or a bigint (up to 2^64 - 1). */
export type FeatureId = number | bigint;

/** A width or size in CSS pixels: one value, or `[[zoom, px], …]` (exponential between the stops). */
export type LayerSize = number | [number, number][];

/** A colour: hex, `#rgb`, `#rrggbb` or `#rrggbbaa` (`setLayerColors` and `rgba()` also take `rgb(…)`/`rgba(…)`). */
export type LayerColor = string;

/** A layer's look; keys left out keep their value (`BirdokuloMap.setLayerStyle`). */
export interface LayerStyle {
  visible?: boolean;
  min_zoom?: number;
  max_zoom?: number;
  /** Drawn over the map's labels instead of below them. */
  above_labels?: boolean;
  /** In 3D, hidden where hills stand between them and the camera (default `true`; since 0.2.6). */
  depth_test?: boolean;
  /** Colour of features whose token has no entry in `colors`. */
  color?: LayerColor;
  /** Token → colour. */
  colors?: LayerColor[];
  /** Polygons: opacity of the fill; rasters: of the image. */
  opacity?: number;
  /** Lines and outlines. */
  width?: LayerSize;
  /** Points without a symbol. */
  radius?: LayerSize;
  stroke?: LayerColor;
  stroke_width?: number;
  /** A symbol id for every point, or one per token (`null`: none). */
  symbol?: number | null;
  symbols?: (number | null)[];
  anchor?: "center" | "bottom";
  symbol_scale?: number;
  selected?: { color?: LayerColor; stroke?: LayerColor; width?: number; radius?: number };
  /** Point layers: clusters (`true` with the defaults). */
  cluster?:
    | boolean
    | null
    | { radius?: number; max_zoom?: number; shape?: "disc" | "ring"; color?: LayerColor; text?: LayerColor; size?: number };
  /** Point labels (`setLabels`): `over` places them before the map's labels, `under` after them. */
  label?: { size?: number; color?: LayerColor; halo?: LayerColor; priority?: "over" | "under"; min_zoom?: number };
}

/** A feature under the pointer (`BirdokuloMap.pick`). */
export interface Hit {
  layer: number;
  /** The feature's id, or for a cluster the cluster's own id. */
  id: bigint;
  kind: "point" | "line" | "polygon" | "cluster";
  /** Points in the cluster (1 for a feature). */
  count: number;
  /** The zoom at which a cluster splits. */
  expansion_zoom?: number;
  /** Ids of up to `maxLeaves` of the cluster's points. */
  leaves: BigUint64Array;
}

/** Where a raster layer's tiles come from: a URL template with `{z}`, `{x}`, `{y}`, or a function. */
export type RasterSource =
  | string
  | ((z: number, x: number, y: number) => Promise<ImageBitmap | ImageData | Blob | null>);

/** Ids as a `BigUint64Array`. */
export function ids(list: ArrayLike<FeatureId>): BigUint64Array {
  const out = new BigUint64Array(list.length);
  for (let i = 0; i < list.length; i++) out[i] = BigInt(list[i]);
  return out;
}

/** `0xRRGGBBAA` from a CSS colour this file understands (hex or `rgb[a](…)`); throws for others. */
export function rgba(color: LayerColor): number {
  const c = color.trim();
  const hex = /^#([0-9a-f]{3,8})$/i.exec(c)?.[1];
  if (hex && [3, 4, 6, 8].includes(hex.length)) {
    const full = hex.length <= 4 ? [...hex].map((h) => h + h).join("") : hex;
    return parseInt(full.length === 6 ? full + "ff" : full, 16) >>> 0;
  }
  const m = /^rgba?\(([^)]*)\)$/i.exec(c);
  if (m) {
    const p = m[1].split(/[\s,/]+/).filter(Boolean).map(Number);
    if (p.length >= 3 && p.every((v) => Number.isFinite(v))) {
      const a = p.length > 3 ? Math.round(p[3] * 255) : 255;
      return (((p[0] & 255) << 24) | ((p[1] & 255) << 16) | ((p[2] & 255) << 8) | (a & 255)) >>> 0;
    }
  }
  throw new Error(`not a colour: ${color}`);
}

/** Straight-alpha RGBA of an image (as `ImageData` has it). */
export async function imageRgba(
  image: ImageBitmap | ImageData | Blob,
): Promise<{ rgba: Uint8Array; width: number; height: number }> {
  if (image instanceof ImageData) {
    return { rgba: new Uint8Array(image.data.buffer, image.data.byteOffset, image.data.byteLength), width: image.width, height: image.height };
  }
  const bitmap =
    image instanceof Blob
      ? await createImageBitmap(image, { premultiplyAlpha: "none", colorSpaceConversion: "none" })
      : image;
  const canvas = new OffscreenCanvas(bitmap.width, bitmap.height);
  const context = canvas.getContext("2d", { willReadFrequently: true });
  if (!context) throw new Error("no 2D context");
  context.drawImage(bitmap, 0, 0);
  const data = context.getImageData(0, 0, bitmap.width, bitmap.height);
  if (image instanceof Blob) bitmap.close();
  return { rgba: new Uint8Array(data.data.buffer), width: data.width, height: data.height };
}

/** A tile's image from a source, or null if there is none. */
export async function rasterTile(
  source: RasterSource,
  z: number,
  x: number,
  y: number,
): Promise<ImageBitmap | ImageData | Blob | null> {
  if (typeof source !== "string") return source(z, x, y);
  const url = source.replace("{z}", `${z}`).replace("{x}", `${x}`).replace("{y}", `${y}`);
  const r = await fetch(url);
  return r.ok ? r.blob() : null;
}
