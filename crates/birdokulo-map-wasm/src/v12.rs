// SPDX-License-Identifier: MIT
//! What birdokulo 0.2.1 added on the web, as in the C ABI 1.2: the ABI version, maps sharing one WebGPU device,
//! gestures and animated flights, cache and memory limits, screenshots as PNG, labels hidden behind buildings and
//! hills (`docs/map.md`, "Embedding").

use std::future::Future;
use std::rc::Rc;

use birdokulo_map::{CameraTarget, Capture, Limits, MapContext, MapError};
use wasm_bindgen::prelude::*;
use web_sys::HtmlCanvasElement;

use crate::webgl::{CopyMode, GlShared, Lost, SharedTarget};
use crate::{Target, WebMap, js_error};

/// The C ABI's version this module matches: `major << 16 | minor`, equal to `birdokulo_map_abi_version()` of the
/// native library of the same release, so a host binding the module directly can check it. 1.3 (0.2.2) added
/// `birdokulo_map_present_read` for native surfaces; on the web a canvas is read back with `capture` as before. 1.4
/// (0.2.3) added the adapter's kind (`WebMap.adapterType`, `v14.rs`).
/// Drawing into IOSurfaces (iOS, macOS), also 1.4, has no counterpart on the web. 1.5 (0.2.6) added labels that fade
/// (`WebMap.set_label_fade`, `v15.rs`).
#[wasm_bindgen]
pub fn abi_version() -> u32 {
    (1 << 16) | 6
}

/// One GPU device for several maps on a page: WebGPU (`create`), or one WebGL 2 context (`create_webgl`, 0.2.3)
/// whose maps draw into a hidden canvas and copy each frame into their own (`webgl.rs`).
#[wasm_bindgen]
#[allow(missing_debug_implementations)] // holds GPU handles and a canvas
pub struct WebContext {
    context: MapContext,
    gl: Option<Rc<GlShared>>,
}

#[wasm_bindgen]
impl WebContext {
    /// A WebGPU device for maps; throws a `BirdokuloMapError` (`no-adapter` where the browser has no WebGPU).
    pub async fn create() -> Result<WebContext, JsValue> {
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        desc.backends = wgpu::Backends::BROWSER_WEBGPU;
        let instance = wgpu::util::new_instance_with_webgpu_detection(desc).await;
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                ..Default::default()
            })
            .await
            .map_err(|e| js_error(&MapError::NoAdapter(format!("no WebGPU adapter: {e}"))))?;
        let context = MapContext::on(instance, adapter).await.map_err(|e| js_error(&e))?;
        Ok(WebContext { context, gl: None })
    }

    /// One WebGL 2 context for maps (0.2.3), on a hidden `OffscreenCanvas`: every map made with `WebMap.create_in`
    /// draws there and copies its frame into its own canvas, which gets a `2d` context (or a `bitmaprenderer` one,
    /// `set_copy_mode`). Throws a `BirdokuloMapError` (`no-adapter` without WebGL 2 or `OffscreenCanvas`).
    pub async fn create_webgl() -> Result<WebContext, JsValue> {
        let (gl, context) = GlShared::create().await?;
        Ok(WebContext { context, gl: Some(Rc::new(gl)) })
    }

    /// The adapter, e.g. `BrowserWebGpu` or `Gl`.
    pub fn backend(&self) -> String {
        format!("{:?}", self.context.adapter.get_info().backend)
    }

    /// Whether the context is a WebGL 2 one (`create_webgl`).
    pub fn is_webgl(&self) -> bool {
        self.gl.is_some()
    }

    /// The hidden canvas of a WebGL 2 context (to watch its `webglcontextlost`, or to test that with
    /// `WEBGL_lose_context`), or `undefined`.
    pub fn canvas(&self) -> Option<web_sys::OffscreenCanvas> {
        self.gl.as_ref().map(|gl| gl.canvas().clone())
    }

    /// Why the context's maps cannot draw any more – the device or the WebGL 2 context was lost: a
    /// `BirdokuloMapError` (`device-lost`), or `undefined`. Make a new context then.
    pub fn error(&self) -> JsValue {
        if self.gl.as_ref().is_some_and(|gl| gl.lost.get()) {
            return js_error(&Lost::error());
        }
        self.context.error().map_or(JsValue::UNDEFINED, |e| js_error(&e))
    }

    /// How maps of a WebGL 2 context made from now on get their frames into their canvas: `draw` (`drawImage` into
    /// a 2D context, the default) or `bitmap` (`transferToImageBitmap` into a `bitmaprenderer` context: less memory,
    /// slower with many maps). Returns the mode in effect (empty for a WebGPU context); throws for another name.
    pub fn set_copy_mode(&self, mode: &str) -> Result<String, JsValue> {
        let Some(gl) = &self.gl else { return Ok(String::new()) };
        gl.copy.set(match mode {
            "bitmap" => CopyMode::Bitmap,
            "draw" => CopyMode::Draw,
            _ => return Err(JsValue::from_str(&format!("no copy mode \"{mode}\" (bitmap, draw)"))),
        });
        Ok(mode.to_owned())
    }
}

/// A frame on its way back from the GPU (`WebMap.capture`).
#[wasm_bindgen]
#[derive(Debug)]
pub struct WebCapture {
    capture: Capture,
    device: wgpu::Device,
}

/// Waits about `ms` milliseconds (a timer of the page, so the browser and WebGL get on with their work).
async fn sleep(ms: i32) {
    let promise = js_sys::Promise::new(&mut |resolve, _| {
        let global = js_sys::global();
        if let Ok(f) = js_sys::Reflect::get(&global, &JsValue::from_str("setTimeout"))
            && let Ok(f) = f.dyn_into::<js_sys::Function>()
        {
            let _ = f.call2(&global, &resolve, &JsValue::from(ms));
        } else {
            let _ = resolve.call0(&JsValue::UNDEFINED);
        }
    });
    let _ = wasm_bindgen_futures::JsFuture::from(promise).await;
}

#[wasm_bindgen]
impl WebCapture {
    /// The picture as a PNG file. Resolves once the GPU has finished (WebGL 2 is asked every few milliseconds,
    /// WebGPU answers by itself).
    pub async fn png(self) -> Result<Vec<u8>, JsValue> {
        let mut future = std::pin::pin!(self.capture.png());
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        for _ in 0..2000 {
            if let std::task::Poll::Ready(r) = future.as_mut().poll(&mut cx) {
                return r.map_err(|e| js_error(&e));
            }
            let _ = self.device.poll(wgpu::PollType::Poll);
            sleep(4).await;
        }
        Err(js_error(&MapError::Frame("the screenshot did not come back".to_owned())))
    }

    /// `[width, height]` in physical pixels.
    pub fn size(&self) -> Vec<u32> {
        let (w, h) = self.capture.size();
        vec![w, h]
    }
}

#[wasm_bindgen]
impl WebMap {
    /// Like `create`, on the context's device (shared with the context's other maps). With a WebGL 2 context the
    /// canvas gets a `2d` (or `bitmaprenderer`) context, not a WebGL one.
    pub fn create_in(
        context: &WebContext,
        canvas: HtmlCanvasElement,
        pixel_ratio: f64,
        max_zoom: u8,
    ) -> Result<WebMap, JsValue> {
        let c = &context.context;
        let (width, height) = (canvas.width().max(1), canvas.height().max(1));
        let info = c.adapter.get_info();
        let backend = format!(
            "{:?}{}",
            info.backend,
            if info.name.is_empty() { String::new() } else { format!(" ({})", info.name) }
        );
        if let Some(gl) = &context.gl {
            let target = SharedTarget::new(gl.clone(), &canvas)?;
            let map = c.map(gl.format(), width, height, pixel_ratio, max_zoom);
            return Ok(WebMap { map, target: Target::Shared(target), backend: format!("{backend}, shared") });
        }
        let surface = c
            .instance
            .create_surface(wgpu::SurfaceTarget::Canvas(canvas))
            .map_err(|e| js_error(&MapError::NoAdapter(format!("no surface for the canvas: {e}"))))?;
        let caps = surface.get_capabilities(&c.adapter);
        let Some(format) = caps.formats.iter().copied().find(|f| !f.is_srgb()).or(caps.formats.first().copied()) else {
            return Err(js_error(&MapError::Device("the adapter cannot draw into this canvas".to_owned())));
        };
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width,
            height,
            present_mode: wgpu::PresentMode::Fifo,
            desired_maximum_frame_latency: 2,
            alpha_mode: caps.alpha_modes.first().copied().unwrap_or(wgpu::CompositeAlphaMode::Auto),
            view_formats: vec![],
            color_space: wgpu::SurfaceColorSpace::Auto,
        };
        surface.configure(&c.device, &config);
        let map = c.map(format, width, height, pixel_ratio, max_zoom);
        Ok(WebMap { map, target: Target::Surface { surface, config, lost: None }, backend })
    }

    /// Turns by `bearing` and tilts by `pitch` degrees around a point (CSS pixels): the ground under it stays.
    pub fn rotate_tilt_around(&mut self, bearing: f64, pitch: f64, x: f64, y: f64) {
        self.map.rotate_tilt_around(bearing, pitch, x, y);
    }

    /// Lets the map glide on after a drag: the pointer's velocity in CSS pixels per second when it was lifted.
    pub fn fling(&mut self, vx: f64, vy: f64) {
        self.map.fling(vx, vy);
    }

    /// Moves the camera in `duration_ms` (0 at once, below 0 from the distance): eased, or along a fly-to arc for
    /// long moves. Frames advance it (`render`); a direct move of the camera cancels it.
    pub fn ease_to(&mut self, lon: f64, lat: f64, zoom: f64, pitch: f64, bearing: f64, duration_ms: f64) {
        self.map.ease_to(CameraTarget { lon, lat, zoom, pitch, bearing }, duration_ms);
    }

    /// `fit_bounds`, animated as `ease_to`; returns the zoom it ends at.
    pub fn fit_bounds_animated(
        &mut self,
        west: f64,
        south: f64,
        east: f64,
        north: f64,
        padding: f64,
        duration_ms: f64,
    ) -> f64 {
        self.map.fit_bounds_animated(west, south, east, north, padding, duration_ms)
    }

    pub fn cancel_animation(&mut self) {
        self.map.cancel_animation();
    }

    pub fn is_animating(&self) -> bool {
        self.map.is_animating()
    }

    /// Advances animations by `dt_ms` (from then on frames no longer advance them by the page's clock); returns
    /// whether one still runs.
    pub fn tick(&mut self, dt_ms: f64) -> bool {
        self.map.tick(dt_ms)
    }

    /// Cache and drawing limits: tiles kept (0: the default 400), megabytes the loaded tiles may take (0: no
    /// limit), tiles drawn at once (0: the default 160).
    pub fn set_limits(&mut self, cache_tiles: u32, cache_mb: f64, max_tiles: u32) {
        let d = Limits::default();
        let pick = |v: u32, default: usize| if v == 0 { default } else { v as usize };
        let bytes = if cache_mb.is_finite() && cache_mb > 0.0 { (cache_mb * 1048576.0) as u64 } else { 0 };
        self.map.set_limits(Limits {
            cache_tiles: pick(cache_tiles, d.cache_tiles),
            cache_bytes: bytes,
            max_tiles: pick(max_tiles, d.max_tiles),
        });
    }

    /// `[tiles loaded, empty, in flight, tile bytes, fixed bytes, cache tiles, cache bytes, max tiles]` (bytes are
    /// estimates from buffer sizes).
    pub fn memory(&self) -> Vec<f64> {
        let (r, l) = (self.map.memory(), self.map.limits());
        vec![
            r.tiles_loaded as f64,
            r.tiles_empty as f64,
            r.tiles_in_flight as f64,
            r.tile_bytes as f64,
            r.fixed_bytes as f64,
            l.cache_tiles as f64,
            l.cache_bytes as f64,
            l.max_tiles as f64,
        ]
    }

    /// Gives memory back: 1 the tiles the last frame did not draw, 2 every tile. Returns the bytes freed.
    pub fn trim_memory(&mut self, level: u32) -> f64 {
        self.map.trim_memory(level) as f64
    }

    /// Draws the current view into a texture of its own and starts reading it back: `await capture.png()`.
    pub fn capture(&mut self) -> Result<WebCapture, JsValue> {
        let capture = self.map.capture().map_err(|e| js_error(&e))?;
        Ok(WebCapture { capture, device: self.map.device().clone() })
    }

    /// Labels hidden from the camera by buildings or hills are left out (`true`, the default) or drawn anyway.
    pub fn set_label_occlusion(&mut self, on: bool) {
        self.map.set_label_occlusion(on);
    }

    /// Of the last frame: `[labels hidden by buildings or hills, milliseconds placing labels]`.
    pub fn occlusion_stats(&self) -> Vec<f64> {
        let (hidden, ms) = self.map.occlusion_stats();
        vec![hidden as f64, ms]
    }
}
