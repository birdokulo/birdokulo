// SPDX-License-Identifier: MIT
//! The functions of ABI 1.3 (birdokulo 0.2.2) for surfaces: reading back what a surface map presented, so that a host
//! – or a test of the host on a machine without a screen – can check the frame really reached the surface
//! (`docs/map.md`, "Drawing into a surface").

use std::ffi::CString;

use birdokulo_map::wgpu;

use crate::{BirdokuloMap, LAST_ERROR, c_string, get};

/// Draws a frame into the map's surface, presents it and reads that frame back from the surface's texture: RGBA,
/// `*width` × `*height` × 4 bytes (physical pixels, rows tight), valid until the next call on the map. The first call
/// configures the surface again so that it can be copied from. Null if nothing was read: then
/// `birdokulo_map_error(map)` is not 0 when the map cannot draw, else `birdokulo_map_error(NULL)` is 0 when the
/// surface was busy or out of date (draw again) and 3 when it cannot be read back, `birdokulo_map_error_text(NULL)`
/// saying why (no surface, a format other than 8-bit RGBA or BGRA, or a surface without copies).
///
/// # Safety
/// `map` as for every function here; `width` and `height` null or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_present_read(
    map: *mut BirdokuloMap,
    width: *mut u32,
    height: *mut u32,
) -> *const u8 {
    // SAFETY: see `get`.
    let Some(m) = (unsafe { get(map) }) else { return std::ptr::null() };
    let outcome = read(m);
    let (code, text) = match &outcome {
        Ok(Some(_)) => (0, CString::default()),
        Ok(None) => (0, c_string("the surface was busy or out of date: draw again")),
        Err(e) => (3, c_string(e)),
    };
    LAST_ERROR.with(|last| *last.borrow_mut() = (code, text));
    let Ok(Some((w, h))) = outcome else { return std::ptr::null() };
    // SAFETY: the caller passes writable u32s or null.
    unsafe {
        if !width.is_null() {
            *width = w;
        }
        if !height.is_null() {
            *height = h;
        }
    }
    m.surface.as_ref().map_or(std::ptr::null(), |s| s.pixels.as_ptr())
}

/// Draws, presents and reads back; the size read, `None` if the surface was busy.
fn read(m: &mut BirdokuloMap) -> Result<Option<(u32, u32)>, String> {
    let BirdokuloMap { map, surface, .. } = m;
    let Some(s) = surface.as_mut() else { return Err("not a surface map".to_owned()) };
    if let Some(e) = map.error() {
        return Err(e.to_string());
    }
    use wgpu::TextureFormat::{Bgra8Unorm, Bgra8UnormSrgb, Rgba8Unorm, Rgba8UnormSrgb};
    let bgra = match s.config.format {
        Bgra8Unorm | Bgra8UnormSrgb => true,
        Rgba8Unorm | Rgba8UnormSrgb => false,
        f => return Err(format!("the surface's format {f:?} cannot be read back")),
    };
    let Some(surface) = s.surface.as_ref() else { return Ok(None) };
    if !s.config.usage.contains(wgpu::TextureUsages::COPY_SRC) {
        if !s.copyable {
            return Err("the adapter cannot copy from this surface".to_owned());
        }
        s.config.usage |= wgpu::TextureUsages::COPY_SRC;
        surface.configure(map.device(), &s.config);
    }
    let started = std::time::Instant::now();
    let frame = match surface.get_current_texture() {
        wgpu::CurrentSurfaceTexture::Success(t) | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
        _ => {
            surface.configure(map.device(), &s.config);
            return Ok(None);
        }
    };
    let view = frame.texture.create_view(&wgpu::TextureViewDescriptor::default());
    map.render(&view);
    let (width, height) = (frame.texture.width(), frame.texture.height());
    let padded_row = (width * 4).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let device = map.device();
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("birdokulo-map surface readback"),
        size: u64::from(padded_row) * u64::from(height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
    encoder.copy_texture_to_buffer(
        frame.texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(padded_row), rows_per_image: None },
        },
        wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
    );
    map.queue().submit([encoder.finish()]);
    map.queue().present(frame);
    let slice = buffer.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    device.poll(wgpu::PollType::wait_indefinitely()).map_err(|e| e.to_string())?;
    rx.recv().map_err(|e| e.to_string())?.map_err(|e| e.to_string())?;
    let row = (width * 4) as usize;
    s.pixels.clear();
    s.pixels.reserve(row * height as usize);
    {
        let data = slice.get_mapped_range().map_err(|e| e.to_string())?;
        for y in 0..height as usize {
            let from = y * padded_row as usize;
            s.pixels.extend_from_slice(&data[from..from + row]);
        }
    }
    buffer.unmap();
    if bgra {
        for px in s.pixels.as_chunks_mut::<4>().0 {
            px.swap(0, 2);
        }
    }
    s.frame_ms = started.elapsed().as_secs_f64() * 1000.0;
    match map.error() {
        Some(e) => Err(e.to_string()),
        None => Ok(Some((width, height))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn null_and_offscreen_maps_read_nothing() {
        // SAFETY: a null map is allowed and ignored.
        unsafe {
            assert!(
                birdokulo_map_present_read(std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()).is_null()
            );
        }
        let m = crate::birdokulo_map_new(8, 8, 1.0, 14);
        if m.is_null() {
            return;
        }
        let (mut w, mut h) = (0, 0);
        // SAFETY: a live map, used by this thread only.
        unsafe {
            assert!(birdokulo_map_present_read(m, &mut w, &mut h).is_null());
            assert_eq!((w, h), (0, 0));
            assert_eq!(crate::birdokulo_map_error(std::ptr::null_mut()), 3);
            assert_eq!(crate::birdokulo_map_error(m), 0);
            crate::birdokulo_map_free(m);
        }
    }
}
