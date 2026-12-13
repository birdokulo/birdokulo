// SPDX-License-Identifier: MIT
//! The functions of ABI 1.4 (birdokulo 0.2.3) for iOS and macOS (those for drawing without a GPU are in `v14.rs`):
//! drawing into IOSurfaces the host owns, so that a
//! frame reaches a compositor that takes IOSurfaces – Flutter's texture registry (a `CVPixelBuffer` backed by the
//! IOSurface), Core Animation, AVFoundation – without a copy through the CPU (`docs/map.md`, "Drawing into
//! IOSurfaces").
//!
//! The host makes two or three IOSurfaces of the same size in 8-bit BGRA (`kCVPixelFormatType_32BGRA`, 'BGRA'),
//! hands them over once, and calls [`birdokulo_map_present_iosurface`] for each frame: the engine draws into the next
//! surface in turn, waits until the GPU is done with it and returns its index – the host then shows that surface.
//! On other platforms the functions exist too (the header is the same everywhere) and fail with error 3.

use std::ffi::{CString, c_void};

use birdokulo_map::offscreen::Offscreen;
use birdokulo_map::wgpu;
use birdokulo_map::{MapContext, MapError};

use crate::v12::BirdokuloContext;
use crate::{BirdokuloMap, LAST_ERROR, c_string, get};

/// The format an IOSurface map draws in: 8-bit BGRA without sRGB conversion, like the other targets.
pub const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8Unorm;

/// The IOSurfaces a map draws into, as wgpu textures, and which comes next.
#[derive(Debug)]
pub(crate) struct IoSurfaceTarget {
    views: Vec<wgpu::TextureView>,
    /// The textures, kept beside their views (and with them the IOSurfaces they were made from).
    _textures: Vec<wgpu::Texture>,
    /// The library's own references to the IOSurfaces (the host may release its own).
    #[cfg(target_vendor = "apple")]
    _surfaces: Vec<objc2_core_foundation::CFRetained<objc2_io_surface::IOSurfaceRef>>,
    /// Physical pixels.
    size: (u32, u32),
    next: usize,
    /// Milliseconds the last `birdokulo_map_present_iosurface` took: draw, submit, until the GPU was done.
    pub(crate) frame_ms: f64,
}

fn error(code: u32, text: &str) {
    LAST_ERROR.with(|last| *last.borrow_mut() = (code, c_string(text)));
}

fn succeed() {
    LAST_ERROR.with(|last| *last.borrow_mut() = (0, CString::default()));
}

/// The host's surface pointers as a slice; why not.
///
/// # Safety
/// `surfaces` is null or points to `count` pointers.
unsafe fn surface_list<'a>(surfaces: *const *mut c_void, count: u32) -> Result<&'a [*mut c_void], String> {
    if surfaces.is_null() || count == 0 {
        return Err("no IOSurfaces given".to_owned());
    }
    if count > 8 {
        return Err(format!("{count} IOSurfaces: at most 8"));
    }
    // SAFETY: the caller passes `count` pointers.
    Ok(unsafe { std::slice::from_raw_parts(surfaces, count as usize) })
}

/// Makes a map that draws into the host's IOSurfaces (`count` of them, 1 to 8, the same size, 8-bit BGRA –
/// `kCVPixelFormatType_32BGRA`, e.g. from a `CVPixelBuffer` made with `kCVPixelBufferIOSurfacePropertiesKey` and
/// `kCVPixelBufferMetalCompatibilityKey`). The map's size is theirs (physical pixels). With a context the map uses
/// its device, else one of its own. The library keeps its own references to the surfaces (the host may release
/// its); it never reads or writes them on the CPU. Null on error: `birdokulo_map_error(NULL)` and
/// `birdokulo_map_error_text(NULL)` say why (3: not an IOSurface of that format, sizes differ, not iOS or macOS).
///
/// # Safety
/// `context` is null or live; `surfaces` points to `count` `IOSurfaceRef`s.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_new_for_iosurfaces(
    context: *const BirdokuloContext,
    surfaces: *const *mut c_void,
    count: u32,
    pixel_ratio: f64,
    max_zoom: u8,
) -> *mut BirdokuloMap {
    // SAFETY: passed on from the caller.
    match unsafe { iosurface_map(context, surfaces, count, pixel_ratio, max_zoom) } {
        Ok(m) => {
            succeed();
            m
        }
        Err(e) => {
            LAST_ERROR.with(|last| *last.borrow_mut() = (e.code(), c_string(&e.to_string())));
            std::ptr::null_mut()
        }
    }
}

/// # Safety
/// As for `birdokulo_map_new_for_iosurfaces`.
unsafe fn iosurface_map(
    context: *const BirdokuloContext,
    surfaces: *const *mut c_void,
    count: u32,
    pixel_ratio: f64,
    max_zoom: u8,
) -> Result<*mut BirdokuloMap, MapError> {
    // SAFETY: the caller passes `count` pointers (or null).
    let list = unsafe { surface_list(surfaces, count) }.map_err(MapError::Device)?;
    // SAFETY: the caller passes a live context or null.
    let context = match unsafe { context.as_ref() } {
        Some(c) => c.context.clone(),
        None => MapContext::new()?,
    };
    // SAFETY: the caller passes IOSurfaceRefs.
    let target = unsafe { make_target(&context.device, list) }.map_err(MapError::Device)?;
    let (width, height) = target.size;
    let map = context.map(FORMAT, width, height, pixel_ratio, max_zoom);
    // The RGBA path is not used for an IOSurface map; a 1 × 1 target keeps the struct whole.
    let offscreen = Offscreen::new(map.device(), 1, 1);
    let m = crate::v12::wrap(map, offscreen, context.adapter_name(), None);
    // SAFETY: just made by `wrap`, not yet handed out.
    unsafe { (*m).iosurfaces = Some(target) };
    Ok(m)
}

/// Gives an IOSurface map new surfaces – for a new size, say (the map takes theirs; the old ones are let go):
/// as for `birdokulo_map_new_for_iosurfaces`. 0 done, -1 not (the map keeps its surfaces;
/// `birdokulo_map_error_text(NULL)` says why).
///
/// # Safety
/// `map` as for every function here; `surfaces` points to `count` `IOSurfaceRef`s.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_set_iosurfaces(
    map: *mut BirdokuloMap,
    surfaces: *const *mut c_void,
    count: u32,
    pixel_ratio: f64,
) -> i32 {
    // SAFETY: see `get`.
    let Some(m) = (unsafe { get(map) }) else { return -1 };
    if m.iosurfaces.is_none() {
        error(3, "not an IOSurface map (birdokulo_map_new_for_iosurfaces)");
        return -1;
    }
    // SAFETY: the caller passes `count` IOSurfaceRefs.
    let made = unsafe { surface_list(surfaces, count) }.and_then(|list| unsafe { make_target(m.map.device(), list) });
    match made {
        Ok(target) => {
            let (width, height) = target.size;
            // The old surfaces may still be drawn into on the GPU: let them go once it is done.
            let _ = m.map.device().poll(wgpu::PollType::wait_indefinitely());
            m.iosurfaces = Some(target);
            m.map.resize(width, height, pixel_ratio);
            succeed();
            0
        }
        Err(e) => {
            error(3, &e);
            -1
        }
    }
}

/// Draws a frame into the next of the map's IOSurfaces (in turn), waits until the GPU is done with it and returns
/// its index (0 to count − 1): show that surface now. The others are not touched by this call, so a compositor may
/// still read the surface shown before. -1 if nothing was drawn: `birdokulo_map_error(map)` is not 0 when the map
/// cannot draw, else `birdokulo_map_error(NULL)` is 3 (not an IOSurface map, or the map was resized with
/// `birdokulo_map_resize` – give it surfaces of the new size with `birdokulo_map_set_iosurfaces`).
/// `birdokulo_map_stat(map, 0)` is the time this call took.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_present_iosurface(map: *mut BirdokuloMap) -> i32 {
    // SAFETY: see `get`.
    let Some(m) = (unsafe { get(map) }) else { return -1 };
    let BirdokuloMap { map, iosurfaces, .. } = m;
    let Some(t) = iosurfaces.as_mut() else {
        error(3, "not an IOSurface map (birdokulo_map_new_for_iosurfaces)");
        return -1;
    };
    if map.error().is_some() {
        return -1;
    }
    let camera = map.camera();
    if (camera.width, camera.height) != t.size {
        error(
            3,
            &format!(
                "the map is {} × {}, its IOSurfaces {} × {}: birdokulo_map_set_iosurfaces",
                camera.width, camera.height, t.size.0, t.size.1
            ),
        );
        return -1;
    }
    let started = std::time::Instant::now();
    let index = t.next;
    t.next = (index + 1) % t.views.len();
    map.render(&t.views[index]);
    // The host shows the surface as soon as this returns, on a queue of its own (or another process): the frame
    // must be complete in it by then.
    if let Err(e) = map.device().poll(wgpu::PollType::wait_indefinitely()) {
        error(3, &e.to_string());
        return -1;
    }
    t.frame_ms = started.elapsed().as_secs_f64() * 1000.0;
    if map.error().is_some() {
        return -1;
    }
    succeed();
    index as i32
}

#[cfg(not(target_vendor = "apple"))]
unsafe fn make_target(_device: &wgpu::Device, _surfaces: &[*mut c_void]) -> Result<IoSurfaceTarget, String> {
    Err("IOSurfaces exist on iOS and macOS only".to_owned())
}

/// wgpu textures on `device` backed by the IOSurfaces, through the Metal textures made from them.
///
/// # Safety
/// `surfaces` are `IOSurfaceRef`s (not null is checked).
#[cfg(target_vendor = "apple")]
unsafe fn make_target(device: &wgpu::Device, surfaces: &[*mut c_void]) -> Result<IoSurfaceTarget, String> {
    use objc2_core_foundation::CFRetained;
    use objc2_io_surface::IOSurfaceRef;
    use objc2_metal::{MTLDevice, MTLPixelFormat, MTLTextureDescriptor, MTLTextureType, MTLTextureUsage};
    use std::ptr::NonNull;

    /// 'BGRA' (`kCVPixelFormatType_32BGRA`).
    const BGRA: u32 = u32::from_be_bytes(*b"BGRA");

    let mut retained = Vec::with_capacity(surfaces.len());
    for &s in surfaces {
        let Some(s) = NonNull::new(s) else { return Err("an IOSurface is null".to_owned()) };
        // SAFETY: the caller passes IOSurfaceRefs; retained, so it lives as long as the target.
        let surface = unsafe { CFRetained::retain(s.cast::<IOSurfaceRef>()) };
        if surface.pixel_format() != BGRA {
            let f = surface.pixel_format().to_be_bytes();
            return Err(format!("an IOSurface's pixel format is {:?}, not 'BGRA'", String::from_utf8_lossy(&f)));
        }
        retained.push(surface);
    }
    let size = (retained[0].width(), retained[0].height());
    if retained.iter().any(|s| (s.width(), s.height()) != size) {
        return Err("the IOSurfaces differ in size".to_owned());
    }
    let limit = device.limits().max_texture_dimension_2d as usize;
    if size.0 == 0 || size.1 == 0 || size.0 > limit || size.1 > limit {
        return Err(format!("IOSurfaces of {} × {}: 1 to {limit} pixels a side", size.0, size.1));
    }
    let (width, height) = (size.0 as u32, size.1 as u32);
    let mut metal = Vec::with_capacity(retained.len());
    {
        // SAFETY: only the Metal device is read, to make textures on it; wgpu's device stays untouched meanwhile.
        let Some(hal) = (unsafe { device.as_hal::<wgpu::hal::api::Metal>() }) else {
            return Err("the map's device is not a Metal device".to_owned());
        };
        let raw = hal.raw_device();
        // SAFETY: a plain descriptor; the format and sizes are valid (checked above).
        let descriptor = unsafe {
            MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(
                MTLPixelFormat::BGRA8Unorm,
                size.0,
                size.1,
                false,
            )
        };
        descriptor.setUsage(MTLTextureUsage::RenderTarget | MTLTextureUsage::ShaderRead);
        for surface in &retained {
            let Some(texture) = raw.newTextureWithDescriptor_iosurface_plane(&descriptor, surface, 0) else {
                return Err("Metal made no texture from an IOSurface".to_owned());
            };
            metal.push(texture);
        }
    }
    let descriptor = wgpu::TextureDescriptor {
        label: Some("birdokulo-map IOSurface"),
        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    };
    let textures: Vec<wgpu::Texture> = metal
        .into_iter()
        .map(|texture| {
            // SAFETY: a 2D texture of one layer and one mip level in `FORMAT`, `width` × `height`, as described.
            let hal = unsafe {
                wgpu::hal::metal::Device::texture_from_raw(
                    texture,
                    FORMAT,
                    MTLTextureType::Type2D,
                    1,
                    1,
                    wgpu::hal::CopyExtent { width, height, depth: 1 },
                    None,
                )
            };
            // SAFETY: made on this device's Metal device, matching `descriptor`; an IOSurface's contents are
            // defined (the engine clears the target first anyway), and Metal has no layouts to track.
            unsafe {
                device.create_texture_from_hal::<wgpu::hal::api::Metal>(
                    hal,
                    &descriptor,
                    wgpu::TextureUses::UNINITIALIZED,
                )
            }
        })
        .collect();
    let views = textures.iter().map(|t| t.create_view(&wgpu::TextureViewDescriptor::default())).collect();
    Ok(IoSurfaceTarget {
        views,
        _textures: textures,
        _surfaces: retained,
        size: (width, height),
        next: 0,
        frame_ms: 0.0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bad_arguments_fail_with_a_reason() {
        // SAFETY: null maps and lists are allowed and refused.
        unsafe {
            assert!(birdokulo_map_new_for_iosurfaces(std::ptr::null(), std::ptr::null(), 0, 1.0, 14).is_null());
            assert_eq!(crate::birdokulo_map_error(std::ptr::null_mut()), 3);
            assert_eq!(birdokulo_map_present_iosurface(std::ptr::null_mut()), -1);
            let none = [std::ptr::null_mut::<c_void>()];
            assert_eq!(birdokulo_map_set_iosurfaces(std::ptr::null_mut(), none.as_ptr(), 1, 1.0), -1);
        }
        let m = crate::birdokulo_map_new(8, 8, 1.0, 14);
        if m.is_null() {
            return;
        }
        // SAFETY: a live map, used by this thread only.
        unsafe {
            assert_eq!(birdokulo_map_present_iosurface(m), -1);
            assert_eq!(crate::birdokulo_map_error(std::ptr::null_mut()), 3);
            assert_eq!(crate::birdokulo_map_error(m), 0);
            crate::birdokulo_map_free(m);
        }
    }

    /// Real IOSurfaces (made here as a host would), drawn into in turn and read on the CPU.
    #[cfg(target_vendor = "apple")]
    pub(crate) fn iosurface(
        width: i32,
        height: i32,
    ) -> objc2_core_foundation::CFRetained<objc2_io_surface::IOSurfaceRef> {
        use objc2_core_foundation::{CFDictionary, CFNumber, CFType};
        use objc2_io_surface::{
            IOSurfaceRef, kIOSurfaceBytesPerElement, kIOSurfaceHeight, kIOSurfacePixelFormat, kIOSurfaceWidth,
        };
        let numbers = [width, height, 4, i32::from_be_bytes(*b"BGRA")].map(CFNumber::new_i32);
        // SAFETY: the keys are IOSurface's constants.
        let keys = unsafe { [kIOSurfaceWidth, kIOSurfaceHeight, kIOSurfaceBytesPerElement, kIOSurfacePixelFormat] };
        let values: Vec<&CFType> = numbers.iter().map(|n| n.as_ref()).collect();
        let properties = CFDictionary::<objc2_core_foundation::CFString, CFType>::from_slices(&keys, &values);
        // SAFETY: a dictionary of the properties IOSurfaceCreate takes.
        unsafe { IOSurfaceRef::new(properties.as_opaque()) }.expect("an IOSurface")
    }

    /// The first pixel of an IOSurface, read on the CPU (BGRA).
    #[cfg(target_vendor = "apple")]
    fn first_pixel(surface: &objc2_io_surface::IOSurfaceRef) -> [u8; 4] {
        use objc2_io_surface::IOSurfaceLockOptions;
        // SAFETY: locked for reading while the bytes are read; the surface has at least one BGRA pixel.
        unsafe {
            assert_eq!(surface.lock(IOSurfaceLockOptions::ReadOnly, std::ptr::null_mut()), 0);
            let p = surface.base_address().as_ptr().cast::<u8>();
            let px = [*p, *p.add(1), *p.add(2), *p.add(3)];
            surface.unlock(IOSurfaceLockOptions::ReadOnly, std::ptr::null_mut());
            px
        }
    }

    #[cfg(target_vendor = "apple")]
    #[test]
    fn draws_into_iosurfaces_in_turn() {
        let surfaces: Vec<_> = (0..3).map(|_| iosurface(64, 48)).collect();
        let ptrs: Vec<*mut c_void> =
            surfaces.iter().map(|s| (&**s as *const objc2_io_surface::IOSurfaceRef).cast_mut().cast()).collect();
        // SAFETY: live IOSurfaces; the map is used by this thread only.
        unsafe {
            let m = birdokulo_map_new_for_iosurfaces(std::ptr::null(), ptrs.as_ptr(), 3, 1.0, 14);
            if m.is_null() {
                let text = std::ffi::CStr::from_ptr(crate::birdokulo_map_error_text(std::ptr::null_mut()));
                assert_ne!(crate::birdokulo_map_error(std::ptr::null_mut()), 3, "{text:?}");
                return eprintln!("skipped: {text:?}");
            }
            assert!(crate::birdokulo_map_render(m).is_null(), "no RGBA path for an IOSurface map");
            for want in [0, 1, 2, 0] {
                assert_eq!(birdokulo_map_present_iosurface(m), want);
            }
            // The theme's background, opaque, in each surface – written by the GPU, read here without a copy.
            for s in &surfaces {
                let [b, g, r, a] = first_pixel(s);
                assert_eq!(a, 255);
                assert!(r > 200 && g > 200 && b > 180, "background {r} {g} {b}");
            }
            assert!(crate::birdokulo_map_stat(m, 0) > 0.0);
            // Resized without new surfaces: refused with a reason, until it gets them.
            crate::birdokulo_map_resize(m, 32, 24, 1.0);
            assert_eq!(birdokulo_map_present_iosurface(m), -1);
            assert_eq!(crate::birdokulo_map_error(std::ptr::null_mut()), 3);
            let small: Vec<_> = (0..2).map(|_| iosurface(32, 24)).collect();
            let small_ptrs: Vec<*mut c_void> =
                small.iter().map(|s| (&**s as *const objc2_io_surface::IOSurfaceRef).cast_mut().cast()).collect();
            assert_eq!(birdokulo_map_set_iosurfaces(m, small_ptrs.as_ptr(), 2, 1.0), 0);
            drop(small);
            assert_eq!(birdokulo_map_present_iosurface(m), 0);
            assert_eq!(birdokulo_map_present_iosurface(m), 1);
            // Surfaces of different sizes are refused.
            let mixed = [ptrs[0], small_ptrs[0]];
            assert_eq!(birdokulo_map_set_iosurfaces(m, mixed.as_ptr(), 2, 1.0), -1);
            let mut len = 0;
            assert!(!crate::v12::birdokulo_map_screenshot_png(m, &mut len).is_null());
            crate::birdokulo_map_free(m);
        }
    }

    /// Frame times with real tiles at 1600 × 1200: drawing into IOSurfaces (until the GPU is done) against drawing
    /// offscreen and reading RGBA back (`BIRDOKULO_TILES=<dir> cargo test -p birdokulo-map-ffi --release --
    /// --ignored --nocapture iosurfaces_against_rgba`).
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore]
    fn iosurfaces_against_rgba() {
        use crate::v12::tests::{load_tiles, median};
        let Ok(dir) = std::env::var("BIRDOKULO_TILES") else { return eprintln!("BIRDOKULO_TILES not set") };
        let dir = std::path::PathBuf::from(dir);
        let (w, h) = (1600, 1200);
        let surfaces: Vec<_> = (0..3).map(|_| iosurface(w, h)).collect();
        let ptrs: Vec<*mut c_void> =
            surfaces.iter().map(|s| (&**s as *const objc2_io_surface::IOSurfaceRef).cast_mut().cast()).collect();
        // SAFETY: live maps and surfaces, used by this thread only.
        unsafe {
            let c = crate::v12::birdokulo_map_context_new();
            let rgba = crate::v12::birdokulo_map_new_in(c, w as u32, h as u32, 2.0, 14);
            let io = birdokulo_map_new_for_iosurfaces(c, ptrs.as_ptr(), 3, 2.0, 14);
            assert!(!io.is_null());
            for m in [rgba, io] {
                crate::birdokulo_map_set_view(m, 13.405, 52.517, 16.0);
                crate::birdokulo_map_set_orientation(m, 50.0, 20.0);
                load_tiles(m, &dir);
            }
            let mut times = [Vec::new(), Vec::new()];
            for i in 0..60 {
                for m in [rgba, io] {
                    crate::birdokulo_map_set_orientation(m, 50.0, 20.0 + f64::from(i));
                }
                let t = std::time::Instant::now();
                assert!(!crate::birdokulo_map_render(rgba).is_null());
                times[0].push(t.elapsed().as_secs_f64() * 1000.0);
                let t = std::time::Instant::now();
                assert!(birdokulo_map_present_iosurface(io) >= 0);
                times[1].push(t.elapsed().as_secs_f64() * 1000.0);
            }
            eprintln!(
                "{w} × {h}: RGBA (draw, read back, copy) median {:.2} ms; IOSurface (draw, GPU done) median {:.2} ms",
                median(times[0].clone()),
                median(times[1].clone())
            );
            crate::birdokulo_map_free(rgba);
            crate::birdokulo_map_free(io);
            crate::v12::birdokulo_map_context_free(c);
        }
    }
}
