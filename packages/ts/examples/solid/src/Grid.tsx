// SPDX-License-Identifier: AGPL-3.0-or-later
// Several maps on one page (`?maps=N`, docs/map.md "Several maps on one device"): N maps in a grid, each a little
// elsewhere in Berlin. `?share` makes them share one device (WebGPU, or with `?gl` one WebGL 2 context), without it
// each has its own. `window.birdokuloGrid` is for measuring from the console or a test: `bench(ms)` turns every map
// for `ms` and gives the page's frame interval and the time the maps took to draw, `remove(n)` destroys the last n
// maps, `add()` puts one more map into the first cell (e.g. after the shared context was lost), `memory()` sums what
// the maps report.
import { BirdokuloMap, MapError } from "@birdokulo/sdk";
import { createSignal, onCleanup, onMount } from "solid-js";

interface Bench {
  frames: number;
  intervalMedian: number;
  intervalP95: number;
  /** Sum over the maps of each one's median `render()` time (ms): what one page frame costs. */
  renderSum: number;
}

export default function Grid(props: { count: number }) {
  let host!: HTMLDivElement;
  const maps: BirdokuloMap[] = [];
  const medians = new Map<BirdokuloMap, number>();
  const [status, setStatus] = createSignal("starting…");
  const params = new URLSearchParams(location.search);
  const cols = Math.ceil(Math.sqrt(props.count));

  const create = (cell: HTMLElement, i: number): Promise<BirdokuloMap> => {
    const map: Promise<BirdokuloMap> = BirdokuloMap.create(cell, {
      archive: params.get("archive") ?? undefined,
      forceWebgl: params.has("gl"),
      shareDevice: params.has("share"),
      view: { lon: 13.36 + (i % cols) * 0.012, lat: 52.53 - Math.floor(i / cols) * 0.008, zoom: 15.5 },
      pitch: 45,
      onChange: async (s) => {
        const m = /frame ([\d.]+) ms/.exec(s.stats);
        if (m) medians.set(await map, Number(m[1]));
      },
      onError: (e) => setStatus(`map ${i} stopped: ${e.kind}: ${e.message}`),
    });
    return map;
  };

  onMount(async () => {
    const started = performance.now();
    const cells = [...host.children] as HTMLElement[];
    for (let i = 0; i < props.count; i++) {
      try {
        maps.push(await create(cells[i], i));
      } catch (e) {
        setStatus(`map ${i}: ${e instanceof MapError ? `${e.kind}: ${e.message}` : e}`);
        return;
      }
    }
    await Promise.all(maps.map((m) => m.idle()));
    setStatus(`${maps.length} maps, ${params.has("share") ? "shared" : "own devices"}, ready in ` +
      `${Math.round(performance.now() - started)} ms`);
    document.body.dataset.ready = "1";
  });
  onCleanup(() => maps.forEach((m) => m.destroy()));

  const bench = (ms = 3000): Promise<Bench> =>
    new Promise((resolve) => {
      medians.clear();
      const times: number[] = [];
      const start = performance.now();
      let last = start;
      const step = (now: number) => {
        times.push(now - last);
        last = now;
        for (const m of maps) m.setOrientation(45, (now - start) * 0.02);
        if (now - start < ms) requestAnimationFrame(step);
        else {
          const sorted = times.slice(2).sort((a, b) => a - b);
          resolve({
            frames: sorted.length,
            intervalMedian: sorted[sorted.length >> 1],
            intervalP95: sorted[Math.floor(sorted.length * 0.95)],
            renderSum: [...medians.values()].reduce((a, b) => a + b, 0),
          });
        }
      };
      requestAnimationFrame(step);
    });
  const remove = (n: number) => {
    for (const m of maps.splice(Math.max(0, maps.length - n))) {
      medians.delete(m);
      m.destroy();
    }
    return maps.length;
  };
  const add = async () => {
    const cell = host.children[0] as HTMLElement;
    cell.querySelector("canvas")?.remove();
    maps.push(await create(cell, maps.length));
    setStatus(`map ${maps.length - 1} added`);
    return maps.length;
  };
  const memory = () =>
    maps.map((m) => m.memory()).reduce((a, r) => ({ tiles: a.tiles + r.tileBytes, fixed: a.fixed + r.fixedBytes }),
      { tiles: 0, fixed: 0 });
  (window as unknown as { birdokuloGrid: unknown }).birdokuloGrid = { bench, remove, add, memory, count: () => maps.length };

  return (
    <>
      <div ref={host} class="grid" style={{ "grid-template-columns": `repeat(${cols}, 1fr)` }}>
        {Array.from({ length: props.count }, () => <div class="cell" />)}
      </div>
      <div class="grid-status">{status()}</div>
    </>
  );
}
