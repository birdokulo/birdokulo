// SPDX-License-Identifier: MIT
//! The host layers through the C ABI (ABI 1.2; `docs/map.md`, "Host layers"): layers of the host's points, lines,
//! polygons and raster tiles, clusters, symbols, hit testing, the scale. Input arrives as pointers to plain arrays
//! (the host's own, or the buffer [`birdokulo_map_layer_buffer`] lends); they are copied before the map is touched.
//! Functions answering 0/-1 give the reason for -1 in [`birdokulo_map_layer_error`].

use std::ffi::{CString, c_char};

use birdokulo_map::format::TileId;
use birdokulo_map::{LayerError, LayerKind, Shape};

use crate::{BirdokuloMap, c_string, get};

/// What the layer functions hand out: the lent input buffer, the last error, hits, leaves, raster requests.
#[derive(Debug, Default)]
pub struct Buffers {
    input: Vec<u64>,
    error: CString,
    pick: Vec<u64>,
    leaves: Vec<u64>,
    raster: Vec<u32>,
}

/// A slice from the host, copied; empty for null or zero length.
///
/// SAFETY (for callers): `p` is null or points to `n` readable values.
unsafe fn copy<T: Copy>(p: *const T, n: usize) -> Vec<T> {
    if p.is_null() || n == 0 {
        return Vec::new();
    }
    // SAFETY: see above.
    unsafe { std::slice::from_raw_parts(p, n) }.to_vec()
}

/// 0, or -1 with the error kept for `birdokulo_map_layer_error`.
fn status<T>(m: &mut BirdokuloMap, r: Result<T, LayerError>) -> i32 {
    match r {
        Ok(_) => {
            m.layers.error = CString::default();
            0
        }
        Err(e) => {
            m.layers.error = c_string(&e.to_string());
            -1
        }
    }
}

/// A buffer of `words` 8-byte words the library owns (zeroed, 8-byte aligned), for hosts without an allocator:
/// write ids (`uint64_t`), coordinates (`double`), offsets and tokens (`uint32_t`, two per word) into it and pass
/// pointers into it to the functions below. Valid until the next call of this function on the same map.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_layer_buffer(map: *mut BirdokuloMap, words: usize) -> *mut u64 {
    // SAFETY: see `get`.
    let Some(m) = (unsafe { get(map) }) else { return std::ptr::null_mut() };
    m.layers.input.clear();
    m.layers.input.resize(words.max(1), 0);
    m.layers.input.as_mut_ptr()
}

/// Why the last layer, symbol or raster call returned -1 (empty after success); valid until the next such call.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_layer_error(map: *mut BirdokuloMap) -> *const c_char {
    // SAFETY: see `get`.
    unsafe { get(map) }.map_or(std::ptr::null(), |m| m.layers.error.as_ptr())
}

/// A new layer: `kind` 0 points, 1 lines, 2 polygons, 3 raster (levels 0 to 22; see `birdokulo_map_raster_add`).
/// Returns its id, or 0 for an unknown kind.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_layer_add(map: *mut BirdokuloMap, kind: u32) -> u32 {
    // SAFETY: see `get`.
    let Some(m) = (unsafe { get(map) }) else { return 0 };
    LayerKind::from_code(kind).map_or(0, |k| m.map.layer_add(k))
}

/// Removes a layer: 1 removed, 0 no such layer.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_layer_remove(map: *mut BirdokuloMap, layer: u32) -> i32 {
    // SAFETY: see `get`.
    unsafe { get(map) }.map_or(0, |m| m.map.layer_remove(layer) as i32)
}

/// Moves a layer to `position` in the drawing order (0: drawn first); 1, or 0 for no such layer.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_layer_set_order(map: *mut BirdokuloMap, layer: u32, position: u32) -> i32 {
    // SAFETY: see `get`.
    unsafe { get(map) }.map_or(0, |m| m.map.layer_set_order(layer, position as usize) as i32)
}

/// About a layer: `what` 0 its kind, 1 its number of features, 2 its position in the drawing order; -1 for no such
/// layer.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_layer_info(map: *mut BirdokuloMap, layer: u32, what: u32) -> i64 {
    // SAFETY: see `get`.
    let Some(m) = (unsafe { get(map) }) else { return -1 };
    let Some(kind) = m.map.layer_kind(layer) else { return -1 };
    match what {
        0 => kind as i64,
        1 => m.map.layer_len(layer) as i64,
        2 => m.map.layer_ids().iter().position(|l| *l == layer).map_or(-1, |p| p as i64),
        _ => -1,
    }
}

/// `n` points: ids at `ids`, `lon, lat` pairs at `lon_lat`, tokens at `tokens` (null: all 0). Features with these
/// ids are replaced. 0 or -1.
///
/// # Safety
/// `map` as for every function here; the arrays hold `n` (`2 * n` coordinates) values or are null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_layer_set_points(
    map: *mut BirdokuloMap,
    layer: u32,
    ids: *const u64,
    n: usize,
    lon_lat: *const f64,
    tokens: *const u32,
) -> i32 {
    // SAFETY: passed on from the caller.
    let (ids, coords, tokens) = unsafe { (copy(ids, n), copy(lon_lat, n.saturating_mul(2)), copy(tokens, n)) };
    // SAFETY: see `get`.
    let Some(m) = (unsafe { get(map) }) else { return -1 };
    let r = m.map.layer_set_points(layer, &ids, &coords, &tokens);
    status(m, r)
}

/// `n` lines: line `i` has the points `offsets[i]..offsets[i + 1]` (`n + 1` offsets from 0) of `lon_lat`. 0 or -1.
///
/// # Safety
/// `map` as for every function here; `offsets` holds `n + 1` values, `lon_lat` `2 * offsets[n]`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_layer_set_lines(
    map: *mut BirdokuloMap,
    layer: u32,
    ids: *const u64,
    n: usize,
    offsets: *const u32,
    lon_lat: *const f64,
    tokens: *const u32,
) -> i32 {
    // SAFETY: passed on from the caller; the number of points is the last offset.
    let (ids, offsets, tokens) = unsafe { (copy(ids, n), copy(offsets, n + 1), copy(tokens, n)) };
    let points = offsets.last().copied().unwrap_or(0) as usize;
    // SAFETY: as above.
    let coords = unsafe { copy(lon_lat, points * 2) };
    // SAFETY: see `get`.
    let Some(m) = (unsafe { get(map) }) else { return -1 };
    let r = m.map.layer_set_lines(layer, &ids, &offsets, &coords, &tokens);
    status(m, r)
}

/// `n` polygons: polygon `i` has the rings `polygon_offsets[i]..polygon_offsets[i + 1]`, ring `r` the points
/// `ring_offsets[r]..ring_offsets[r + 1]` of `lon_lat`; first ring the outline, the others holes. 0 or -1.
///
/// # Safety
/// `map` as for every function here; `polygon_offsets` holds `n + 1` values, `ring_offsets`
/// `polygon_offsets[n] + 1`, `lon_lat` `2 * ring_offsets[polygon_offsets[n]]`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_layer_set_polygons(
    map: *mut BirdokuloMap,
    layer: u32,
    ids: *const u64,
    n: usize,
    polygon_offsets: *const u32,
    ring_offsets: *const u32,
    lon_lat: *const f64,
    tokens: *const u32,
) -> i32 {
    // SAFETY: passed on from the caller; the counts are the last offsets.
    let (ids, polygons, tokens) = unsafe { (copy(ids, n), copy(polygon_offsets, n + 1), copy(tokens, n)) };
    let rings_n = polygons.last().copied().unwrap_or(0) as usize;
    // SAFETY: as above.
    let rings = unsafe { copy(ring_offsets, rings_n + 1) };
    let points = rings.last().copied().unwrap_or(0) as usize;
    // SAFETY: as above.
    let coords = unsafe { copy(lon_lat, points * 2) };
    // SAFETY: see `get`.
    let Some(m) = (unsafe { get(map) }) else { return -1 };
    let r = m.map.layer_set_polygons(layer, &ids, &polygons, &rings, &coords, &tokens);
    status(m, r)
}

/// Removes the features with these ids; returns how many went, or -1.
///
/// # Safety
/// `map` as for every function here; `ids` holds `n` values.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_layer_remove_features(
    map: *mut BirdokuloMap,
    layer: u32,
    ids: *const u64,
    n: usize,
) -> i64 {
    // SAFETY: passed on from the caller.
    let ids = unsafe { copy(ids, n) };
    // SAFETY: see `get`.
    let Some(m) = (unsafe { get(map) }) else { return -1 };
    let r = m.map.layer_remove_features(layer, &ids);
    let gone = r.as_ref().map_or(-1, |n| *n as i64);
    status(m, r);
    gone
}

/// Removes every feature and label of a layer (a raster layer forgets its tiles). 0 or -1.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_layer_clear(map: *mut BirdokuloMap, layer: u32) -> i32 {
    // SAFETY: see `get`.
    let Some(m) = (unsafe { get(map) }) else { return -1 };
    let r = m.map.layer_clear(layer);
    status(m, r)
}

/// Changes a layer's look: a JSON object (UTF-8, `len` bytes; keys left out keep their value). 0 or -1.
///
/// # Safety
/// `map` as for every function here; `json` holds `len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_layer_set_style(
    map: *mut BirdokuloMap,
    layer: u32,
    json: *const u8,
    len: usize,
) -> i32 {
    // SAFETY: passed on from the caller.
    let bytes = unsafe { copy(json, len) };
    // SAFETY: see `get`.
    let Some(m) = (unsafe { get(map) }) else { return -1 };
    let r = match std::str::from_utf8(&bytes) {
        Ok(text) => m.map.layer_set_style(layer, text),
        Err(_) => Err(LayerError::Input("the style is not UTF-8".into())),
    };
    status(m, r)
}

/// The token → colour table: `n` colours `0xRRGGBBAA`. 0 or -1.
///
/// # Safety
/// `map` as for every function here; `rgba` holds `n` values.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_layer_set_colors(
    map: *mut BirdokuloMap,
    layer: u32,
    rgba: *const u32,
    n: usize,
) -> i32 {
    // SAFETY: passed on from the caller.
    let colors = unsafe { copy(rgba, n) };
    // SAFETY: see `get`.
    let Some(m) = (unsafe { get(map) }) else { return -1 };
    let r = m.map.layer_set_colors(layer, &colors);
    status(m, r)
}

/// The selected features (replacing the selection; `n` 0 clears it). 0 or -1.
///
/// # Safety
/// `map` as for every function here; `ids` holds `n` values.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_layer_select(
    map: *mut BirdokuloMap,
    layer: u32,
    ids: *const u64,
    n: usize,
) -> i32 {
    // SAFETY: passed on from the caller.
    let ids = unsafe { copy(ids, n) };
    // SAFETY: see `get`.
    let Some(m) = (unsafe { get(map) }) else { return -1 };
    let r = m.map.layer_select(layer, &ids);
    status(m, r)
}

/// Shows (1) or hides (0) a layer. 0 or -1.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_layer_set_visible(map: *mut BirdokuloMap, layer: u32, visible: i32) -> i32 {
    // SAFETY: see `get`.
    let Some(m) = (unsafe { get(map) }) else { return -1 };
    let r = m.map.layer_set_visible(layer, visible != 0);
    status(m, r)
}

/// Labels of `n` points: text `i` is the UTF-8 bytes `offsets[i]..offsets[i + 1]` of `text` (empty removes it).
/// 0 or -1.
///
/// # Safety
/// `map` as for every function here; `ids` holds `n` values, `offsets` `n + 1`, `text` `offsets[n]` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_layer_set_labels(
    map: *mut BirdokuloMap,
    layer: u32,
    ids: *const u64,
    n: usize,
    text: *const u8,
    offsets: *const u32,
) -> i32 {
    // SAFETY: passed on from the caller.
    let (ids, offsets) = unsafe { (copy(ids, n), copy(offsets, n + 1)) };
    let len = offsets.last().copied().unwrap_or(0) as usize;
    // SAFETY: as above.
    let bytes = unsafe { copy(text, len) };
    // SAFETY: see `get`.
    let Some(m) = (unsafe { get(map) }) else { return -1 };
    if offsets.len() != n + 1 || offsets.windows(2).any(|w| w[0] > w[1]) {
        return status(m, Err::<(), _>(LayerError::Input("label offsets must never fall".into())));
    }
    let texts: Option<Vec<&str>> =
        offsets.windows(2).map(|w| std::str::from_utf8(&bytes[w[0] as usize..w[1] as usize]).ok()).collect();
    let r = match texts {
        Some(texts) => m.map.layer_set_labels(layer, &ids, &texts),
        None => Err(LayerError::Input("a label is not UTF-8".into())),
    };
    status(m, r)
}

/// Moves a point of a point layer (a point the user drags): 1 moved, 0 no such id, -1 error.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_layer_move_point(
    map: *mut BirdokuloMap,
    layer: u32,
    id: u64,
    lon: f64,
    lat: f64,
) -> i32 {
    // SAFETY: see `get`.
    let Some(m) = (unsafe { get(map) }) else { return -1 };
    let r = m.map.layer_move_point(layer, id, lon, lat);
    let moved = r.as_ref().map_or(-1, |b| *b as i32);
    status(m, r);
    moved
}

/// The zoom level at which a cluster (an id from `birdokulo_map_pick`) splits; -1 for no such cluster.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_cluster_expansion_zoom(map: *mut BirdokuloMap, layer: u32, cluster: u64) -> i32 {
    // SAFETY: see `get`.
    unsafe { get(map) }.and_then(|m| m.map.cluster_expansion_zoom(layer, cluster)).map_or(-1, i32::from)
}

/// Ids of up to `limit` points of a cluster: the number first, then the ids; valid until the next call.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_cluster_leaves(
    map: *mut BirdokuloMap,
    layer: u32,
    cluster: u64,
    limit: usize,
) -> *const u64 {
    // SAFETY: see `get`.
    let Some(m) = (unsafe { get(map) }) else { return std::ptr::null() };
    let ids = m.map.cluster_leaves(layer, cluster, limit);
    m.layers.leaves = std::iter::once(ids.len() as u64).chain(ids).collect();
    m.layers.leaves.as_ptr()
}

/// Registers an image symbol: `width` × `height` RGBA pixels (straight alpha, rows from the top), `ratio` pixels
/// per logical pixel; at most 256 × 256. The same id replaces. 0 or -1.
///
/// # Safety
/// `map` as for every function here; `rgba` holds `width * height * 4` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_symbol_add_image(
    map: *mut BirdokuloMap,
    id: u32,
    rgba: *const u8,
    width: u32,
    height: u32,
    ratio: f32,
) -> i32 {
    // SAFETY: passed on from the caller.
    let pixels = unsafe { copy(rgba, (width as usize).saturating_mul(height as usize).saturating_mul(4)) };
    // SAFETY: see `get`.
    let Some(m) = (unsafe { get(map) }) else { return -1 };
    let r = m.map.symbol_add_image(id, &pixels, width, height, ratio);
    status(m, r)
}

/// Registers a shape symbol: `shape` 0 circle, 1 square, 2 triangle, 3 diamond, 4 pin, 5 star, 6 cross; `size`
/// logical pixels across (2 to 128); fill and outline `0xRRGGBBAA` (a fill with alpha 0 takes each feature's
/// colour and the layer's stroke colour). 0 or -1.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_symbol_add_shape(
    map: *mut BirdokuloMap,
    id: u32,
    shape: u32,
    size: f32,
    fill: u32,
    stroke: u32,
    stroke_width: f32,
) -> i32 {
    // SAFETY: see `get`.
    let Some(m) = (unsafe { get(map) }) else { return -1 };
    let r = match Shape::from_code(shape) {
        Some(s) => m.map.symbol_add_shape(id, s, size, fill, stroke, stroke_width),
        None => Err(LayerError::Input(format!("no shape {shape}"))),
    };
    status(m, r)
}

/// Removes a symbol: 1 removed, 0 none with this id.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_symbol_remove(map: *mut BirdokuloMap, id: u32) -> i32 {
    // SAFETY: see `get`.
    unsafe { get(map) }.map_or(0, |m| m.map.symbol_remove(id) as i32)
}

/// A raster layer with tiles from level `min_level` to `max_level` (stretched above it); returns its id.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_raster_add(map: *mut BirdokuloMap, min_level: u32, max_level: u32) -> u32 {
    // SAFETY: see `get`.
    let Some(m) = (unsafe { get(map) }) else { return 0 };
    m.map.raster_add(min_level.min(22) as u8, max_level.min(22) as u8)
}

/// Raster tiles to fetch now: the number first, then `layer, z, x, y` for each; valid until the next call.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_raster_requests(map: *mut BirdokuloMap) -> *const u32 {
    // SAFETY: see `get`.
    let Some(m) = (unsafe { get(map) }) else { return std::ptr::null() };
    let wanted = m.map.raster_requests();
    m.layers.raster = std::iter::once(wanted.len() as u32)
        .chain(wanted.into_iter().flat_map(|(l, t)| [l, t.z as u32, t.x, t.y]))
        .collect();
    m.layers.raster.as_ptr()
}

/// A raster tile's pixels: `width` × `height` RGBA (straight alpha, rows from the top, at most 4096 a side).
/// 0 or -1.
///
/// # Safety
/// `map` as for every function here; `rgba` holds `width * height * 4` bytes.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn birdokulo_map_raster_loaded(
    map: *mut BirdokuloMap,
    layer: u32,
    z: u32,
    x: u32,
    y: u32,
    rgba: *const u8,
    width: u32,
    height: u32,
) -> i32 {
    // SAFETY: passed on from the caller.
    let pixels = unsafe { copy(rgba, (width as usize).saturating_mul(height as usize).saturating_mul(4)) };
    // SAFETY: see `get`.
    let Some(m) = (unsafe { get(map) }) else { return -1 };
    let r = m.map.raster_loaded(layer, TileId::new(z.min(22) as u8, x, y), &pixels, width, height);
    status(m, r)
}

/// A raster tile the host does not have. 0 or -1.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_raster_missing(
    map: *mut BirdokuloMap,
    layer: u32,
    z: u32,
    x: u32,
    y: u32,
) -> i32 {
    // SAFETY: see `get`.
    let Some(m) = (unsafe { get(map) }) else { return -1 };
    let r = m.map.raster_missing(layer, TileId::new(z.min(22) as u8, x, y));
    status(m, r)
}

/// Features of the host's layers at `x, y` (logical pixels) within `radius`, topmost first; returns how many. Read
/// them with `birdokulo_map_pick_result`.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_pick(
    map: *mut BirdokuloMap,
    x: f64,
    y: f64,
    radius: f64,
    max_leaves: u32,
) -> u32 {
    // SAFETY: see `get`.
    let Some(m) = (unsafe { get(map) }) else { return 0 };
    let hits = m.map.pick(x, y, radius, max_leaves as usize);
    let n = hits.len();
    let mut table: Vec<u64> = Vec::with_capacity(n * 7);
    let mut leaves: Vec<u64> = Vec::new();
    for h in &hits {
        let zoom = h.expansion_zoom.map_or(u64::MAX, u64::from);
        let start = (n * 7 + leaves.len()) as u64;
        table.extend_from_slice(&[
            h.layer as u64,
            h.id,
            h.kind as u64,
            h.count as u64,
            zoom,
            start,
            h.leaves.len() as u64,
        ]);
        leaves.extend_from_slice(&h.leaves);
    }
    table.extend(leaves);
    m.layers.pick = table;
    n as u32
}

/// The hits of the last `birdokulo_map_pick`: per hit 7 values – layer, id, kind (0 point, 1 line, 2 polygon,
/// 3 cluster), count, expansion zoom (`UINT64_MAX`: none), index and number of its leaves' ids, which follow the
/// table in the same array. Valid until the next pick.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_pick_result(map: *mut BirdokuloMap) -> *const u64 {
    // SAFETY: see `get`.
    unsafe { get(map) }.map_or(std::ptr::null(), |m| m.layers.pick.as_ptr())
}

/// Metres per logical pixel at the centre of the view (across the screen), for a scale bar; NaN without a map.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_metres_per_pixel(map: *mut BirdokuloMap) -> f64 {
    // SAFETY: see `get`.
    unsafe { get(map) }.map_or(f64::NAN, |m| m.map.metres_per_pixel())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Layers, picking and clusters through the ABI (skipped without a GPU adapter).
    #[test]
    fn layers_through_the_abi() {
        let m = crate::birdokulo_map_new(800, 600, 2.0, 14);
        if m.is_null() {
            eprintln!("skipped: no GPU");
            return;
        }
        // SAFETY: `m` is a live map, used by this thread only; the arrays have the sizes passed.
        unsafe {
            crate::birdokulo_map_set_view(m, 13.4, 52.52, 16.0);
            assert_eq!(birdokulo_map_layer_add(m, 9), 0);
            let l = birdokulo_map_layer_add(m, 0);
            // Through the lent buffer: ids, then coordinates.
            let buf = birdokulo_map_layer_buffer(m, 4);
            let words = std::slice::from_raw_parts_mut(buf, 4);
            words[0] = 5;
            words[1] = 6;
            words[2] = 13.4f64.to_bits();
            words[3] = 52.52f64.to_bits();
            let coords = [13.4, 52.52, 13.401, 52.52];
            assert_eq!(birdokulo_map_layer_set_points(m, l, buf, 2, coords.as_ptr(), std::ptr::null()), 0);
            assert_eq!(birdokulo_map_layer_info(m, l, 1), 2);
            assert_eq!(birdokulo_map_layer_set_points(m, l, buf, 2, coords.as_ptr(), [1u32, 2].as_ptr()), 0);
            assert_eq!(birdokulo_map_layer_set_points(m, 77, buf, 1, coords.as_ptr(), std::ptr::null()), -1);
            let why = std::ffi::CStr::from_ptr(birdokulo_map_layer_error(m)).to_str().unwrap().to_owned();
            assert_eq!(why, "no layer 77");
            let style = br#"{"radius": 6}"#;
            assert_eq!(birdokulo_map_layer_set_style(m, l, style.as_ptr(), style.len()), 0);
            assert_eq!(birdokulo_map_layer_set_style(m, l, b"{".as_ptr(), 1), -1);
            let text = b"ab";
            assert_eq!(birdokulo_map_layer_set_labels(m, l, [5u64].as_ptr(), 1, text.as_ptr(), [0u32, 2].as_ptr()), 0);
            assert!(!crate::birdokulo_map_render(m).is_null());
            assert_eq!(birdokulo_map_pick(m, 200.0, 150.0, 3.0, 0), 1);
            let hit = std::slice::from_raw_parts(birdokulo_map_pick_result(m), 7);
            assert_eq!(hit, [l as u64, 5, 0, 1, u64::MAX, 7, 0]);
            assert_eq!(birdokulo_map_layer_move_point(m, l, 5, 13.3, 52.5), 1);
            assert_eq!(birdokulo_map_layer_move_point(m, l, 99, 13.3, 52.5), 0);
            assert_eq!(birdokulo_map_layer_remove_features(m, l, [6u64].as_ptr(), 1), 1);
            let polygons = birdokulo_map_layer_add(m, 2);
            let square = [13.39, 52.51, 13.41, 52.51, 13.41, 52.53, 13.39, 52.53];
            let r = birdokulo_map_layer_set_polygons(
                m,
                polygons,
                [1u64].as_ptr(),
                1,
                [0u32, 1].as_ptr(),
                [0u32, 4].as_ptr(),
                square.as_ptr(),
                std::ptr::null(),
            );
            assert_eq!(r, 0);
            let lines = birdokulo_map_layer_add(m, 1);
            let r = birdokulo_map_layer_set_lines(
                m,
                lines,
                [2u64].as_ptr(),
                1,
                [0u32, 2].as_ptr(),
                square.as_ptr(),
                std::ptr::null(),
            );
            assert_eq!(r, 0);
            assert_eq!(birdokulo_map_layer_set_colors(m, polygons, [0xff0000ffu32].as_ptr(), 1), 0);
            assert_eq!(birdokulo_map_layer_select(m, polygons, [1u64].as_ptr(), 1), 0);
            assert_eq!(birdokulo_map_layer_set_order(m, polygons, 0), 1);
            assert_eq!(birdokulo_map_layer_info(m, polygons, 2), 0);
            assert_eq!(birdokulo_map_pick(m, 200.0, 150.0, 0.0, 0), 1);
            assert_eq!(birdokulo_map_symbol_add_shape(m, 1, 4, 20.0, 0, 0xffffffff, 1.0), 0);
            assert_eq!(birdokulo_map_symbol_add_shape(m, 1, 40, 20.0, 0, 0, 1.0), -1);
            assert_eq!(birdokulo_map_symbol_add_image(m, 2, [255u8; 16].as_ptr(), 2, 2, 1.0), 0);
            assert_eq!(birdokulo_map_symbol_remove(m, 2), 1);
            let raster = birdokulo_map_raster_add(m, 0, 18);
            let wanted = birdokulo_map_raster_requests(m);
            let n = *wanted as usize;
            assert!(n > 0);
            let first = std::slice::from_raw_parts(wanted.add(1), 4).to_vec();
            assert_eq!(first[0], raster);
            assert_eq!(
                birdokulo_map_raster_loaded(m, raster, first[1], first[2], first[3], [255u8; 16].as_ptr(), 2, 2),
                0
            );
            assert_eq!(birdokulo_map_raster_missing(m, raster, 3, 1, 1), 0);
            assert_eq!(birdokulo_map_layer_set_visible(m, raster, 0), 0);
            assert!(!crate::birdokulo_map_render(m).is_null());
            assert!(birdokulo_map_metres_per_pixel(m) > 0.5 && birdokulo_map_metres_per_pixel(m) < 2.0);
            assert_eq!(birdokulo_map_cluster_expansion_zoom(m, l, 0), -1);
            assert_eq!(*birdokulo_map_cluster_leaves(m, l, 0, 10), 0);
            assert_eq!(birdokulo_map_layer_clear(m, l), 0);
            assert_eq!(birdokulo_map_layer_remove(m, l), 1);
            assert_eq!(birdokulo_map_layer_info(m, l, 0), -1);
            crate::birdokulo_map_free(m);
        }
        // SAFETY: null maps are ignored.
        unsafe {
            assert!(birdokulo_map_metres_per_pixel(std::ptr::null_mut()).is_nan());
            assert_eq!(birdokulo_map_layer_add(std::ptr::null_mut(), 0), 0);
        }
    }
}
