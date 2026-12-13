// SPDX-License-Identifier: AGPL-3.0-or-later
// `?bench&maps=N` measures several maps on one page with the WASM module used directly (docs/map.md, "Several maps on
// one device"): `share` one device (WebGPU, or with `gl` one WebGL 2 context; `copy=draw` copies frames with
// drawImage instead of handing them over as ImageBitmap), without it a device or context per map. It makes the maps,
// loads their tiles, then draws `frames` page frames back to back (every map turned a little each) and waits for the
// GPU at the end by reading one frame back. `window.birdokuloBench` keeps the maps for further checks.
import init, { WebContext, WebMap } from "../../../src/pkg/birdokulo_map_wasm.js";
import { serverSource } from "@birdokulo/sdk";

export async function bench(root: HTMLElement): Promise<void> {
  const params = new URLSearchParams(location.search);
  const count = Number(params.get("maps")) || 4;
  const frames = Number(params.get("frames")) || 60;
  const gl = params.has("gl");
  const t0 = Date.now();
  await init();
  const source = serverSource("/tiles");
  const meta = await source.meta();
  const cols = Math.ceil(Math.sqrt(count));
  root.innerHTML = "";
  root.className = "grid";
  root.style.gridTemplateColumns = `repeat(${cols}, 1fr)`;
  const out = document.createElement("pre");
  out.className = "grid-status";
  const ratio = window.devicePixelRatio || 1;
  const cells = Array.from({ length: count }, () => {
    const cell = document.createElement("div");
    cell.className = "cell";
    root.append(cell);
    return cell;
  });
  root.append(out);
  let context: WebContext | undefined;
  if (params.has("share")) {
    context = gl ? await WebContext.create_webgl() : await WebContext.create();
    if (params.get("copy")) context.set_copy_mode(params.get("copy")!);
  }
  const maps: WebMap[] = [];
  const created: number[] = [];
  for (let i = 0; i < count; i++) {
    const canvas = document.createElement("canvas");
    canvas.width = Math.round(cells[i].clientWidth * ratio);
    canvas.height = Math.round(cells[i].clientHeight * ratio);
    cells[i].append(canvas);
    const t = performance.now();
    const map = context
      ? WebMap.create_in(context, canvas, ratio, meta.maxzoom ?? 14)
      : await WebMap.create(canvas, ratio, meta.maxzoom ?? 14, gl);
    map.set_meta(JSON.stringify(meta));
    map.set_view(13.36 + (i % cols) * 0.012, 52.53 - Math.floor(i / cols) * 0.008, 15.5);
    map.set_orientation(45, 0);
    try {
      map.render();
    } catch { /* counted below */ }
    created.push(performance.now() - t);
    maps.push(map);
  }
  // Load every map's tiles.
  for (let round = 0, busy = true; round < 400 && busy; round++) {
    busy = false;
    await Promise.all(maps.map(async (m) => {
      const want = m.requests();
      if (want.length > 0 || m.loading() || m.needs_redraw()) busy = true;
      const jobs = [];
      for (let i = 0; i < want.length; i += 3) {
        const [z, x, y] = [want[i], want[i + 1], want[i + 2]];
        jobs.push(source.tile(z, x, y, meta.version ?? 0).then((b) => (b ? m.tile_loaded(z, x, y, b) : m.tile_missing(z, x, y)),
          () => m.tile_missing(z, x, y)));
      }
      await Promise.all(jobs);
      try {
        if (m.needs_redraw()) m.render();
      } catch { /* a lost map */ }
    }));
    await new Promise((r) => setTimeout(r, 0));
  }
  const errors = () => maps.map((m) => m.error()).filter((e) => e !== undefined).length;
  // Page frames back to back.
  const start = performance.now();
  for (let f = 0; f < frames; f++) {
    for (const m of maps) {
      m.rotate_tilt(1, 0);
      try {
        m.render();
      } catch { /* a lost map */ }
    }
  }
  await maps[maps.length - 1].capture().png();
  const frame = (performance.now() - start) / frames;
  const memory = maps.map((m) => m.memory()).reduce((a, r) => [a[0] + r[3], a[1] + r[4]], [0, 0]);
  const result = {
    mode: `${context ? "shared" : "own"} ${maps[0].backend()}${params.get("copy") ? ` copy=${params.get("copy")}` : ""}`,
    maps: count,
    size: `${maps.length ? `${cells[0].clientWidth}×${cells[0].clientHeight}` : ""} @${ratio}`,
    createMedianMs: [...created].sort((a, b) => a - b)[created.length >> 1],
    pageFrameMs: frame,
    perMapMs: frame / count,
    lostMaps: errors(),
    tileMB: memory[0] / 1048576,
    fixedMB: memory[1] / 1048576,
    /** Wall clock at the start and the end (s), to line up outside measurements of the browser's GPU process. */
    clock: [t0 / 1000, Date.now() / 1000],
    heapMB: ((performance as unknown as { memory?: { usedJSHeapSize: number } }).memory?.usedJSHeapSize ?? NaN) / 1048576,
  };
  out.textContent = JSON.stringify(result, null, 1);
  document.body.dataset.ready = "1";
  (window as unknown as { birdokuloBench: unknown }).birdokuloBench = { result, maps, context, errors };
}
