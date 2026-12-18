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
//!
//! The header is a public interface: [`ABI_MAJOR`] changes when a function changes or goes, [`ABI_MINOR`] when
//! functions are added (`docs/map.md`, "Using the C ABI directly").
#![allow(unsafe_code)] // The C ABI needs raw pointers; every use is checked and commented.

pub mod addons;
#[cfg(target_os = "android")]
pub mod android;
pub mod iosurface;
pub mod surface;
pub mod v12;
pub mod v13;
pub mod v14;
pub mod v15;
pub mod v16;

use std::cell::RefCell;
use std::ffi::{CString, c_char};

use birdokulo_map::format::{Source, TileId};
use birdokulo_map::offscreen::{FORMAT, Offscreen, device};
use birdokulo_map::{Map, MapError};

mod layers;

/// The ABI's major version: a host built for another major version must not use this library.
pub const ABI_MAJOR: u32 = 1;
/// The ABI's minor version: functions added since the first release (0.1: 1.0; 0.2: 1.1; 0.2.1: 1.2; 0.2.2: 1.3;
/// 0.2.3: 1.4; 0.2.6: 1.5; 0.3.1: 1.6).
pub const ABI_MINOR: u32 = 6;

thread_local! {
    /// Why the last `birdokulo_map_new` on this thread returned null: code and text.
    static LAST_ERROR: RefCell<(u32, CString)> = RefCell::new((0, CString::default()));
}

/// A string for C: NUL bytes inside are dropped.
fn c_string(text: &str) -> CString {
    CString::new(text.replace('\0', "")).unwrap_or_default()
}

/// Sources as lines of `id TAB licence TAB url TAB text`.
fn source_lines<'a>(sources: impl Iterator<Item = (&'a str, Option<&'a Source>)>) -> String {
    sources
        .map(|(id, s)| match s {
            Some(s) => format!("{}\t{}\t{}\t{}", s.id, s.licence, s.url, s.text),
            None => format!("{id}\t\t\t"),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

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
    /// The last error text or source list asked for.
    text: CString,
    /// Why the last `birdokulo_map_set_meta` failed (empty after success).
    meta_error: CString,
    /// A buffer of points for `birdokulo_map_project`/`_unproject` (`birdokulo_map_points`).
    points: Vec<f64>,
    /// What the host layer functions hand out (`layers`).
    layers: layers::Buffers,
    /// The host's surface the map draws into (`birdokulo_map_new_for_surface`), instead of `target`.
    surface: Option<v12::SurfaceTarget>,
    /// The host's IOSurfaces the map draws into (`birdokulo_map_new_for_iosurfaces`, ABI 1.4), instead of `target`.
    iosurfaces: Option<iosurface::IoSurfaceTarget>,
    /// The last screenshot (`birdokulo_map_screenshot_png`).
    png: Vec<u8>,
}

/// Turns the host's pointer back into the map. `None` for null.
///
/// SAFETY (for callers): `map` is null or a pointer from `birdokulo_map_new` not yet freed, used by one thread at a time.
unsafe fn get<'a>(map: *mut BirdokuloMap) -> Option<&'a mut BirdokuloMap> {
    // SAFETY: see above; the host keeps the pointer exclusive while calling.
    unsafe { map.as_mut() }
}

/// The ABI version: `major << 16 | minor` ([`ABI_MAJOR`], [`ABI_MINOR`]).
#[unsafe(no_mangle)]
pub extern "C" fn birdokulo_map_abi_version() -> u32 {
    (ABI_MAJOR << 16) | ABI_MINOR
}

/// Creates a map of `width` × `height` physical pixels. Returns null if the GPU cannot draw it:
/// `birdokulo_map_error(NULL)` and `birdokulo_map_error_text(NULL)` say why.
#[unsafe(no_mangle)]
pub extern "C" fn birdokulo_map_new(width: u32, height: u32, pixel_ratio: f64, max_zoom: u8) -> *mut BirdokuloMap {
    let (dev, queue, adapter) = match device() {
        Ok(d) => d,
        Err(e) => {
            LAST_ERROR.with(|last| *last.borrow_mut() = (e.code(), c_string(&e.to_string())));
            return std::ptr::null_mut();
        }
    };
    LAST_ERROR.with(|last| *last.borrow_mut() = (0, CString::default()));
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
        text: CString::default(),
        meta_error: CString::default(),
        points: Vec::new(),
        layers: layers::Buffers::default(),
        surface: None,
        iosurfaces: None,
        png: Vec::new(),
    }))
}

/// Why the map cannot draw: 0 nothing wrong, 1 no GPU adapter, 2 GPU limits too small, 3 no device, 4 device lost,
/// 5 a frame failed. With `map` null: why the last `birdokulo_map_new` on this thread returned null. 1–3 mean this
/// GPU will not draw the map (show something else); after 4 or 5 a new map may work.
///
/// # Safety
/// `map` as for every function here (null allowed).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_error(map: *mut BirdokuloMap) -> u32 {
    // SAFETY: see `get`.
    match unsafe { get(map) } {
        Some(m) => m.map.error().map_or(0, |e| e.code()),
        None => LAST_ERROR.with(|last| last.borrow().0),
    }
}

/// The error of `birdokulo_map_error` in words, NUL-terminated (empty without one); valid until the next call on
/// the same map (with `map` null: on the same thread).
///
/// # Safety
/// `map` as for every function here (null allowed).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_error_text(map: *mut BirdokuloMap) -> *const c_char {
    // SAFETY: see `get`.
    match unsafe { get(map) } {
        Some(m) => {
            m.text = c_string(&m.map.error().map(|e: MapError| e.to_string()).unwrap_or_default());
            m.text.as_ptr()
        }
        None => LAST_ERROR.with(|last| last.borrow().1.as_ptr()),
    }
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
    if let Some(s) = m.surface.as_mut() {
        s.resize(m.map.device(), width, height);
    } else if m.iosurfaces.is_none() && m.target.size() != (width.max(1), height.max(1)) {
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

/// Centre and zoom: `what` 0 = longitude, 1 = latitude, 2 = zoom, 3 = pitch, 4 = bearing (degrees), 5 = lowest
/// and 6 = highest zoom allowed, 7 = 1 in 2D.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_view(map: *mut BirdokuloMap, what: u32) -> f64 {
    // SAFETY: see `get`.
    let Some(m) = (unsafe { get(map) }) else { return f64::NAN };
    let (lon, lat, zoom) = m.map.view();
    let (pitch, bearing) = m.map.orientation();
    let (min, max) = m.map.zoom_range();
    let flat = f64::from(u8::from(m.map.is_2d()));
    [lon, lat, zoom, pitch, bearing, min, max, flat].get(what as usize).copied().unwrap_or(f64::NAN)
}

/// A number that grows whenever the view changes (centre, zoom, pitch, bearing, size, the ground's height): project
/// again what is drawn over the map.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_view_revision(map: *mut BirdokuloMap) -> u64 {
    // SAFETY: see `get`.
    unsafe { get(map) }.map_or(0, |m| m.map.view_revision())
}

/// Reads `n` points of two doubles at `input`, maps them with `f` and writes `n` points to `out` (which may be
/// `input`). Returns `n`, or 0 for null pointers.
///
/// # Safety
/// `input` and `out` point to `2 * n` doubles (readable, writable).
unsafe fn map_points(input: *const f64, n: usize, out: *mut f64, f: impl FnOnce(&[f64]) -> Vec<f64>) -> usize {
    if input.is_null() || out.is_null() || n == 0 {
        return 0;
    }
    let Some(len) = n.checked_mul(2) else { return 0 };
    // SAFETY: the caller guarantees `2 * n` readable doubles; copied before `out` (maybe the same memory) is written.
    let points = unsafe { std::slice::from_raw_parts(input, len) }.to_vec();
    let result = f(&points);
    // SAFETY: the caller guarantees `2 * n` writable doubles at `out`; `result` has exactly `2 * n`.
    unsafe { std::ptr::copy_nonoverlapping(result.as_ptr(), out, len) };
    n
}

/// A buffer of `2 * n` doubles the library owns (zeroed), for hosts without an allocator: write points into it and
/// pass it to `birdokulo_map_project` or `_unproject` as input and output. Valid until the next call of this function
/// on the same map.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_points(map: *mut BirdokuloMap, n: usize) -> *mut f64 {
    // SAFETY: see `get`.
    let Some(m) = (unsafe { get(map) }) else { return std::ptr::null_mut() };
    let Some(len) = n.checked_mul(2) else { return std::ptr::null_mut() };
    m.points.clear();
    m.points.resize(len, 0.0);
    m.points.as_mut_ptr()
}

/// `n` points (`lon, lat` in degrees at `lon_lat`) to the screen (`x, y` in logical pixels at `out`, which may be
/// `lon_lat`), each at the ground's height where a loaded tile has terrain; NaN behind the camera. Returns `n`.
///
/// # Safety
/// `map` as for every function here; `lon_lat` and `out` point to `2 * n` doubles.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_project(
    map: *mut BirdokuloMap,
    lon_lat: *const f64,
    n: usize,
    out: *mut f64,
) -> usize {
    // SAFETY: see `get`.
    let Some(m) = (unsafe { get(map) }) else { return 0 };
    // SAFETY: passed on from the caller.
    unsafe { map_points(lon_lat, n, out, |p| m.map.project(p)) }
}

/// `n` screen points (`x, y` in logical pixels at `xy`) to the ground under them (`lon, lat` at `out`, which may be
/// `xy`); NaN above the horizon. Returns `n`.
///
/// # Safety
/// `map` as for every function here; `xy` and `out` point to `2 * n` doubles.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_unproject(
    map: *mut BirdokuloMap,
    xy: *const f64,
    n: usize,
    out: *mut f64,
) -> usize {
    // SAFETY: see `get`.
    let Some(m) = (unsafe { get(map) }) else { return 0 };
    // SAFETY: passed on from the caller.
    unsafe { map_points(xy, n, out, |p| m.map.unproject(p)) }
}

/// Shows the box (degrees) as large as it fits, `padding` logical pixels from the edges, at the current pitch and
/// bearing. Returns the zoom chosen.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_fit_bounds(
    map: *mut BirdokuloMap,
    west: f64,
    south: f64,
    east: f64,
    north: f64,
    padding: f64,
) -> f64 {
    // SAFETY: see `get`.
    unsafe { get(map) }.map_or(f64::NAN, |m| m.map.fit_bounds(west, south, east, north, padding))
}

/// The zoom levels the camera may take (within 0 to 22; default 2 to 19); `birdokulo_map_view` 5 and 6 give the
/// range in effect.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_set_zoom_range(map: *mut BirdokuloMap, min: f64, max: f64) {
    // SAFETY: see `get`.
    if let Some(m) = unsafe { get(map) } {
        m.map.set_zoom_range(min, max);
    }
}

/// 2D (`on` = 1): footprints, flat terrain, straight down with north up, turning and tilting locked; 0: free again,
/// buildings in 3D. Returns the setting in effect.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_set_2d(map: *mut BirdokuloMap, on: i32) -> i32 {
    // SAFETY: see `get`.
    unsafe { get(map) }.map_or(0, |m| {
        m.map.set_2d(on != 0);
        i32::from(m.map.is_2d())
    })
}

/// The sources of what the last frame showed, NUL-terminated: one per line, `id TAB licence TAB url TAB text`,
/// OpenStreetMap first; valid until the next call.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_sources(map: *mut BirdokuloMap) -> *const c_char {
    // SAFETY: see `get`.
    let Some(m) = (unsafe { get(map) }) else { return std::ptr::null() };
    m.text = c_string(&source_lines(m.map.sources().into_iter().map(|s| (s.id, Some(s)))));
    m.text.as_ptr()
}

/// Reads the tile set's `meta.json` (`len` bytes of UTF-8): limits tile requests to its bounds, keeps its data date
/// and sources. Returns 0, or -1 (`birdokulo_map_meta_text(map, 2)` says why).
///
/// # Safety
/// `map` as for every function here; `json` points to `len` readable bytes (it may be the staging buffer).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_set_meta(map: *mut BirdokuloMap, json: *const u8, len: usize) -> i32 {
    // SAFETY: see `get`.
    let Some(m) = (unsafe { get(map) }) else { return -1 };
    // SAFETY: passed on from the caller.
    let result = unsafe { utf8(json, len) }.and_then(|text| m.map.set_meta(&text).map(|_| ()));
    m.meta_error = c_string(result.as_ref().err().map_or("", String::as_str));
    if result.is_ok() { 0 } else { -1 }
}

/// What the last `birdokulo_map_set_meta` read: `what` 0 = the data's date (ISO 8601; empty if the tile set names
/// none), 1 = its sources as lines like `birdokulo_map_sources`, 2 = why it failed. NUL-terminated, valid until the
/// next call.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_meta_text(map: *mut BirdokuloMap, what: u32) -> *const c_char {
    // SAFETY: see `get`.
    let Some(m) = (unsafe { get(map) }) else { return std::ptr::null() };
    if what == 2 {
        return m.meta_error.as_ptr();
    }
    let text = match (m.map.meta(), what) {
        (Some(meta), 0) => meta.data_date.clone().unwrap_or_default(),
        (Some(meta), 1) => source_lines(meta.source_info().into_iter()),
        _ => String::new(),
    };
    m.text = c_string(&text);
    m.text.as_ptr()
}

/// `len` bytes at `bytes` as UTF-8 text.
///
/// # Safety
/// `bytes` is null or points to `len` readable bytes.
unsafe fn utf8(bytes: *const u8, len: usize) -> Result<String, String> {
    if bytes.is_null() {
        return Err("nothing given".to_owned());
    }
    // SAFETY: the caller guarantees `len` readable bytes at `bytes` for the duration of the call.
    let slice = unsafe { std::slice::from_raw_parts(bytes, len) };
    std::str::from_utf8(slice).map(str::to_owned).map_err(|e| format!("not UTF-8: {e}"))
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
/// 16 house numbers, 32 stations alone (since birdokulo 0.3.1: a station shows where 8 or 32 is set; masks without
/// 32 work as before). Default 63, all (31 before 0.3.1: the same labels). Returns the mask now in effect.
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
    if m.surface.is_some() || m.iosurfaces.is_some() {
        return std::ptr::null();
    }
    match m.target.render(&mut m.map) {
        Ok(()) => m.target.pixels.as_ptr(),
        Err(_) => std::ptr::null(),
    }
}

/// Statistics of the last frame: 0 = total ms (draw and read back), 1 = CPU ms, 2 = tiles, 3 = draw calls,
/// 4 = triangles, 5 = labels, 6 = 1 while tiles are being fetched, 7 = GPU ms of an earlier frame (NaN without
/// timestamp queries), 8 = labels left out because buildings or hills hide them, 9 = ms placing labels. For a
/// surface map, 0 is the CPU time of `birdokulo_map_present` (the GPU works on after it).
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_stat(map: *mut BirdokuloMap, what: u32) -> f64 {
    // SAFETY: see `get`.
    let Some(m) = (unsafe { get(map) }) else { return f64::NAN };
    let s = m.map.stats();
    match what {
        0 => match (&m.surface, &m.iosurfaces) {
            (Some(s), _) => s.frame_ms,
            (_, Some(t)) => t.frame_ms,
            _ => m.target.frame_ms,
        },
        1 => s.cpu_ms,
        2 => s.tiles as f64,
        3 => s.draw_calls as f64,
        4 => s.triangles as f64,
        5 => s.labels as f64,
        6 => m.map.loading() as u8 as f64,
        7 => s.gpu_ms.unwrap_or(f64::NAN),
        8 => m.map.occlusion_stats().0 as f64,
        9 => m.map.occlusion_stats().1,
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

/// Switches to the theme `id` (NUL-terminated UTF-8): a built-in one or a style added with
/// `birdokulo_map_add_style`. Returns 0, or -1 if there is no such theme.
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
    match id.to_str() {
        Ok(id) if m.map.set_theme_id(id) => 0,
        _ => -1,
    }
}

/// Loads a style (JSON, `len` bytes of UTF-8; format in `docs/map.md`; `extends` may name a built-in theme or a
/// style added before) and switches to it. Returns 0, or -1 if the style is invalid: then the map keeps its theme
/// and `birdokulo_map_theme_error` says why.
///
/// `json` may point into the staging buffer (`birdokulo_map_staging`), so a host needs no allocator of its own.
///
/// # Safety
/// `map` as for every function here; `json` points to `len` readable bytes (or is null).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_load_theme(map: *mut BirdokuloMap, json: *const u8, len: usize) -> i32 {
    // SAFETY: see `get`.
    let Some(m) = (unsafe { get(map) }) else { return -1 };
    // SAFETY: passed on from the caller.
    let result = unsafe { utf8(json, len) }.and_then(|text| m.map.load_style(&text).map_err(|e| e.to_string()));
    m.theme_error = c_string(result.as_ref().err().map_or("", String::as_str));
    if result.is_ok() { 0 } else { -1 }
}

/// Adds a style of one's own (JSON with an `id`, not a built-in one) to the map's library without switching to it:
/// later styles may `extend` it, `birdokulo_map_set_theme` and pairs find it by id. A style of the same id is
/// replaced. Returns 0, or -1 (`birdokulo_map_theme_error` says why).
///
/// # Safety
/// `map` as for every function here; `json` points to `len` readable bytes (it may be the staging buffer).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_add_style(map: *mut BirdokuloMap, json: *const u8, len: usize) -> i32 {
    // SAFETY: see `get`.
    let Some(m) = (unsafe { get(map) }) else { return -1 };
    // SAFETY: passed on from the caller.
    let result = unsafe { utf8(json, len) }.and_then(|text| m.map.add_style(&text).map_err(|e| e.to_string()));
    m.theme_error = c_string(result.as_ref().err().map_or("", String::as_str));
    if result.is_ok() { 0 } else { -1 }
}

/// Light (`dark` = 0) or dark (1) appearance: switches to that member of the current theme's pair. Returns 1 if the
/// theme changed, 0 if not (no pair, or already that member), -1 if the pair names an unknown id
/// (`birdokulo_map_theme_error` says which).
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_set_appearance(map: *mut BirdokuloMap, dark: i32) -> i32 {
    // SAFETY: see `get`.
    let Some(m) = (unsafe { get(map) }) else { return -1 };
    match m.map.set_appearance(dark != 0) {
        Ok(changed) => i32::from(changed),
        Err(e) => {
            m.theme_error = c_string(&e.to_string());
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

/// The current theme's `what`: 0 = id, 1 = display name, 2 = the id of its pair's light and 3 of its dark member
/// (empty without a pair); NUL-terminated, valid until the next call.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_theme_text(map: *mut BirdokuloMap, what: u32) -> *const std::ffi::c_char {
    // SAFETY: see `get`.
    let Some(m) = (unsafe { get(map) }) else { return std::ptr::null() };
    let theme = m.map.theme();
    let pair = theme.pair();
    let text = match what {
        0 => theme.id(),
        1 => theme.name(),
        2 => pair.map_or("", |p| p.0),
        3 => pair.map_or("", |p| p.1),
        _ => "",
    };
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

    #[test]
    fn abi_and_null_maps() {
        assert_eq!(birdokulo_map_abi_version(), 0x0001_0006);
        let null = std::ptr::null_mut();
        let mut out = [0.0; 2];
        // SAFETY: null maps and null pointers are allowed and ignored.
        unsafe {
            assert_eq!(birdokulo_map_project(null, [13.4, 52.5].as_ptr(), 1, out.as_mut_ptr()), 0);
            assert_eq!(birdokulo_map_view_revision(null), 0);
            assert!(birdokulo_map_sources(null).is_null());
            assert_eq!(birdokulo_map_set_meta(null, b"{}".as_ptr(), 2), -1);
            assert_eq!(birdokulo_map_add_style(null, b"{}".as_ptr(), 2), -1);
            assert!(birdokulo_map_view(null, 5).is_nan());
        }
    }

    /// The new functions on a real map (skipped without a GPU adapter, which `birdokulo_map_error` then names).
    #[test]
    fn a_map_through_the_abi() {
        let m = birdokulo_map_new(800, 600, 2.0, 14);
        let text = |p: *const c_char| {
            // SAFETY: the library returns NUL-terminated strings, valid until the next call.
            unsafe { std::ffi::CStr::from_ptr(p) }.to_str().unwrap().to_owned()
        };
        if m.is_null() {
            // SAFETY: null asks for the last creation error.
            let (code, why) = unsafe { (birdokulo_map_error(m), text(birdokulo_map_error_text(m))) };
            assert!((1..=3).contains(&code), "{code}");
            eprintln!("skipped: {why}");
            return;
        }
        // SAFETY: `m` is a live map, used by this thread only; the buffers have the sizes passed.
        unsafe {
            assert_eq!(birdokulo_map_error(m), 0);
            assert_eq!(text(birdokulo_map_error_text(m)), "");
            birdokulo_map_set_view(m, 13.4, 52.52, 15.0);
            let r = birdokulo_map_view_revision(m);
            let buf = birdokulo_map_points(m, 2);
            std::slice::from_raw_parts_mut(buf, 4).copy_from_slice(&[13.4, 52.52, 13.401, 52.521]);
            assert_eq!(birdokulo_map_project(m, buf, 2, buf), 2);
            let mut points = [0.0; 4];
            points.copy_from_slice(std::slice::from_raw_parts(buf, 4));
            assert!((points[0] - 200.0).abs() < 1e-6 && (points[1] - 150.0).abs() < 1e-6, "{points:?}");
            assert_eq!(birdokulo_map_unproject(m, points.as_ptr(), 2, points.as_mut_ptr()), 2);
            assert!((points[2] - 13.401).abs() < 1e-9);
            let zoom = birdokulo_map_fit_bounds(m, 13.3, 52.4, 13.5, 52.6, 10.0);
            assert!(zoom > 9.0 && zoom < 13.0 && birdokulo_map_view_revision(m) > r);
            birdokulo_map_set_zoom_range(m, 4.0, 12.0);
            assert_eq!((birdokulo_map_view(m, 5), birdokulo_map_view(m, 6)), (4.0, 12.0));
            assert_eq!(birdokulo_map_set_2d(m, 1), 1);
            assert_eq!(birdokulo_map_view(m, 7), 1.0);
            assert_eq!(
                text(birdokulo_map_sources(m)),
                "osm\tODbL-1.0\thttps://www.openstreetmap.org/copyright\t© OpenStreetMap contributors"
            );
            let meta = br#"{"bounds": [13, 52, 14, 53], "data_date": "2026-12-01T00:00:00Z", "sources": [{"id": "osm"}, {"id": "new"}]}"#;
            assert_eq!(birdokulo_map_set_meta(m, meta.as_ptr(), meta.len()), 0);
            assert_eq!(text(birdokulo_map_meta_text(m, 0)), "2026-12-01T00:00:00Z");
            assert!(text(birdokulo_map_meta_text(m, 1)).ends_with("\nnew\t\t\t"));
            assert_eq!(birdokulo_map_set_meta(m, b"[".as_ptr(), 1), -1);
            assert!(text(birdokulo_map_meta_text(m, 2)).contains("syntax"));
            let style = br#"{"birdokulo_style": 1, "id": "mine", "extends": "korvo"}"#;
            assert_eq!(birdokulo_map_add_style(m, style.as_ptr(), style.len()), 0);
            let child = br#"{"birdokulo_style": 1, "extends": "mine"}"#;
            assert_eq!(birdokulo_map_load_theme(m, child.as_ptr(), child.len()), 0);
            assert_eq!(birdokulo_map_set_theme(m, c"mine".as_ptr()), 0);
            assert_eq!(birdokulo_map_set_theme(m, c"cigno".as_ptr()), 0);
            assert_eq!(text(birdokulo_map_theme_text(m, 3)), "korvo");
            assert_eq!(birdokulo_map_set_appearance(m, 1), 1);
            assert_eq!(text(birdokulo_map_theme_text(m, 0)), "korvo");
            assert!(!birdokulo_map_render(m).is_null());
            birdokulo_map_free(m);
        }
    }
}
