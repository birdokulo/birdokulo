// SPDX-License-Identifier: AGPL-3.0-or-later
// Development: `pnpm dev` serves the app; /tiles goes to the tile server (birdokulo-map-prep serve), /api to the
// birdokulo geocoder – both local, nothing is loaded from elsewhere. `BIRDOKULO_TILES`, `BIRDOKULO_GEOCODER` and `PORT`
// override the defaults (to run a second checkout beside the first).
import { defineConfig } from "vite";
import solid from "vite-plugin-solid";

export default defineConfig({
  plugins: [solid()],
  build: { outDir: "dist", emptyOutDir: true, assetsInlineLimit: 0, target: "es2022" },
  server: {
    // BIRDOKULO_WEB_PORT and BIRDOKULO_TILES move the dev server and the tile server (e.g. for a second checkout).
    port: Number(process.env.BIRDOKULO_WEB_PORT ?? 8096),
    proxy: {
      "/tiles": {
        target: process.env.BIRDOKULO_TILES ?? "http://127.0.0.1:18098",
        rewrite: (p) => p.replace(/^\/tiles/, ""),
      },
      "/api": process.env.BIRDOKULO_GEOCODER ?? "http://127.0.0.1:18097",
    },
  },
});
