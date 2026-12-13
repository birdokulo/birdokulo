// SPDX-License-Identifier: MIT
//! Several maps on one WebGL 2 context (birdokulo 0.2.3; `docs/map.md`, "Several maps on one device"). A WebGL 2
//! context belongs to one canvas and its resources cannot be used in another, and browsers keep only a few contexts
//! alive (about 16). So a WebGL 2 [`crate::v12::WebContext`] draws into a hidden `OffscreenCanvas` of its own: every
//! map draws its frame there (the canvas is sized to the map first) and copies it at once into its visible canvas –
//! by default with `drawImage` into a 2D context, or by handing the picture over (`transferToImageBitmap` into a
//! `bitmaprenderer` context; less memory, but slower with many maps – measured in `docs/map.md`). N maps use one
//! context, one device and one shadow map.

use std::cell::Cell;
use std::rc::Rc;

use birdokulo_map::{Map, MapContext, MapError};
use wasm_bindgen::prelude::*;
use web_sys::{CanvasRenderingContext2d, HtmlCanvasElement, ImageBitmapRenderingContext, OffscreenCanvas};

use crate::js_error;

/// Calls back on an event of a target until dropped.
pub(crate) struct Listener {
    target: web_sys::EventTarget,
    kind: &'static str,
    callback: Closure<dyn FnMut(web_sys::Event)>,
}

impl Listener {
    pub(crate) fn new(
        target: &web_sys::EventTarget,
        kind: &'static str,
        f: impl FnMut(web_sys::Event) + 'static,
    ) -> Self {
        let callback = Closure::<dyn FnMut(web_sys::Event)>::new(f);
        let _ = target.add_event_listener_with_callback(kind, callback.as_ref().unchecked_ref());
        Listener { target: target.clone(), kind, callback }
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        let _ = self.target.remove_event_listener_with_callback(self.kind, self.callback.as_ref().unchecked_ref());
    }
}

/// Set once the WebGL 2 context behind a canvas was lost (`webglcontextlost`): its maps cannot draw any more. wgpu
/// does not notice by itself (the calls on a lost context do nothing), so the binding watches the canvas.
#[derive(Clone, Default)]
pub(crate) struct Lost(Rc<Cell<bool>>);

impl Lost {
    pub(crate) fn watch(target: &web_sys::EventTarget) -> (Lost, Listener) {
        let lost = Lost::default();
        let flag = lost.0.clone();
        let listener = Listener::new(target, "webglcontextlost", move |_| flag.set(true));
        (lost, listener)
    }

    pub(crate) fn get(&self) -> bool {
        self.0.get()
    }

    /// The error to report once lost.
    pub(crate) fn error() -> MapError {
        MapError::DeviceLost("the WebGL 2 context was lost (webglcontextlost)".to_owned())
    }
}

/// How a map's frame gets from the hidden canvas into its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CopyMode {
    /// `transferToImageBitmap` and `transferFromImageBitmap` into a `bitmaprenderer` context: hands the picture
    /// over without copying it, but the hidden canvas then needs a new drawing buffer for every frame.
    Bitmap,
    /// `drawImage` into a 2D context: one copy on the GPU (the default).
    Draw,
}

/// The hidden canvas, its WebGL 2 context and the surface on it, shared by the maps of a context.
pub(crate) struct GlShared {
    canvas: OffscreenCanvas,
    surface: wgpu::Surface<'static>,
    format: wgpu::TextureFormat,
    alpha: wgpu::CompositeAlphaMode,
    /// The size the surface is configured to (0 × 0: not yet).
    size: Cell<(u32, u32)>,
    pub(crate) copy: Cell<CopyMode>,
    pub(crate) lost: Lost,
    _lost: Listener,
}

impl GlShared {
    /// A hidden canvas with a WebGL 2 context, and a map context on it.
    pub(crate) async fn create() -> Result<(GlShared, MapContext), JsValue> {
        let canvas = OffscreenCanvas::new(1, 1)
            .map_err(|_| js_error(&MapError::NoAdapter("no OffscreenCanvas in this browser".to_owned())))?;
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        desc.backends = wgpu::Backends::GL;
        let instance = wgpu::Instance::new(desc);
        let surface = instance
            .create_surface(wgpu::SurfaceTarget::OffscreenCanvas(canvas.clone()))
            .map_err(|e| js_error(&MapError::NoAdapter(format!("no WebGL 2 context: {e}"))))?;
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: Some(&surface),
                ..Default::default()
            })
            .await
            .map_err(|e| js_error(&MapError::NoAdapter(e.to_string())))?;
        let caps = surface.get_capabilities(&adapter);
        // The style's colours are sRGB values: draw into a non-sRGB format so they come out as written.
        let Some(format) = caps.formats.iter().copied().find(|f| !f.is_srgb()).or(caps.formats.first().copied()) else {
            return Err(js_error(&MapError::Device("the adapter cannot draw into a canvas".to_owned())));
        };
        let alpha = caps.alpha_modes.first().copied().unwrap_or(wgpu::CompositeAlphaMode::Auto);
        let context = MapContext::on(instance, adapter).await.map_err(|e| js_error(&e))?;
        let (lost, listener) = Lost::watch(&canvas);
        let shared = GlShared {
            canvas,
            surface,
            format,
            alpha,
            size: Cell::new((0, 0)),
            copy: Cell::new(CopyMode::Draw),
            lost,
            _lost: listener,
        };
        Ok((shared, context))
    }

    pub(crate) fn canvas(&self) -> &OffscreenCanvas {
        &self.canvas
    }

    pub(crate) fn format(&self) -> wgpu::TextureFormat {
        self.format
    }

    /// The surface's texture for a frame of `width` × `height` (the canvas is resized when the size differs from the
    /// map drawn last).
    fn frame(&self, device: &wgpu::Device, width: u32, height: u32) -> Result<wgpu::SurfaceTexture, MapError> {
        let configure = |s: &Self| {
            s.surface.configure(
                device,
                &wgpu::SurfaceConfiguration {
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                    format: s.format,
                    width,
                    height,
                    present_mode: wgpu::PresentMode::Fifo,
                    desired_maximum_frame_latency: 2,
                    alpha_mode: s.alpha,
                    view_formats: vec![],
                    color_space: wgpu::SurfaceColorSpace::Auto,
                },
            );
            s.size.set((width, height));
        };
        if self.size.get() != (width, height) {
            configure(self);
        }
        match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t) | wgpu::CurrentSurfaceTexture::Suboptimal(t) => Ok(t),
            _ => {
                configure(self);
                Err(MapError::Frame("surface not ready".to_owned()))
            }
        }
    }
}

/// Where a map of a WebGL 2 context shows its frames: its own canvas, filled from the context's hidden one.
pub(crate) struct SharedTarget {
    gl: Rc<GlShared>,
    out: Output,
    size: (u32, u32),
}

enum Output {
    Bitmap(ImageBitmapRenderingContext),
    Draw(CanvasRenderingContext2d),
}

impl SharedTarget {
    pub(crate) fn new(gl: Rc<GlShared>, canvas: &HtmlCanvasElement) -> Result<SharedTarget, JsValue> {
        let no =
            |kind: &str| js_error(&MapError::Device(format!("no {kind} context for the canvas (in use already?)")));
        let out = match gl.copy.get() {
            CopyMode::Bitmap => Output::Bitmap(
                canvas
                    .get_context("bitmaprenderer")
                    .ok()
                    .flatten()
                    .ok_or_else(|| no("bitmaprenderer"))?
                    .unchecked_into(),
            ),
            CopyMode::Draw => {
                let options = js_sys::Object::new();
                let _ = js_sys::Reflect::set(&options, &"alpha".into(), &JsValue::FALSE);
                Output::Draw(
                    canvas
                        .get_context_with_context_options("2d", &options)
                        .ok()
                        .flatten()
                        .ok_or_else(|| no("2d"))?
                        .unchecked_into(),
                )
            }
        };
        let size = (canvas.width().max(1), canvas.height().max(1));
        Ok(SharedTarget { gl, out, size })
    }

    pub(crate) fn resize(&mut self, width: u32, height: u32) {
        self.size = (width.max(1), height.max(1));
    }

    pub(crate) fn lost(&self) -> bool {
        self.gl.lost.get()
    }

    /// Draws `map` into the hidden canvas and shows the frame in the map's canvas.
    pub(crate) fn render(&self, map: &mut Map) -> Result<birdokulo_map::FrameStats, MapError> {
        let (width, height) = self.size;
        let frame = self.gl.frame(map.device(), width, height)?;
        let view = frame.texture.create_view(&wgpu::TextureViewDescriptor::default());
        let stats = map.render(&view);
        map.queue().present(frame);
        let copied = match &self.out {
            Output::Bitmap(context) => {
                self.gl.canvas.transfer_to_image_bitmap().map(|b| context.transfer_from_image_bitmap(&b))
            }
            Output::Draw(context) => context.draw_image_with_offscreen_canvas(&self.gl.canvas, 0.0, 0.0),
        };
        copied.map_err(|e| MapError::Frame(format!("copying the frame to the canvas failed: {e:?}")))?;
        Ok(stats)
    }
}
