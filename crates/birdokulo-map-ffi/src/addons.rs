// SPDX-License-Identifier: MIT
//! Split maps, ABI 1.3 (birdokulo 0.2.2; `docs/map.md`, "Split maps: base and 3D add-on"): 3D add-ons – tile sets
//! with terrain and buildings – laid over the base. The host fetches add-on tiles as it fetches base tiles: it asks
//! which ([`birdokulo_map_addon_requests`]), writes each into the staging buffer and reports it
//! ([`birdokulo_map_addon_loaded`]) or reports it missing. A base tile is drawn once its add-on tiles are there.

use birdokulo_map::format::TileId;

use crate::{BirdokuloMap, c_string, get, utf8};

/// Lays a 3D add-on over the map: `len` bytes of its `meta.json` (`"layer": "3d"`). Returns its id (from 1), or 0
/// (`birdokulo_map_meta_text(map, 2)` says why). Tiles loaded so far are asked for again.
///
/// # Safety
/// `map` as for every function here; `json` points to `len` readable bytes (it may be the staging buffer).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_addon_add(map: *mut BirdokuloMap, json: *const u8, len: usize) -> u32 {
    // SAFETY: see `get`.
    let Some(m) = (unsafe { get(map) }) else { return 0 };
    // SAFETY: passed on from the caller.
    let result = unsafe { utf8(json, len) }.and_then(|text| m.map.add_addon(&text));
    m.meta_error = c_string(result.as_ref().err().map_or("", String::as_str));
    result.unwrap_or(0)
}

/// Removes an add-on: 1 removed, 0 no add-on of that id.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_addon_remove(map: *mut BirdokuloMap, addon: u32) -> i32 {
    // SAFETY: see `get`.
    unsafe { get(map) }.map_or(0, |m| m.map.remove_addon(addon) as i32)
}

/// Add-on tiles to fetch now, in an array the library owns: the number of tiles, then `addon, z, x, y` for each.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_addon_requests(map: *mut BirdokuloMap) -> *const u32 {
    // SAFETY: see `get`.
    let Some(m) = (unsafe { get(map) }) else { return std::ptr::null() };
    let tiles = m.map.addon_requests();
    m.requests = std::iter::once(tiles.len() as u32)
        .chain(tiles.into_iter().flat_map(|(a, t)| [a, t.z as u32, t.x, t.y]))
        .collect();
    m.requests.as_ptr()
}

/// The first `len` bytes of the staging buffer are tile `z/x/y` of add-on `addon`. Returns 0, or -1 if the tile
/// it completes could not be put together (it is then drawn from the base alone or not at all).
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_addon_loaded(
    map: *mut BirdokuloMap,
    addon: u32,
    z: u32,
    x: u32,
    y: u32,
    len: usize,
) -> i32 {
    // SAFETY: see `get`.
    let Some(m) = (unsafe { get(map) }) else { return -1 };
    let len = len.min(m.staging.len());
    let bytes = std::mem::take(&mut m.staging);
    let result = m.map.addon_loaded(addon, TileId::new(z.min(31) as u8, x, y), &bytes[..len]);
    m.staging = bytes;
    if result.is_ok() { 0 } else { -1 }
}

/// Tile `z/x/y` of add-on `addon` does not exist or could not be fetched.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_addon_missing(map: *mut BirdokuloMap, addon: u32, z: u32, x: u32, y: u32) {
    // SAFETY: see `get`.
    if let Some(m) = unsafe { get(map) } {
        m.map.addon_missing(addon, TileId::new(z.min(31) as u8, x, y));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn null_maps() {
        let null = std::ptr::null_mut();
        // SAFETY: null maps are allowed and ignored.
        unsafe {
            assert_eq!(birdokulo_map_addon_add(null, b"{}".as_ptr(), 2), 0);
            assert_eq!(birdokulo_map_addon_remove(null, 1), 0);
            assert!(birdokulo_map_addon_requests(null).is_null());
            assert_eq!(birdokulo_map_addon_loaded(null, 1, 0, 0, 0, 0), -1);
            birdokulo_map_addon_missing(null, 1, 0, 0, 0);
        }
    }
}
