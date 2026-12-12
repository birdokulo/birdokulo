// SPDX-License-Identifier: MIT
//! The birdokulo map engine: draws birdokulo map tiles (`birdokulo-map-format`) with wgpu.
//!
//! The engine does no I/O. A host (the FFI library for Flutter, the WASM module for the web, a test) asks it which
//! tiles it wants ([`Map::requests`]), fetches them from wherever the tiles are served and hands the bytes back
//! ([`Map::tile_loaded`], [`Map::tile_missing`]). Input arrives as pan and zoom calls; [`Map::render`] draws into
//! any texture view of the format the map was created with.

mod edges;
mod gpu;
mod json;
pub mod labels;
#[cfg(not(target_arch = "wasm32"))]
pub mod offscreen;
pub mod style;
pub mod text;
pub mod theme;

use std::collections::HashMap;

pub use birdokulo_map_format as format;
use birdokulo_map_format::{EXTENT, TileId, TileView, lon_lat_to_world, world_to_lon_lat};
pub use gpu::SAMPLE_COUNT;
use gpu::{Draw, Gpu, GpuTile};
pub use labels::{LABELS_ALL, LABELS_HOUSE_NUMBERS, LABELS_PLACES, LABELS_POIS, LABELS_ROADS, LABELS_WATER};
use text::Atlas;
pub use text::TextVertex;
pub use theme::{StyleError, Theme};
pub use wgpu;

/// Attribution the data needs; hosts show it on the map.
pub const ATTRIBUTION: &str = "© OpenStreetMap contributors, ODbL 1.0";
/// Logical pixels across the whole world at zoom 0 (zoom levels as in OpenStreetMap's tiles).
const WORLD_PIXELS: f64 = 256.0;
const MIN_ZOOM: f64 = 2.0;
const MAX_ZOOM: f64 = 19.0;
/// Tiles fetched at the same time.
const MAX_IN_FLIGHT: usize = 12;
/// Tiles kept on the GPU before the least recently used go.
const CACHE_TILES: usize = 400;
const MAX_LABELS: usize = 600;

/// Vertical field of view: the camera is 1.5 viewport heights above the centre (as in other web maps).
const FOV_Y: f64 = 0.643_501_108_793_284_4; // 2 · atan(1/3)
/// The highest pitch: above it, the horizon would come into view.
pub const MAX_PITCH: f64 = 60.0;
/// Buildings grow from nothing between these zoom levels.
const BUILDINGS_FROM: f64 = 14.8;
const BUILDINGS_FULL: f64 = 15.3;
/// Tiles drawn at once, at most (when the map is tilted, far tiles come from lower zoom levels).
const MAX_TILES: usize = 160;

/// Where the map looks: centre in world coordinates (`0..1`), zoom, pitch (degrees from straight down) and bearing
/// (degrees clockwise from north: the compass direction at the top of the screen), viewport in physical pixels.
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
}

impl Camera {
    /// Physical pixels across the world at the centre of the screen.
    pub fn world_pixels(&self) -> f64 {
        WORLD_PIXELS * self.zoom.exp2() * self.pixel_ratio
    }

    /// Distance of the camera from the centre, in physical pixels.
    fn distance(&self) -> f64 {
        0.5 * self.height as f64 / (FOV_Y / 2.0).tan()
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
        (ez > d * 0.05).then(|| (self.width as f64 / 2.0 + ex * d / ez, self.height as f64 / 2.0 + ey * d / ez))
    }

    /// Screen point (physical pixels) to the world point under it at the height of the centre's ground; none above
    /// the horizon.
    pub fn to_world(&self, sx: f64, sy: f64) -> Option<(f64, f64)> {
        let d = self.distance();
        let (sb, cb, sp, cp) = self.angles();
        let (ex, ey) = ((sx - self.width as f64 / 2.0) / d, (sy - self.height as f64 / 2.0) / d);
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
            ey.map(|v| -v * d / (h / 2.0)),
            std::array::from_fn(|i| f * (ez[i] - if i == 3 { near } else { 0.0 })),
            ez,
        ];
        std::array::from_fn(|k| rows[k % 4][k / 4] as f32)
    }
}

/// The direction towards the light (x east, y south, z up), as `LIGHT` in the shader.
const LIGHT: [f64; 3] = [-0.42, -0.56, 0.71];
/// Shadows are cast within this many metres of the middle of the visible ground (and fade out towards it); the
/// shadow map covers that disc, so its texels grow with it.
const SHADOW_MAX_METRES: f64 = 1500.0;
const SHADOW_MIN_METRES: f64 = 150.0;
/// Room for the shadows of tall buildings beyond the disc, and their heights, in metres.
const SHADOW_MARGIN_METRES: f64 = 400.0;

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

enum Slot {
    Requested,
    Empty,
    Ready(Box<GpuTile>),
}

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

/// The map.
pub struct Map {
    gpu: Gpu,
    camera: Camera,
    max_zoom: u8,
    tiles: HashMap<TileId, Slot>,
    in_flight: usize,
    frame: u64,
    atlas: Atlas,
    marker: Option<(f64, f64)>,
    /// This frame's shadow box.
    light: LightFrame,
    /// Label layers shown (`LABELS_*` bits).
    label_mask: u32,
    /// Where the tiles have data, in world coordinates (`x0, y0, x1, y1`); no tile outside is fetched.
    bounds: Option<[f64; 4]>,
    /// Sources named by the tiles of the last frame (`birdokulo_map_format::SOURCES`).
    sources: u32,
    dirty: bool,
    stats: FrameStats,
    theme: Theme,
    /// 2D: buildings as flat footprints and the terrain flat, instead of bodies on true terrain (3D); the camera is
    /// free either way.
    footprints: bool,
    /// The terrain exaggeration for 3D (`camera.exaggeration` is 0 in 2D).
    terrain_3d: f64,
}

impl std::fmt::Debug for Map {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Map").field("camera", &self.camera).field("tiles", &self.tiles.len()).finish()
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
        let (x, y) = lon_lat_to_world(10.45, 51.16);
        let camera = Camera {
            x,
            y,
            zoom: 5.5,
            pitch: 0.0,
            bearing: 0.0,
            width: width.max(1),
            height: height.max(1),
            pixel_ratio,
            elevation: 0.0,
            exaggeration: 1.0,
        };
        Map {
            gpu: Gpu::new(device, queue, format, camera.width, camera.height),
            camera,
            max_zoom,
            tiles: HashMap::new(),
            in_flight: 0,
            frame: 0,
            atlas: Atlas::new(pixel_ratio as f32),
            marker: None,
            label_mask: LABELS_ALL,
            bounds: None,
            sources: 0,
            footprints: false,
            light: LightFrame::default(),
            terrain_3d: 1.0,
            dirty: true,
            stats: FrameStats::default(),
            theme: Theme::default(),
        }
    }

    pub fn camera(&self) -> Camera {
        self.camera
    }

    /// Whether something changed since the last frame (hosts that draw on demand ask this).
    pub fn needs_redraw(&self) -> bool {
        self.dirty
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
        self.camera.width = width.max(1);
        self.camera.height = height.max(1);
        self.camera.pixel_ratio = pixel_ratio;
        self.gpu.resize(self.camera.width, self.camera.height);
        self.dirty = true;
    }

    /// Centre (degrees) and zoom.
    pub fn view(&self) -> (f64, f64, f64) {
        let (lon, lat) = world_to_lon_lat(self.camera.x, self.camera.y);
        (lon, lat, self.camera.zoom)
    }

    pub fn set_view(&mut self, lon: f64, lat: f64, zoom: f64) {
        let (x, y) = lon_lat_to_world(lon, lat);
        self.camera.x = x;
        self.camera.y = y;
        self.camera.zoom = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        self.dirty = true;
    }

    /// Moves the map by logical pixels (the ground under the pointer follows it).
    pub fn pan(&mut self, dx: f64, dy: f64) {
        let r = self.camera.pixel_ratio;
        let (cx, cy) = (self.camera.width as f64 / 2.0, self.camera.height as f64 / 2.0);
        if let (Some(a), Some(b)) = (self.camera.to_world(cx, cy), self.camera.to_world(cx - dx * r, cy - dy * r)) {
            self.camera.x = (self.camera.x + b.0 - a.0).clamp(0.0, 1.0);
            self.camera.y = (self.camera.y + b.1 - a.1).clamp(0.0, 1.0);
        }
        self.dirty = true;
    }

    /// Zooms by `delta` levels keeping the point under `(x, y)` (logical pixels) where it is.
    pub fn zoom_around(&mut self, delta: f64, x: f64, y: f64) {
        let r = self.camera.pixel_ratio;
        let before = self.camera.to_world(x * r, y * r);
        self.camera.zoom = (self.camera.zoom + delta).clamp(MIN_ZOOM, MAX_ZOOM);
        if let (Some(before), Some(after)) = (before, self.camera.to_world(x * r, y * r)) {
            self.camera.x = (self.camera.x + before.0 - after.0).clamp(0.0, 1.0);
            self.camera.y = (self.camera.y + before.1 - after.1).clamp(0.0, 1.0);
        }
        self.dirty = true;
    }

    /// Pitch (degrees from straight down, `0..=60`) and bearing (degrees clockwise from north).
    pub fn orientation(&self) -> (f64, f64) {
        (self.camera.pitch, self.camera.bearing)
    }

    pub fn set_orientation(&mut self, pitch: f64, bearing: f64) {
        self.camera.pitch = pitch.clamp(0.0, MAX_PITCH);
        self.camera.bearing = bearing.rem_euclid(360.0);
        self.dirty = true;
    }

    /// Turns the map by `bearing` degrees and tilts it by `pitch` degrees, around the centre.
    pub fn rotate_tilt(&mut self, bearing: f64, pitch: f64) {
        self.set_orientation(self.camera.pitch + pitch, self.camera.bearing + bearing);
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

    /// A marker at a position (degrees), or none.
    pub fn set_marker(&mut self, at: Option<(f64, f64)>) {
        self.marker = at.map(|(lon, lat)| lon_lat_to_world(lon, lat));
        self.dirty = true;
    }

    /// How much building colours from the data (`building:colour`) replace the theme's building
    /// colours: 0 never, 1 fully. Each theme sets its own (`buildings.data_colours`); this overrides it until the
    /// next theme.
    pub fn set_data_colours(&mut self, mix: f32) {
        self.theme.set_data_colours(mix);
        self.dirty = true;
    }

    /// 2D (`true`): buildings as flat footprints and the terrain laid flat; 3D (`false`, default): buildings as
    /// bodies on the terrain. Only what is drawn changes: the map can still be turned and tilted.
    pub fn set_footprints(&mut self, on: bool) {
        self.footprints = on;
        self.camera.exaggeration = if on { 0.0 } else { self.terrain_3d };
        self.dirty = true;
    }

    pub fn footprints(&self) -> bool {
        self.footprints
    }

    /// Terrain exaggeration: 0 lays the map flat, 1 shows true heights (default), more steepens them (at most 10).
    pub fn set_terrain(&mut self, exaggeration: f64) {
        self.terrain_3d = if exaggeration.is_finite() { exaggeration.clamp(0.0, 10.0) } else { 1.0 };
        self.camera.exaggeration = if self.footprints { 0.0 } else { self.terrain_3d };
        self.dirty = true;
    }

    /// The terrain exaggeration for 3D (in 2D the terrain is drawn flat whatever it is).
    pub fn terrain(&self) -> f64 {
        self.terrain_3d
    }

    /// Height of the terrain at a point (degrees) in metres, from the loaded tile of the highest level that holds
    /// it; none where no loaded tile has terrain there.
    pub fn ground_height(&self, lon: f64, lat: f64) -> Option<f64> {
        let (x, y) = lon_lat_to_world(lon, lat);
        self.terrain_at(x, y)
    }

    fn terrain_at(&self, x: f64, y: f64) -> Option<f64> {
        for z in (0..=self.max_zoom).rev() {
            let n = (1u64 << z) as f64;
            let id = TileId::new(z, (x * n).floor() as u32, (y * n).floor() as u32);
            if let Some(Slot::Ready(t)) = self.tiles.get(&id)
                && let Some(g) = &t.terrain
            {
                let e = EXTENT as f64;
                return Some(g.at((x * n - id.x as f64) * e, (y * n - id.y as f64) * e));
            }
        }
        None
    }

    /// Which label layers to show: a combination of [`LABELS_PLACES`], [`LABELS_ROADS`], [`LABELS_WATER`],
    /// [`LABELS_POIS`] and [`LABELS_HOUSE_NUMBERS`] (default [`LABELS_ALL`]).
    pub fn set_label_mask(&mut self, mask: u32) {
        self.label_mask = mask & LABELS_ALL;
        self.dirty = true;
    }

    pub fn label_mask(&self) -> u32 {
        self.label_mask
    }

    /// Where the tiles have data (degrees, as `meta.json` gives them): tiles outside are not fetched.
    pub fn set_bounds(&mut self, west: f64, south: f64, east: f64, north: f64) {
        let (x0, y0) = lon_lat_to_world(west, north);
        let (x1, y1) = lon_lat_to_world(east, south);
        self.bounds = Some([x0, y0, x1, y1]);
    }

    fn outside(&self, id: TileId) -> bool {
        let Some([x0, y0, x1, y1]) = self.bounds else { return false };
        let n = (1u64 << id.z) as f64;
        let (tx0, ty0, tx1, ty1) = (id.x as f64 / n, id.y as f64 / n, (id.x + 1) as f64 / n, (id.y + 1) as f64 / n);
        tx1 < x0 || tx0 > x1 || ty1 < y0 || ty0 > y1
    }

    /// The ground the screen shows (world coordinates), a convex quadrilateral.
    fn footprint(&self) -> Vec<(f64, f64)> {
        let (w, h) = (self.camera.width as f64, self.camera.height as f64);
        // Where the top of the screen is near the horizon, a little below it.
        let top = (0..=20)
            .map(|i| h * i as f64 / 20.0)
            .find(|y| self.camera.to_world(0.0, *y).is_some() && self.camera.to_world(w, *y).is_some())
            .unwrap_or(0.0);
        [(0.0, top), (w, top), (w, h), (0.0, h)].iter().filter_map(|(x, y)| self.camera.to_world(*x, *y)).collect()
    }

    /// Tiles covering the screen, nearest first. Straight down, all of the current zoom level; tilted, further
    /// tiles come from lower levels (a quadtree walk by distance to the camera).
    fn visible(&self) -> Vec<TileId> {
        let poly = self.footprint();
        if poly.len() < 3 {
            return Vec::new();
        }
        let top = (self.camera.zoom.floor().max(0.0) as u8).min(self.max_zoom);
        let (cx, cy, ch) = self.camera.position();
        let near = self.camera.distance() / self.camera.world_pixels();
        let mut out: Vec<(f64, TileId)> = Vec::new();
        let mut stack = vec![TileId::new(0, 0, 0)];
        while let Some(t) = stack.pop() {
            let n = (1u64 << t.z) as f64;
            let r = [t.x as f64 / n, t.y as f64 / n, (t.x + 1) as f64 / n, (t.y + 1) as f64 / n];
            if !overlaps(&poly, r) {
                continue;
            }
            let (dx, dy) = (cx.clamp(r[0], r[2]) - cx, cy.clamp(r[1], r[3]) - cy);
            let dist = (dx * dx + dy * dy + ch * ch).sqrt();
            // A tile up to 1.5 × the camera's distance away gets the full zoom level, then one level less for
            // every doubling of the distance.
            let wanted = self.camera.zoom - (dist / (near * 1.5)).max(1.0).log2();
            let level = (wanted.floor().max(0.0) as u8).min(top);
            if t.z >= level {
                out.push((dist, t));
            } else {
                for (i, j) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    stack.push(TileId::new(t.z + 1, t.x * 2 + i, t.y * 2 + j));
                }
            }
        }
        out.sort_by(|a, b| a.0.total_cmp(&b.0));
        out.truncate(MAX_TILES);
        out.into_iter().map(|(_, t)| t).collect()
    }

    /// Tiles to fetch now. Each is asked for once; answer with [`Map::tile_loaded`] or [`Map::tile_missing`].
    pub fn requests(&mut self) -> Vec<TileId> {
        let mut out = Vec::new();
        for id in self.visible() {
            if self.in_flight >= MAX_IN_FLIGHT {
                break;
            }
            let outside = self.outside(id);
            if let std::collections::hash_map::Entry::Vacant(e) = self.tiles.entry(id) {
                if outside {
                    e.insert(Slot::Empty);
                    continue;
                }
                e.insert(Slot::Requested);
                self.in_flight += 1;
                out.push(id);
            }
        }
        out
    }

    /// Whether tiles are still being fetched.
    pub fn loading(&self) -> bool {
        self.in_flight > 0
    }

    fn settle(&mut self, id: TileId) {
        if matches!(self.tiles.get(&id), Some(Slot::Requested)) {
            self.in_flight = self.in_flight.saturating_sub(1);
        }
    }

    /// A fetched tile. Bytes that are not a valid tile count as missing; the error says why.
    pub fn tile_loaded(&mut self, id: TileId, bytes: &[u8]) -> Result<(), format::Error> {
        self.settle(id);
        let bytes = match format::decompress(bytes) {
            Ok(bytes) => bytes,
            Err(e) => {
                self.tiles.insert(id, Slot::Empty);
                return Err(e);
            }
        };
        let view = match TileView::parse(&bytes) {
            Ok(view) => view,
            Err(e) => {
                self.tiles.insert(id, Slot::Empty);
                return Err(e);
            }
        };
        let tile = self.gpu.upload(&bytes, &view, self.frame);
        self.tiles.insert(id, Slot::Ready(Box::new(tile)));
        self.evict();
        self.dirty = true;
        Ok(())
    }

    /// A tile that does not exist (nothing there) or could not be fetched.
    pub fn tile_missing(&mut self, id: TileId) {
        self.settle(id);
        self.tiles.insert(id, Slot::Empty);
        self.dirty = true;
    }

    fn evict(&mut self) {
        if self.tiles.len() <= CACHE_TILES {
            return;
        }
        let mut old: Vec<(u64, TileId)> = self
            .tiles
            .iter()
            .filter_map(|(id, s)| match s {
                Slot::Ready(t) => Some((t.last_used, *id)),
                Slot::Empty => Some((0, *id)),
                Slot::Requested => None,
            })
            .filter(|(used, _)| *used + 2 < self.frame)
            .collect();
        old.sort();
        let excess = self.tiles.len() - CACHE_TILES;
        for (_, id) in old.into_iter().take(excess) {
            self.tiles.remove(&id);
        }
    }

    /// How far buildings have grown at the current zoom (0: not shown, 1: full height).
    fn building_factor(&self) -> f32 {
        ((self.camera.zoom - BUILDINGS_FROM) / (BUILDINGS_FULL - BUILDINGS_FROM)).clamp(0.0, 1.0) as f32
    }

    /// A tile drawn as itself (`id == part`) or a parent standing in for `part`.
    fn draw(&self, id: TileId, part: TileId) -> Draw {
        let e = EXTENT as f32;
        let k = (1u32 << (part.z - id.z)) as f32;
        let (x0, y0) = ((part.x as f32 / k - id.x as f32) * e, (part.y as f32 / k - id.y as f32) * e);
        let n = (1u64 << id.z) as f64;
        let px_per_unit = self.camera.world_pixels() / n / EXTENT as f64;
        let units = n * EXTENT as f64;
        let lat = std::f64::consts::FRAC_PI_2
            - 2.0 * (std::f64::consts::PI * (2.0 * (id.y as f64 + 0.5) / n - 1.0)).exp().atan();
        let (cx, cy, ch) = self.camera.position();
        let ground = self.camera.elevation * self.camera.pixels_per_metre() / self.camera.world_pixels();
        Draw {
            id,
            matrix: self.camera.tile_matrix(id),
            clip: [x0, y0, x0 + e / k, y0 + e / k],
            px_per_unit: px_per_unit as f32,
            buildings: self.building_factor(),
            footprints: self.footprints,
            units_per_metre: (units / (EARTH_CIRCUMFERENCE * lat.cos())) as f32,
            eye: [
                ((cx * n - id.x as f64) * EXTENT as f64) as f32,
                ((cy * n - id.y as f64) * EXTENT as f64) as f32,
                ((ch + ground) * units) as f32,
            ],
            light: self.camera.light_matrix(id, &self.light),
        }
    }

    /// Draws a frame into `target` (a view of a texture of the map's format and size).
    pub fn render(&mut self, target: &wgpu::TextureView) -> FrameStats {
        let started = now_ms();
        self.frame += 1;
        // The camera looks at the ground under the centre.
        let ground = self.terrain_at(self.camera.x, self.camera.y).unwrap_or(0.0);
        self.camera.elevation = ground * self.camera.exaggeration;
        self.light = self.camera.light_frame();
        let mut stats = FrameStats::default();
        let mut draws: Vec<Draw> = Vec::new();
        let mut fallbacks: Vec<Draw> = Vec::new();
        let mut label_tiles: Vec<TileId> = Vec::new();
        for id in self.visible() {
            match self.tiles.get(&id) {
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
                        if let Some(Slot::Ready(_)) = self.tiles.get(&p) {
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
        for d in &draws {
            if let Some(Slot::Ready(t)) = self.tiles.get_mut(&d.id) {
                t.last_used = self.frame;
                stats.triangles += (t.fill_count + t.line_count) as u64 / 3;
                if buildings {
                    stats.triangles += t.building_count as u64 / 3;
                    self.sources |= t.flags;
                }
                if self.camera.exaggeration > 0.0 {
                    self.sources |= t.flags & format::SOURCE_TERRAIN;
                }
            }
        }

        let text = self.place_labels(&label_tiles, &mut stats);
        let mut style = style::StyleTable::at(&self.theme, self.camera.zoom as f32, self.camera.pixel_ratio as f32);
        style.exaggeration = self.camera.exaggeration as f32;
        let tiles = &self.tiles;
        stats.draw_calls = self.gpu.render(
            target,
            &draws,
            |id| match tiles.get(&id) {
                Some(Slot::Ready(t)) => Some(&**t),
                _ => None,
            },
            &style,
            &mut self.atlas,
            &text,
        );
        self.dirty = false;
        stats.cpu_ms = now_ms() - started;
        stats.gpu_ms = self.gpu.gpu_ms();
        self.stats = stats;
        stats
    }

    /// Labels of the drawn tiles, most important first, none overlapping another; plus the marker.
    fn place_labels(&mut self, tiles: &[TileId], stats: &mut FrameStats) -> Vec<TextVertex> {
        let inputs: Vec<labels::TileLabels> = tiles
            .iter()
            .filter_map(|id| match self.tiles.get(id) {
                Some(Slot::Ready(t)) => Some((*id, t.labels.as_slice(), t.line_labels.as_slice(), t.terrain.as_ref())),
                _ => None,
            })
            .collect();
        let (out, count) = labels::place(
            &self.camera,
            &self.theme,
            &inputs,
            &mut self.atlas,
            self.marker,
            self.label_mask,
            MAX_LABELS,
        );
        stats.labels = count;
        out
    }
}
