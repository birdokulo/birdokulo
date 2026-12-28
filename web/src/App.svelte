<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<script lang="ts">
  import { api } from "./lib/api";
  import type { components } from "./lib/api-types";

  type Hit = components["schemas"]["HitView"];
  type Located = components["schemas"]["LocatedView"];

  let query = $state("");
  let hits = $state<Hit[]>([]);
  // The point asked for, where the query is one – the server reads coordinates in every usual form: what lies there.
  let located = $state<Located | null>(null);
  let error = $state("");
  let note = $state("");
  let asked = 0;
  // What the sources of the shown results ask to be named.
  let attribution = $derived([...new Set([...(located?.attribution ?? []), ...hits.flatMap((hit) => hit.attribution)])]);

  // Search as you type; an answer to an older query is dropped.
  async function search() {
    const mine = ++asked;
    note = "";
    if (!query.trim()) {
      hits = [];
      located = null;
      error = "";
      return;
    }
    const { data, error: problem } = await api.GET("/api/v1/search", {
      params: { query: { q: query, limit: 10, complete: true } },
    });
    if (mine !== asked) return;
    const [first] = data ?? [];
    error = problem?.error ?? "";
    if (first?.quality !== "point") {
      located = null;
      hits = data ?? [];
      return;
    }
    const at = await api.GET("/api/v1/locate", { params: { query: { lat: first.lat, lon: first.lon, limit: 8 } } });
    if (mine !== asked) return;
    located = at.data ?? null;
    hits = (data ?? []).slice(1);
    note = hits.length ? "nearest addresses, within 1 km" : "no address within 1 km";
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
  {#if located}
    {@const areas = located.areas}
    <section class="located">
      <strong>{located.label || `${located.lat.toFixed(5)}, ${located.lon.toFixed(5)}`}</strong>
      <dl>
        {#if areas}
          {#each [["postcode", areas.postcode], ["district", areas.district], ["municipality", areas.municipality], ["county", areas.county], ["state", areas.state_name], ["country", areas.country_name]] as [what, value] (what)}
            {#if value}<dt>{what}</dt><dd>{value}</dd>{/if}
          {/each}
          {#if areas.protected.length}
            <dt>protected</dt><dd>{areas.protected.map((p) => p.name).join(", ")}</dd>
          {/if}
        {/if}
        {#if located.address_of_building && located.address}
          <dt>building</dt><dd>{located.address.label}</dd>
        {/if}
        {#if located.road}
          {@const road = located.road}
          <dt>street</dt>
          <dd>
            {[road.name, road.number].filter(Boolean).join(", ") || road.class}{#if road.kilometre != null}, km {road.kilometre}{/if}
            <span class="quality">{Math.round(road.distance)} m</span>
          </dd>
        {/if}
        {#if located.objects.length}
          <dt>nearby</dt>
          <dd>
            {#each located.objects as object, i (i)}
              <div>{object.name} <span class="quality">{Math.round(object.distance ?? 0)} m</span></div>
            {/each}
          </dd>
        {/if}
      </dl>
    </section>
  {/if}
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
          {hit.lat.toFixed(5)}, {hit.lon.toFixed(5)}{#if hit.state}&nbsp;· {hit.state}{/if}{#if hit.county && hit.county !== hit.place}&nbsp;· {hit.county}{/if} · {hit.sources.join(", ")}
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
  <footer class="licences"><a href="/licenses.txt">Licences</a></footer>
</main>
