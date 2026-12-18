// SPDX-License-Identifier: MIT
//! What birdokulo 0.3.1 added on the web, as in the C ABI 1.6: whether the camera moves by itself.

use wasm_bindgen::prelude::*;

use crate::WebMap;

#[wasm_bindgen]
impl WebMap {
    /// Whether the camera moves by itself (a flight or a fling), as `birdokulo_map_is_moving`: unlike `is_animating`
    /// false while only labels fade. Direct moves (a host's gestures) are the host's to know; `view_revision` counts
    /// them.
    pub fn is_moving(&self) -> bool {
        self.map.is_moving()
    }
}
