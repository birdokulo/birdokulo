// SPDX-License-Identifier: MIT
//! Split maps on the web, as in the C ABI 1.3 (birdokulo 0.2.2; `docs/map.md`, "Split maps: base and 3D add-on"):
//! 3D add-ons laid over the base tile set. Fetch add-on tiles as base tiles: `addon_requests()` gives
//! `[addon, z, x, y, …]`; answer each with `addon_loaded` or `addon_missing`.

use birdokulo_map::format::TileId;
use wasm_bindgen::prelude::*;

use crate::WebMap;

#[wasm_bindgen]
impl WebMap {
    /// Lays a 3D add-on over the map (its `meta.json`, `"layer": "3d"`); returns its id. Throws with the reason.
    pub fn addon_add(&mut self, meta_json: &str) -> Result<u32, JsValue> {
        self.map.add_addon(meta_json).map_err(|e| JsValue::from_str(&e))
    }

    /// Removes an add-on; false if there is none of that id.
    pub fn addon_remove(&mut self, addon: u32) -> bool {
        self.map.remove_addon(addon)
    }

    /// Add-on tiles to fetch now: `[addon, z, x, y, …]`.
    pub fn addon_requests(&mut self) -> Vec<u32> {
        self.map.addon_requests().into_iter().flat_map(|(a, t)| [a, t.z as u32, t.x, t.y]).collect()
    }

    /// A fetched add-on tile (bytes as fetched). Throws if the tile it completes could not be put together.
    pub fn addon_loaded(&mut self, addon: u32, z: u8, x: u32, y: u32, bytes: &[u8]) -> Result<(), JsValue> {
        self.map.addon_loaded(addon, TileId::new(z, x, y), bytes).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    /// An add-on tile that does not exist or could not be fetched.
    pub fn addon_missing(&mut self, addon: u32, z: u8, x: u32, y: u32) {
        self.map.addon_missing(addon, TileId::new(z, x, y));
    }
}
