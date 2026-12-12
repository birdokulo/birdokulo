// SPDX-License-Identifier: AGPL-3.0-or-later
// Host layers in the demo (`?layers`, or `?layers=<points>`): a few thousand random points around the view's centre,
// clustered and coloured by token, some polygons with holes; a click shows what is under the pointer (a cluster
// zooms in to where it splits), and selects it. The data is made up here – nothing is loaded.
import type { BirdokuloMap, LayerHit } from "@birdokulo/sdk";

/** A small seeded random generator, so that every load shows the same data. */
function random(seed: number): () => number {
  let s = seed >>> 0;
  return () => {
    s = (s + 0x6d2b79f5) >>> 0;
    let t = s;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

export function showHostLayers(map: BirdokuloMap, host: HTMLElement, count: number): void {
  const [lon, lat] = map.view();
  const rand = random(7);
  const spread = 0.08;

  // Polygons: squares with a hole in every third.
  const polygons = map.addLayer("polygons", { opacity: 0.35, width: 1.5, stroke: "#1d4ed8", color: "#60a5fa",
    selected: { color: "#f59e0b", stroke: "#b45309", width: 3 } });
  const polygonIds: number[] = [];
  const polygonOffsets = [0];
  const ringOffsets = [0];
  const ring: number[] = [];
  const square = (x: number, y: number, r: number) => {
    ring.push(x - r, y - r, x + r, y - r, x + r, y + r, x - r, y + r);
    ringOffsets.push(ring.length / 2);
  };
  for (let i = 0; i < 300; i++) {
    const [x, y, r] = [lon + (rand() - 0.5) * spread * 2, lat + (rand() - 0.5) * spread, 0.001 + rand() * 0.003];
    square(x, y, r);
    if (i % 3 === 0) square(x, y, r / 2.5);
    polygonIds.push(i + 1);
    polygonOffsets.push(ringOffsets.length - 1);
  }
  map.setPolygons(polygons, polygonIds, polygonOffsets, ringOffsets, ring);

  // Points: tokens 0 to 3 pick colour and symbol; clustered up to z15.
  const points = map.addLayer("points", {
    colors: ["#dc2626", "#16a34a", "#9333ea", "#ea580c"],
    radius: 5,
    stroke: "#ffffff",
    stroke_width: 1.5,
    symbols: [null, null, 1, 1],
    anchor: "bottom",
    cluster: { radius: 50, max_zoom: 15, color: "#0f766e", text: "#ffffff" },
    selected: { color: "#facc15", radius: 8 },
    label: { size: 12, priority: "under", min_zoom: 15 },
  });
  map.addShapeSymbol(1, "pin", 22, { stroke: "#ffffff", strokeWidth: 1.5 });
  const ids: number[] = [];
  const lonLat: number[] = [];
  const tokens: number[] = [];
  for (let i = 0; i < count; i++) {
    // Denser towards the centre, so that clusters of every size show.
    const [a, d] = [rand() * Math.PI * 2, Math.pow(rand(), 1.5) * spread];
    ids.push(i + 1);
    lonLat.push(lon + Math.cos(a) * d * 1.6, lat + Math.sin(a) * d);
    tokens.push(i % 4);
  }
  map.setPoints(points, ids, lonLat, tokens);
  map.setLabels(points, ids.slice(0, 500), ids.slice(0, 500).map((id) => `P${id}`));

  const info = document.createElement("div");
  info.className = "hits";
  info.textContent = `${count} points, 300 polygons – click one`;
  host.append(info);

  const describe = (h: LayerHit) =>
    h.kind === "cluster" ? `cluster of ${h.count} (splits at z${h.expansion_zoom})` : `${h.kind} ${h.id}`;
  let down: { x: number; y: number } | undefined;
  host.addEventListener("pointerdown", (e) => (down = { x: e.clientX, y: e.clientY }));
  host.addEventListener("click", (e) => {
    // A drag is not a click.
    if (!down || Math.hypot(e.clientX - down.x, e.clientY - down.y) > 4) return;
    const r = host.getBoundingClientRect();
    const start = performance.now();
    const hits = map.pick(e.clientX - r.left, e.clientY - r.top, 6, 5);
    const ms = performance.now() - start;
    info.textContent = hits.length
      ? `${hits.slice(0, 3).map(describe).join(" · ")}${hits.length > 3 ? ` · +${hits.length - 3}` : ""} (${ms.toFixed(1)} ms)`
      : `nothing here (${ms.toFixed(1)} ms) · ${map.metresPerPixel().toFixed(2)} m/px`;
    const top = hits[0];
    map.select(points, top?.layer === points && top.kind === "point" ? [top.id] : []);
    map.select(polygons, top?.layer === polygons ? [top.id] : []);
    if (top?.kind === "cluster" && top.expansion_zoom !== undefined) {
      const [, , zoom] = map.view();
      const [lon, lat] = map.unproject([e.clientX - r.left, e.clientY - r.top]);
      map.setView(lon, lat, Math.max(zoom, top.expansion_zoom + 0.2));
    }
  });
}
