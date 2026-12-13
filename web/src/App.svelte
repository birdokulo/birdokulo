<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<script lang="ts">
  import { api } from "./lib/api";
  import type { components } from "./lib/api-types";

  type Hit = components["schemas"]["HitView"];

  let query = $state("");
  let hits = $state<Hit[]>([]);
  let error = $state("");
  let note = $state("");
  let asked = 0;
  // What the sources of the shown results ask to be named.
  let attribution = $derived([...new Set(hits.flatMap((hit) => hit.attribution))]);

  // A point typed as latitude and longitude – "52.5208, 13.4094" –, if the query is one: then the addresses nearest
  // to it are shown (reverse geocoding). Each number needs a decimal point, so "10115 Berlin" stays a search.
  function point(text: string): [number, number] | null {
    const parts = text.split(/[,;\s]+/).filter((p) => p !== "");
    if (parts.length !== 2 || !parts.every((p) => /^-?\d+\.\d*$/.test(p))) return null;
    const lat = Number(parts[0]);
    const lon = Number(parts[1]);
    return Math.abs(lat) <= 90 && Math.abs(lon) <= 180 ? [lat, lon] : null;
  }

  // Search as you type; an answer to an older query is dropped.
  async function search() {
    const mine = ++asked;
    note = "";
    if (!query.trim()) {
      hits = [];
      error = "";
      return;
    }
    const at = point(query);
    const { data, error: problem } = at
      ? await api.GET("/api/v1/reverse", { params: { query: { lat: at[0], lon: at[1], limit: 10 } } })
      : await api.GET("/api/v1/search", { params: { query: { q: query, limit: 10, complete: true } } });
    if (mine !== asked) return;
    hits = data ?? [];
    error = problem?.error ?? "";
    if (at && !error) note = hits.length ? "nearest addresses, within 1 km" : "no address within 1 km";
  }

  // The addresses near a result, or near the device – the browser asks before it tells where it is.
  function nearby(lat: number, lon: number) {
    query = `${lat.toFixed(6)}, ${lon.toFixed(6)}`;
    search();
  }

  function nearMe() {
    if (!navigator.geolocation) {
      error = "this browser does not tell where it is";
      return;
    }
    navigator.geolocation.getCurrentPosition(
      (p) => nearby(p.coords.latitude, p.coords.longitude),
      (e) => (error = e.message),
    );
  }
</script>

<main>
  <h1>birdokulo</h1>
  <div class="ask">
    <input
      bind:value={query}
      oninput={search}
      placeholder="Musterstraße 7-9, 12345 Musterstadt – or 52.5208, 13.4094"
      aria-label="Address or point"
      autocomplete="off"
    />
    <button type="button" onclick={nearMe} title="The addresses nearest to this device">near me</button>
  </div>
  {#if error}<p class="error">{error}</p>{/if}
  {#if note}<p class="note">{note}</p>{/if}
  <ol>
    {#each hits as hit, i (i)}
      <li>
        <strong>{hit.label}</strong>
        {#if hit.distance != null}
          <span class="quality">{Math.round(hit.distance)} m</span>
        {:else}
          <span class="quality">{hit.quality.replace("_", " ")}</span>
        {/if}
        <small>
          {hit.lat.toFixed(5)}, {hit.lon.toFixed(5)}{#if hit.state}&nbsp;· {hit.state}{/if} · {hit.sources.join(", ")}
          {#if hit.missing.length}· missing: {hit.missing.join(", ")}{/if}
          {#if hit.distance == null}
            · <button type="button" class="link" onclick={() => nearby(hit.lat, hit.lon)}>nearby</button>
          {/if}
        </small>
      </li>
    {/each}
  </ol>
  {#if attribution.length}
    <footer class="attribution">Data: {attribution.join(" · ")}</footer>
  {/if}
</main>
