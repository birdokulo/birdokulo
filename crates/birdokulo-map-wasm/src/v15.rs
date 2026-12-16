// SPDX-License-Identifier: MIT
//! What birdokulo 0.2.6 added on the web, as in the C ABI 1.5: labels that fade in and out across frames.

use wasm_bindgen::prelude::*;

use crate::WebMap;

#[wasm_bindgen]
impl WebMap {
    /// Labels fade in and out over `ms` milliseconds (0: at once; default 200) – since 0.3.0 the host's labels and the
    /// marker too –, as `birdokulo_map_set_label_fade`;
    /// returns the duration in effect. While they fade, `needs_redraw` and `is_animating` say so.
    pub fn set_label_fade(&mut self, ms: f64) -> f64 {
        self.map.set_label_fade(ms);
        self.map.label_fade()
    }

    pub fn label_fade(&self) -> f64 {
        self.map.label_fade()
    }
}
