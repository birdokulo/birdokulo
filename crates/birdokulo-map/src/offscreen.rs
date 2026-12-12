// SPDX-License-Identifier: MIT
//! Drawing without a window: a GPU device of its own, a texture to draw into and the pixels read back (RGBA,
//! rows tight). Used by the FFI library (Flutter shows the pixels) and by snapshots in tests.

use std::time::Instant;

use crate::{Map, MapError};

/// Format of offscreen frames.
pub const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// A device and queue on the best adapter, without a surface, and the adapter's name and backend. The error says
/// why there is none ([`MapError::NoAdapter`], [`MapError::Limits`], [`MapError::Device`]).
pub fn device() -> Result<(wgpu::Device, wgpu::Queue, String), MapError> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        force_fallback_adapter: false,
        compatible_surface: None,
        ..Default::default()
    }))
    .map_err(|e| MapError::NoAdapter(e.to_string()))?;
    let name = format!("{} ({:?})", adapter.get_info().name, adapter.get_info().backend);
    let (device, queue) = pollster::block_on(crate::request_device(&adapter))?;
    Ok((device, queue, name))
}

/// A target texture and a buffer to read it back.
#[derive(Debug)]
pub struct Offscreen {
    texture: wgpu::Texture,
    readback: wgpu::Buffer,
    width: u32,
    height: u32,
    padded_row: u32,
    pub pixels: Vec<u8>,
    /// Milliseconds the last frame took from start to pixels in memory (GPU included).
    pub frame_ms: f64,
}

impl Offscreen {
    pub fn new(device: &wgpu::Device, width: u32, height: u32) -> Offscreen {
        let (width, height) = (width.max(1), height.max(1));
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("birdokulo-map offscreen"),
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let padded_row = (width * 4).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("birdokulo-map readback"),
            size: (padded_row * height) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        Offscreen {
            texture,
            readback,
            width,
            height,
            padded_row,
            pixels: vec![0; (width * height * 4) as usize],
            frame_ms: 0.0,
        }
    }

    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// Draws the map and reads the frame into [`Offscreen::pixels`]. A failed readback is also recorded on the map
    /// ([`Map::error`]).
    pub fn render(&mut self, map: &mut Map) -> Result<(), MapError> {
        if let Some(e) = map.error() {
            return Err(e);
        }
        let result = self.draw(map);
        if let Err(e) = &result {
            map.report(MapError::Frame(e.clone()));
        }
        result.map_err(MapError::Frame)
    }

    fn draw(&mut self, map: &mut Map) -> Result<(), String> {
        let started = Instant::now();
        let view = self.texture.create_view(&wgpu::TextureViewDescriptor::default());
        map.render(&view);
        let device = map.device();
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        encoder.copy_texture_to_buffer(
            self.texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &self.readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(self.padded_row),
                    rows_per_image: None,
                },
            },
            wgpu::Extent3d { width: self.width, height: self.height, depth_or_array_layers: 1 },
        );
        map.queue().submit([encoder.finish()]);
        let slice = self.readback.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        device.poll(wgpu::PollType::wait_indefinitely()).map_err(|e| e.to_string())?;
        rx.recv().map_err(|e| e.to_string())?.map_err(|e| e.to_string())?;
        {
            let data = slice.get_mapped_range().map_err(|e| e.to_string())?;
            let row = (self.width * 4) as usize;
            for y in 0..self.height as usize {
                let from = y * self.padded_row as usize;
                self.pixels[y * row..(y + 1) * row].copy_from_slice(&data[from..from + row]);
            }
        }
        self.readback.unmap();
        self.frame_ms = started.elapsed().as_secs_f64() * 1000.0;
        Ok(())
    }
}
