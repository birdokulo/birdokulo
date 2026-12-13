// SPDX-License-Identifier: MIT
//! Several maps on one GPU device (`docs/map.md`, "Several maps on one device"): a context owns the instance, the
//! adapter, the device and its queue, and watches the device once for loss and errors on behalf of every map made
//! in it. The maps share the shadow map (drawn anew at the start of each frame); each keeps its own pipelines,
//! attachments, glyph atlas and tile cache (OPEN: share pipelines and the glyph atlas between maps of the same format
//! and pixel ratio).

use std::sync::{Arc, OnceLock};

use crate::error::Fault;
use crate::{Map, MapError};

/// A GPU device shared by maps. Cheap to clone (the handles are reference-counted); maps keep the device alive
/// after the context is dropped.
#[derive(Clone, Debug)]
pub struct MapContext {
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    fault: Fault,
    /// The shadow map of every map in the context, made with the first map.
    shadow_map: Arc<OnceLock<wgpu::TextureView>>,
}

impl MapContext {
    /// A context on `adapter` of `instance` (the device as [`crate::request_device`] asks for it).
    pub async fn on(instance: wgpu::Instance, adapter: wgpu::Adapter) -> Result<MapContext, MapError> {
        let (device, queue) = crate::request_device(&adapter).await?;
        let fault = Fault::watch(&device);
        Ok(MapContext { instance, adapter, device, queue, fault, shadow_map: Arc::default() })
    }

    /// A context on the best adapter, without a surface (natively; as [`crate::offscreen::device`] picks it).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn new() -> Result<MapContext, MapError> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .map_err(|e| MapError::NoAdapter(e.to_string()))?;
        pollster::block_on(MapContext::on(instance, adapter))
    }

    /// Name and backend of the adapter.
    pub fn adapter_name(&self) -> String {
        let info = self.adapter.get_info();
        format!("{} ({:?})", info.name, info.backend)
    }

    /// Why the context's device cannot draw any more (lost), as every map in it reports it too.
    pub fn error(&self) -> Option<MapError> {
        self.fault.get()
    }

    /// A map on this device, drawing into textures of `format` (as [`Map::new`]).
    pub fn map(&self, format: wgpu::TextureFormat, width: u32, height: u32, pixel_ratio: f64, max_zoom: u8) -> Map {
        Map::new_in(
            self.device.clone(),
            self.queue.clone(),
            format,
            width,
            height,
            pixel_ratio,
            max_zoom,
            self.fault.clone(),
            Some(self.shadow_map.get_or_init(|| crate::gpu::shadow_map(&self.device)).clone()),
        )
    }
}

/// Runs a future to its end on this thread (natively; for hosts and bindings without an executor).
#[cfg(not(target_arch = "wasm32"))]
pub fn block_on<F: std::future::Future>(future: F) -> F::Output {
    pollster::block_on(future)
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    /// Maps of a context draw with one shadow map (not counted per map); a map on the device without the context
    /// has its own.
    #[test]
    fn maps_share_the_shadow_map() {
        let Ok(c) = MapContext::new() else { return }; // no GPU here
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let (mut a, mut b) = (c.map(format, 64, 48, 1.0, 14), c.map(format, 64, 48, 1.0, 14));
        let own = Map::new(c.device.clone(), c.queue.clone(), format, 64, 48, 1.0, 14);
        let side = 4096.min(c.device.limits().max_texture_dimension_2d) as u64;
        assert_eq!(a.memory().fixed_bytes, b.memory().fixed_bytes);
        assert_eq!(own.memory().fixed_bytes, a.memory().fixed_bytes + side * side * 4);
        let target = c.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: 64, height: 48, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());
        a.render(&view);
        b.render(&view);
        let _ = c.device.poll(wgpu::PollType::wait_indefinitely());
        assert_eq!(c.error(), None);
        assert_eq!((a.error(), b.error()), (None, None));
    }
}
