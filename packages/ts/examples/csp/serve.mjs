// SPDX-License-Identifier: AGPL-3.0-or-later
// Serves the CSP test page and the SDK as built (packages/ts/dist) with a strict Content Security Policy, and tiles
// below /tiles: from a directory (`--tiles <dir>`, written by `birdokulo-map-prep build`) or, without one, a
// meta.json and no tiles. `--policy <text>` sends another policy (to see what fails without a directive).
// Usage: node examples/csp/serve.mjs [--port 8771] [--tiles <dir>] [--policy <text>]
import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
import { extname, join, normalize, resolve } from "node:path";
import { fileURLToPath } from "node:url";

// What the SDK needs, and nothing more (docs/map.md, "Content Security Policy").
export const POLICY = [
  "default-src 'none'",
  "script-src 'self' 'wasm-unsafe-eval'",
  "connect-src 'self'",
  "style-src 'self'",
  "base-uri 'none'",
  "form-action 'none'",
  "frame-ancestors 'none'",
].join("; ");

const root = resolve(fileURLToPath(new URL("../..", import.meta.url)));
const args = process.argv.slice(2);
const arg = (name) => (args.includes(name) ? args[args.indexOf(name) + 1] : undefined);
const port = Number(arg("--port") ?? 8771);
const tiles = arg("--tiles");
const policy = arg("--policy") ?? POLICY;
const types = { ".html": "text/html; charset=utf-8", ".js": "text/javascript", ".css": "text/css", ".wasm": "application/wasm", ".json": "application/json", ".bmt": "application/octet-stream" };
const meta = JSON.stringify({ version: 8, maxzoom: 14, bounds: [13.0, 52.3, 13.8, 52.7] });

/** A path below `base`, or undefined if it leaves it. */
const inside = (base, path) => {
  const full = normalize(join(base, path));
  return full.startsWith(base) ? full : undefined;
};

createServer(async (req, res) => {
  const path = decodeURIComponent(new URL(req.url, "http://localhost").pathname);
  let file;
  if (path === "/") file = join(root, "examples/csp/index.html");
  else if (path.startsWith("/dist/") || path.startsWith("/examples/csp/")) file = inside(root, path);
  else if (path.startsWith("/tiles/") && tiles) file = inside(resolve(tiles), path.slice("/tiles".length));
  const headers = { "Content-Security-Policy": policy, "X-Content-Type-Options": "nosniff" };
  if (path === "/tiles/meta.json" && !tiles) {
    res.writeHead(200, { ...headers, "Content-Type": types[".json"] }).end(meta);
    return;
  }
  try {
    if (!file) throw new Error("not found");
    const body = await readFile(file);
    res.writeHead(200, { ...headers, "Content-Type": types[extname(file)] ?? "application/octet-stream" }).end(body);
  } catch {
    res.writeHead(404, headers).end();
  }
}).listen(port, "127.0.0.1", () => console.log(`http://127.0.0.1:${port}/  (policy: ${policy})`));
