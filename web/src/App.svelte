<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<script lang="ts">
  import { api } from "./lib/api";
  import type { components } from "./lib/api-types";

  type Hit = components["schemas"]["HitView"];

  let query = $state("");
  let hits = $state<Hit[]>([]);
  let error = $state("");
  let asked = 0;
  // What the sources of the shown results ask to be named.
  let attribution = $derived([...new Set(hits.flatMap((hit) => hit.attribution))]);

  // Search as you type; an answer to an older query is dropped.
  async function search() {
    const mine = ++asked;
    if (!query.trim()) {
      hits = [];
      error = "";
      return;
    }
    const { data, error: problem } = await api.GET("/api/v1/search", {
      params: { query: { q: query, limit: 10, complete: true } },
    });
    if (mine !== asked) return;
    hits = data ?? [];
    error = problem?.error ?? "";
  }
</script>

<main>
  <h1>birdokulo</h1>
  <input
    bind:value={query}
    oninput={search}
    placeholder="Musterstraße 7-9, 12345 Musterstadt"
    aria-label="Address"
    autocomplete="off"
  />
  {#if error}<p class="error">{error}</p>{/if}
  <ol>
    {#each hits as hit, i (i)}
      <li>
        <strong>{hit.label}</strong>
        <span class="quality">{hit.quality.replace("_", " ")}</span>
        <small>
          {hit.lat.toFixed(5)}, {hit.lon.toFixed(5)}{#if hit.state}&nbsp;· {hit.state}{/if} · {hit.sources.join(", ")}
          {#if hit.missing.length}· missing: {hit.missing.join(", ")}{/if}
        </small>
      </li>
    {/each}
  </ol>
  {#if attribution.length}
    <footer class="attribution">Data: {attribution.join(" · ")}</footer>
  {/if}
</main>
