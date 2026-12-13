// SPDX-License-Identifier: MIT
//! ABI 1.4 (birdokulo 0.2.3): a surface map's surface taken away and given again – for platforms where the host's
//! surface goes and comes while the map lives on (Android: a Flutter `SurfaceProducer`'s `Surface` when the app goes
//! to the background and comes back, or after a resize; `docs/map.md`, "Drawing into a surface").
//!
//! The map keeps everything else – camera, tiles, theme, layers – so the next frame needs nothing fetched again.

use std::ffi::{CString, c_void};

use birdokulo_map::wgpu;

use crate::{BirdokuloMap, LAST_ERROR, c_string, get};

fn error(text: &str) {
    LAST_ERROR.with(|last| *last.borrow_mut() = (3, c_string(text)));
}

/// Gives a surface map (`birdokulo_map_new_for_surface`) a new surface: `kind`, `handle` and `display` as there; the
/// size stays the map's (`birdokulo_map_resize` changes it). With `handle` null the map lets its surface go – after
/// the GPU is done with it, so the host may release the handle when this returns – and `birdokulo_map_present`
/// returns 1 until it has a new one. The new surface must offer the map's format (the platform and adapter the map
/// was made for give the same). 0 done (the next `birdokulo_map_present` draws a full frame), -1 not: not a surface
/// map, or the surface cannot be made – the map is then without a surface; `birdokulo_map_error(NULL)` is 3 and
/// `birdokulo_map_error_text(NULL)` says why.
///
/// # Safety
/// `map` as for every function here; `handle` and `display` null or what `kind` names, valid until the next call
/// of this function on the map or until the map is freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_set_surface(
    map: *mut BirdokuloMap,
    kind: u32,
    handle: *mut c_void,
    display: *mut c_void,
) -> i32 {
    // SAFETY: see `get`.
    let Some(m) = (unsafe { get(map) }) else { return -1 };
    let BirdokuloMap { map, surface, .. } = m;
    let Some(s) = surface.as_mut() else {
        error("not a surface map (birdokulo_map_new_for_surface)");
        return -1;
    };
    // The old surface goes first: frames still in flight finish on the GPU before it is dropped.
    if s.surface.is_some() {
        let _ = map.device().poll(wgpu::PollType::wait_indefinitely());
        s.surface = None;
    }
    if handle.is_null() {
        LAST_ERROR.with(|last| *last.borrow_mut() = (0, CString::default()));
        return 0;
    }
    // SAFETY: the caller passes handles of `kind`, valid while the map uses them.
    let made = unsafe { crate::v12::target(kind, handle, display) }
        .and_then(|target| unsafe { s.instance.create_surface_unsafe(target) }.map_err(|e| e.to_string()));
    let new = match made {
        Ok(new) => new,
        Err(e) => {
            error(&format!("no surface: {e}"));
            return -1;
        }
    };
    let caps = new.get_capabilities(&s.adapter);
    if !caps.formats.contains(&s.config.format) {
        error(&format!("the new surface does not offer the map's format {:?}", s.config.format));
        return -1;
    }
    s.copyable = caps.usages.contains(wgpu::TextureUsages::COPY_SRC);
    if !s.copyable {
        s.config.usage -= wgpu::TextureUsages::COPY_SRC;
    }
    if !caps.alpha_modes.contains(&s.config.alpha_mode) {
        s.config.alpha_mode = caps.alpha_modes.first().copied().unwrap_or(wgpu::CompositeAlphaMode::Auto);
    }
    new.configure(map.device(), &s.config);
    s.surface = Some(new);
    // Everything is drawn again into the new surface (a resize to the same size marks the map as moved).
    let camera = map.camera();
    map.resize(camera.width, camera.height, camera.pixel_ratio);
    LAST_ERROR.with(|last| *last.borrow_mut() = (0, CString::default()));
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_surface_maps_take_a_surface() {
        // SAFETY: null maps are refused; an offscreen map is live and used by this thread only.
        unsafe {
            assert_eq!(
                birdokulo_map_set_surface(std::ptr::null_mut(), 1, std::ptr::null_mut(), std::ptr::null_mut()),
                -1
            );
            let m = crate::birdokulo_map_new(8, 8, 1.0, 14);
            if m.is_null() {
                return;
            }
            assert_eq!(birdokulo_map_set_surface(m, 1, std::ptr::null_mut(), std::ptr::null_mut()), -1);
            assert_eq!(crate::birdokulo_map_error(std::ptr::null_mut()), 3);
            crate::birdokulo_map_free(m);
        }
    }

    /// A surface taken away and a new one given (two `CAMetalLayer`s standing in for Android's windows): nothing is
    /// drawn in between, the new one gets a full frame that can be read back.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_surface_goes_and_a_new_one_comes() {
        use crate::v12::kind::METAL_LAYER;
        use crate::v12::tests::{metal_layer, send};
        let (a, b) = (metal_layer(), metal_layer());
        // SAFETY: live layers that outlive the map's use of them, the map used by this thread only.
        unsafe {
            let m = crate::v12::birdokulo_map_new_for_surface(
                std::ptr::null(),
                METAL_LAYER,
                a,
                std::ptr::null_mut(),
                64,
                48,
                1.0,
                14,
            );
            if m.is_null() {
                eprintln!("no GPU");
            } else {
                crate::birdokulo_map_set_view(m, 13.4, 52.5, 14.0);
                assert_eq!(crate::v12::birdokulo_map_present(m), 0);
                assert_eq!(birdokulo_map_set_surface(m, METAL_LAYER, std::ptr::null_mut(), std::ptr::null_mut()), 0);
                assert_eq!(crate::v12::birdokulo_map_present(m), 1);
                assert!(
                    crate::v13::birdokulo_map_present_read(m, std::ptr::null_mut(), std::ptr::null_mut()).is_null()
                );
                assert_eq!(birdokulo_map_set_surface(m, METAL_LAYER, b, std::ptr::null_mut()), 0);
                assert_eq!(crate::birdokulo_map_needs_redraw(m), 1);
                let (mut w, mut h) = (0, 0);
                let mut pixels = std::ptr::null();
                for _ in 0..10 {
                    pixels = crate::v13::birdokulo_map_present_read(m, &mut w, &mut h);
                    if !pixels.is_null() {
                        break;
                    }
                }
                assert!(!pixels.is_null());
                assert_eq!((w, h), (64, 48));
                crate::birdokulo_map_free(m);
            }
            send(a, c"release");
            send(b, c"release");
        }
    }
}
