// SPDX-License-Identifier: MIT
//! A plain C ABI for the birdokulo map engine (header: `include/birdokulo_map.h`).
//!
//! The engine draws offscreen on its own GPU device and hands out the frame as RGBA pixels; the host shows them
//! (Flutter: as an image). Tiles are fetched by the host: it asks which ([`birdokulo_map_requests`]), writes the bytes
//! into a staging buffer the library owns ([`birdokulo_map_staging`]) and reports them ([`birdokulo_map_tile_loaded`]).
//! So the host needs no allocator of its own, and the library no network code.
//!
//! All functions must be called from one thread at a time for a given map. Pointers returned stay valid until the
//! next call on the same map.
#![allow(unsafe_code)] // The C ABI needs raw pointers; every use is checked and commented.

use birdokulo_map::format::TileId;
use birdokulo_map::offscreen::{FORMAT, Offscreen, device};
use birdokulo_map::{Map, Theme};

/// The opaque handle the host holds.
#[derive(Debug)]
pub struct BirdokuloMap {
    map: Map,
    target: Offscreen,
    requests: Vec<u32>,
    staging: Vec<u8>,
    adapter: std::ffi::CString,
    attribution: std::ffi::CString,
    /// Why the last `birdokulo_map_load_theme` failed (empty after success).
    theme_error: std::ffi::CString,
    /// Id or name of the current theme, as last asked for.
    theme_text: std::ffi::CString,
}

/// Turns the host's pointer back into the map. `None` for null.
///
/// SAFETY (for callers): `map` is null or a pointer from `birdokulo_map_new` not yet freed, used by one thread at a time.
unsafe fn get<'a>(map: *mut BirdokuloMap) -> Option<&'a mut BirdokuloMap> {
    // SAFETY: see above; the host keeps the pointer exclusive while calling.
    unsafe { map.as_mut() }
}

/// Creates a map of `width` × `height` physical pixels. Returns null if no GPU adapter is available.
#[unsafe(no_mangle)]
pub extern "C" fn birdokulo_map_new(width: u32, height: u32, pixel_ratio: f64, max_zoom: u8) -> *mut BirdokuloMap {
    let Ok((dev, queue, adapter)) = device() else { return std::ptr::null_mut() };
    let map = Map::new(dev, queue, FORMAT, width, height, pixel_ratio, max_zoom);
    let target = Offscreen::new(map.device(), width, height);
    let adapter = std::ffi::CString::new(adapter.replace('\0', "")).unwrap_or_default();
    let attribution = std::ffi::CString::default();
    let theme_error = std::ffi::CString::default();
    Box::into_raw(Box::new(BirdokuloMap {
        map,
        target,
        requests: Vec::new(),
        staging: Vec::new(),
        adapter,
        attribution,
        theme_error,
        theme_text: std::ffi::CString::default(),
    }))
}

/// Frees a map. Null is ignored.
///
/// # Safety
/// `map` is null or from `birdokulo_map_new`, and not used afterwards.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_free(map: *mut BirdokuloMap) {
    if !map.is_null() {
        // SAFETY: the pointer came from Box::into_raw in birdokulo_map_new and is freed once.
        drop(unsafe { Box::from_raw(map) });
    }
}

/// Name and backend of the GPU adapter, as a NUL-terminated string.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_adapter(map: *mut BirdokuloMap) -> *const std::ffi::c_char {
    // SAFETY: see `get`.
    unsafe { get(map) }.map_or(std::ptr::null(), |m| m.adapter.as_ptr())
}

/// The attribution the data needs, NUL-terminated (static).
#[unsafe(no_mangle)]
pub extern "C" fn birdokulo_map_attribution() -> *const std::ffi::c_char {
    c"© OpenStreetMap contributors, ODbL 1.0".as_ptr()
}

/// The attribution of what the last frame showed (OpenStreetMap, and e.g. LoD2 sources when their buildings are
/// visible), NUL-terminated; valid until the next call.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_attribution_now(map: *mut BirdokuloMap) -> *const std::ffi::c_char {
    // SAFETY: see `get`.
    let Some(m) = (unsafe { get(map) }) else { return std::ptr::null() };
    m.attribution = std::ffi::CString::new(m.map.attribution().replace('\0', "")).unwrap_or_default();
    m.attribution.as_ptr()
}

/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_resize(map: *mut BirdokuloMap, width: u32, height: u32, pixel_ratio: f64) {
    // SAFETY: see `get`.
    let Some(m) = (unsafe { get(map) }) else { return };
    if m.target.size() != (width.max(1), height.max(1)) {
        m.target = Offscreen::new(m.map.device(), width, height);
    }
    m.map.resize(width, height, pixel_ratio);
}

/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_set_view(map: *mut BirdokuloMap, lon: f64, lat: f64, zoom: f64) {
    // SAFETY: see `get`.
    if let Some(m) = unsafe { get(map) } {
        m.map.set_view(lon, lat, zoom);
    }
}

/// Centre and zoom: `what` 0 = longitude, 1 = latitude, 2 = zoom, 3 = pitch, 4 = bearing (degrees).
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_view(map: *mut BirdokuloMap, what: u32) -> f64 {
    // SAFETY: see `get`.
    let Some(m) = (unsafe { get(map) }) else { return f64::NAN };
    let (lon, lat, zoom) = m.map.view();
    let (pitch, bearing) = m.map.orientation();
    [lon, lat, zoom, pitch, bearing].get(what as usize).copied().unwrap_or(f64::NAN)
}

/// Pitch (degrees from straight down, 0 to 60) and bearing (degrees clockwise from north).
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_set_orientation(map: *mut BirdokuloMap, pitch: f64, bearing: f64) {
    // SAFETY: see `get`.
    if let Some(m) = unsafe { get(map) } {
        m.map.set_orientation(pitch, bearing);
    }
}

/// Turns by `bearing` and tilts by `pitch` degrees.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_rotate_tilt(map: *mut BirdokuloMap, bearing: f64, pitch: f64) {
    // SAFETY: see `get`.
    if let Some(m) = unsafe { get(map) } {
        m.map.rotate_tilt(bearing, pitch);
    }
}

/// Which label layers to show: bits 1 places, 2 street names, 4 water names, 8 stations and points of interest,
/// 16 house numbers (default 31, all). Returns the mask now in effect.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_set_label_mask(map: *mut BirdokuloMap, mask: u32) -> u32 {
    // SAFETY: see `get`.
    unsafe { get(map) }.map_or(0, |m| {
        m.map.set_label_mask(mask);
        m.map.label_mask()
    })
}

/// Where the tiles have data (degrees, the `bounds` of `meta.json`); tiles outside are not fetched.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_set_bounds(
    map: *mut BirdokuloMap,
    west: f64,
    south: f64,
    east: f64,
    north: f64,
) {
    // SAFETY: see `get`.
    if let Some(m) = unsafe { get(map) } {
        m.map.set_bounds(west, south, east, north);
    }
}

/// Moves the map by logical pixels.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_pan(map: *mut BirdokuloMap, dx: f64, dy: f64) {
    // SAFETY: see `get`.
    if let Some(m) = unsafe { get(map) } {
        m.map.pan(dx, dy);
    }
}

/// Zooms by `delta` levels around a point in logical pixels.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_zoom_around(map: *mut BirdokuloMap, delta: f64, x: f64, y: f64) {
    // SAFETY: see `get`.
    if let Some(m) = unsafe { get(map) } {
        m.map.zoom_around(delta, x, y);
    }
}

/// Sets the marker (`show` ≠ 0) or removes it.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_set_marker(map: *mut BirdokuloMap, show: i32, lon: f64, lat: f64) {
    // SAFETY: see `get`.
    if let Some(m) = unsafe { get(map) } {
        m.map.set_marker((show != 0).then_some((lon, lat)));
    }
}

/// How much building colours from the data replace the style's building colours (0 never, 1 fully; default 1).
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_set_data_colours(map: *mut BirdokuloMap, mix: f32) {
    // SAFETY: see `get`.
    if let Some(m) = unsafe { get(map) } {
        m.map.set_data_colours(mix);
    }
}

/// Terrain exaggeration: 0 flat, 1 true heights (default), at most 10; returns the value in effect.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_set_terrain(map: *mut BirdokuloMap, exaggeration: f64) -> f64 {
    // SAFETY: see `get`.
    unsafe { get(map) }.map_or(0.0, |m| {
        m.map.set_terrain(exaggeration);
        m.map.terrain()
    })
}

/// 2D (`on` = 1: buildings as flat footprints, terrain flat) or 3D (0, default); returns the setting in effect.
/// Only what is drawn changes: the map can still be turned and tilted.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_set_footprints(map: *mut BirdokuloMap, on: i32) -> i32 {
    // SAFETY: see `get`.
    unsafe { get(map) }.map_or(0, |m| {
        m.map.set_footprints(on != 0);
        i32::from(m.map.footprints())
    })
}

/// Tiles to fetch now, in an array the library owns: first the number of tiles, then `z, x, y` for each.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_requests(map: *mut BirdokuloMap) -> *const u32 {
    // SAFETY: see `get`.
    let Some(m) = (unsafe { get(map) }) else { return std::ptr::null() };
    let tiles = m.map.requests();
    m.requests =
        std::iter::once(tiles.len() as u32).chain(tiles.into_iter().flat_map(|t| [t.z as u32, t.x, t.y])).collect();
    m.requests.as_ptr()
}

/// A staging buffer of `len` bytes to write a fetched tile into before `birdokulo_map_tile_loaded`.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_staging(map: *mut BirdokuloMap, len: usize) -> *mut u8 {
    // SAFETY: see `get`.
    let Some(m) = (unsafe { get(map) }) else { return std::ptr::null_mut() };
    m.staging.clear();
    m.staging.resize(len, 0);
    m.staging.as_mut_ptr()
}

/// The first `len` bytes of the staging buffer are tile `z/x/y`. Returns 0, or -1 if they are not a valid tile.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_tile_loaded(map: *mut BirdokuloMap, z: u32, x: u32, y: u32, len: usize) -> i32 {
    // SAFETY: see `get`.
    let Some(m) = (unsafe { get(map) }) else { return -1 };
    let len = len.min(m.staging.len());
    let bytes = std::mem::take(&mut m.staging);
    let result = m.map.tile_loaded(TileId::new(z as u8, x, y), &bytes[..len]);
    m.staging = bytes;
    if result.is_ok() { 0 } else { -1 }
}

/// Tile `z/x/y` does not exist or could not be fetched.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_tile_missing(map: *mut BirdokuloMap, z: u32, x: u32, y: u32) {
    // SAFETY: see `get`.
    if let Some(m) = unsafe { get(map) } {
        m.map.tile_missing(TileId::new(z as u8, x, y));
    }
}

/// 1 if something changed since the last frame.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_needs_redraw(map: *mut BirdokuloMap) -> i32 {
    // SAFETY: see `get`.
    unsafe { get(map) }.map_or(0, |m| m.map.needs_redraw() as i32)
}

/// Draws a frame and returns its pixels: RGBA, `width * height * 4` bytes, rows tight. Null on error.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_render(map: *mut BirdokuloMap) -> *const u8 {
    // SAFETY: see `get`.
    let Some(m) = (unsafe { get(map) }) else { return std::ptr::null() };
    match m.target.render(&mut m.map) {
        Ok(()) => m.target.pixels.as_ptr(),
        Err(_) => std::ptr::null(),
    }
}

/// Statistics of the last frame: 0 = total ms (draw and read back), 1 = CPU ms, 2 = tiles, 3 = draw calls,
/// 4 = triangles, 5 = labels, 6 = 1 while tiles are being fetched, 7 = GPU ms of an earlier frame (NaN without
/// timestamp queries).
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_stat(map: *mut BirdokuloMap, what: u32) -> f64 {
    // SAFETY: see `get`.
    let Some(m) = (unsafe { get(map) }) else { return f64::NAN };
    let s = m.map.stats();
    match what {
        0 => m.target.frame_ms,
        1 => s.cpu_ms,
        2 => s.tiles as f64,
        3 => s.draw_calls as f64,
        4 => s.triangles as f64,
        5 => s.labels as f64,
        6 => m.map.loading() as u8 as f64,
        7 => s.gpu_ms.unwrap_or(f64::NAN),
        _ => f64::NAN,
    }
}

/// The directories of a tile archive (`.bmap`) read so far; the host fetches the byte ranges it names.
#[derive(Debug)]
pub struct BirdokuloArchive(birdokulo_map::format::archive::Archive);

/// Bytes to read from the start of an archive for `birdokulo_archive_new`.
#[unsafe(no_mangle)]
pub extern "C" fn birdokulo_archive_first_fetch() -> u32 {
    birdokulo_map::format::archive::FIRST_FETCH as u32
}

/// An archive index from its first bytes (header and root directory); null if they are not an archive.
///
/// # Safety
/// `bytes` must point to `len` readable bytes (or be null with `len` 0).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_archive_new(bytes: *const u8, len: usize) -> *mut BirdokuloArchive {
    if bytes.is_null() {
        return std::ptr::null_mut();
    }
    // SAFETY: the caller guarantees `len` readable bytes at `bytes`.
    let start = unsafe { std::slice::from_raw_parts(bytes, len) };
    match birdokulo_map::format::archive::Archive::from_start(start) {
        Ok(a) => Box::into_raw(Box::new(BirdokuloArchive(a))),
        Err(_) => std::ptr::null_mut(),
    }
}

/// Frees an archive index.
///
/// # Safety
/// `archive` must come from `birdokulo_archive_new` and not be used afterwards (null is ignored).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_archive_free(archive: *mut BirdokuloArchive) {
    if !archive.is_null() {
        // SAFETY: created by `Box::into_raw` in `birdokulo_archive_new`, freed once.
        drop(unsafe { Box::from_raw(archive) });
    }
}

/// Where a tile is: writes `offset, length` to `out` and returns 0 (the tile), 1 (a directory to read and pass to
/// `birdokulo_archive_add_directory` first) or 2 (no such tile); -1 for a null archive.
///
/// # Safety
/// `archive` from `birdokulo_archive_new`; `out` must point to two writable `uint64_t`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_archive_lookup(
    archive: *const BirdokuloArchive,
    z: u8,
    x: u32,
    y: u32,
    out: *mut u64,
) -> i32 {
    use birdokulo_map::format::archive::Lookup;
    // SAFETY: the caller passes a live archive or null.
    let Some(a) = (unsafe { archive.as_ref() }) else { return -1 };
    let (kind, offset, len) = match a.0.lookup(TileId::new(z, x, y)) {
        Lookup::Tile { offset, len } => (0, offset, len),
        Lookup::Directory { offset, len } => (1, offset, len),
        Lookup::Missing => (2, 0, 0),
    };
    if !out.is_null() {
        // SAFETY: the caller guarantees two writable u64 at `out`.
        unsafe {
            *out = offset;
            *out.add(1) = len as u64;
        }
    }
    kind
}

/// Where `meta.json` is: writes `offset, length` to `out`.
///
/// # Safety
/// As for `birdokulo_archive_lookup`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_archive_meta(archive: *const BirdokuloArchive, out: *mut u64) {
    // SAFETY: the caller passes a live archive or null.
    let Some(a) = (unsafe { archive.as_ref() }) else { return };
    if !out.is_null() {
        // SAFETY: the caller guarantees two writable u64 at `out`.
        unsafe {
            *out = a.0.header.meta.0;
            *out.add(1) = a.0.header.meta.1 as u64;
        }
    }
}

/// A directory read for a lookup that returned 1 (at `offset`). Returns 0, or -1 if it is not that directory.
///
/// # Safety
/// `archive` as above (mutable, not shared); `bytes` must point to `len` readable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_archive_add_directory(
    archive: *mut BirdokuloArchive,
    offset: u64,
    bytes: *const u8,
    len: usize,
) -> i32 {
    // SAFETY: the caller passes a live archive or null.
    let Some(a) = (unsafe { archive.as_mut() }) else { return -1 };
    if bytes.is_null() {
        return -1;
    }
    // SAFETY: the caller guarantees `len` readable bytes at `bytes`.
    let data = unsafe { std::slice::from_raw_parts(bytes, len) };
    if a.0.add_directory(offset, data).is_ok() { 0 } else { -1 }
}

/// The built-in themes, NUL-terminated (static): one per line, `id` TAB `display name`.
#[unsafe(no_mangle)]
pub extern "C" fn birdokulo_map_themes() -> *const std::ffi::c_char {
    static LIST: std::sync::OnceLock<std::ffi::CString> = std::sync::OnceLock::new();
    LIST.get_or_init(|| {
        let text: Vec<String> =
            birdokulo_map::theme::BUILTIN.iter().map(|(id, name, _)| format!("{id}\t{name}")).collect();
        std::ffi::CString::new(text.join("\n")).unwrap_or_default()
    })
    .as_ptr()
}

/// Switches to the built-in theme `id` (NUL-terminated UTF-8). Returns 0, or -1 if there is no such theme.
///
/// # Safety
/// `map` as for every function here; `id` is null or a NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_set_theme(map: *mut BirdokuloMap, id: *const std::ffi::c_char) -> i32 {
    // SAFETY: see `get`.
    let Some(m) = (unsafe { get(map) }) else { return -1 };
    if id.is_null() {
        return -1;
    }
    // SAFETY: the caller passes a NUL-terminated string that stays valid during the call.
    let id = unsafe { std::ffi::CStr::from_ptr(id) };
    match id.to_str().ok().and_then(Theme::builtin) {
        Some(theme) => {
            m.map.set_theme(theme);
            0
        }
        None => -1,
    }
}

/// Loads a style (JSON, `len` bytes of UTF-8; format in `docs/map.md`) and switches to it. Returns 0, or -1 if
/// the style is invalid: then the map keeps its theme and `birdokulo_map_theme_error` says why.
///
/// `json` may point into the staging buffer (`birdokulo_map_staging`), so a host needs no allocator of its own.
///
/// # Safety
/// `map` as for every function here; `json` points to `len` readable bytes (or is null).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_load_theme(map: *mut BirdokuloMap, json: *const u8, len: usize) -> i32 {
    // SAFETY: see `get`.
    let Some(m) = (unsafe { get(map) }) else { return -1 };
    let result = if json.is_null() {
        Err("no style given".to_owned())
    } else {
        // SAFETY: the caller guarantees `len` readable bytes at `json` for the duration of the call.
        let bytes = unsafe { std::slice::from_raw_parts(json, len) };
        std::str::from_utf8(bytes)
            .map_err(|e| format!("not UTF-8: {e}"))
            .and_then(|text| Theme::from_json(text).map_err(|e| e.to_string()))
    };
    match result {
        Ok(theme) => {
            m.map.set_theme(theme);
            m.theme_error = std::ffi::CString::default();
            0
        }
        Err(e) => {
            m.theme_error = std::ffi::CString::new(e.replace('\0', "")).unwrap_or_default();
            -1
        }
    }
}

/// Why the last `birdokulo_map_load_theme` failed, NUL-terminated (empty after a success); valid until the next call.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_theme_error(map: *mut BirdokuloMap) -> *const std::ffi::c_char {
    // SAFETY: see `get`.
    unsafe { get(map) }.map_or(std::ptr::null(), |m| m.theme_error.as_ptr())
}

/// The current theme: `what` 0 = background colour as `0xRRGGBBAA`, 1 = 1 if the background is dark (a hint for
/// the host's own controls).
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_theme_info(map: *mut BirdokuloMap, what: u32) -> u32 {
    // SAFETY: see `get`.
    let Some(m) = (unsafe { get(map) }) else { return 0 };
    let theme = m.map.theme();
    match what {
        0 => theme.background().iter().fold(0, |acc, c| (acc << 8) | (c.clamp(0.0, 1.0) * 255.0).round() as u32),
        1 => theme.is_dark() as u32,
        _ => 0,
    }
}

/// The JSON of the built-in theme `id` (a starting point for a style of one's own), NUL-terminated (static); null
/// if there is no such theme.
///
/// # Safety
/// `id` is null or a NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_theme_json(id: *const std::ffi::c_char) -> *const std::ffi::c_char {
    static JSON: std::sync::OnceLock<Vec<std::ffi::CString>> = std::sync::OnceLock::new();
    if id.is_null() {
        return std::ptr::null();
    }
    // SAFETY: the caller passes a NUL-terminated string that stays valid during the call.
    let id = unsafe { std::ffi::CStr::from_ptr(id) };
    let all = JSON.get_or_init(|| {
        birdokulo_map::theme::BUILTIN.iter().map(|(_, _, j)| std::ffi::CString::new(*j).unwrap_or_default()).collect()
    });
    birdokulo_map::theme::BUILTIN
        .iter()
        .position(|(i, _, _)| id.to_str() == Ok(*i))
        .map_or(std::ptr::null(), |k| all[k].as_ptr())
}

/// The current theme's `what`: 0 = id, 1 = display name; NUL-terminated, valid until the next call.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_theme_text(map: *mut BirdokuloMap, what: u32) -> *const std::ffi::c_char {
    // SAFETY: see `get`.
    let Some(m) = (unsafe { get(map) }) else { return std::ptr::null() };
    let theme = m.map.theme();
    let text = if what == 0 { theme.id() } else { theme.name() };
    m.theme_text = std::ffi::CString::new(text.replace('\0', "")).unwrap_or_default();
    m.theme_text.as_ptr()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn themes_without_a_map() {
        // SAFETY: the list is a static NUL-terminated string.
        let list = unsafe { std::ffi::CStr::from_ptr(birdokulo_map_themes()) }.to_str().unwrap();
        assert_eq!(list, "cigno\tcigno\nkorvo\tkorvo\namtlich\tamtlich");
        let null = std::ptr::null_mut();
        // SAFETY: null maps and null strings are allowed and ignored.
        unsafe {
            assert_eq!(birdokulo_map_set_theme(null, c"amtlich".as_ptr()), -1);
            assert_eq!(birdokulo_map_load_theme(null, b"{}".as_ptr(), 2), -1);
            assert!(birdokulo_map_theme_error(null).is_null());
            assert_eq!(birdokulo_map_theme_info(null, 0), 0);
            assert!(birdokulo_map_theme_text(null, 0).is_null());
            assert!(birdokulo_map_theme_json(c"nope".as_ptr()).is_null());
            let json = std::ffi::CStr::from_ptr(birdokulo_map_theme_json(c"amtlich".as_ptr()));
            assert_eq!(json.to_str().unwrap(), birdokulo_map::Theme::builtin_json("amtlich").unwrap());
        }
    }
}
