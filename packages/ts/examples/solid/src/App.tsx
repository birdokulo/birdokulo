// SPDX-License-Identifier: AGPL-3.0-or-later
// Demo of the birdokulo map engine on the web: the map from the Rust core (WASM), search via the birdokulo geocoder
// (`GET /api/v1/search`), search as you type. `?q=…` searches on load and shows the first hit (for screenshots).
import { createSignal, For, onCleanup, Show } from "solid-js";
import MapView, { type MapHandle } from "./MapView";
import ThemePicker from "./ThemePicker";

interface Hit {
  label: string;
  lat: number;
  lon: number;
  quality: string;
  sources: string[];
}

const ATTRIBUTION = "© OpenStreetMap contributors, ODbL 1.0";

export default function App() {
  const [query, setQuery] = createSignal("");
  const [hits, setHits] = createSignal<Hit[]>([]);
  const [active, setActive] = createSignal(0);
  const [error, setError] = createSignal<string>();
  const [attribution, setAttribution] = createSignal(ATTRIBUTION);
  const [handle, setHandle] = createSignal<MapHandle>();
  let map: MapHandle | undefined;
  let timer: number | undefined;
  let controller: AbortController | undefined;

  const search = async (text: string): Promise<Hit[]> => {
    controller?.abort();
    if (text.trim().length < 2) {
      setHits([]);
      return [];
    }
    controller = new AbortController();
    try {
      const params = new URLSearchParams({ q: text, limit: "8" });
      const r = await fetch(`/api/v1/search?${params}`, { signal: controller.signal });
      if (!r.ok) throw new Error(`HTTP ${r.status}`);
      const found = (await r.json()) as Hit[];
      setHits(found);
      setActive(0);
      setError(undefined);
      return found;
    } catch (e) {
      if ((e as Error).name !== "AbortError") setError(`geocoder: ${(e as Error).message}`);
      return [];
    }
  };

  const onInput = (text: string) => {
    setQuery(text);
    clearTimeout(timer);
    timer = window.setTimeout(() => search(text), 200);
  };
  onCleanup(() => clearTimeout(timer));

  const select = (hit: Hit, keepList = false) => {
    map?.showPlace(hit.lon, hit.lat, hit.quality === "place" ? 13 : 16.5);
    if (!keepList) setHits([]);
  };

  const onKey = (e: KeyboardEvent) => {
    const list = hits();
    if (e.key === "ArrowDown") setActive((a) => Math.min(a + 1, list.length - 1));
    else if (e.key === "ArrowUp") setActive((a) => Math.max(a - 1, 0));
    else if (e.key === "Enter" && list[active()]) select(list[active()]);
    else if (e.key === "Escape") setHits([]);
    else return;
    e.preventDefault();
  };

  const onMap = async (handle: MapHandle) => {
    map = handle;
    setHandle(handle);
    const q = new URLSearchParams(location.search).get("q");
    if (q) {
      setQuery(q);
      const found = await search(q);
      if (found[0]) select(found[0], true);
      await handle.idle();
      document.body.dataset.ready = "1";
    }
  };

  return (
    <>
      <MapView ref={onMap} onAttribution={setAttribution} />
      <div class="search">
        <input
          type="search"
          placeholder="Search an address or place"
          value={query()}
          onInput={(e) => onInput(e.currentTarget.value)}
          onKeyDown={onKey}
          autocomplete="off"
        />
        <Show when={error()}>
          <div class="error">{error()}</div>
        </Show>
        <Show when={hits().length > 0}>
          <ul>
            <For each={hits()}>
              {(hit, i) => (
                <li>
                  <button classList={{ active: i() === active() }} onClick={() => select(hit)}>
                    <div class="label">{hit.label}</div>
                    <div class="meta">
                      {hit.quality} · {hit.sources.join(", ")}
                    </div>
                  </button>
                </li>
              )}
            </For>
          </ul>
        </Show>
      </div>
      <Show when={handle()}>{(h) => <ThemePicker map={h()} />}</Show>
      <div class="attribution">{attribution()}</div>
    </>
  );
}
