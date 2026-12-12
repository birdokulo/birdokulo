// SPDX-License-Identifier: AGPL-3.0-or-later
// The web app is built into crates/birdokulo-http/web/, which that crate embeds (and packs for crates.io). In development, `pnpm dev` serves it and passes
// /api on to a `birdokulo serve` running on the usual port.
import { defineConfig } from "vite";
import { svelte } from "@sveltejs/vite-plugin-svelte";

export default defineConfig({
  plugins: [svelte()],
  build: { outDir: "../crates/birdokulo-http/web", emptyOutDir: true, assetsInlineLimit: 0 },
  server: { proxy: { "/api": "http://127.0.0.1:18095" } },
});
