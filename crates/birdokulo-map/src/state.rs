// SPDX-License-Identifier: MIT
//! The map without a GPU (`docs/map.md`, "Feature `gpu`"): the camera's state and its animations, which tiles the
//! screen needs, the cache of loaded tiles with its limits, and label placement with the labels' fading. [`Map`]
//! (feature `gpu`) owns a [`MapState`] and adds only what draws; a host that draws on its own keeps one of its own,
//! and a [`TileCache`] serves any host that keeps decoded tiles.
//!
//! [`Map`]: crate::Map

use std::collections::HashMap;

use birdokulo_map_format::{EXTENT, LabelView, LineLabelView, TerrainGrid, TileId, lon_lat_to_world, world_to_lon_lat};

use crate::labels::{self, HostBox, LABELS_ALL};
use crate::memory::{Limits, trim};
use crate::motion::Motion;
use crate::occlusion::{self, Roofs};
use crate::text::{Atlas, TextVertex};
use crate::{
    BUILDINGS_FROM, BUILDINGS_FULL, Camera, DEFAULT_LABEL_FADE_MS, DEFAULT_ZOOM_RANGE, MAX_IN_FLIGHT, MAX_LABELS,
    MAX_PITCH, Theme, ZOOM_LIMITS, now_ms, overlaps,
};

/// A loaded tile as a [`TileCache`] keeps it: the GPU map's uploaded tile, or a host's decoded one. The cache needs
/// its size and when it was last used; label placement and heights read its labels, terrain and roofs, where it has
/// them.
pub trait CachedTile {
    /// Bytes the tile holds (an estimate; [`Limits::cache_bytes`] counts them).
    fn bytes(&self) -> u64;
    /// The frame (or any other clock of the host's) that last used the tile; the least recently used go first.
    fn last_used(&self) -> u64;
    fn set_last_used(&mut self, frame: u64);
    /// The tile's point and line labels.
    fn labels(&self) -> (&[LabelView], &[LineLabelView]) {
        (&[], &[])
    }
    /// The tile's terrain grid.
    fn terrain(&self) -> Option<&TerrainGrid> {
        None
    }
    /// Heights of the tile's buildings, for labels they hide.
    fn roofs(&self) -> Option<&Roofs> {
        None
    }
}

/// A tile in the cache: asked for and not answered yet, known to be empty (or missing), or loaded.
pub enum Slot<T> {
    Requested,
    Empty,
    Ready(Box<T>),
}

impl<T> std::fmt::Debug for Slot<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Slot::Requested => "Requested",
            Slot::Empty => "Empty",
            Slot::Ready(_) => "Ready",
        })
    }
}

/// Tiles by id: those asked for, those known to be empty and those loaded; the least recently used go when the cache
/// holds more than its [`Limits`] allow.
pub struct TileCache<T> {
    pub(crate) slots: HashMap<TileId, Slot<T>>,
    /// Tiles asked for and not answered yet.
    pub(crate) in_flight: usize,
}

impl<T> Default for TileCache<T> {
    fn default() -> TileCache<T> {
        TileCache { slots: HashMap::new(), in_flight: 0 }
    }
}

impl<T> std::fmt::Debug for TileCache<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TileCache").field("tiles", &self.slots.len()).field("in_flight", &self.in_flight).finish()
    }
}

impl<T: CachedTile> TileCache<T> {
    pub fn get(&self, id: TileId) -> Option<&Slot<T>> {
        self.slots.get(&id)
    }

    pub fn get_mut(&mut self, id: TileId) -> Option<&mut Slot<T>> {
        self.slots.get_mut(&id)
    }

    /// The tile, if it is loaded.
    pub fn ready(&self, id: TileId) -> Option<&T> {
        match self.slots.get(&id) {
            Some(Slot::Ready(t)) => Some(t),
            _ => None,
        }
    }

    /// Tiles in the cache, of every kind.
    pub fn len(&self) -> usize {
        self.slots.len()
    }

    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    /// Tiles asked for and not answered yet.
    pub fn in_flight(&self) -> usize {
        self.in_flight
    }

    /// Marks a tile as asked for, unless the cache knows it already; returns whether it was new.
    pub fn request(&mut self, id: TileId) -> bool {
        if let std::collections::hash_map::Entry::Vacant(e) = self.slots.entry(id) {
            e.insert(Slot::Requested);
            self.in_flight += 1;
            true
        } else {
            false
        }
    }

    /// An answer to a request arrived (before the tile is stored).
    pub fn settle(&mut self, id: TileId) {
        if matches!(self.slots.get(&id), Some(Slot::Requested)) {
            self.in_flight = self.in_flight.saturating_sub(1);
        }
    }

    /// Stores a loaded tile.
    pub fn insert_ready(&mut self, id: TileId, tile: T) {
        self.slots.insert(id, Slot::Ready(Box::new(tile)));
    }

    /// Remembers that a tile is empty or missing.
    pub fn insert_empty(&mut self, id: TileId) {
        self.slots.insert(id, Slot::Empty);
    }

    /// Bytes of the loaded tiles.
    pub fn bytes(&self) -> u64 {
        self.slots.values().map(|s| if let Slot::Ready(t) = s { t.bytes() } else { 0 }).sum()
    }

    /// Drops the least recently used tiles – those known to be empty first – until the cache holds no more tiles and
    /// bytes than `limits` allow; tiles used in the last two frames before `frame` and tiles asked for stay.
    pub fn evict(&mut self, limits: &Limits, frame: u64) {
        let (count, budget) = (limits.cache_tiles, limits.cache_bytes);
        let mut bytes = if budget > 0 { self.bytes() } else { 0 };
        if self.slots.len() <= count && bytes <= budget {
            return;
        }
        let mut old: Vec<(u64, TileId)> = self
            .slots
            .iter()
            .filter_map(|(id, s)| match s {
                Slot::Ready(t) => Some((t.last_used(), *id)),
                Slot::Empty => Some((0, *id)),
                Slot::Requested => None,
            })
            .filter(|(used, _)| *used + 2 < frame)
            .collect();
        old.sort();
        let mut excess = self.slots.len().saturating_sub(count);
        for (_, id) in old {
            if excess == 0 && bytes <= budget {
                break;
            }
            if let Some(Slot::Ready(t)) = self.slots.remove(&id) {
                bytes = bytes.saturating_sub(t.bytes());
            }
            excess = excess.saturating_sub(1);
        }
    }

    /// Gives memory back ([`trim::UNUSED_TILES`]: loaded tiles not used in `frame`; [`trim::EVERYTHING`]: all but
    /// those asked for).
    pub fn trim(&mut self, level: u32, frame: u64) {
        if level == 0 {
            return;
        }
        self.slots.retain(|_, slot| match slot {
            Slot::Requested => true,
            Slot::Empty => level < trim::EVERYTHING,
            Slot::Ready(t) => level < trim::EVERYTHING && t.last_used() >= frame,
        });
    }

    /// Loaded, empty and requested tiles.
    pub fn counts(&self) -> (usize, usize, usize) {
        let mut c = (0, 0, 0);
        for slot in self.slots.values() {
            match slot {
                Slot::Ready(_) => c.0 += 1,
                Slot::Empty => c.1 += 1,
                Slot::Requested => c.2 += 1,
            }
        }
        c
    }
}

/// The map without what draws: camera, animations, tiles and labels. [`crate::Map`] keeps one; its methods of the
/// same names are documented there.
pub struct MapState<T> {
    pub(crate) camera: Camera,
    /// The highest zoom level the tiles have.
    pub(crate) max_zoom: u8,
    pub(crate) tiles: TileCache<T>,
    /// Frames begun ([`MapState::begin_frame`]): the clock of the tile cache.
    pub(crate) frame: u64,
    pub(crate) marker: Option<(f64, f64)>,
    /// Label layers shown (`LABELS_*` bits).
    pub(crate) label_mask: u32,
    /// Where the tiles have data, in world coordinates (`x0, y0, x1, y1`); no tile outside is fetched.
    pub(crate) bounds: Option<[f64; 4]>,
    pub(crate) dirty: bool,
    /// Counts every change of what a screen point shows ([`MapState::view_revision`]).
    pub(crate) revision: u64,
    /// 2D: buildings as flat footprints and the terrain flat, instead of bodies on true terrain (3D); the camera is
    /// free either way.
    pub(crate) footprints: bool,
    /// The terrain exaggeration for 3D (`camera.exaggeration` is 0 in 2D).
    pub(crate) terrain_3d: f64,
    /// The zoom levels the camera may take (`set_zoom_range`).
    pub(crate) zoom_range: (f64, f64),
    /// A flat map: footprints, flat terrain, pitch and bearing 0 and locked ([`MapState::set_2d`]).
    pub(crate) two_d: bool,
    /// A running flight or fling ([`MapState::ease_to`], [`MapState::fling`]).
    pub(crate) motion: Motion,
    /// Cache and drawing limits ([`MapState::set_limits`]).
    pub(crate) limits: Limits,
    /// Labels hidden behind buildings and hills are left out ([`MapState::set_label_occlusion`]); of the last frame:
    /// how many, and the milliseconds label placement took with the test.
    pub(crate) occlusion: bool,
    pub(crate) occlusion_stats: (u32, f64),
    /// Labels fading in and out across frames ([`MapState::set_label_fade`]).
    pub(crate) fades: labels::Fades,
}

impl<T> std::fmt::Debug for MapState<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MapState").field("camera", &self.camera).field("tiles", &self.tiles).finish()
    }
}

impl<T: CachedTile> MapState<T> {
    /// A map of `width` × `height` physical pixels over tiles up to `max_zoom`, looking at Germany.
    pub fn new(width: u32, height: u32, pixel_ratio: f64, max_zoom: u8) -> MapState<T> {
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
            pixel_aspect: 1.0,
            wrap: false,
        };
        MapState {
            camera,
            max_zoom,
            tiles: TileCache::default(),
            frame: 0,
            marker: None,
            label_mask: LABELS_ALL,
            bounds: None,
            dirty: true,
            revision: 0,
            footprints: false,
            terrain_3d: 1.0,
            zoom_range: DEFAULT_ZOOM_RANGE,
            two_d: false,
            motion: Motion::default(),
            limits: Limits::default(),
            occlusion: true,
            occlusion_stats: (0, 0.0),
            fades: labels::Fades::new(DEFAULT_LABEL_FADE_MS),
        }
    }

    /// Something changed that moves what is drawn where: a new frame is due and the view revision grows.
    pub(crate) fn moved(&mut self) {
        self.dirty = true;
        self.revision += 1;
    }

    pub fn view_revision(&self) -> u64 {
        self.revision
    }

    pub fn camera(&self) -> Camera {
        self.camera
    }

    pub fn needs_redraw(&self) -> bool {
        self.dirty || self.motion.active()
    }

    /// A frame was drawn: nothing is due until something changes.
    pub fn drawn(&mut self) {
        self.dirty = false;
    }

    pub fn tiles(&self) -> &TileCache<T> {
        &self.tiles
    }

    pub fn tiles_mut(&mut self) -> &mut TileCache<T> {
        &mut self.tiles
    }

    /// The frames begun, the clock of the tile cache.
    pub fn frame(&self) -> u64 {
        self.frame
    }

    pub fn resize(&mut self, width: u32, height: u32, pixel_ratio: f64) {
        self.camera.width = width.max(1);
        self.camera.height = height.max(1);
        self.camera.pixel_ratio = pixel_ratio;
        self.fades.reset();
        self.moved();
    }

    /// How much higher a physical pixel is than wide (1: square, as the GPU map's; a terminal's cell: about 2),
    /// within 0.1 to 10; screen coordinates count these pixels across and down. Returns the aspect taken.
    pub fn set_pixel_aspect(&mut self, aspect: f64) -> f64 {
        if aspect.is_finite() && aspect > 0.0 {
            self.camera.pixel_aspect = aspect.clamp(0.1, 10.0);
            self.fades.reset();
            self.moved();
        }
        self.camera.pixel_aspect
    }

    pub fn pixel_aspect(&self) -> f64 {
        self.camera.pixel_aspect
    }

    /// Whether the centre wraps around the world at 180° (east of it is west again) instead of stopping at the
    /// world's edge. Tiles are not repeated: the world's copies beyond its edge are not drawn (`visible` names tiles
    /// of the world only).
    pub fn set_wrap(&mut self, on: bool) {
        self.camera.wrap = on;
        self.camera.x = self.camera.settle_x(self.camera.x);
        self.moved();
    }

    pub fn wrap(&self) -> bool {
        self.camera.wrap
    }

    pub fn view(&self) -> (f64, f64, f64) {
        let (lon, lat) = world_to_lon_lat(self.camera.x, self.camera.y);
        (lon, lat, self.camera.zoom)
    }

    pub fn set_view(&mut self, lon: f64, lat: f64, zoom: f64) {
        self.motion.stop();
        self.fades.reset();
        let (x, y) = lon_lat_to_world(lon, lat);
        self.camera.x = x;
        self.camera.y = y;
        self.camera.zoom = zoom.clamp(self.zoom_range.0, self.zoom_range.1);
        self.moved();
    }

    pub fn set_zoom_range(&mut self, min: f64, max: f64) -> (f64, f64) {
        let (lo, hi) = ZOOM_LIMITS;
        let min = if min.is_finite() { min.clamp(lo, hi) } else { lo };
        let max = if max.is_finite() { max.clamp(lo, hi) } else { hi };
        self.zoom_range = (min.min(max), max.max(min));
        let zoom = self.camera.zoom.clamp(self.zoom_range.0, self.zoom_range.1);
        if zoom != self.camera.zoom {
            self.camera.zoom = zoom;
            self.moved();
        }
        self.zoom_range
    }

    pub fn zoom_range(&self) -> (f64, f64) {
        self.zoom_range
    }

    pub fn fit_bounds(&mut self, west: f64, south: f64, east: f64, north: f64, padding: f64) -> f64 {
        self.fades.reset();
        self.fit(west, south, east, north, padding)
    }

    /// [`MapState::fit_bounds`] without the jump for the labels (for [`MapState::fit_bounds_animated`]).
    pub(crate) fn fit(&mut self, west: f64, south: f64, east: f64, north: f64, padding: f64) -> f64 {
        self.motion.stop();
        let (west, east) = (west.min(east), west.max(east));
        let (south, north) = (south.min(north), south.max(north));
        let r = self.camera.pixel_ratio;
        let pad = if padding.is_finite() { padding.max(0.0) * r } else { 0.0 };
        let (w, h) = (self.camera.width as f64, self.camera.height as f64);
        let pad = pad.min(w / 2.0 - 1.0).min(h / 2.0 - 1.0).max(0.0);
        let corners = [
            lon_lat_to_world(west, north),
            lon_lat_to_world(east, north),
            lon_lat_to_world(east, south),
            lon_lat_to_world(west, south),
        ];
        let (x0, y0) = lon_lat_to_world(west, north);
        let (x1, y1) = lon_lat_to_world(east, south);
        let mut cam = self.camera;
        (cam.x, cam.y) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
        // The box's extent on the screen (physical pixels), or none if a corner is behind the camera.
        let extent = |cam: &Camera| -> Option<[f64; 4]> {
            let mut e = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
            for (x, y) in corners {
                let (sx, sy) = cam.to_screen(x, y)?;
                e = [e[0].min(sx), e[1].min(sy), e[2].max(sx), e[3].max(sy)];
            }
            Some(e)
        };
        let fits = |e: [f64; 4]| e[2] - e[0] <= w - 2.0 * pad && e[3] - e[1] <= h - 2.0 * pad;
        // Zoom by bisection (a tilted projection is not linear in the zoom), then move the centre so the box's
        // extent sits in the middle of the screen; twice, since moving changes the perspective a little.
        for _ in 0..3 {
            let (mut lo, mut hi) = self.zoom_range;
            cam.zoom = hi;
            if extent(&cam).is_some_and(fits) {
                lo = hi;
            }
            for _ in 0..40 {
                if lo == hi {
                    break;
                }
                cam.zoom = (lo + hi) / 2.0;
                if extent(&cam).is_some_and(fits) { lo = cam.zoom } else { hi = cam.zoom }
            }
            cam.zoom = lo;
            if let Some(e) = extent(&cam)
                && let Some((mx, my)) = cam.to_world((e[0] + e[2]) / 2.0, (e[1] + e[3]) / 2.0)
            {
                (cam.x, cam.y) = (cam.settle_x(cam.x + mx - cam.x), (cam.y + my - cam.y).clamp(0.0, 1.0));
            }
        }
        self.camera.x = cam.x;
        self.camera.y = cam.y;
        self.camera.zoom = cam.zoom;
        self.moved();
        cam.zoom
    }

    pub fn pan(&mut self, dx: f64, dy: f64) {
        self.motion.stop();
        let r = self.camera.pixel_ratio;
        let (cx, cy) = (self.camera.width as f64 / 2.0, self.camera.height as f64 / 2.0);
        if let (Some(a), Some(b)) = (self.camera.to_world(cx, cy), self.camera.to_world(cx - dx * r, cy - dy * r)) {
            self.camera.x = self.camera.settle_x(self.camera.x + b.0 - a.0);
            self.camera.y = (self.camera.y + b.1 - a.1).clamp(0.0, 1.0);
        }
        self.moved();
    }

    pub fn zoom_around(&mut self, delta: f64, x: f64, y: f64) {
        self.motion.stop();
        let r = self.camera.pixel_ratio;
        let before = self.camera.to_world(x * r, y * r);
        self.camera.zoom = (self.camera.zoom + delta).clamp(self.zoom_range.0, self.zoom_range.1);
        if let (Some(before), Some(after)) = (before, self.camera.to_world(x * r, y * r)) {
            self.camera.x = self.camera.settle_x(self.camera.x + before.0 - after.0);
            self.camera.y = (self.camera.y + before.1 - after.1).clamp(0.0, 1.0);
        }
        self.moved();
    }

    pub fn orientation(&self) -> (f64, f64) {
        (self.camera.pitch, self.camera.bearing)
    }

    pub fn set_orientation(&mut self, pitch: f64, bearing: f64) {
        self.motion.stop();
        if self.two_d {
            return;
        }
        self.camera.pitch = pitch.clamp(0.0, MAX_PITCH);
        self.camera.bearing = bearing.rem_euclid(360.0);
        self.moved();
    }

    pub fn set_2d(&mut self, on: bool) {
        self.two_d = false;
        if on {
            self.set_orientation(0.0, 0.0);
        }
        self.set_footprints(on);
        self.two_d = on;
        self.fades.reset();
        self.moved();
    }

    pub fn is_2d(&self) -> bool {
        self.two_d
    }

    pub fn project(&self, lon_lat: &[f64]) -> Vec<f64> {
        let r = self.camera.pixel_ratio;
        lon_lat
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|p| {
                let (x, y) = lon_lat_to_world(p[0], p[1]);
                let ground = match self.terrain_at(x, y) {
                    Some(m) => m * self.camera.exaggeration,
                    None => self.camera.elevation,
                };
                match self.camera.to_screen_at(x, y, ground) {
                    Some((sx, sy)) => [sx / r, sy / r],
                    None => [f64::NAN; 2],
                }
            })
            .collect()
    }

    pub fn unproject(&self, xy: &[f64]) -> Vec<f64> {
        let r = self.camera.pixel_ratio;
        xy.as_chunks::<2>()
            .0
            .iter()
            .flat_map(|p| match self.camera.to_world(p[0] * r, p[1] * r) {
                Some((x, y)) => {
                    let (lon, lat) = world_to_lon_lat(x, y);
                    [lon, lat]
                }
                None => [f64::NAN; 2],
            })
            .collect()
    }

    pub fn rotate_tilt(&mut self, bearing: f64, pitch: f64) {
        self.set_orientation(self.camera.pitch + pitch, self.camera.bearing + bearing);
    }

    pub fn set_marker(&mut self, at: Option<(f64, f64)>) {
        self.marker = at.map(|(lon, lat)| lon_lat_to_world(lon, lat));
        self.dirty = true;
    }

    pub fn set_footprints(&mut self, on: bool) {
        let on = on || self.two_d;
        self.footprints = on;
        self.camera.exaggeration = if on { 0.0 } else { self.terrain_3d };
        self.moved();
    }

    pub fn footprints(&self) -> bool {
        self.footprints
    }

    pub fn set_terrain(&mut self, exaggeration: f64) {
        self.terrain_3d = if exaggeration.is_finite() { exaggeration.clamp(0.0, 10.0) } else { 1.0 };
        self.camera.exaggeration = if self.footprints { 0.0 } else { self.terrain_3d };
        self.moved();
    }

    pub fn terrain(&self) -> f64 {
        self.terrain_3d
    }

    pub fn ground_height(&self, lon: f64, lat: f64) -> Option<f64> {
        let (x, y) = lon_lat_to_world(lon, lat);
        self.terrain_at(x, y)
    }

    /// Height of the terrain at a world point (metres), from the loaded tile of the highest level that has terrain.
    pub(crate) fn terrain_at(&self, x: f64, y: f64) -> Option<f64> {
        for z in (0..=self.max_zoom).rev() {
            let n = (1u64 << z) as f64;
            let id = TileId::new(z, (x * n).floor() as u32, (y * n).floor() as u32);
            if let Some(g) = self.tiles.ready(id).and_then(|t| t.terrain()) {
                let e = EXTENT as f64;
                return Some(g.at((x * n - id.x as f64) * e, (y * n - id.y as f64) * e));
            }
        }
        None
    }

    pub fn set_label_mask(&mut self, mask: u32) {
        self.label_mask = mask & LABELS_ALL;
        self.dirty = true;
    }

    pub fn label_mask(&self) -> u32 {
        self.label_mask
    }

    pub fn set_bounds(&mut self, west: f64, south: f64, east: f64, north: f64) {
        let (x0, y0) = lon_lat_to_world(west, north);
        let (x1, y1) = lon_lat_to_world(east, south);
        self.bounds = Some([x0, y0, x1, y1]);
    }

    pub(crate) fn outside(&self, id: TileId) -> bool {
        let Some([x0, y0, x1, y1]) = self.bounds else { return false };
        let n = (1u64 << id.z) as f64;
        let (tx0, ty0, tx1, ty1) = (id.x as f64 / n, id.y as f64 / n, (id.x + 1) as f64 / n, (id.y + 1) as f64 / n);
        tx1 < x0 || tx0 > x1 || ty1 < y0 || ty0 > y1
    }

    /// The ground the screen shows (world coordinates), a convex quadrilateral.
    pub(crate) fn footprint(&self) -> Vec<(f64, f64)> {
        let (w, h) = (self.camera.width as f64, self.camera.height as f64);
        // Where the top of the screen is near the horizon, a little below it.
        let top = (0..=20)
            .map(|i| h * i as f64 / 20.0)
            .find(|y| self.camera.to_world(0.0, *y).is_some() && self.camera.to_world(w, *y).is_some())
            .unwrap_or(0.0);
        [(0.0, top), (w, top), (w, h), (0.0, h)].iter().filter_map(|(x, y)| self.camera.to_world(*x, *y)).collect()
    }

    /// Tiles covering the screen, nearest first. Straight down, all of the current zoom level; tilted, further
    /// tiles come from lower levels (a quadtree walk by distance to the camera). At most [`Limits::max_tiles`].
    pub fn visible(&self) -> Vec<TileId> {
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
        out.truncate(self.limits.max_tiles);
        out.into_iter().map(|(_, t)| t).collect()
    }

    /// Tiles to fetch now, at most a few at a time; each is asked for once (tiles outside the bounds count as
    /// empty). Answer by storing them in [`MapState::tiles_mut`] after [`TileCache::settle`].
    pub fn requests(&mut self) -> Vec<TileId> {
        let mut out = Vec::new();
        for id in self.visible() {
            if self.tiles.in_flight >= MAX_IN_FLIGHT {
                break;
            }
            if self.tiles.slots.contains_key(&id) {
                continue;
            }
            if self.outside(id) {
                self.tiles.insert_empty(id);
                continue;
            }
            self.tiles.request(id);
            out.push(id);
        }
        out
    }

    /// Drops tiles the limits do not allow ([`TileCache::evict`]).
    pub fn evict(&mut self) {
        self.tiles.evict(&self.limits, self.frame);
    }

    pub fn set_limits(&mut self, limits: Limits) -> Limits {
        self.limits = Limits {
            cache_tiles: limits.cache_tiles.max(16),
            cache_bytes: limits.cache_bytes,
            max_tiles: limits.max_tiles.clamp(16, 1024),
        };
        self.dirty = true;
        self.evict();
        self.limits
    }

    pub fn limits(&self) -> Limits {
        self.limits
    }

    /// Starts a frame: the cache's clock goes on, and the camera looks at the ground under the centre (the view
    /// revision grows when its height changed).
    pub fn begin_frame(&mut self) {
        self.frame += 1;
        let ground = self.terrain_at(self.camera.x, self.camera.y).unwrap_or(0.0);
        let elevation = ground * self.camera.exaggeration;
        if elevation != self.camera.elevation {
            self.camera.elevation = elevation;
            self.revision += 1;
        }
    }

    /// How far buildings have grown at the current zoom (0: not shown, 1: full height).
    pub fn building_factor(&self) -> f32 {
        ((self.camera.zoom - BUILDINGS_FROM) / (BUILDINGS_FULL - BUILDINGS_FROM)).clamp(0.0, 1.0) as f32
    }

    /// Labels of `tiles` (loaded ones; most important first, none overlapping another) and the marker, in `theme`'s
    /// looks with the glyphs of `atlas`, faded in and out across frames; boxes of the host's own labels in `host`
    /// get their places. Labels hidden behind buildings or hills are left out ([`MapState::set_label_occlusion`]).
    /// Returns the quads and how many labels were placed.
    pub fn place_labels(
        &mut self,
        tiles: &[TileId],
        theme: &Theme,
        atlas: &mut Atlas,
        host: &mut [HostBox],
    ) -> (Vec<TextVertex>, u32) {
        let inputs: Vec<labels::TileLabels> = tiles
            .iter()
            .filter_map(|id| {
                let t = self.tiles.ready(*id)?;
                let (points, lines) = t.labels();
                Some((*id, points, lines, t.terrain()))
            })
            .collect();
        let started = now_ms();
        let buildings = if self.footprints { 0.0 } else { self.building_factor() as f64 };
        let surface = (self.occlusion && self.camera.pitch > 1.0).then(|| {
            occlusion::Surface::new(
                tiles.iter().filter_map(|id| self.tiles.ready(*id).map(|t| (*id, t.terrain(), t.roofs()))),
                self.camera.exaggeration,
                buildings,
            )
        });
        let (mut out, count, hidden, placed) = labels::place(
            &self.camera,
            theme,
            &inputs,
            atlas,
            self.marker,
            self.label_mask,
            MAX_LABELS,
            host,
            surface.as_ref(),
        );
        let dt = self.motion.take_fade_ms();
        let fading = self.fades.apply(&self.camera, placed, &mut out, dt);
        self.motion.set_fading(fading);
        self.occlusion_stats = (hidden, now_ms() - started);
        (out, count)
    }

    /// Labels of `tiles` (loaded ones) placed on a grid of character cells – the camera's physical pixels, its
    /// `pixel_aspect` the cells' height over their width – for a host that writes names as text (the terminal):
    /// the label layers of [`MapState::set_label_mask`], the same order as [`MapState::place_labels`], whole cells,
    /// no fading ([`crate::cell_labels`]). `width` says how many cells a text takes; names keep clear of the marker
    /// and of `keep_clear` (world points).
    pub fn place_cell_labels(
        &self,
        tiles: &[TileId],
        theme: &Theme,
        width: &dyn Fn(&str) -> usize,
        keep_clear: &[(f64, f64)],
    ) -> Vec<crate::CellLabel> {
        let inputs: Vec<labels::TileLabels> = tiles
            .iter()
            .filter_map(|id| {
                let t = self.tiles.ready(*id)?;
                let (points, lines) = t.labels();
                Some((*id, points, lines, t.terrain()))
            })
            .collect();
        let mut clear = keep_clear.to_vec();
        clear.extend(self.marker);
        let options = crate::CellOptions { mask: self.label_mask, width, keep_clear: &clear };
        crate::cell_labels::place(&self.camera, theme, &inputs, options)
    }

    /// Keeps the quads a frame drew, for the labels that fade out in the next frames.
    pub fn keep_labels(&mut self, text: Vec<TextVertex>) {
        self.fades.last = text;
    }

    pub fn set_label_fade(&mut self, ms: f64) {
        self.fades.duration_ms = if ms.is_finite() { ms.clamp(0.0, 10_000.0) } else { 0.0 };
        self.fades.reset();
        self.dirty = true;
    }

    pub fn label_fade(&self) -> f64 {
        self.fades.duration_ms
    }

    pub fn set_label_occlusion(&mut self, on: bool) {
        self.occlusion = on;
        self.dirty = true;
    }

    pub fn label_occlusion(&self) -> bool {
        self.occlusion
    }

    pub fn occlusion_stats(&self) -> (u32, f64) {
        self.occlusion_stats
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tile of a host that keeps nothing but its size.
    struct Plain(u64, u64);

    impl CachedTile for Plain {
        fn bytes(&self) -> u64 {
            self.0
        }
        fn last_used(&self) -> u64 {
            self.1
        }
        fn set_last_used(&mut self, frame: u64) {
            self.1 = frame;
        }
    }

    #[test]
    fn the_cache_drops_the_least_recently_used() {
        let mut c: TileCache<Plain> = TileCache::default();
        let id = |x| TileId::new(5, x, 0);
        assert!(c.request(id(0)) && !c.request(id(0)));
        assert_eq!(c.in_flight(), 1);
        c.settle(id(0));
        c.insert_ready(id(0), Plain(100, 1));
        c.insert_ready(id(1), Plain(100, 5));
        c.insert_ready(id(2), Plain(100, 9));
        c.insert_empty(id(3));
        assert_eq!((c.in_flight(), c.bytes(), c.counts()), (0, 300, (3, 1, 0)));
        // Over 150 bytes: the empty tile and the oldest go; the tile of the last two frames stays whatever it costs.
        c.evict(&Limits { cache_tiles: 100, cache_bytes: 150, max_tiles: 16 }, 10);
        assert!(c.get(id(3)).is_none() && c.ready(id(0)).is_none() && c.ready(id(1)).is_none());
        assert!(c.ready(id(2)).is_some());
        c.trim(trim::UNUSED_TILES, 10);
        assert!(c.is_empty());
    }

    #[test]
    fn the_camera_moves_without_a_gpu() {
        let mut s: MapState<Plain> = MapState::new(800, 600, 2.0, 14);
        s.set_view(13.4, 52.5, 12.0);
        let (lon, lat, zoom) = s.view();
        assert!((lon - 13.4).abs() < 1e-9 && (lat - 52.5).abs() < 1e-9 && zoom == 12.0);
        let before = s.unproject(&[100.0, 100.0]);
        s.zoom_around(1.0, 100.0, 100.0);
        let after = s.unproject(&[100.0, 100.0]);
        assert!((before[0] - after[0]).abs() < 1e-9 && (before[1] - after[1]).abs() < 1e-9);
        let wanted = s.requests();
        assert!(!wanted.is_empty() && wanted.iter().all(|t| t.z == 13));
        assert_eq!(s.tiles().in_flight(), wanted.len());
        s.set_2d(true);
        s.set_orientation(40.0, 10.0);
        assert_eq!(s.orientation(), (0.0, 0.0));
        let mut atlas = Atlas::new(2.0);
        let (text, count) = s.place_labels(&wanted, &Theme::default(), &mut atlas, &mut []);
        assert!(text.is_empty() && count == 0);
    }

    /// Cells twice as high as wide: a square on the ground is twice as many pixels across as down, and points go
    /// there and back.
    #[test]
    fn pixels_higher_than_wide() {
        let mut s: MapState<Plain> = MapState::new(120, 40, 1.0 / 8.0, 14);
        assert_eq!(s.set_pixel_aspect(2.0), 2.0);
        assert_eq!(s.set_pixel_aspect(f64::NAN), 2.0);
        s.set_2d(true);
        s.set_view(11.33, 50.98, 12.0);
        let (x, y) = lon_lat_to_world(11.33, 50.98);
        let d = 1e-4;
        let c = s.camera();
        let (o, e, south) =
            (c.to_screen(x, y).unwrap(), c.to_screen(x + d, y).unwrap(), c.to_screen(x, y + d).unwrap());
        assert!((o.0 - 60.0).abs() < 1e-9 && (o.1 - 20.0).abs() < 1e-9, "{o:?}");
        assert!(((e.0 - o.0) - 2.0 * (south.1 - o.1)).abs() < 1e-9, "{e:?} {south:?}");
        // A cell is 8 logical pixels across: zoom 12 has 256 · 2^12 / 8 cells around the world.
        assert!(((e.0 - o.0) - d * 256.0 * 4096.0 / 8.0).abs() < 1e-6);
        let back = s.unproject(&s.project(&[11.4, 51.0]));
        assert!((back[0] - 11.4).abs() < 1e-9 && (back[1] - 51.0).abs() < 1e-9, "{back:?}");
    }

    /// With the wrap, the centre goes on round the world at 180° – by panning and the shorter way of a flight –;
    /// without it, it stops at the edge.
    #[test]
    fn the_world_wraps_around() {
        let mut s: MapState<Plain> = MapState::new(800, 600, 1.0, 14);
        s.set_view(179.9, 0.0, 10.0);
        s.pan(-2000.0, 0.0);
        assert_eq!(s.view().0, 180.0);
        s.set_wrap(true);
        s.set_view(179.9, 0.0, 10.0);
        s.pan(-2000.0, 0.0);
        let lon = s.view().0;
        assert!((lon + 177.35).abs() < 0.01, "2.75° on, past 180°: {lon}");
        s.set_view(179.0, 0.0, 10.0);
        s.ease_to(crate::CameraTarget { lon: -179.0, lat: 0.0, zoom: 10.0, pitch: 0.0, bearing: 0.0 }, 200.0);
        while s.tick(16.0) {
            assert!(s.view().0.abs() >= 179.0 - 1e-9, "{:?}", s.view());
        }
        assert!((s.view().0 + 179.0).abs() < 1e-9);
    }
}
