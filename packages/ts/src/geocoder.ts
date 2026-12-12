// SPDX-License-Identifier: MIT
// The client of the birdokulo geocoder's API (`birdokulo serve`, /api/v1): typed from api/openapi.json – api-types.ts
// is the web app's (web/src/lib/api-types.ts, made by openapi-typescript; `pnpm api` copies it) –, with nothing but fetch.
import type { components } from "./api-types.js";

/** One result of a search: the address, its coordinate (WGS 84) and how good it is. */
export type Hit = components["schemas"]["HitView"];
/** How good a result is: `exact`, `block`, `partial_block`, `interpolated`, `street` or `place`. */
export type Quality = components["schemas"]["QualityView"];

export interface GeocoderOptions {
  /** Another fetch (a test, a server runtime with its own). */
  fetch?: typeof fetch;
}

export interface SearchOptions {
  /** How many results at most, 1 to 50 (the server's default otherwise). */
  limit?: number;
  /** Cancels the request – for search-as-you-type. */
  signal?: AbortSignal;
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
  async search(query: string, options: SearchOptions = {}): Promise<Hit[]> {
    const params = new URLSearchParams({ q: query });
    if (options.limit !== undefined) params.set("limit", String(options.limit));
    const response = await this.#fetch(`${this.#base}/api/v1/search?${params}`, {
      headers: { accept: "application/json" },
      signal: options.signal,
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
    return (await response.json()) as Hit[];
  }
}
