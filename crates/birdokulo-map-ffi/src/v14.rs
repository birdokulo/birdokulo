// SPDX-License-Identifier: MIT
//! The functions of ABI 1.4 (birdokulo 0.2.3) for drawing without a GPU (`docs/map.md`, "When the GPU cannot
//! draw"): what kind of adapter a map or context draws on – so that a host can tell a software rasteriser (lavapipe,
//! llvmpipe, WARP) from a GPU and choose, say, server-drawn raster tiles instead – and a context on wgpu's fallback
//! adapter, which a host asks for itself where it wants the map drawn in software. The engine never falls back on
//! its own: the default stays "the GPU's adapter, or an error".

use birdokulo_map::wgpu;
use birdokulo_map::{MapContext, MapError};

use crate::v12::BirdokuloContext;
use crate::{BirdokuloMap, LAST_ERROR, c_string, get};

/// The adapter's kind as the ABI numbers it: 0 other or unknown, 1 integrated GPU, 2 discrete GPU, 3 virtual GPU,
/// 4 CPU (a software rasteriser).
fn kind(info: &wgpu::AdapterInfo) -> i32 {
    match info.device_type {
        wgpu::DeviceType::Other => 0,
        wgpu::DeviceType::IntegratedGpu => 1,
        wgpu::DeviceType::DiscreteGpu => 2,
        wgpu::DeviceType::VirtualGpu => 3,
        wgpu::DeviceType::Cpu => 4,
    }
}

/// The kind of the map's adapter: 0 other or unknown, 1 integrated GPU, 2 discrete GPU, 3 virtual GPU, 4 CPU (a
/// software rasteriser – drawing works, but slowly). -1 for a null map.
///
/// # Safety
/// `map` as for every function here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_adapter_type(map: *mut BirdokuloMap) -> i32 {
    // SAFETY: see `get`.
    unsafe { get(map) }.map_or(-1, |m| kind(&m.map.device().adapter_info()))
}

/// The kind of the context's adapter, numbered as for `birdokulo_map_adapter_type`; -1 for a null context.
///
/// # Safety
/// `context` is null or a live context.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn birdokulo_map_context_adapter_type(context: *const BirdokuloContext) -> i32 {
    // SAFETY: the caller passes a live context or null.
    unsafe { context.as_ref() }.map_or(-1, |c| kind(&c.context.adapter.get_info()))
}

/// A context on wgpu's fallback adapter – a software rasteriser: lavapipe or llvmpipe with Mesa on Linux, WARP on
/// Windows; none on Apple platforms – even where a GPU is there. Maps are made in it as in any context
/// (`birdokulo_map_new_in`, `birdokulo_map_new_for_surface`). Null if there is none: `birdokulo_map_error(NULL)` and
/// `birdokulo_map_error_text(NULL)` say why.
#[unsafe(no_mangle)]
pub extern "C" fn birdokulo_map_context_new_software() -> *mut BirdokuloContext {
    match software() {
        Ok(context) => {
            LAST_ERROR.with(|last| *last.borrow_mut() = (0, Default::default()));
            crate::v12::context(context)
        }
        Err(e) => {
            LAST_ERROR.with(|last| *last.borrow_mut() = (e.code(), c_string(&e.to_string())));
            std::ptr::null_mut()
        }
    }
}

fn software() -> Result<MapContext, MapError> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = birdokulo_map::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        force_fallback_adapter: true,
        compatible_surface: None,
        ..Default::default()
    }))
    .map_err(|e| MapError::NoAdapter(format!("no fallback (software) adapter: {e}")))?;
    birdokulo_map::block_on(MapContext::on(instance, adapter))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::v12::{birdokulo_map_context_free, birdokulo_map_new_in};
    use crate::{birdokulo_map_error, birdokulo_map_free};

    #[test]
    fn null_and_kinds() {
        // SAFETY: null is allowed.
        unsafe {
            assert_eq!(birdokulo_map_adapter_type(std::ptr::null_mut()), -1);
            assert_eq!(birdokulo_map_context_adapter_type(std::ptr::null()), -1);
        }
    }

    /// A software context where the platform has one (Linux with Mesa, Windows); elsewhere (Apple, no Mesa) null with
    /// the error "no adapter". A map made in it says its adapter is a CPU.
    #[test]
    fn a_software_context() {
        let c = birdokulo_map_context_new_software();
        if c.is_null() {
            // SAFETY: null asks for the last creation error.
            assert_eq!(unsafe { birdokulo_map_error(std::ptr::null_mut()) }, 1);
            // CI's lavapipe job sets this: there a software adapter must be found, not skipped.
            assert!(
                std::env::var_os("BIRDOKULO_REQUIRE_SOFTWARE").is_none(),
                "no fallback adapter, but BIRDOKULO_REQUIRE_SOFTWARE is set"
            );
            eprintln!("skipped: no fallback adapter here");
            return;
        }
        // SAFETY: `c` is a live context; the map is used by this thread only and freed before the context.
        unsafe {
            assert_eq!(birdokulo_map_context_adapter_type(c), 4);
            let m = birdokulo_map_new_in(c, 64, 64, 1.0, 14);
            assert_eq!(birdokulo_map_adapter_type(m), 4);
            birdokulo_map_free(m);
            birdokulo_map_context_free(c);
        }
    }
}
