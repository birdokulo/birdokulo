// SPDX-License-Identifier: MIT
// The client of the birdokulo geocoder's API (`birdokulo serve`, /api/v1): typed from api/openapi.json – api-types.ts
// is the web app's (web/src/lib/api-types.ts, made by openapi-typescript; `pnpm api` copies it) –, with nothing but fetch.
import type { components } from "./api-types.js";

/** One result of a search: the address, its coordinate (WGS 84) and how good it is. */
export type Hit = components["schemas"]["HitView"];
/** How good a result is: `exact`, `block`, `partial_block`, `interpolated`, `street`, `place`, or `name` for a named place. */
export type Quality = components["schemas"]["QualityView"];
/** What a server serves: version, files, sources with the date of their data, and the addresses per state. */
export type Data = components["schemas"]["DataView"];

export interface GeocoderOptions {
  /** Another fetch (a test, a server runtime with its own). */
  fetch?: typeof fetch;
}

export interface SearchOptions {
  /** How many results at most, 1 to 50 (the server's default otherwise). */
  limit?: number;
  /** Cancels the request – for search-as-you-type. */
  signal?: AbortSignal;
  /** A point: among equally good answers the closer comes first – for streets of the same name. */
  near?: { lat: number; lon: number };
  /** Only answers inside the box: west, south, east, north in degrees. */
  bbox?: readonly [west: number, south: number, east: number, north: number];
}

export interface TextSearchOptions extends SearchOptions {
  /** Search as you type: the last word may be unfinished – the start of a street or place, or of a postcode. */
  complete?: boolean;
}

export interface ReverseOptions {
  /** How many addresses at most, 1 to 50 (the server's default otherwise, 5). */
  limit?: number;
  /** Only addresses at most this many metres away, up to 10,000 (the server's default otherwise, 1,000). */
  radius?: number;
  /** Cancels the request. */
  signal?: AbortSignal;
}

/** An address in fields instead of free text; a street or a place is needed. */
export interface Fields {
  street?: string;
  /** A house number, a block (`7-9`) or a list (`72/74`). */
  housenumber?: string;
  /** Five digits. */
  postcode?: string;
  /** The place or district. */
  place?: string;
}

/** The server refused or failed: the HTTP status, and the server's message where it sent one. */
export class GeocoderError extends Error {
  constructor(
    message: string,
    readonly status: number,
  ) {
    super(message);
    this.name = "GeocoderError";
  }
}

/**
 * A birdokulo geocoder, reached at its base URL: `new Geocoder("https://geo.example.org")`, or `new Geocoder("/")` for
 * the server the page came from.
 */
export class Geocoder {
  readonly #base: string;
  readonly #fetch: typeof fetch;

  constructor(baseUrl: string, options: GeocoderOptions = {}) {
    this.#base = baseUrl.replace(/\/+$/, "");
    this.#fetch = options.fetch ?? globalThis.fetch.bind(globalThis);
  }

  /** Forward geocoding of free text (`Bismarckstraße 27, 50672 Köln`): the best results first. */
  async search(query: string, options: TextSearchOptions = {}): Promise<Hit[]> {
    const params = new URLSearchParams({ q: query });
    if (options.complete) params.set("complete", "true");
    return this.#get<Hit[]>("search", withOptions(params, options), options.signal);
  }

  /** Forward geocoding of an address in fields: no guessing which word is the street and which the place. */
  async searchStructured(fields: Fields, options: SearchOptions = {}): Promise<Hit[]> {
    const params = new URLSearchParams();
    for (const [key, value] of Object.entries(fields)) if (value) params.set(key, value);
    return this.#get<Hit[]>("search/structured", withOptions(params, options), options.signal);
  }

  /** Reverse geocoding: the addresses nearest to a point, the nearest first, each with its `distance` in metres. */
  async reverse(lat: number, lon: number, options: ReverseOptions = {}): Promise<Hit[]> {
    const params = new URLSearchParams({ lat: String(lat), lon: String(lon) });
    if (options.limit !== undefined) params.set("limit", String(options.limit));
    if (options.radius !== undefined) params.set("radius", String(options.radius));
    return this.#get<Hit[]>("reverse", params, options.signal);
  }

  /** Whether the server is up: it answers only once its data is loaded. */
  async health(signal?: AbortSignal): Promise<boolean> {
    try {
      const health = await this.#get<components["schemas"]["Health"]>("health", new URLSearchParams(), signal);
      return health.status === "ok";
    } catch (error) {
      if (error instanceof GeocoderError) return false;
      throw error;
    }
  }

  /** What the server serves: version, files, sources with the date of their data, and the addresses per state. */
  async data(signal?: AbortSignal): Promise<Data> {
    return this.#get<Data>("data", new URLSearchParams(), signal);
  }

  async #get<T>(route: string, params: URLSearchParams, signal?: AbortSignal): Promise<T> {
    const query = params.size ? `?${params}` : "";
    const response = await this.#fetch(`${this.#base}/api/v1/${route}${query}`, {
      headers: { accept: "application/json" },
      signal,
    });
    if (!response.ok) {
      let message = `HTTP ${response.status}`;
      try {
        const problem = (await response.json()) as Partial<components["schemas"]["Problem"]>;
        if (typeof problem.error === "string") message = problem.error;
      } catch {
        // No JSON body: keep the status.
      }
      throw new GeocoderError(message, response.status);
    }
    return (await response.json()) as T;
  }
}

function withOptions(params: URLSearchParams, options: SearchOptions): URLSearchParams {
  if (options.limit !== undefined) params.set("limit", String(options.limit));
  if (options.near) {
    params.set("lat", String(options.near.lat));
    params.set("lon", String(options.near.lon));
  }
  if (options.bbox) params.set("bbox", options.bbox.join(","));
  return params;
}
