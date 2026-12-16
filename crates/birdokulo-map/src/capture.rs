// SPDX-License-Identifier: MIT
//! A picture of the current view: drawn into a texture of its own, read back and encoded as PNG in the engine
//! (`docs/map.md`, "Screenshots"). The readback is asynchronous on every platform; natively a host may wait for it
//! ([`Capture::wait`]), on the web it is awaited ([`Capture::rgba`]).

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};

use crate::{Map, MapError};

/// The readback's outcome once the GPU is done, and who waits for it.
type Shared = Arc<Mutex<(Option<Result<(), String>>, Option<Waker>)>>;

/// A frame on its way back from the GPU.
#[derive(Debug)]
pub struct Capture {
    buffer: wgpu::Buffer,
    width: u32,
    height: u32,
    padded_row: u32,
    /// The map draws blue first (`Bgra8Unorm`, as surfaces on Apple and Windows): swap to RGBA.
    bgra: bool,
    state: Shared,
}

impl Map {
    /// Draws the current view (as [`Map::render`] would; labels and all) into a texture of its own and starts
    /// reading it back. Size: the map's, in physical pixels.
    pub fn capture(&mut self) -> Result<Capture, MapError> {
        if let Some(e) = self.error() {
            return Err(e);
        }
        let (width, height) = (self.state.camera.width, self.state.camera.height);
        let format = self.gpu.format();
        let texture = self.gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("birdokulo-map capture"),
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let dirty = self.state.dirty;
        self.render(&texture.create_view(&wgpu::TextureViewDescriptor::default()));
        // A host drawing on demand still owes its own target the frame it asked for.
        self.state.dirty = dirty;
        let padded_row = (width * 4).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let buffer = self.gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("birdokulo-map capture"),
            size: (padded_row * height) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self.gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_row),
                    rows_per_image: None,
                },
            },
            wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        );
        self.gpu.queue.submit([encoder.finish()]);
        let state: Shared = Arc::default();
        let done = state.clone();
        buffer.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            if let Ok(mut s) = done.lock() {
                s.0 = Some(r.map_err(|e| e.to_string()));
                if let Some(w) = s.1.take() {
                    w.wake();
                }
            }
        });
        let bgra = matches!(format, wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb);
        Ok(Capture { buffer, width, height, padded_row, bgra, state })
    }

    /// The current view as PNG, natively: draws, waits for the GPU and encodes.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn screenshot_png(&mut self) -> Result<Vec<u8>, MapError> {
        let capture = self.capture()?;
        let rgba = capture.wait(self.device())?;
        Ok(crate::png::encode(capture.width, capture.height, &rgba))
    }
}

impl Capture {
    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// The pixels (RGBA, rows tight) once the readback finished; waits for it.
    pub fn rgba(&self) -> impl Future<Output = Result<Vec<u8>, MapError>> + '_ {
        Readback(self)
    }

    /// The same, natively: blocks until the GPU has finished.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn wait(&self, device: &wgpu::Device) -> Result<Vec<u8>, MapError> {
        device.poll(wgpu::PollType::wait_indefinitely()).map_err(|e| MapError::Frame(e.to_string()))?;
        pollster::block_on(self.rgba())
    }

    /// The PNG of the pixels once they are back.
    pub async fn png(&self) -> Result<Vec<u8>, MapError> {
        let rgba = self.rgba().await?;
        Ok(crate::png::encode(self.width, self.height, &rgba))
    }

    fn take(&self) -> Result<Vec<u8>, MapError> {
        let out = {
            let data = self.buffer.slice(..).get_mapped_range().map_err(|e| MapError::Frame(e.to_string()))?;
            let row = (self.width * 4) as usize;
            let mut out = Vec::with_capacity(row * self.height as usize);
            for y in 0..self.height as usize {
                let from = y * self.padded_row as usize;
                out.extend_from_slice(&data[from..from + row]);
            }
            out
        };
        self.buffer.unmap();
        let mut out = out;
        if self.bgra {
            for p in out.as_chunks_mut::<4>().0 {
                p.swap(0, 2);
            }
        }
        Ok(out)
    }
}

struct Readback<'a>(&'a Capture);

impl Future for Readback<'_> {
    type Output = Result<Vec<u8>, MapError>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let Ok(mut s) = self.0.state.lock() else {
            return Poll::Ready(Err(MapError::Frame("capture state poisoned".to_owned())));
        };
        match s.0.take() {
            Some(Ok(())) => {
                drop(s);
                Poll::Ready(self.0.take())
            }
            Some(Err(e)) => Poll::Ready(Err(MapError::Frame(e))),
            None => {
                s.1 = Some(cx.waker().clone());
                Poll::Pending
            }
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    #[test]
    fn a_screenshot_is_a_png_of_the_view() {
        let Ok((d, q, _)) = crate::offscreen::device() else { return };
        let mut m = crate::Map::new(d, q, crate::offscreen::FORMAT, 64, 48, 1.0, 14);
        let png = m.screenshot_png().unwrap();
        let mut reader = png::Decoder::new(std::io::Cursor::new(png)).read_info().unwrap();
        let mut out = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut out).unwrap();
        assert_eq!((info.width, info.height), (64, 48));
        // Nothing loaded: the theme's background everywhere.
        let bg = m.theme().background().map(|c| (c * 255.0).round() as u8);
        assert_eq!(&out[..4], &bg);
        assert_eq!(&out[out.len() - 4..], &bg);
    }
}
