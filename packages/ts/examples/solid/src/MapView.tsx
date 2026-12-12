// SPDX-License-Identifier: AGPL-3.0-or-later
// The map as a Solid component: @birdokulo/sdk draws it and handles input; this adds the buttons (2D/3D, north up,
// look straight down) and the line of measurements, and takes the first view from the address:
// `?lon=&lat=&zoom=&pitch=&bearing=`, `?labels=` (label layers), `?terrain=` (exaggeration), `?gl` (WebGL 2),
// `?archive=<url>` (one archive read with range requests instead of the tile server under /tiles), `?2d` (a flat map
// with north up, no turning or tilting), `?layers` (host layers: random points and polygons, hit test on click).
import { BirdokuloMap, MapError } from "@birdokulo/sdk";
import { createSignal, onCleanup, onMount } from "solid-js";
import { showHostLayers } from "./hostLayers";

export interface MapHandle {
  showPlace(lon: number, lat: number, zoom: number): void;
  /** Resolves once no tile is loading and the last frame is drawn. */
  idle(): Promise<void>;
  /** Themes (see ThemePicker.tsx): built-in ids and names, switch, load a style (throws why it is invalid). */
  themes(): { id: string; name: string }[];
  setTheme(id: string): void;
  loadTheme(json: string): void;
  /** The current theme: `[id, name, background, "dark" | "light"]`. */
  theme(): string[];
}

export default function MapView(props: { ref?: (h: MapHandle) => void; onAttribution?: (text: string) => void }) {
  let host!: HTMLDivElement;
  let map: BirdokuloMap | undefined;
  let attribution = "";
  const [stats, setStats] = createSignal("starting…");
  const [bearing, setBearing] = createSignal(0);
  const [pitch, setPitch] = createSignal(0);
  const [footprints, setFootprints] = createSignal(false);

  onMount(async () => {
    const params = new URLSearchParams(location.search);
    const num = (k: string) => (params.has(k) ? Number(params.get(k)) : undefined);
    const [lon, lat] = [num("lon"), num("lat")];
    try {
      map = await BirdokuloMap.create(host, {
        archive: params.get("archive") ?? undefined,
        forceWebgl: params.has("gl"),
        view: lon !== undefined && lat !== undefined ? { lon, lat, zoom: num("zoom") } : undefined,
        pitch: num("pitch"),
        bearing: num("bearing"),
        labels: num("labels"),
        terrain: num("terrain"),
        twoD: params.has("2d"),
        onError: (e) => setStats(`the map stopped: ${e.message}`),
        onChange: (s) => {
          setStats(s.stats);
          setPitch(s.pitch);
          setBearing(s.bearing);
          setFootprints(s.footprints);
          if (s.attribution !== attribution) {
            attribution = s.attribution;
            props.onAttribution?.(s.attribution);
          }
        },
      });
    } catch (e) {
      // A permanent MapError (no adapter, limits, device): an app would show something else here.
      setStats(e instanceof MapError ? `no map on this GPU (${e.kind}): ${e.message}` : `no map: ${e}`);
      return;
    }
    const m = map;
    if (params.has("layers")) showHostLayers(m, host, Number(params.get("layers")) || 5000);
    props.ref?.({
      showPlace: (lon, lat, zoom) => m.showPlace(lon, lat, zoom),
      idle: () => m.idle(),
      themes: () => BirdokuloMap.themes(),
      setTheme: (id) => m.setTheme(id),
      loadTheme: (json) => m.loadTheme(json),
      theme: () => m.theme(),
    });
  });
  onCleanup(() => map?.destroy());

  // 2D/3D concerns what is drawn (footprints on flat terrain, or bodies on the terrain); the camera stays free.
  const toggleBuildings = () => map && setFootprints(map.setFootprints(!footprints()));
  const north = () => map?.setOrientation(pitch(), 0);
  const lookDown = () => map?.setOrientation(0, bearing());

  return (
    <div class="map" ref={host}>
      <div class="controls">
        <button title={footprints() ? "Buildings and terrain in 3D" : "Flat: footprints, no terrain (2D)"} onClick={toggleBuildings}>
          {footprints() ? "3D" : "2D"}
        </button>
        <button title="North up" onClick={north}>
          <span style={{ display: "inline-block", transform: `rotate(${-bearing()}deg)` }}>↑</span>
        </button>
        <button title="Look straight down" onClick={lookDown} disabled={pitch() <= 0.01}>
          ⤓
        </button>
      </div>
      <div class="stats">{stats()}</div>
    </div>
  );
}
