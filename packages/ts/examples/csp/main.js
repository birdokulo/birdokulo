// SPDX-License-Identifier: AGPL-3.0-or-later
// Loads the SDK as built (dist/) under the policy serve.mjs sends, creates a map, waits for it to settle and writes
// what happened into #result: `pass` is true when the WebAssembly core loaded and no request was blocked – a map
// that cannot draw for want of a GPU (a MapError) still passes, the policy was not in its way.
import { BirdokuloMap, MapError } from "/dist/index.js";

const violations = [];
document.addEventListener("securitypolicyviolation", (e) => violations.push({ directive: e.effectiveDirective, blocked: e.blockedURI }));
const result = { pass: false, policyActive: false, wasm: false, map: "", error: "", sources: [], violations: [] };

// The policy is really in force: eval is refused (and reported as a violation, left out below).
try {
  (0, eval)("1");
} catch {
  result.policyActive = true;
}

const params = new URLSearchParams(location.search);
try {
  const map = await BirdokuloMap.create(document.getElementById("map"), {
    tiles: "/tiles",
    forceWebgl: params.has("gl"),
    view: { lon: 13.4, lat: 52.52, zoom: 8 },
  });
  result.wasm = BirdokuloMap.themes().length > 0;
  await Promise.race([map.idle(), new Promise((r) => setTimeout(r, 10000))]);
  result.map = "drawn";
  result.sources = map.sources().map((s) => s.id);
} catch (e) {
  if (e instanceof MapError) {
    // The error came from the WebAssembly core: it loaded.
    result.wasm = true;
    result.map = "no GPU";
    result.error = `${e.kind}: ${e.message}`;
  } else {
    result.error = String(e);
  }
}
// Violations are reported asynchronously.
await new Promise((r) => setTimeout(r, 300));
result.violations = violations.filter((v) => v.blocked !== "eval");
result.pass = result.policyActive && result.wasm && result.violations.length === 0;
document.getElementById("result").textContent = JSON.stringify(result, null, 2);
document.title = result.pass ? "pass" : "fail";
