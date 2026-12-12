// SPDX-License-Identifier: MIT
//! The host layers on the web (`docs/map.md`, "Host layers"): the same calls as the C ABI's
//! `birdokulo_map_layer_*`, `_cluster_*`, `_symbol_*`, `_raster_*`, `_pick` and `_metres_per_pixel`, with typed arrays:
//! ids as `BigUint64Array`, coordinates as `Float64Array`, offsets, tokens and colours as `Uint32Array`. Errors are
//! thrown as strings.

use birdokulo_map::format::TileId;
use birdokulo_map::{HitKind, LayerError, LayerKind, Shape};
use wasm_bindgen::prelude::*;

use crate::WebMap;

fn js(e: LayerError) -> JsValue {
    JsValue::from_str(&e.to_string())
}

fn set(o: &js_sys::Object, key: &str, value: JsValue) {
    let _ = js_sys::Reflect::set(o, &JsValue::from_str(key), &value);
}

#[wasm_bindgen]
impl WebMap {
    /// A new layer: `kind` 0 points, 1 lines, 2 polygons, 3 raster. Returns its id.
    pub fn layer_add(&mut self, kind: u32) -> Result<u32, JsValue> {
        let kind = LayerKind::from_code(kind).ok_or_else(|| JsValue::from_str("no such kind of layer"))?;
        Ok(self.map.layer_add(kind))
    }

    pub fn layer_remove(&mut self, layer: u32) -> bool {
        self.map.layer_remove(layer)
    }

    /// The layers' ids in drawing order.
    pub fn layer_ids(&self) -> Vec<u32> {
        self.map.layer_ids()
    }

    pub fn layer_set_order(&mut self, layer: u32, position: u32) -> bool {
        self.map.layer_set_order(layer, position as usize)
    }

    pub fn layer_len(&self, layer: u32) -> u32 {
        self.map.layer_len(layer) as u32
    }

    pub fn layer_set_points(
        &mut self,
        layer: u32,
        ids: &[u64],
        lon_lat: &[f64],
        tokens: &[u32],
    ) -> Result<(), JsValue> {
        self.map.layer_set_points(layer, ids, lon_lat, tokens).map_err(js)
    }

    pub fn layer_set_lines(
        &mut self,
        layer: u32,
        ids: &[u64],
        offsets: &[u32],
        lon_lat: &[f64],
        tokens: &[u32],
    ) -> Result<(), JsValue> {
        self.map.layer_set_lines(layer, ids, offsets, lon_lat, tokens).map_err(js)
    }

    pub fn layer_set_polygons(
        &mut self,
        layer: u32,
        ids: &[u64],
        polygon_offsets: &[u32],
        ring_offsets: &[u32],
        lon_lat: &[f64],
        tokens: &[u32],
    ) -> Result<(), JsValue> {
        self.map.layer_set_polygons(layer, ids, polygon_offsets, ring_offsets, lon_lat, tokens).map_err(js)
    }

    pub fn layer_remove_features(&mut self, layer: u32, ids: &[u64]) -> Result<u32, JsValue> {
        self.map.layer_remove_features(layer, ids).map(|n| n as u32).map_err(js)
    }

    pub fn layer_clear(&mut self, layer: u32) -> Result<(), JsValue> {
        self.map.layer_clear(layer).map_err(js)
    }

    /// Changes a layer's look (JSON; keys left out keep their value).
    pub fn layer_set_style(&mut self, layer: u32, json: &str) -> Result<(), JsValue> {
        self.map.layer_set_style(layer, json).map_err(js)
    }

    /// The token → colour table, `0xRRGGBBAA` each.
    pub fn layer_set_colors(&mut self, layer: u32, rgba: &[u32]) -> Result<(), JsValue> {
        self.map.layer_set_colors(layer, rgba).map_err(js)
    }

    pub fn layer_select(&mut self, layer: u32, ids: &[u64]) -> Result<(), JsValue> {
        self.map.layer_select(layer, ids).map_err(js)
    }

    pub fn layer_set_visible(&mut self, layer: u32, visible: bool) -> Result<(), JsValue> {
        self.map.layer_set_visible(layer, visible).map_err(js)
    }

    pub fn layer_set_labels(&mut self, layer: u32, ids: &[u64], texts: Vec<String>) -> Result<(), JsValue> {
        let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
        self.map.layer_set_labels(layer, ids, &texts).map_err(js)
    }

    pub fn layer_move_point(&mut self, layer: u32, id: u64, lon: f64, lat: f64) -> Result<bool, JsValue> {
        self.map.layer_move_point(layer, id, lon, lat).map_err(js)
    }

    pub fn cluster_expansion_zoom(&self, layer: u32, cluster: u64) -> Option<u8> {
        self.map.cluster_expansion_zoom(layer, cluster)
    }

    pub fn cluster_leaves(&self, layer: u32, cluster: u64, limit: u32) -> Vec<u64> {
        self.map.cluster_leaves(layer, cluster, limit as usize)
    }

    /// An image symbol: RGBA (straight alpha), `ratio` pixels per logical pixel.
    pub fn symbol_add_image(
        &mut self,
        id: u32,
        rgba: &[u8],
        width: u32,
        height: u32,
        ratio: f32,
    ) -> Result<(), JsValue> {
        self.map.symbol_add_image(id, rgba, width, height, ratio).map_err(js)
    }

    /// A shape symbol: `shape` 0 circle, 1 square, 2 triangle, 3 diamond, 4 pin, 5 star, 6 cross.
    pub fn symbol_add_shape(
        &mut self,
        id: u32,
        shape: u32,
        size: f32,
        fill: u32,
        stroke: u32,
        stroke_width: f32,
    ) -> Result<(), JsValue> {
        let shape = Shape::from_code(shape).ok_or_else(|| JsValue::from_str("no such shape"))?;
        self.map.symbol_add_shape(id, shape, size, fill, stroke, stroke_width).map_err(js)
    }

    pub fn symbol_remove(&mut self, id: u32) -> bool {
        self.map.symbol_remove(id)
    }

    pub fn raster_add(&mut self, min_level: u8, max_level: u8) -> u32 {
        self.map.raster_add(min_level.min(22), max_level.min(22))
    }

    /// Raster tiles to fetch now: `layer, z, x, y` for each.
    pub fn raster_requests(&mut self) -> Vec<u32> {
        self.map.raster_requests().into_iter().flat_map(|(l, t)| [l, t.z as u32, t.x, t.y]).collect()
    }

    /// A raster tile's pixels, RGBA with straight alpha (as `ImageData` has them).
    #[allow(clippy::too_many_arguments)]
    pub fn raster_loaded(
        &mut self,
        layer: u32,
        z: u8,
        x: u32,
        y: u32,
        rgba: &[u8],
        width: u32,
        height: u32,
    ) -> Result<(), JsValue> {
        self.map.raster_loaded(layer, TileId::new(z.min(22), x, y), rgba, width, height).map_err(js)
    }

    pub fn raster_missing(&mut self, layer: u32, z: u8, x: u32, y: u32) -> Result<(), JsValue> {
        self.map.raster_missing(layer, TileId::new(z.min(22), x, y)).map_err(js)
    }

    /// Features at `x, y` (logical pixels) within `radius`, topmost first: objects `{layer, id (bigint), kind
    /// ("point", "line", "polygon", "cluster"), count, expansion_zoom (or undefined), leaves (BigUint64Array)}`.
    pub fn pick(&self, x: f64, y: f64, radius: f64, max_leaves: u32) -> js_sys::Array {
        self.map
            .pick(x, y, radius, max_leaves as usize)
            .into_iter()
            .map(|h| {
                let o = js_sys::Object::new();
                set(&o, "layer", JsValue::from(h.layer));
                set(&o, "id", JsValue::from(h.id));
                let kind = match h.kind {
                    HitKind::Point => "point",
                    HitKind::Line => "line",
                    HitKind::Polygon => "polygon",
                    HitKind::Cluster => "cluster",
                };
                set(&o, "kind", JsValue::from_str(kind));
                set(&o, "count", JsValue::from(h.count));
                set(&o, "expansion_zoom", h.expansion_zoom.map_or(JsValue::UNDEFINED, JsValue::from));
                set(&o, "leaves", js_sys::BigUint64Array::from(h.leaves.as_slice()).into());
                JsValue::from(o)
            })
            .collect()
    }

    /// Metres per logical pixel at the centre of the view (across the screen).
    pub fn metres_per_pixel(&self) -> f64 {
        self.map.metres_per_pixel()
    }
}
