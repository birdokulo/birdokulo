// SPDX-License-Identifier: MIT
//! The birdokulo map engine on the web: draws into a `<canvas>` with WebGPU where the browser has it, else WebGL 2.
//! Like every host, JavaScript fetches the tiles the engine asks for and hands the bytes back.

#![cfg(target_arch = "wasm32")]

use birdokulo_map::format::TileId;
use birdokulo_map::{Map, Theme};
use wasm_bindgen::prelude::*;
use web_sys::HtmlCanvasElement;

/// The map in a canvas.
#[wasm_bindgen]
#[allow(missing_debug_implementations)] // holds GPU handles; nothing useful to print
pub struct WebMap {
    map: Map,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    backend: String,
}

#[wasm_bindgen]
impl WebMap {
    /// Sets up the GPU for `canvas` (its `width`/`height` are the physical size).
    /// `force_webgl` skips WebGPU (to compare, or where it misbehaves).
    pub async fn create(
        canvas: HtmlCanvasElement,
        pixel_ratio: f64,
        max_zoom: u8,
        force_webgl: bool,
    ) -> Result<WebMap, JsValue> {
        let (width, height) = (canvas.width().max(1), canvas.height().max(1));
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        desc.backends =
            if force_webgl { wgpu::Backends::GL } else { wgpu::Backends::BROWSER_WEBGPU | wgpu::Backends::GL };
        let instance = wgpu::util::new_instance_with_webgpu_detection(desc).await;
        let surface = instance
            .create_surface(wgpu::SurfaceTarget::Canvas(canvas))
            .map_err(|e| JsValue::from_str(&format!("surface: {e}")))?;
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: Some(&surface),
                ..Default::default()
            })
            .await
            .map_err(|e| JsValue::from_str(&format!("no GPU adapter: {e}")))?;
        let info = adapter.get_info();
        let backend = format!(
            "{:?}{}",
            info.backend,
            if info.name.is_empty() { String::new() } else { format!(" ({})", info.name) }
        );
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("birdokulo-map"),
                required_features: adapter.features() & wgpu::Features::TIMESTAMP_QUERY,
                required_limits: wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits()),
                ..Default::default()
            })
            .await
            .map_err(|e| JsValue::from_str(&format!("device: {e}")))?;
        let caps = surface.get_capabilities(&adapter);
        // The style's colours are sRGB values: draw into a non-sRGB format so they come out as written.
        let format = caps.formats.iter().copied().find(|f| !f.is_srgb()).unwrap_or(caps.formats[0]);
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width,
            height,
            present_mode: wgpu::PresentMode::Fifo,
            desired_maximum_frame_latency: 2,
            alpha_mode: caps.alpha_modes[0],
            view_formats: vec![],
            color_space: wgpu::SurfaceColorSpace::Auto,
        };
        surface.configure(&device, &config);
        let map = Map::new(device, queue, format, width, height, pixel_ratio, max_zoom);
        Ok(WebMap { map, surface, config, backend })
    }

    /// Which GPU interface draws: `BrowserWebGpu` or `Gl` (WebGL 2).
    pub fn backend(&self) -> String {
        self.backend.clone()
    }

    pub fn attribution() -> String {
        birdokulo_map::ATTRIBUTION.to_string()
    }

    pub fn resize(&mut self, width: u32, height: u32, pixel_ratio: f64) {
        self.config.width = width.max(1);
        self.config.height = height.max(1);
        self.surface.configure(self.map.device(), &self.config);
        self.map.resize(width, height, pixel_ratio);
    }

    /// Where the tiles have data (`bounds` of `meta.json`); tiles outside are not fetched.
    pub fn set_bounds(&mut self, west: f64, south: f64, east: f64, north: f64) {
        self.map.set_bounds(west, south, east, north);
    }

    pub fn set_view(&mut self, lon: f64, lat: f64, zoom: f64) {
        self.map.set_view(lon, lat, zoom);
    }

    /// `[lon, lat, zoom, pitch, bearing]` (degrees).
    pub fn view(&self) -> Vec<f64> {
        let (lon, lat, zoom) = self.map.view();
        let (pitch, bearing) = self.map.orientation();
        vec![lon, lat, zoom, pitch, bearing]
    }

    /// Pitch (degrees from straight down, 0 to 60) and bearing (degrees clockwise from north).
    pub fn set_orientation(&mut self, pitch: f64, bearing: f64) {
        self.map.set_orientation(pitch, bearing);
    }

    /// Turns by `bearing` and tilts by `pitch` degrees.
    pub fn rotate_tilt(&mut self, bearing: f64, pitch: f64) {
        self.map.rotate_tilt(bearing, pitch);
    }

    /// Which label layers to show: bits 1 places, 2 street names, 4 water names, 8 stations and points of
    /// interest, 16 house numbers (default 31, all). Returns the mask now in effect.
    pub fn set_label_mask(&mut self, mask: u32) -> u32 {
        self.map.set_label_mask(mask);
        self.map.label_mask()
    }

    /// The attribution of what the last frame showed (OpenStreetMap, and LoD2 sources when visible).
    pub fn attribution_now(&self) -> String {
        self.map.attribution()
    }

    pub fn pan(&mut self, dx: f64, dy: f64) {
        self.map.pan(dx, dy);
    }

    pub fn zoom_around(&mut self, delta: f64, x: f64, y: f64) {
        self.map.zoom_around(delta, x, y);
    }

    pub fn set_marker(&mut self, lon: f64, lat: f64) {
        self.map.set_marker(Some((lon, lat)));
    }

    pub fn clear_marker(&mut self) {
        self.map.set_marker(None);
    }

    /// How much building colours from the data replace the style's building colours (0 never, 1 fully).
    pub fn set_data_colours(&mut self, mix: f32) {
        self.map.set_data_colours(mix);
    }

    /// 2D (`true`: buildings as flat footprints, terrain flat) or 3D (`false`, default); the camera stays free.
    pub fn set_footprints(&mut self, on: bool) {
        self.map.set_footprints(on);
    }

    pub fn footprints(&self) -> bool {
        self.map.footprints()
    }

    /// Terrain exaggeration: 0 flat, 1 true heights (default), at most 10.
    pub fn set_terrain(&mut self, exaggeration: f64) {
        self.map.set_terrain(exaggeration);
    }

    pub fn terrain(&self) -> f64 {
        self.map.terrain()
    }

    /// Height of the terrain at a point (degrees) in metres, from the loaded tiles; none where they have none.
    pub fn ground_height(&self, lon: f64, lat: f64) -> Option<f64> {
        self.map.ground_height(lon, lat)
    }

    /// Ids of the built-in themes (`cigno`, `korvo`, `amtlich`).
    pub fn theme_ids() -> Vec<String> {
        Theme::builtin_ids().map(str::to_owned).collect()
    }

    /// Display names of the built-in themes, in the order of `theme_ids`.
    pub fn theme_names() -> Vec<String> {
        birdokulo_map::theme::BUILTIN.iter().map(|(_, name, _)| name.to_string()).collect()
    }

    /// The JSON of a built-in theme (a starting point for one's own), or `undefined`.
    pub fn theme_json(id: &str) -> Option<String> {
        Theme::builtin_json(id).map(str::to_owned)
    }

    /// Switches to a built-in theme; throws for an unknown id.
    pub fn set_theme(&mut self, id: &str) -> Result<(), JsValue> {
        let theme = Theme::builtin(id).ok_or_else(|| JsValue::from_str(&format!("no built-in theme \"{id}\"")))?;
        self.map.set_theme(theme);
        Ok(())
    }

    /// Loads a style (JSON; format in `docs/map.md`) and switches to it. Throws with the reason if it is invalid;
    /// the map then keeps its theme.
    pub fn load_theme(&mut self, json: &str) -> Result<(), JsValue> {
        let theme = Theme::from_json(json).map_err(|e| JsValue::from_str(&e.to_string()))?;
        self.map.set_theme(theme);
        Ok(())
    }

    /// The current theme: `[id, name, background "#rrggbb", "dark" | "light"]`.
    pub fn theme(&self) -> Vec<String> {
        let t = self.map.theme();
        let [r, g, b, _] = t.background().map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8);
        vec![
            t.id().to_owned(),
            t.name().to_owned(),
            format!("#{r:02x}{g:02x}{b:02x}"),
            if t.is_dark() { "dark" } else { "light" }.to_owned(),
        ]
    }

    /// Tiles to fetch now: `z, x, y` for each.
    pub fn requests(&mut self) -> Vec<u32> {
        self.map.requests().into_iter().flat_map(|t| [t.z as u32, t.x, t.y]).collect()
    }

    pub fn tile_loaded(&mut self, z: u8, x: u32, y: u32, bytes: &[u8]) -> Result<(), JsValue> {
        self.map.tile_loaded(TileId::new(z, x, y), bytes).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    pub fn tile_missing(&mut self, z: u8, x: u32, y: u32) {
        self.map.tile_missing(TileId::new(z, x, y));
    }

    pub fn needs_redraw(&self) -> bool {
        self.map.needs_redraw()
    }

    pub fn loading(&self) -> bool {
        self.map.loading()
    }

    /// Draws a frame. Returns `[tiles, fallback tiles, draw calls, triangles, labels, GPU ms]` (GPU ms: of an
    /// earlier frame, NaN where the adapter has no timestamp queries).
    pub fn render(&mut self) -> Result<Vec<f64>, JsValue> {
        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t) | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
            _ => {
                self.surface.configure(self.map.device(), &self.config);
                return Err(JsValue::from_str("surface not ready"));
            }
        };
        let view = frame.texture.create_view(&wgpu::TextureViewDescriptor::default());
        let s = self.map.render(&view);
        self.map.queue().present(frame);
        Ok(vec![
            s.tiles as f64,
            s.fallback_tiles as f64,
            s.draw_calls as f64,
            s.triangles as f64,
            s.labels as f64,
            s.gpu_ms.unwrap_or(f64::NAN),
        ])
    }
}

/// The directories of a tile archive (`.bmap`) read so far; the page fetches the byte ranges it names. It does no
/// I/O itself.
#[wasm_bindgen]
#[derive(Debug)]
pub struct ArchiveIndex {
    archive: birdokulo_map::format::archive::Archive,
}

#[wasm_bindgen]
impl ArchiveIndex {
    /// How many bytes to fetch from the start of the file for [`ArchiveIndex::new`].
    pub fn first_fetch() -> u32 {
        birdokulo_map::format::archive::FIRST_FETCH as u32
    }

    /// From the first bytes of the archive (header and root directory).
    #[wasm_bindgen(constructor)]
    pub fn new(start: &[u8]) -> Result<ArchiveIndex, JsValue> {
        birdokulo_map::format::archive::Archive::from_start(start)
            .map(|archive| ArchiveIndex { archive })
            .map_err(|e| JsValue::from_str(&e.to_string()))
    }

    /// Where `meta.json` is: `[offset, length]`.
    pub fn meta(&self) -> Vec<f64> {
        let (offset, len) = self.archive.header.meta;
        vec![offset as f64, len as f64]
    }

    /// `[kind, offset, length]`: kind 0 the tile's bytes, 1 a directory to fetch and pass to `add_directory`
    /// first, 2 no such tile.
    pub fn lookup(&self, z: u8, x: u32, y: u32) -> Vec<f64> {
        use birdokulo_map::format::archive::Lookup;
        match self.archive.lookup(TileId::new(z, x, y)) {
            Lookup::Tile { offset, len } => vec![0.0, offset as f64, len as f64],
            Lookup::Directory { offset, len } => vec![1.0, offset as f64, len as f64],
            Lookup::Missing => vec![2.0, 0.0, 0.0],
        }
    }

    /// A directory fetched for a lookup of kind 1.
    pub fn add_directory(&mut self, offset: f64, bytes: &[u8]) -> Result<(), JsValue> {
        self.archive.add_directory(offset as u64, bytes).map_err(|e| JsValue::from_str(&e.to_string()))
    }
}
