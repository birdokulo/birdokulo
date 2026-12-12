// SPDX-License-Identifier: AGPL-3.0-or-later
// Theme switcher: the built-in themes of the engine (cigno, korvo, amtlich) and a style file of one's
// own (JSON, format in docs/map.md, "Styles and themes"; read locally, nothing is uploaded).
// `?theme=<id>` picks a built-in theme on load. The page's own controls follow the theme's background.
import { createSignal, For, onMount, Show } from "solid-js";
import type { MapHandle } from "./MapView";

const CUSTOM = "custom";

export default function ThemePicker(props: { map: MapHandle }) {
  const themes = props.map.themes();
  const [current, setCurrent] = createSignal(themes[0]?.id ?? "");
  const [custom, setCustom] = createSignal<string>();
  const [error, setError] = createSignal<string>();
  let file!: HTMLInputElement;

  /** Matches the page (background, light or dark controls) to the theme the map now has. */
  const follow = () => {
    const [, , background, shade] = props.map.theme();
    if (background) document.documentElement.style.setProperty("--map-background", background);
    document.documentElement.dataset.shade = shade ?? "light";
  };

  const pick = (id: string) => {
    if (id === CUSTOM) {
      file.click();
      return;
    }
    props.map.setTheme(id);
    setCurrent(id);
    setError(undefined);
    follow();
    const url = new URL(location.href);
    url.searchParams.set("theme", id);
    history.replaceState(null, "", url);
  };

  const load = async () => {
    const f = file.files?.[0];
    file.value = "";
    if (!f) return;
    try {
      props.map.loadTheme(await f.text());
      setCustom(props.map.theme()[1] || f.name);
      setCurrent(CUSTOM);
      setError(undefined);
      follow();
    } catch (e) {
      setError(`${f.name}: ${e}`);
    }
  };

  onMount(() => {
    const wanted = new URLSearchParams(location.search).get("theme");
    if (wanted && themes.some((t) => t.id === wanted)) pick(wanted);
    else if (wanted) setError(`unknown theme "${wanted}"`);
    follow();
  });

  return (
    <div class="themes" onPointerDown={(e) => e.stopPropagation()}>
      <select title="Map theme" value={current()} onChange={(e) => pick(e.currentTarget.value)}>
        <For each={themes}>{(t) => <option value={t.id}>{t.name}</option>}</For>
        <option value={CUSTOM}>{custom() ? `${custom()} (file)` : "Load style file…"}</option>
      </select>
      <input ref={file} type="file" accept=".json,application/json" hidden onChange={load} />
      <Show when={error()}>
        <div class="error" title={error()}>
          {error()}
        </div>
      </Show>
    </div>
  );
}
