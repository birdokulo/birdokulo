// SPDX-License-Identifier: MIT
//! The birdokulo map engine: draws birdokulo map tiles (`birdokulo-map-format`) with wgpu.
//!
//! The engine does no I/O. A host (the FFI library for Flutter, the WASM module for the web, a test) asks it which
//! tiles it wants ([`Map::requests`]), fetches them from wherever the tiles are served and hands the bytes back
//! ([`Map::tile_loaded`], [`Map::tile_missing`]). Input arrives as pan and zoom calls; [`Map::render`] draws into
//! any texture view of the format the map was created with.

#[cfg(feature = "gpu")]
pub mod addons;
pub mod cell_labels;
#[cfg(feature = "gpu")]
mod edges;
#[cfg(feature = "gpu")]
mod error;
#[cfg(feature = "gpu")]
mod gpu;
mod json;
pub mod labels;
#[cfg(feature = "gpu")]
pub mod layers;
pub mod meta;
#[cfg(all(feature = "gpu", not(target_arch = "wasm32")))]
pub mod offscreen;
pub mod style;
pub mod text;
pub mod theme;
// 0.2.1: embedding and platform features.
#[cfg(feature = "gpu")]
mod capture;
#[cfg(feature = "gpu")]
pub mod context;
#[cfg(feature = "gpu")]
mod dash;
pub mod memory;
pub mod motion;
mod occlusion;
pub mod png;
pub mod state;

pub use birdokulo_map_format as format;
#[cfg(feature = "gpu")]
use birdokulo_map_format::{EXTENT, Source, TileId, TileView};
#[cfg(feature = "gpu")]
pub use capture::Capture;
pub use cell_labels::{CellLabel, CellOptions};
#[cfg(feature = "gpu")]
pub use context::MapContext;
#[cfg(all(feature = "gpu", not(target_arch = "wasm32")))]
pub use context::block_on;
#[cfg(feature = "gpu")]
pub use error::{MapError, request_device, required_limits};
#[cfg(feature = "gpu")]
pub use gpu::SAMPLE_COUNT;
#[cfg(feature = "gpu")]
use gpu::{Draw, Gpu, GpuTile};
pub use labels::{
    LABELS_ALL, LABELS_HOUSE_NUMBERS, LABELS_PLACES, LABELS_POIS, LABELS_ROADS, LABELS_STATIONS, LABELS_WATER,
};
#[cfg(feature = "gpu")]
pub use layers::{Anchor, Hit, HitKind, LayerError, LayerKind, LayerStyle, Shape};
pub use memory::{Limits, MemoryReport};
pub use meta::TileSetMeta;
pub use motion::CameraTarget;
pub use state::{CachedTile, MapState, TileCache};
#[cfg(feature = "gpu")]
use text::Atlas;
pub use text::TextVertex;
pub use theme::{Library, StyleError, Theme};
#[cfg(feature = "gpu")]
pub use wgpu;

/// Attribution the data needs; hosts show it on the map.
pub const ATTRIBUTION: &str = "© OpenStreetMap contributors, ODbL 1.0";
/// Logical pixels across the whole world at zoom 0 (zoom levels as in OpenStreetMap's tiles).
const WORLD_PIXELS: f64 = 256.0;
/// The zoom range a map starts with ([`Map::set_zoom_range`] changes it).
pub const DEFAULT_ZOOM_RANGE: (f64, f64) = (2.0, 19.0);
/// The widest zoom range a host may set. Above z19 the engine is not measured (OPEN): tiles are overzoomed from z14,
/// the camera's matrices are computed in `f64` relative to the centre.
pub const ZOOM_LIMITS: (f64, f64) = (0.0, 22.0);
/// Tiles fetched at the same time.
const MAX_IN_FLIGHT: usize = 12;
const MAX_LABELS: usize = 600;
/// Milliseconds a label takes to fade in or out by default ([`Map::set_label_fade`]).
pub const DEFAULT_LABEL_FADE_MS: f64 = 200.0;

/// Vertical field of view: the camera is 1.5 viewport heights above the centre (as in other web maps).
const FOV_Y: f64 = 0.643_501_108_793_284_4; // 2 · atan(1/3)
/// The highest pitch: above it, the horizon would come into view.
pub const MAX_PITCH: f64 = 60.0;
/// Buildings grow from nothing between these zoom levels.
const BUILDINGS_FROM: f64 = 14.8;
const BUILDINGS_FULL: f64 = 15.3;

/// Where the map looks: centre in world coordinates (`0..1`), zoom, pitch (degrees from straight down) and bearing
/// (degrees clockwise from north: the compass direction at the top of the screen), viewport in physical pixels.
///
/// A physical pixel may be higher than wide (`pixel_aspect`; a terminal's character cell is about twice as high as
/// wide): screen coordinates count such pixels, across and down, and the projection makes the ground come out
/// undistorted on them. The GPU map's pixels are square (1). With `wrap` the centre goes round the world at 180°
/// instead of stopping at its edge.
#[derive(Clone, Copy, Debug)]
pub struct Camera {
    pub x: f64,
    pub y: f64,
    pub zoom: f64,
    pub pitch: f64,
    pub bearing: f64,
    pub width: u32,
    pub height: u32,
    pub pixel_ratio: f64,
    /// Height of the terrain under the centre in metres (exaggerated): the camera looks at the ground there.
    pub elevation: f64,
    /// Terrain exaggeration (0: flat, 1: true heights).
    pub exaggeration: f64,
    /// How much higher a physical pixel is than wide (1: square).
    pub pixel_aspect: f64,
    /// The centre wraps around the world horizontally (east of 180° is west of it again) instead of stopping at its
    /// edge.
    pub wrap: bool,
}

impl Camera {
    /// Physical pixels across the world at the centre of the screen.
    pub fn world_pixels(&self) -> f64 {
        WORLD_PIXELS * self.zoom.exp2() * self.pixel_ratio
    }

    /// Distance of the camera from the centre, in physical pixels (of the pixels' width).
    fn distance(&self) -> f64 {
        0.5 * (self.height as f64 * self.pixel_aspect) / (FOV_Y / 2.0).tan()
    }

    /// A world x for the centre: wrapped around the world (`wrap`) or kept on it.
    pub(crate) fn settle_x(&self, x: f64) -> f64 {
        if self.wrap { x.rem_euclid(1.0) } else { x.clamp(0.0, 1.0) }
    }

    fn angles(&self) -> (f64, f64, f64, f64) {
        let (sb, cb) = self.bearing.to_radians().sin_cos();
        let (sp, cp) = self.pitch.to_radians().sin_cos();
        (sb, cb, sp, cp)
    }

    /// Physical pixels per metre at the centre of the screen.
    fn pixels_per_metre(&self) -> f64 {
        let lat = std::f64::consts::FRAC_PI_2 - 2.0 * (std::f64::consts::PI * (2.0 * self.y - 1.0)).exp().atan();
        self.world_pixels() / (EARTH_CIRCUMFERENCE * lat.cos())
    }

    /// Eye coordinates (right, down, depth; physical pixels) of a world point `height` pixels above sea level.
    fn eye(&self, wx: f64, wy: f64, height: f64) -> [f64; 3] {
        let s = self.world_pixels();
        let (sb, cb, sp, cp) = self.angles();
        let height = height - self.elevation * self.pixels_per_metre();
        let (x, y) = ((wx - self.x) * s, (wy - self.y) * s);
        let (xr, yr) = (x * cb + y * sb, -x * sb + y * cb);
        [xr, yr * cp - height * sp, self.distance() - yr * sp - height * cp]
    }

    /// World point at the height of the centre's ground to screen (physical pixels); none if it is behind the
    /// camera.
    pub fn to_screen(&self, wx: f64, wy: f64) -> Option<(f64, f64)> {
        self.to_screen_at(wx, wy, self.elevation)
    }

    /// World point `metres` above sea level (exaggerated) to screen (physical pixels); none if it is behind the
    /// camera.
    pub fn to_screen_at(&self, wx: f64, wy: f64, metres: f64) -> Option<(f64, f64)> {
        let [ex, ey, ez] = self.eye(wx, wy, metres * self.pixels_per_metre());
        let d = self.distance();
        let a = self.pixel_aspect;
        (ez > d * 0.05).then(|| (self.width as f64 / 2.0 + ex * d / ez, self.height as f64 / 2.0 + ey * d / ez / a))
    }

    /// Screen point (physical pixels) to the world point under it at the height of the centre's ground; none above
    /// the horizon.
    pub fn to_world(&self, sx: f64, sy: f64) -> Option<(f64, f64)> {
        let d = self.distance();
        let (sb, cb, sp, cp) = self.angles();
        let (ex, ey) = ((sx - self.width as f64 / 2.0) / d, (sy - self.height as f64 / 2.0) * self.pixel_aspect / d);
        let down = ey * sp + cp;
        if down < 1e-3 {
            return None;
        }
        let t = d * cp / down;
        let (xr, yr) = (t * ex, d * sp + t * (ey * cp - sp));
        let (x, y) = (xr * cb - yr * sb, xr * sb + yr * cb);
        let s = self.world_pixels();
        Some((self.x + x / s, self.y + y / s))
    }

    /// The camera's position over the ground (world coordinates) and its height (world units).
    fn position(&self) -> (f64, f64, f64) {
        let (sb, cb, sp, cp) = self.angles();
        let s = self.world_pixels();
        let d = self.distance();
        (self.x - sb * d * sp / s, self.y + cb * d * sp / s, d * cp / s)
    }

    #[cfg(feature = "gpu")]
    /// Matrix (column-major) from a tile's units – x, y in `0..EXTENT` and height in metres – to clip space.
    fn tile_matrix(&self, id: TileId) -> [f32; 16] {
        let n = (1u64 << id.z) as f64;
        let s = self.world_pixels();
        let (sb, cb, sp, cp) = self.angles();
        let d = self.distance();
        let (w, h) = (self.width as f64, self.height as f64);
        // Ground pixels relative to the centre: X = x0 + a·u, Y = y0 + a·v; height: pixels per metre.
        let a = s / n / EXTENT as f64;
        let (x0, y0) = ((id.x as f64 / n - self.x) * s, (id.y as f64 / n - self.y) * s);
        let lat = std::f64::consts::FRAC_PI_2
            - 2.0 * (std::f64::consts::PI * (2.0 * (id.y as f64 + 0.5) / n - 1.0)).exp().atan();
        let per_metre = s / (EARTH_CIRCUMFERENCE * lat.cos());
        // Rows over (u, v, metres, 1): rotated ground, then eye coordinates, then clip space. Heights count from
        // the ground under the centre.
        let xr = [a * cb, a * sb, 0.0, x0 * cb + y0 * sb];
        let yr = [-a * sb, a * cb, 0.0, -x0 * sb + y0 * cb];
        let zr = [0.0, 0.0, per_metre, -self.elevation * self.pixels_per_metre()];
        let ex = xr;
        let ey: [f64; 4] = std::array::from_fn(|i| yr[i] * cp - zr[i] * sp);
        let ez: [f64; 4] = std::array::from_fn(|i| -yr[i] * sp - zr[i] * cp + if i == 3 { d } else { 0.0 });
        let (near, far) = (d * 0.02, d * 100.0);
        let f = far / (far - near);
        let rows = [
            ex.map(|v| v * d / (w / 2.0)),
            ey.map(|v| -v * d / (h * self.pixel_aspect / 2.0)),
            std::array::from_fn(|i| f * (ez[i] - if i == 3 { near } else { 0.0 })),
            ez,
        ];
        std::array::from_fn(|k| rows[k % 4][k / 4] as f32)
    }
}

#[cfg(feature = "gpu")]
/// The direction towards the light (x east, y south, z up), as `LIGHT` in the shader.
const LIGHT: [f64; 3] = [-0.42, -0.56, 0.71];
#[cfg(feature = "gpu")]
/// Shadows are cast within this many metres of the middle of the visible ground (and fade out towards it); the
/// shadow map covers that disc, so its texels grow with it.
const SHADOW_MAX_METRES: f64 = 1500.0;
#[cfg(feature = "gpu")]
const SHADOW_MIN_METRES: f64 = 150.0;
#[cfg(feature = "gpu")]
/// Room for the shadows of tall buildings beyond the disc, and their heights, in metres.
const SHADOW_MARGIN_METRES: f64 = 400.0;

#[cfg(feature = "gpu")]
/// The box the shadow map covers, in ground pixels around the centre of the screen (x east, y south, z up):
/// its middle, half its width and half its depth along the light.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct LightFrame {
    centre: [f64; 2],
    half: f64,
    depth: f64,
    right: [f64; 3],
    up: [f64; 3],
    forward: [f64; 3],
}

#[cfg(feature = "gpu")]
impl Camera {
    /// The shadow box for this view: around the visible ground (corners of the screen, those above the horizon
    /// taken at the largest distance), at most `SHADOW_MAX_METRES` from the centre of the screen.
    pub(crate) fn light_frame(&self) -> LightFrame {
        let s = self.world_pixels();
        let ppm = self.pixels_per_metre();
        let max = SHADOW_MAX_METRES * ppm;
        let (w, h) = (self.width as f64, self.height as f64);
        let corners: Vec<[f64; 2]> = [(0.0, 0.0), (w, 0.0), (w, h), (0.0, h), (w / 2.0, h / 2.0)]
            .iter()
            .map(|&(sx, sy)| {
                // Above the horizon: as far as allowed, straight up the screen.
                let p = self.to_world(sx, sy).map_or_else(
                    || {
                        let (sb, cb) = self.bearing.to_radians().sin_cos();
                        [sb * max, -cb * max]
                    },
                    |(x, y)| [(x - self.x) * s, (y - self.y) * s],
                );
                let d = (p[0] * p[0] + p[1] * p[1]).sqrt();
                if d > max { [p[0] * max / d, p[1] * max / d] } else { p }
            })
            .collect();
        let (lo, hi) = corners.iter().fold(([f64::MAX; 2], [f64::MIN; 2]), |(lo, hi), p| {
            ([lo[0].min(p[0]), lo[1].min(p[1])], [hi[0].max(p[0]), hi[1].max(p[1])])
        });
        let centre = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0];
        let radius = corners
            .iter()
            .map(|p| ((p[0] - centre[0]).powi(2) + (p[1] - centre[1]).powi(2)).sqrt())
            .fold(SHADOW_MIN_METRES * ppm, f64::max);
        let l = LIGHT;
        let n = (l[0] * l[0] + l[1] * l[1] + l[2] * l[2]).sqrt();
        let forward = [-l[0] / n, -l[1] / n, -l[2] / n];
        let r = [forward[1], -forward[0], 0.0];
        let rn = (r[0] * r[0] + r[1] * r[1]).sqrt();
        let right = [r[0] / rn, r[1] / rn, 0.0];
        let up = [
            right[1] * forward[2] - right[2] * forward[1],
            right[2] * forward[0] - right[0] * forward[2],
            right[0] * forward[1] - right[1] * forward[0],
        ];
        let margin = SHADOW_MARGIN_METRES * ppm;
        LightFrame { centre, half: radius + margin, depth: radius + 2.0 * margin, right, up, forward }
    }

    /// Matrix (column-major) from a tile's units – x, y in `0..EXTENT`, height in metres – to the shadow map:
    /// x and y in -1..1 across the box, depth 0..1 along the light.
    pub(crate) fn light_matrix(&self, id: TileId, f: &LightFrame) -> [f32; 16] {
        let n = (1u64 << id.z) as f64;
        let s = self.world_pixels();
        let a = s / n / EXTENT as f64;
        let (x0, y0) = ((id.x as f64 / n - self.x) * s - f.centre[0], (id.y as f64 / n - self.y) * s - f.centre[1]);
        let lat = std::f64::consts::FRAC_PI_2
            - 2.0 * (std::f64::consts::PI * (2.0 * (id.y as f64 + 0.5) / n - 1.0)).exp().atan();
        let per_metre = s / (EARTH_CIRCUMFERENCE * lat.cos());
        // Ground pixels over (u, v, metres, 1); heights from the ground under the centre.
        let gx = [a, 0.0, 0.0, x0];
        let gy = [0.0, a, 0.0, y0];
        let gz = [0.0, 0.0, per_metre, -self.elevation * self.pixels_per_metre()];
        let along = |d: [f64; 3]| -> [f64; 4] { std::array::from_fn(|i| d[0] * gx[i] + d[1] * gy[i] + d[2] * gz[i]) };
        let (rx, ry, rz) = (along(f.right), along(f.up), along(f.forward));
        let rows = [
            rx.map(|v| v / f.half),
            ry.map(|v| v / f.half),
            std::array::from_fn(|i| (rz[i] + if i == 3 { f.depth } else { 0.0 }) / (2.0 * f.depth)),
            [0.0, 0.0, 0.0, 1.0],
        ];
        std::array::from_fn(|k| rows[k % 4][k / 4] as f32)
    }
}

/// Earth's circumference at the equator in metres (Web Mercator sphere).
const EARTH_CIRCUMFERENCE: f64 = 40_075_016.686;

/// Whether a convex polygon and an axis-aligned rectangle overlap (separating axes).
fn overlaps(poly: &[(f64, f64)], r: [f64; 4]) -> bool {
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for p in poly {
        (x0, y0, x1, y1) = (x0.min(p.0), y0.min(p.1), x1.max(p.0), y1.max(p.1));
    }
    if x1 < r[0] || x0 > r[2] || y1 < r[1] || y0 > r[3] {
        return false;
    }
    let corners = [(r[0], r[1]), (r[2], r[1]), (r[2], r[3]), (r[0], r[3])];
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
        let normal = (b.1 - a.1, a.0 - b.0);
        let side = |p: (f64, f64)| (p.0 - a.0) * normal.0 + (p.1 - a.1) * normal.1;
        let inner = poly.iter().map(|p| side(*p)).fold(0.0, |m: f64, v| if v.abs() > m.abs() { v } else { m });
        if corners.iter().all(|c| side(*c) * inner < 0.0) {
            return false;
        }
    }
    true
}

#[cfg(feature = "gpu")]
pub(crate) type Slot = state::Slot<GpuTile>;

#[cfg(feature = "gpu")]
impl state::CachedTile for GpuTile {
    fn bytes(&self) -> u64 {
        self.bytes
    }
    fn last_used(&self) -> u64 {
        self.last_used
    }
    fn set_last_used(&mut self, frame: u64) {
        self.last_used = frame;
    }
    fn labels(&self) -> (&[format::LabelView], &[format::LineLabelView]) {
        (&self.labels, &self.line_labels)
    }
    fn terrain(&self) -> Option<&format::TerrainGrid> {
        self.terrain.as_ref()
    }
    fn roofs(&self) -> Option<&occlusion::Roofs> {
        self.roofs.as_ref()
    }
}

#[cfg(feature = "gpu")]
/// What the last frame took.
#[derive(Clone, Copy, Debug, Default)]
pub struct FrameStats {
    /// Milliseconds on the CPU: choosing tiles, placing labels, encoding and submitting commands.
    pub cpu_ms: f64,
    /// Milliseconds the GPU spent on the render pass of a recent frame (timestamp queries; none where the adapter
    /// lacks them, as WebGL 2 does).
    pub gpu_ms: Option<f64>,
    pub tiles: u32,
    pub fallback_tiles: u32,
    pub draw_calls: u32,
    pub triangles: u64,
    pub labels: u32,
}

#[cfg(feature = "gpu")]
/// The map: a [`MapState`] (camera, animations, tile cache, labels – no GPU) and what draws it.
pub struct Map {
    gpu: Gpu,
    /// Camera, animations, tiles and label placement ([`MapState`]).
    state: MapState<GpuTile>,
    atlas: Atlas,
    /// This frame's shadow box.
    light: LightFrame,
    /// Sources named by the tiles of the last frame (`birdokulo_map_format::SOURCES`).
    sources: u32,
    stats: FrameStats,
    theme: Theme,
    /// The device's loss or unexpected errors ([`Map::error`]).
    fault: error::Fault,
    /// The tile set's `meta.json` ([`Map::set_meta`]).
    meta: Option<TileSetMeta>,
    /// Styles of one's own, for `extends` and switching by id ([`Map::add_style`]).
    styles: Library,
    /// The host's own layers and symbols (`layers`).
    host: layers::Host,
    /// The device's loss and unexpected errors, shared by every map on the device ([`MapContext`]); `fault` keeps
    /// what went wrong with this map's own frames.
    device_fault: error::Fault,
    /// 3D add-ons laid over the tiles, and tiles waiting for theirs (`addons`, 0.2.2).
    addons: addons::Addons,
}

#[cfg(feature = "gpu")]
impl std::fmt::Debug for Map {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Map").field("camera", &self.state.camera).field("tiles", &self.state.tiles.len()).finish()
    }
}

/// Monotonic milliseconds (0 on the web, where hosts measure with `performance.now()` themselves).
fn now_ms() -> f64 {
    #[cfg(not(target_arch = "wasm32"))]
    {
        use std::sync::OnceLock;
        use std::time::Instant;
        static START: OnceLock<Instant> = OnceLock::new();
        START.get_or_init(Instant::now).elapsed().as_secs_f64() * 1000.0
    }
    #[cfg(target_arch = "wasm32")]
    {
        0.0
    }
}

#[cfg(feature = "gpu")]
impl Map {
    /// A map drawing into textures of `format` (use a non-sRGB format: the style's colours are sRGB values).
    /// `width`/`height` in physical pixels; `max_zoom` is the highest zoom level the tiles have.
    pub fn new(
        device: wgpu::Device,
        queue: wgpu::Queue,
        format: wgpu::TextureFormat,
        width: u32,
        height: u32,
        pixel_ratio: f64,
        max_zoom: u8,
    ) -> Map {
        let fault = error::Fault::watch(&device);
        Map::new_in(device, queue, format, width, height, pixel_ratio, max_zoom, fault, None)
    }

    /// [`Map::new`] on a device whose faults are watched already (by a [`MapContext`]).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new_in(
        device: wgpu::Device,
        queue: wgpu::Queue,
        format: wgpu::TextureFormat,
        width: u32,
        height: u32,
        pixel_ratio: f64,
        max_zoom: u8,
        device_fault: error::Fault,
        shadow_map: Option<wgpu::TextureView>,
    ) -> Map {
        let state = MapState::new(width, height, pixel_ratio, max_zoom);
        Map {
            gpu: Gpu::new(device, queue, format, state.camera.width, state.camera.height, shadow_map),
            state,
            atlas: Atlas::new(pixel_ratio as f32),
            sources: 0,
            light: LightFrame::default(),
            stats: FrameStats::default(),
            theme: Theme::default(),
            fault: error::Fault::default(),
            meta: None,
            styles: Library::default(),
            host: layers::Host::default(),
            device_fault,
            addons: addons::Addons::default(),
        }
    }

    /// A number that grows whenever the view changes – centre, zoom, pitch, bearing, size, or the height of the
    /// ground the camera looks at – so a host that draws things of its own over the map (pins, say) knows when to
    /// project them again ([`Map::project`]).
    pub fn view_revision(&self) -> u64 {
        self.state.view_revision()
    }

    /// Why the map cannot draw (any more): its device was lost, or a frame failed. A map with an error draws
    /// nothing; a host creates a new one or falls back to something else ([`MapError::is_permanent`]).
    pub fn error(&self) -> Option<MapError> {
        self.fault.get().or_else(|| self.device_fault.get())
    }

    /// Records why a frame could not be drawn (for hosts that present the frame themselves).
    pub fn report(&self, error: MapError) {
        self.fault.set(error);
    }

    pub fn camera(&self) -> Camera {
        self.state.camera()
    }

    /// Whether something changed since the last frame (hosts that draw on demand ask this).
    pub fn needs_redraw(&self) -> bool {
        self.state.needs_redraw()
    }

    pub fn stats(&self) -> FrameStats {
        self.stats
    }

    pub fn device(&self) -> &wgpu::Device {
        &self.gpu.device
    }

    pub fn queue(&self) -> &wgpu::Queue {
        &self.gpu.queue
    }

    pub fn resize(&mut self, width: u32, height: u32, pixel_ratio: f64) {
        self.state.resize(width, height, pixel_ratio);
        self.gpu.resize(self.state.camera.width, self.state.camera.height);
    }

    /// Centre (degrees) and zoom.
    pub fn view(&self) -> (f64, f64, f64) {
        self.state.view()
    }

    /// Jumps there: labels show at once instead of fading ([`Map::set_label_fade`]).
    pub fn set_view(&mut self, lon: f64, lat: f64, zoom: f64) {
        self.state.set_view(lon, lat, zoom);
    }

    /// The zoom levels the camera may take: at least `min`, at most `max` (within [`ZOOM_LIMITS`]; default
    /// [`DEFAULT_ZOOM_RANGE`]). Returns the range in effect; the current zoom is moved into it.
    pub fn set_zoom_range(&mut self, min: f64, max: f64) -> (f64, f64) {
        self.state.set_zoom_range(min, max)
    }

    pub fn zoom_range(&self) -> (f64, f64) {
        self.state.zoom_range()
    }

    /// Shows the box `west, south, east, north` (degrees) as large as it fits, `padding` logical pixels from every
    /// edge, at the current pitch and bearing (a tilted view shows the box's near side larger: the box is fitted as
    /// it appears, not as seen from above). The zoom stays within the zoom range; returns the zoom chosen.
    pub fn fit_bounds(&mut self, west: f64, south: f64, east: f64, north: f64, padding: f64) -> f64 {
        self.state.fit_bounds(west, south, east, north, padding)
    }

    /// Moves the map by logical pixels (the ground under the pointer follows it).
    pub fn pan(&mut self, dx: f64, dy: f64) {
        self.state.pan(dx, dy);
    }

    /// Zooms by `delta` levels keeping the point under `(x, y)` (logical pixels) where it is.
    pub fn zoom_around(&mut self, delta: f64, x: f64, y: f64) {
        self.state.zoom_around(delta, x, y);
    }

    /// Pitch (degrees from straight down, `0..=60`) and bearing (degrees clockwise from north).
    pub fn orientation(&self) -> (f64, f64) {
        self.state.orientation()
    }

    /// Ignored in 2D ([`Map::set_2d`]): the map then looks straight down with north up.
    pub fn set_orientation(&mut self, pitch: f64, bearing: f64) {
        self.state.set_orientation(pitch, bearing);
    }

    /// 2D (`true`): a flat map – buildings as footprints, the terrain flat, the camera straight down with north up,
    /// and turning and tilting locked (hosts leave out those gestures). 3D (`false`): the camera is free again and
    /// buildings stand on the terrain ([`Map::set_footprints`] keeps footprints on a free camera).
    pub fn set_2d(&mut self, on: bool) {
        self.state.set_2d(on);
    }

    pub fn is_2d(&self) -> bool {
        self.state.is_2d()
    }

    /// Points (degrees, `[lon, lat, lon, lat, …]`) to the screen (logical pixels, `[x, y, …]`), each at the height
    /// of the ground under it where a loaded tile has terrain (else at the ground under the centre); NaN for a point
    /// behind the camera. As the last frame drew them – call it again when [`Map::view_revision`] changes.
    pub fn project(&self, lon_lat: &[f64]) -> Vec<f64> {
        self.state.project(lon_lat)
    }

    /// Screen points (logical pixels, `[x, y, …]`) to the ground under them (degrees, `[lon, lat, …]`), taken at the
    /// height of the ground under the centre; NaN above the horizon.
    pub fn unproject(&self, xy: &[f64]) -> Vec<f64> {
        self.state.unproject(xy)
    }

    /// Turns the map by `bearing` degrees and tilts it by `pitch` degrees, around the centre.
    pub fn rotate_tilt(&mut self, bearing: f64, pitch: f64) {
        self.state.rotate_tilt(bearing, pitch);
    }

    /// What the map shows needs naming: OpenStreetMap, and the sources of what the last frame drew.
    pub fn attribution(&self) -> String {
        let mut out = ATTRIBUTION.to_string();
        for (bit, text) in format::SOURCES {
            if self.sources & bit != 0 {
                out.push_str(" · ");
                out.push_str(text);
            }
        }
        out
    }

    /// The sources of what the last frame showed, as data: OpenStreetMap first, then those of the drawn tiles (in
    /// the order of [`birdokulo_map_format::SOURCE_INFO`]). [`Map::attribution`] is the same as one line of text.
    pub fn sources(&self) -> Vec<&'static Source> {
        std::iter::once(&format::OPENSTREETMAP)
            .chain(format::SOURCE_INFO.iter().filter(|s| self.sources & s.bit != 0))
            .collect()
    }

    /// A marker at a position (degrees), or none.
    pub fn set_marker(&mut self, at: Option<(f64, f64)>) {
        self.state.set_marker(at);
    }

    /// How much building colours from the data (`building:colour`) replace the theme's building
    /// colours: 0 never, 1 fully. Each theme sets its own (`buildings.data_colours`); this overrides it until the
    /// next theme.
    pub fn set_data_colours(&mut self, mix: f32) {
        self.theme.set_data_colours(mix);
        self.state.dirty = true;
    }

    /// 2D (`true`): buildings as flat footprints and the terrain laid flat; 3D (`false`, default): buildings as
    /// bodies on the terrain. Only what is drawn changes: the map can still be turned and tilted.
    /// In 2D ([`Map::set_2d`]) footprints stay on.
    pub fn set_footprints(&mut self, on: bool) {
        self.state.set_footprints(on);
    }

    pub fn footprints(&self) -> bool {
        self.state.footprints()
    }

    /// Terrain exaggeration: 0 lays the map flat, 1 shows true heights (default), more steepens them (at most 10).
    pub fn set_terrain(&mut self, exaggeration: f64) {
        self.state.set_terrain(exaggeration);
    }

    /// The terrain exaggeration for 3D (in 2D the terrain is drawn flat whatever it is).
    pub fn terrain(&self) -> f64 {
        self.state.terrain()
    }

    /// Height of the terrain at a point (degrees) in metres, from the loaded tile of the highest level that holds
    /// it; none where no loaded tile has terrain there.
    pub fn ground_height(&self, lon: f64, lat: f64) -> Option<f64> {
        self.state.ground_height(lon, lat)
    }

    /// Which label layers to show: a combination of [`LABELS_PLACES`], [`LABELS_ROADS`], [`LABELS_WATER`],
    /// [`LABELS_POIS`], [`LABELS_HOUSE_NUMBERS`] and [`LABELS_STATIONS`] (default [`LABELS_ALL`]). A station shows
    /// where [`LABELS_POIS`] or [`LABELS_STATIONS`] is set.
    pub fn set_label_mask(&mut self, mask: u32) {
        self.state.set_label_mask(mask);
    }

    pub fn label_mask(&self) -> u32 {
        self.state.label_mask()
    }

    /// Where the tiles have data (degrees, as `meta.json` gives them): tiles outside are not fetched.
    pub fn set_bounds(&mut self, west: f64, south: f64, east: f64, north: f64) {
        self.state.set_bounds(west, south, east, north);
    }

    fn visible(&self) -> Vec<TileId> {
        self.state.visible()
    }

    /// Tiles to fetch now. Each is asked for once; answer with [`Map::tile_loaded`] or [`Map::tile_missing`].
    pub fn requests(&mut self) -> Vec<TileId> {
        let out = self.state.requests();
        for id in &out {
            self.addons.requested(*id);
        }
        out
    }

    /// Whether tiles are still being fetched.
    pub fn loading(&self) -> bool {
        self.state.tiles.in_flight > 0 || self.addons.loading()
    }

    fn settle(&mut self, id: TileId) {
        self.state.tiles.settle(id);
    }

    /// A fetched tile. Bytes that are not a valid tile count as missing; the error says why.
    pub fn tile_loaded(&mut self, id: TileId, bytes: &[u8]) -> Result<(), format::Error> {
        self.settle(id);
        if self.addons.base_arrived(id, Some(bytes)) {
            return self.finish_addon_tile(id);
        }
        self.install(id, bytes)
    }

    /// Uploads a tile (compressed or raw); bytes that are not a valid tile leave it empty.
    fn install(&mut self, id: TileId, bytes: &[u8]) -> Result<(), format::Error> {
        let bytes = match format::decompress(bytes) {
            Ok(bytes) => bytes,
            Err(e) => {
                self.state.tiles.insert_empty(id);
                return Err(e);
            }
        };
        let view = match TileView::parse(&bytes) {
            Ok(view) => view,
            Err(e) => {
                self.state.tiles.insert_empty(id);
                return Err(e);
            }
        };
        let tile = self.gpu.upload(&bytes, &view, self.state.frame);
        self.host.terrain_rev += view.terrain.is_some() as u64;
        self.state.tiles.insert_ready(id, tile);
        self.evict();
        self.state.dirty = true;
        Ok(())
    }

    /// A tile that does not exist (nothing there) or could not be fetched.
    pub fn tile_missing(&mut self, id: TileId) {
        self.settle(id);
        if self.addons.base_arrived(id, None) {
            let _ = self.finish_addon_tile(id);
            return;
        }
        self.state.tiles.insert_empty(id);
        self.state.dirty = true;
    }

    fn evict(&mut self) {
        self.state.evict();
    }

    /// How far buildings have grown at the current zoom (0: not shown, 1: full height).
    fn building_factor(&self) -> f32 {
        self.state.building_factor()
    }

    /// A tile drawn as itself (`id == part`) or a parent standing in for `part`.
    fn draw(&self, id: TileId, part: TileId) -> Draw {
        let camera = &self.state.camera;
        let e = EXTENT as f32;
        let k = (1u32 << (part.z - id.z)) as f32;
        let (x0, y0) = ((part.x as f32 / k - id.x as f32) * e, (part.y as f32 / k - id.y as f32) * e);
        let n = (1u64 << id.z) as f64;
        let px_per_unit = camera.world_pixels() / n / EXTENT as f64;
        let units = n * EXTENT as f64;
        let lat = std::f64::consts::FRAC_PI_2
            - 2.0 * (std::f64::consts::PI * (2.0 * (id.y as f64 + 0.5) / n - 1.0)).exp().atan();
        let (cx, cy, ch) = camera.position();
        let ground = camera.elevation * camera.pixels_per_metre() / camera.world_pixels();
        Draw {
            id,
            matrix: camera.tile_matrix(id),
            clip: [x0, y0, x0 + e / k, y0 + e / k],
            px_per_unit: px_per_unit as f32,
            buildings: self.building_factor(),
            footprints: self.state.footprints,
            units_per_metre: (units / (EARTH_CIRCUMFERENCE * lat.cos())) as f32,
            eye: [
                ((cx * n - id.x as f64) * EXTENT as f64) as f32,
                ((cy * n - id.y as f64) * EXTENT as f64) as f32,
                ((ch + ground) * units) as f32,
            ],
            light: camera.light_matrix(id, &self.light),
        }
    }

    /// Draws a frame into `target` (a view of a texture of the map's format and size).
    /// Draws nothing once the device is lost ([`Map::error`]).
    pub fn render(&mut self, target: &wgpu::TextureView) -> FrameStats {
        #[cfg(not(target_arch = "wasm32"))]
        self.advance_with_frame(now_ms());
        if self.error().is_some() {
            self.state.dirty = false;
            return FrameStats::default();
        }
        let started = now_ms();
        // The camera looks at the ground under the centre.
        self.state.begin_frame();
        self.light = self.state.camera.light_frame();
        let mut stats = FrameStats::default();
        let mut draws: Vec<Draw> = Vec::new();
        let mut fallbacks: Vec<Draw> = Vec::new();
        let mut label_tiles: Vec<TileId> = Vec::new();
        for id in self.visible() {
            match self.state.tiles.get(id) {
                Some(Slot::Ready(_)) => {
                    draws.push(self.draw(id, id));
                    label_tiles.push(id);
                }
                Some(Slot::Empty) => {}
                _ => {
                    // Not there yet: draw the nearest ancestor we have, cut to this tile's square.
                    let mut up = id.parent();
                    while let Some(p) = up {
                        if id.z - p.z > 6 {
                            break;
                        }
                        if self.state.tiles.ready(p).is_some() {
                            fallbacks.push(self.draw(p, id));
                            break;
                        }
                        up = p.parent();
                    }
                }
            }
        }
        stats.tiles = draws.len() as u32;
        stats.fallback_tiles = fallbacks.len() as u32;
        // Far tiles first, so that near ones (of a higher level) are drawn over them where they meet.
        fallbacks.extend(draws.into_iter().rev());
        let draws = fallbacks;
        let buildings = self.building_factor() > 0.0;
        self.sources = 0;
        let (frame, exaggeration) = (self.state.frame, self.state.camera.exaggeration);
        for d in &draws {
            if let Some(Slot::Ready(t)) = self.state.tiles.get_mut(d.id) {
                t.last_used = frame;
                stats.triangles += (t.fill_count + t.line_count) as u64 / 3;
                if buildings {
                    stats.triangles += t.building_count as u64 / 3;
                    self.sources |= t.flags;
                }
                if exaggeration > 0.0 {
                    self.sources |= t.flags & format::SOURCE_TERRAIN;
                }
            }
        }

        let mut host = self.host_prepare();
        let (text, labels) = self.state.place_labels(&label_tiles, &self.theme, &mut self.atlas, &mut host.boxes);
        stats.labels = labels;
        self.host_finish(host);
        let camera = self.state.camera;
        let mut style = style::StyleTable::at(&self.theme, camera.zoom as f32, camera.pixel_ratio as f32);
        style.exaggeration = camera.exaggeration as f32;
        let tiles = &self.state.tiles;
        stats.draw_calls = self.gpu.render(target, &draws, |id| tiles.ready(id), &style, &mut self.atlas, &text);
        // Kept for the labels that fade out in the next frames.
        self.state.keep_labels(text);
        self.state.drawn();
        stats.cpu_ms = now_ms() - started;
        stats.gpu_ms = self.gpu.gpu_ms();
        self.stats = stats;
        stats
    }

    /// Labels fade in when they are placed and out when they are not any more, over `ms` milliseconds (0: they
    /// appear and go at once, as before 0.2.6; default [`DEFAULT_LABEL_FADE_MS`]). While labels fade, the map
    /// counts as animating ([`Map::is_animating`], [`Map::needs_redraw`]); time passes as for every animation – with
    /// the frames, or with [`Map::tick`] where the host ticks. A jump ([`Map::set_view`], [`Map::fit_bounds`], a
    /// resize, [`Map::set_2d`]) and the first frame show labels at once.
    pub fn set_label_fade(&mut self, ms: f64) {
        self.state.set_label_fade(ms);
    }

    pub fn label_fade(&self) -> f64 {
        self.state.label_fade()
    }

    /// Labels whose anchor is hidden from the camera by buildings or hills are left out (`true`, the default) or
    /// drawn anyway.
    pub fn set_label_occlusion(&mut self, on: bool) {
        self.state.set_label_occlusion(on);
    }

    pub fn label_occlusion(&self) -> bool {
        self.state.label_occlusion()
    }

    /// Of the last frame: labels left out because something hid them, and the milliseconds placing labels took
    /// (with the test when it is on).
    pub fn occlusion_stats(&self) -> (u32, f64) {
        self.state.occlusion_stats()
    }
}

/// The camera, the view and the theme on a real map; skipped where the machine has no GPU adapter.
#[cfg(all(test, feature = "gpu", not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    fn map(width: u32, height: u32) -> Option<Map> {
        match offscreen::device() {
            Ok((device, queue, _)) => Some(Map::new(device, queue, offscreen::FORMAT, width, height, 2.0, 14)),
            Err(e) => {
                eprintln!("skipped: {e}");
                None
            }
        }
    }

    #[test]
    fn project_and_unproject() {
        let Some(mut m) = map(1200, 800) else { return };
        m.set_view(13.4, 52.52, 15.0);
        m.set_orientation(45.0, 30.0);
        // The centre is in the middle of the screen (logical pixels).
        let c = m.project(&[13.4, 52.52]);
        assert!((c[0] - 300.0).abs() < 1e-6 && (c[1] - 200.0).abs() < 1e-6, "{c:?}");
        let screen = m.project(&[13.401, 52.521, 13.399, 52.519]);
        let back = m.unproject(&screen);
        for (a, b) in back.iter().zip([13.401, 52.521, 13.399, 52.519]) {
            assert!((a - b).abs() < 1e-9, "{back:?}");
        }
        assert!(m.project(&[13.4]).is_empty());
    }

    #[test]
    fn view_revision_counts_moves() {
        let Some(mut m) = map(400, 300) else { return };
        let r = m.view_revision();
        m.set_marker(Some((13.4, 52.5)));
        m.set_label_mask(1);
        assert_eq!(m.view_revision(), r);
        m.pan(10.0, 0.0);
        m.zoom_around(0.5, 10.0, 10.0);
        m.set_orientation(10.0, 10.0);
        m.resize(500, 300, 2.0);
        assert_eq!(m.view_revision(), r + 4);
    }

    #[test]
    fn fit_bounds_tilted_and_turned() {
        let Some(mut m) = map(1200, 800) else { return };
        let (w, s, e, n) = (13.37, 52.50, 13.43, 52.53);
        for (pitch, bearing) in [(0.0, 0.0), (50.0, 40.0), (60.0, 200.0)] {
            m.set_orientation(pitch, bearing);
            let zoom = m.fit_bounds(w, s, e, n, 20.0);
            let p = m.project(&[w, n, e, n, e, s, w, s]);
            let (xs, ys): (Vec<f64>, Vec<f64>) = p.chunks(2).map(|c| (c[0], c[1])).unzip();
            let (x0, x1) = (xs.iter().copied().fold(f64::MAX, f64::min), xs.iter().copied().fold(f64::MIN, f64::max));
            let (y0, y1) = (ys.iter().copied().fold(f64::MAX, f64::min), ys.iter().copied().fold(f64::MIN, f64::max));
            assert!(x0 >= 19.0 && x1 <= 581.0 && y0 >= 19.0 && y1 <= 381.0, "{pitch} {bearing}: {p:?}");
            // Tight: one side touches its padding, and the box is in the middle.
            assert!((x0 - 20.0).abs() < 1.0 || (y0 - 20.0).abs() < 1.0, "{pitch} {bearing}: {p:?}");
            assert!(((x0 + x1) / 2.0 - 300.0).abs() < 1.0 && ((y0 + y1) / 2.0 - 200.0).abs() < 1.0);
            assert!((12.0..17.0).contains(&zoom), "{zoom}");
        }
    }

    #[test]
    fn zoom_range() {
        let Some(mut m) = map(400, 300) else { return };
        assert_eq!(m.zoom_range(), DEFAULT_ZOOM_RANGE);
        assert_eq!(m.set_zoom_range(5.0, 8.0), (5.0, 8.0));
        m.set_view(13.4, 52.5, 15.0);
        assert_eq!(m.view().2, 8.0);
        m.zoom_around(-10.0, 0.0, 0.0);
        assert_eq!(m.view().2, 5.0);
        assert_eq!(m.fit_bounds(13.0, 52.0, 13.001, 52.001, 0.0), 8.0);
        assert_eq!(m.set_zoom_range(-3.0, 40.0), ZOOM_LIMITS);
        assert_eq!(m.set_zoom_range(9.0, 10.0), (9.0, 10.0));
        assert_eq!(m.view().2, 9.0);
        assert_eq!(m.set_zoom_range(9.0, 7.0), (7.0, 9.0));
    }

    #[test]
    fn two_d_locks_the_camera() {
        let Some(mut m) = map(400, 300) else { return };
        m.set_orientation(40.0, 90.0);
        m.set_2d(true);
        assert!(m.is_2d() && m.footprints());
        assert_eq!(m.orientation(), (0.0, 0.0));
        m.set_orientation(40.0, 90.0);
        m.rotate_tilt(10.0, 10.0);
        m.set_footprints(false);
        assert_eq!(m.orientation(), (0.0, 0.0));
        assert!(m.footprints());
        m.set_2d(false);
        assert!(!m.is_2d() && !m.footprints());
        m.set_orientation(40.0, 90.0);
        assert_eq!(m.orientation(), (40.0, 90.0));
    }

    #[test]
    fn sources_meta_and_appearance() {
        let Some(mut m) = map(400, 300) else { return };
        assert_eq!(m.sources().iter().map(|s| s.id).collect::<Vec<_>>(), ["osm"]);
        assert!(m.error().is_none());
        m.set_meta(
            r#"{"bounds": [13.0, 52.0, 14.0, 53.0], "data_date": "2026-12-01T00:00:00Z", "sources": [{"id": "osm"}]}"#,
        )
        .unwrap();
        assert_eq!(m.meta().and_then(|x| x.data_date.as_deref()), Some("2026-12-01T00:00:00Z"));
        assert!(m.set_meta("{").is_err());
        assert!(m.meta().is_some());
        assert_eq!(m.set_appearance(false), Ok(false));
        assert_eq!(m.set_appearance(true), Ok(true));
        assert_eq!(m.theme().id(), "korvo");
        assert!(m.set_theme_id("amtlich"));
        assert_eq!(m.set_appearance(false), Ok(false));
        m.add_style(
            r##"{"birdokulo_style": 1, "id": "day", "extends": "amtlich", "pair": {"light": "day", "dark": "night"}}"##,
        )
        .unwrap();
        m.add_style(r##"{"birdokulo_style": 1, "id": "night", "extends": "day", "background": "#101010"}"##).unwrap();
        assert!(m.set_theme_id("day"));
        assert_eq!(m.set_appearance(true), Ok(true));
        assert_eq!((m.theme().id(), m.theme().is_dark()), ("night", true));
        // The dark member names no pair of its own; it keeps the one it came from, so switching back works.
        assert_eq!(m.set_appearance(false), Ok(true));
        assert_eq!(m.theme().id(), "day");
        m.load_style(r#"{"birdokulo_style": 1, "extends": "night", "pair": {"light": "x", "dark": "night"}}"#).unwrap();
        assert!(m.set_appearance(false).is_err());
    }
}
