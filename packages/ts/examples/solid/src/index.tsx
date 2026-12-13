// SPDX-License-Identifier: AGPL-3.0-or-later
import { render } from "solid-js/web";
import App from "./App";
import Grid from "./Grid";
import "./style.css";

// `?maps=N`: N maps on one page (Grid.tsx; with `?bench` measured with the WASM module directly, bench.ts);
// otherwise the map with search.
const params = new URLSearchParams(location.search);
const maps = Number(params.get("maps")) || 0;
const root = document.getElementById("root")!;
if (params.has("bench")) import("./bench").then((b) => b.bench(root));
else render(() => (maps > 0 ? <Grid count={maps} /> : <App />), root);
