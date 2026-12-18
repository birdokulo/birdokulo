// SPDX-License-Identifier: MIT
//! Label placement: place names, stations, points of interest with their symbols, house numbers, names of areas,
//! and street and river names along their lines – most important first, none overlapping another (a grid of
//! occupied boxes on the screen), each kind from its own zoom level (`docs/map.md`, "Labels").
//!
//! Names along lines are laid out glyph by glyph on the projected line, turned to its direction, kept upright, and
//! left out where the line bends too sharply. They repeat along long lines at anchors fixed in tile units (so they
//! do not wander while panning), and a tile places only the anchors inside its own square.
//!
//! Labels fade in and out (since 0.2.6, [`Fades`]): placement starts afresh every frame, but each placed label has a
//! key (class, name, place in the world), and its opacity follows it from frame to frame.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};

use birdokulo_map_format::{Class, EXTENT, Icon, LabelView, LineLabelView, TerrainGrid, TileId};

use crate::style::{self, LabelLook};
use crate::text::{self, Atlas, IconPart, TextVertex};
use crate::{Camera, Theme};

/// Label layers ([`crate::Map::set_label_mask`]): names of places (states to hamlets).
pub const LABELS_PLACES: u32 = 1;
/// Street names along their roads.
pub const LABELS_ROADS: u32 = 2;
/// Names of rivers, canals, streams and lakes.
pub const LABELS_WATER: u32 = 4;
/// Stations, points of interest (stops among them), names of parks, squares and pedestrian areas.
pub const LABELS_POIS: u32 = 8;
/// House numbers.
pub const LABELS_HOUSE_NUMBERS: u32 = 16;
/// Railway stations and halts (subway and light rail too) alone, without the other points of interest: a station is
/// shown where this bit or [`LABELS_POIS`] is set, so masks without it work as before (since 0.3.1).
pub const LABELS_STATIONS: u32 = 32;
/// Every layer.
pub const LABELS_ALL: u32 = 63;

/// The layers a label class belongs to (bits of the mask); it is shown where any of them is set.
pub fn layer(class: Class) -> u32 {
    match class {
        Class::RoadName => LABELS_ROADS,
        Class::WaterName | Class::WaterwayName => LABELS_WATER,
        Class::Station => LABELS_POIS | LABELS_STATIONS,
        Class::Poi | Class::AreaName => LABELS_POIS,
        Class::HouseNumber => LABELS_HOUSE_NUMBERS,
        _ => LABELS_PLACES,
    }
}

/// Logical pixels between repeated names on a line (at the integer zoom level).
const LINE_SPACING: f64 = 320.0;
/// Largest turn between neighbouring glyphs of a name along a line (radians), and in all.
const MAX_BEND: f32 = 0.55;
const MAX_TOTAL_BEND: f32 = 1.3;
/// The same name of the same class is not repeated closer than this (logical pixels): along lines, and for points.
const LINE_REPEAT: f32 = 180.0;
const POINT_REPEAT: f32 = 80.0;

/// Occupied boxes on the screen, indexed by a grid of cells.
struct Grid {
    cell: f32,
    cols: usize,
    rows: usize,
    cells: Vec<Vec<u32>>,
    boxes: Vec<[f32; 4]>,
}

impl Grid {
    fn new(width: f32, height: f32, cell: f32) -> Grid {
        let (cols, rows) = ((width / cell).ceil().max(1.0) as usize, (height / cell).ceil().max(1.0) as usize);
        Grid { cell, cols, rows, cells: vec![Vec::new(); cols * rows], boxes: Vec::new() }
    }

    fn span(&self, b: &[f32; 4]) -> (usize, usize, usize, usize) {
        let c = |v: f32, n: usize| ((v / self.cell).floor().max(0.0) as usize).min(n - 1);
        (c(b[0], self.cols), c(b[1], self.rows), c(b[2], self.cols), c(b[3], self.rows))
    }

    fn hits(&self, b: &[f32; 4], pad: f32) -> bool {
        let b = [b[0] - pad, b[1] - pad, b[2] + pad, b[3] + pad];
        let (x0, y0, x1, y1) = self.span(&b);
        for y in y0..=y1 {
            for x in x0..=x1 {
                for i in &self.cells[y * self.cols + x] {
                    let p = &self.boxes[*i as usize];
                    if b[0] < p[2] && b[2] > p[0] && b[1] < p[3] && b[3] > p[1] {
                        return true;
                    }
                }
            }
        }
        false
    }

    fn insert(&mut self, b: [f32; 4]) {
        let i = self.boxes.len() as u32;
        let (x0, y0, x1, y1) = self.span(&b);
        for y in y0..=y1 {
            for x in x0..=x1 {
                self.cells[y * self.cols + x].push(i);
            }
        }
        self.boxes.push(b);
    }
}

/// What a frame's labels come from: per drawn tile, its point and line labels and its terrain.
pub type TileLabels<'a> = (TileId, &'a [LabelView], &'a [LineLabelView], Option<&'a TerrainGrid>);

enum Candidate<'a> {
    /// A label, where it is on the screen and in the world (with its height, exaggerated metres).
    Point(&'a LabelView, f32, f32, (f64, f64, f64)),
    Line(TileId, &'a LineLabelView, Option<&'a TerrainGrid>),
}

/// The height (metres, exaggerated) of a point of a tile on its terrain.
/// How far a label's glyphs lean (0 upright).
fn slant(look: LabelLook) -> f32 {
    if look.italic { text::SLANT } else { 0.0 }
}

fn height(camera: &Camera, terrain: Option<&TerrainGrid>, x: f64, y: f64) -> f64 {
    terrain.map_or(0.0, |t| t.at(x, y) * camera.exaggeration)
}

struct Placer<'a> {
    camera: &'a Camera,
    theme: &'a Theme,
    atlas: &'a mut Atlas,
    grid: Grid,
    out: Vec<TextVertex>,
    /// Centres of placed names, by class and name.
    seen: HashMap<(Class, &'a str), Vec<(f32, f32)>>,
    ratio: f32,
    pad: f32,
    /// What may hide labels from the camera (buildings, hills); none: nothing hides them.
    surface: Option<&'a crate::occlusion::Surface<'a>>,
    /// Labels left out because something hides them.
    hidden: u32,
    /// The labels placed, for fading.
    placed: Vec<Placed>,
}

/// A label placed in a frame: its key, its quads in the frame's output, and its anchor in the world (and where that
/// was on the screen) – so that it can fade out where it was when it is no longer placed.
#[derive(Clone, Debug)]
pub struct Placed {
    key: u64,
    range: std::ops::Range<usize>,
    world: (f64, f64, f64),
    at: (f32, f32),
}

impl Placed {
    /// A label of another source (the host's layers): its key, its quads in that source's output, its anchor in the
    /// world (exaggerated metres) and where that is on the screen.
    pub fn new(key: u64, range: std::ops::Range<usize>, world: (f64, f64, f64), at: (f32, f32)) -> Placed {
        Placed { key, range, world, at }
    }
}

/// The marker's key among the labels (it fades in and out as they do).
const MARKER_KEY: u64 = 0x6d61_726b_6572;

/// A label's key: its class, its name and its place in the world (to about 2 m; the same label from tiles of
/// different levels gets the same key).
fn key(class: Class, name: &str, (x, y): (f64, f64)) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    std::mem::discriminant(&class).hash(&mut h);
    name.hash(&mut h);
    ((x * (1u64 << 24) as f64).round() as i64).hash(&mut h);
    ((y * (1u64 << 24) as f64).round() as i64).hash(&mut h);
    h.finish()
}

/// Opacity of a label across frames.
#[derive(Clone, Debug)]
struct Fade {
    alpha: f32,
    /// Its quads in the last frame's output, and its anchor.
    range: std::ops::Range<usize>,
    world: (f64, f64, f64),
    at: (f32, f32),
    placed: bool,
}

/// Fading labels in and out ([`crate::Map::set_label_fade`]): the state of each label of the last frames, and the
/// last frame's output, from which labels that are no longer placed are drawn while they fade out (moved with
/// their anchor, not laid out again).
#[derive(Debug, Default)]
pub struct Fades {
    /// Milliseconds a label takes to fade in or out (0: none).
    pub duration_ms: f64,
    states: HashMap<u64, Fade>,
    /// The last frame's labels.
    pub last: Vec<TextVertex>,
    /// The next frame shows its labels at once (the first frame, and after a jump: `set_view`, a resize, a theme).
    fresh: bool,
    /// The last [`Fades::apply`]: the milliseconds it faded by and whether it showed labels at once – other sources
    /// of labels (the host's layers) fade by the same step.
    pub step: (f64, bool),
    /// Labels of other sources are fading: the map counts as animating while they do.
    pub others_fading: bool,
}

/// Scales the opacity of quads (text and halo) by `k`.
fn fade_quads(quads: &mut [TextVertex], k: f32) {
    for v in quads {
        v.color[3] = (v.color[3] as f32 * k).round().clamp(0.0, 255.0) as u8;
        v.halo[3] = (v.halo[3] as f32 * k).round().clamp(0.0, 255.0) as u8;
    }
}

impl Fades {
    pub fn new(duration_ms: f64) -> Fades {
        Fades { duration_ms, fresh: true, ..Default::default() }
    }

    /// The next frame shows its labels at once, without fading.
    pub fn reset(&mut self) {
        self.fresh = true;
    }

    /// Fades this frame's labels: the placed ones in (from where they were), the others out – drawn from the last
    /// frame's quads, moved with their anchor – after `dt_ms` milliseconds. Returns whether any label is still
    /// fading (the host keeps drawing frames).
    pub fn apply(&mut self, camera: &Camera, placed: Vec<Placed>, out: &mut Vec<TextVertex>, dt_ms: f64) -> bool {
        self.step = (dt_ms, self.fresh);
        if self.duration_ms <= 0.0 {
            self.states.clear();
            self.fresh = false;
            return false;
        }
        let step = (dt_ms.max(0.0) / self.duration_ms) as f32;
        if self.fresh {
            self.states.clear();
        }
        for f in self.states.values_mut() {
            f.placed = false;
        }
        let mut fading = false;
        for p in placed {
            let alpha = match self.states.get(&p.key) {
                _ if self.fresh => 1.0,
                Some(f) => (f.alpha + step).min(1.0),
                None => step.min(1.0),
            };
            if alpha < 1.0 {
                fade_quads(&mut out[p.range.clone()], alpha);
                fading = true;
            }
            self.states.insert(p.key, Fade { alpha, range: p.range, world: p.world, at: p.at, placed: true });
        }
        let last = std::mem::take(&mut self.last);
        self.states.retain(|_, f| {
            if f.placed {
                return true;
            }
            let before = f.alpha;
            f.alpha -= step;
            let Some(range) = last.get(f.range.clone()) else { return false };
            let Some((x, y)) = camera.to_screen_at(f.world.0, f.world.1, f.world.2) else { return false };
            if f.alpha <= 0.0 || before <= 0.0 {
                return false;
            }
            let (dx, dy) = (x as f32 - f.at.0, y as f32 - f.at.1);
            let start = out.len();
            out.extend(range.iter().map(|v| TextVertex { pos: [v.pos[0] + dx, v.pos[1] + dy], ..*v }));
            fade_quads(&mut out[start..], f.alpha / before);
            (f.range, f.at) = (start..out.len(), (x as f32, y as f32));
            fading = true;
            true
        });
        self.fresh = false;
        fading || self.others_fading
    }
}

/// A label of the host's layers ([`crate::layers`]): two places to try (right of its point, then left), whether
/// it is placed before the map's labels (`over`: they make room) or after them; `placed` says which place it got.
#[derive(Clone, Debug)]
pub struct HostBox {
    pub over: bool,
    pub options: [[f32; 4]; 2],
    pub placed: Option<usize>,
    /// Its point in the world, where hills and buildings may hide it (as the map's labels: left out then).
    pub world: Option<(f64, f64)>,
}

/// Places the labels of the drawn tiles and the marker in the theme's looks; returns the quads, the number of
/// labels, and how many were left out because buildings or hills hide them from the camera.
#[allow(clippy::too_many_arguments)]
pub fn place(
    camera: &Camera,
    theme: &Theme,
    tiles: &[TileLabels<'_>],
    atlas: &mut Atlas,
    marker: Option<(f64, f64)>,
    mask: u32,
    max_labels: usize,
    host: &mut [HostBox],
    surface: Option<&crate::occlusion::Surface<'_>>,
) -> (Vec<TextVertex>, u32, u32, Vec<Placed>) {
    let r = camera.pixel_ratio as f32;
    let (w, h) = (camera.width as f32, camera.height as f32);
    let zoom10 = (camera.zoom * 10.0 + 1e-6) as u32;
    let shown = |class: Class, min_zoom: u8| {
        mask & layer(class) != 0 && zoom10 >= min_zoom as u32 && theme.label(class, camera.zoom as f32).is_some()
    };
    let mut candidates: Vec<((u8, std::cmp::Reverse<u32>), Candidate)> = Vec::new();
    for (id, labels, lines, terrain) in tiles {
        let n = (1u64 << id.z) as f64;
        for l in labels.iter().filter(|l| shown(l.class, l.min_zoom)) {
            let (wx, wy) =
                ((id.x as f64 + l.x as f64 / EXTENT as f64) / n, (id.y as f64 + l.y as f64 / EXTENT as f64) / n);
            let metres = height(camera, *terrain, l.x as f64, l.y as f64);
            let Some((x, y)) = camera.to_screen_at(wx, wy, metres) else { continue };
            let (x, y) = (x as f32, y as f32);
            if x > -200.0 && y > -50.0 && x < w + 200.0 && y < h + 50.0 {
                let key = (style::label_priority(l.class), std::cmp::Reverse(l.population));
                candidates.push((key, Candidate::Point(l, x, y, (wx, wy, metres))));
            }
        }
        for l in lines.iter().filter(|l| shown(l.class, l.min_zoom)) {
            let key = (style::label_priority(l.class), std::cmp::Reverse(l.rank as u32));
            candidates.push((key, Candidate::Line(*id, l, *terrain)));
        }
    }
    // Stable: within a key, the tiles' own order (most important first) holds.
    candidates.sort_by_key(|(key, _)| *key);
    let mut p = Placer {
        camera,
        theme,
        atlas,
        grid: Grid::new(w, h, 48.0 * r),
        out: Vec::new(),
        seen: HashMap::new(),
        ratio: r,
        pad: 3.0 * r,
        surface: surface.filter(|s| s.can_hide()),
        hidden: 0,
        placed: Vec::new(),
    };
    // The marker first, so labels keep clear of it.
    if let Some((mx, my)) = marker
        && let Some((sx, sy)) = camera.to_screen(mx, my)
    {
        let g = p.atlas.marker();
        let (sx, sy) = (sx.round() as f32, sy.round() as f32);
        let half = g.w as f32 / 2.0;
        let rect = [sx - half, sy - half, sx + half, sy + half];
        let (color, halo) = theme.marker();
        text::quad(&mut p.out, rect, g, color, halo);
        p.grid.insert(rect);
        // It fades in and out as the labels do (since 0.3.0).
        p.placed.push(Placed {
            key: MARKER_KEY,
            range: 0..p.out.len(),
            world: (mx, my, camera.elevation),
            at: (sx, sy),
        });
    }
    for b in host.iter_mut().filter(|b| b.over) {
        p.host(b);
    }
    let mut count = 0u32;
    for (_, c) in candidates {
        if count as usize >= max_labels {
            break;
        }
        count += match c {
            Candidate::Point(l, x, y, world) => p.point(l, x, y, world) as u32,
            Candidate::Line(id, l, terrain) => p.line(id, l, terrain),
        };
    }
    for b in host.iter_mut().filter(|b| !b.over) {
        p.host(b);
    }
    (p.out, count, p.hidden, p.placed)
}

impl Placer<'_> {
    /// A host label at the first of its places that is on the screen and free.
    fn host(&mut self, b: &mut HostBox) {
        let (w, h) = (self.camera.width as f32, self.camera.height as f32);
        if let (Some(s), Some((x, y))) = (self.surface, b.world)
            && s.hidden(self.camera, x, y)
        {
            b.placed = None;
            return;
        }
        b.placed = b
            .options
            .iter()
            .position(|r| r[0] >= 0.0 && r[1] >= 0.0 && r[2] <= w && r[3] <= h && !self.grid.hits(r, self.pad));
        if let Some(i) = b.placed {
            self.grid.insert(b.options[i]);
        }
    }
}

impl<'a> Placer<'a> {
    fn repeated(&self, class: Class, name: &str, (x, y): (f32, f32), min: f32) -> bool {
        self.seen.get(&(class, name)).is_some_and(|v| v.iter().any(|(a, b)| (a - x).hypot(b - y) < min * self.ratio))
    }

    /// A point label placed: its quads from `start` on, for fading.
    fn record(&mut self, class: Class, name: &str, world: (f64, f64, f64), at: (f32, f32), start: usize) {
        let range = start..self.out.len();
        self.placed.push(Placed { key: key(class, name, (world.0, world.1)), range, world, at });
    }

    fn remember(&mut self, class: Class, name: &'a str, at: (f32, f32)) {
        self.seen.entry((class, name)).or_default().push(at);
    }

    /// Whether something stands between the camera and a point on the ground (world units); counts it.
    fn hides(&mut self, (x, y): (f64, f64)) -> bool {
        let hidden = self.surface.is_some_and(|s| s.hidden(self.camera, x, y));
        self.hidden += hidden as u32;
        hidden
    }

    /// A label at a point (with its symbol, if any); whether it was placed.
    fn point(&mut self, l: &'a LabelView, x: f32, y: f32, world: (f64, f64, f64)) -> bool {
        let (w, h) = (self.camera.width as f32, self.camera.height as f32);
        let r = self.ratio;
        let Some(look) = self.theme.label(l.class, self.camera.zoom as f32) else { return false };
        let px = look.size * r;
        if self.repeated(l.class, &l.name, (x, y), POINT_REPEAT) {
            return false;
        }
        let name = if look.caps { l.name.to_uppercase() } else { l.name.clone() };
        let spacing = if look.caps { 0.08 * px } else { 0.0 };
        if l.icon == Icon::None {
            // A cheap estimate first; only labels that may fit are laid out.
            let estimate = name.chars().count() as f32 * px * (0.5 + if look.caps { 0.15 } else { 0.0 });
            let rough = [x - estimate / 2.0, y - px * 0.6, x + estimate / 2.0, y + px * 0.3];
            if rough[2] < 0.0 || rough[0] > w || rough[3] < 0.0 || rough[1] > h || self.grid.hits(&rough, self.pad) {
                return false;
            }
            let (quads, bbox) =
                text::layout_slanted(self.atlas, &name, px, spacing, x, y, look.color, look.halo, slant(look));
            if self.grid.hits(&bbox, self.pad) || self.hides((world.0, world.1)) {
                return false;
            }
            self.grid.insert(bbox);
            let start = self.out.len();
            self.out.extend(quads);
            self.record(l.class, &l.name, world, (x, y), start);
            self.remember(l.class, &l.name, (x, y));
            return true;
        }
        // Symbol at the point, the name to its right (or else to its left).
        let icon = self.theme.symbol(l.icon, self.camera.zoom as f32);
        let (x, y) = (x.round(), y.round());
        let half = (icon.size * r / 2.0).round();
        let icon_box = [x - half, y - half, x + half, y + half];
        if icon_box[2] < 0.0
            || icon_box[0] > w
            || icon_box[3] < 0.0
            || icon_box[1] > h
            || self.grid.hits(&icon_box, self.pad)
        {
            return false;
        }
        let (_, width) = text::shape(self.atlas, &name, px, spacing);
        let gap = 3.0 * r;
        let text_box = |left: f32| [left - 2.0, y - px * 0.62, left + width + 2.0, y + px * 0.38];
        let Some(left) = [x + half + gap, x - half - gap - width]
            .into_iter()
            .find(|left| !self.grid.hits(&text_box(*left), self.pad))
        else {
            return false;
        };
        if self.hides((world.0, world.1)) {
            return false;
        }
        let (Some(bg), Some(symbol)) = (
            self.atlas.icon(l.icon, IconPart::Background, 2.0 * half),
            self.atlas.icon(l.icon, IconPart::Symbol, 2.0 * half),
        ) else {
            return false;
        };
        let (quads, bbox) = text::layout_slanted(
            self.atlas,
            &name,
            px,
            spacing,
            left + width / 2.0,
            y,
            look.color,
            look.halo,
            slant(look),
        );
        let start = self.out.len();
        for (g, color, halo) in [(bg, icon.background, icon.halo.unwrap_or(look.halo)), (symbol, icon.symbol, [0; 4])] {
            let rect = [x + g.dx, y + g.dy, x + g.dx + g.w as f32, y + g.dy + g.h as f32];
            text::quad(&mut self.out, rect, g, color, halo);
        }
        self.out.extend(quads);
        self.grid.insert(icon_box);
        self.grid.insert(bbox);
        self.record(l.class, &l.name, world, (x, y), start);
        self.remember(l.class, &l.name, (x, y));
        true
    }

    /// A name along a line, at each of its anchors that fits; returns how many were placed.
    fn line(&mut self, id: TileId, l: &'a LineLabelView, terrain: Option<&TerrainGrid>) -> u32 {
        let camera = self.camera;
        let (w, h) = (camera.width as f32, camera.height as f32);
        let r = self.ratio;
        let n = (1u64 << id.z) as f64;
        let e = EXTENT as f64;
        let mut screen: Vec<[f32; 2]> = Vec::with_capacity(l.points.len());
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for (u, v) in &l.points {
            let (wx, wy) = ((id.x as f64 + *u as f64 / e) / n, (id.y as f64 + *v as f64 / e) / n);
            let Some((x, y)) = camera.to_screen_at(wx, wy, height(camera, terrain, *u as f64, *v as f64)) else {
                return 0;
            };
            let (x, y) = (x as f32, y as f32);
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
            screen.push([x, y]);
        }
        if x1 < 0.0 || y1 < 0.0 || x0 > w || y0 > h {
            return 0;
        }
        // Arc lengths: in tile units (for the anchors) and on the screen (for the glyphs).
        let mut units = vec![0.0f64];
        let mut arc = vec![0.0f32];
        for i in 1..l.points.len() {
            let (a, b) = (l.points[i - 1], l.points[i]);
            units.push(units[i - 1] + ((b.0 - a.0) as f64).hypot((b.1 - a.1) as f64));
            arc.push(arc[i - 1] + (screen[i][0] - screen[i - 1][0]).hypot(screen[i][1] - screen[i - 1][1]));
        }
        let total = *arc.last().unwrap();
        let Some(look) = self.theme.label(l.class, camera.zoom as f32) else { return 0 };
        let px = look.size * r;
        if total < px * 2.0 {
            return 0;
        }
        let (glyphs, width) = text::shape(self.atlas, &l.name, px, 0.0);
        if width <= 0.0 || total < width + 4.0 * r {
            return 0;
        }
        // Anchors fixed in tile units for the integer zoom level: they do not move while panning.
        let length = *units.last().unwrap();
        let over = (camera.zoom.floor() - id.z as f64).max(0.0).exp2();
        let spacing = LINE_SPACING * (e / 256.0) / over;
        let count = (length / spacing).floor().max(1.0) as usize;
        let mut placed = 0;
        for k in 0..count {
            let s = (k as f64 + 0.5) * length / count as f64;
            let i = units.partition_point(|u| *u < s).clamp(1, units.len() - 1);
            let t = ((s - units[i - 1]) / (units[i] - units[i - 1]).max(1e-9)) as f32;
            let (a, b) = (l.points[i - 1], l.points[i]);
            let (au, av) = (a.0 as f32 + (b.0 - a.0) as f32 * t, a.1 as f32 + (b.1 - a.1) as f32 * t);
            if au < 0.0 || av < 0.0 || au >= EXTENT as f32 || av >= EXTENT as f32 {
                continue;
            }
            let centre = (arc[i - 1] + (arc[i] - arc[i - 1]) * t).clamp(width / 2.0, total - width / 2.0);
            if self.surface.is_some()
                && self.hides(((id.x as f64 + au as f64 / e) / n, (id.y as f64 + av as f64 / e) / n))
            {
                continue;
            }
            if let Some(quads) = self.along(&screen, &arc, centre, &glyphs, width, px, look, l) {
                let start = self.out.len();
                self.out.extend(quads);
                let world = ((id.x as f64 + au as f64 / e) / n, (id.y as f64 + av as f64 / e) / n);
                let metres = height(camera, terrain, au as f64, av as f64);
                if let Some((x, y)) = camera.to_screen_at(world.0, world.1, metres) {
                    self.placed.push(Placed {
                        key: key(l.class, &l.name, world),
                        range: start..self.out.len(),
                        world: (world.0, world.1, metres),
                        at: (x as f32, y as f32),
                    });
                }
                placed += 1;
            }
        }
        placed
    }

    /// Glyph quads for a name centred at arc length `centre` of a screen polyline, or none if it does not fit.
    #[allow(clippy::too_many_arguments)]
    fn along(
        &mut self,
        screen: &[[f32; 2]],
        arc: &[f32],
        centre: f32,
        glyphs: &[(f32, text::Glyph)],
        width: f32,
        px: f32,
        look: LabelLook,
        l: &'a LineLabelView,
    ) -> Option<Vec<TextVertex>> {
        let (w, h) = (self.camera.width as f32, self.camera.height as f32);
        // Point and direction at an arc length.
        let at = |s: f32| -> ([f32; 2], [f32; 2]) {
            let i = arc.partition_point(|a| *a < s).clamp(1, arc.len() - 1);
            let (a, b) = (screen[i - 1], screen[i]);
            let len = (arc[i] - arc[i - 1]).max(1e-6);
            let t = ((s - arc[i - 1]) / len).clamp(0.0, 1.0);
            ([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t], [(b[0] - a[0]) / len, (b[1] - a[1]) / len])
        };
        let (start, end) = (at(centre - width / 2.0).0, at(centre + width / 2.0).0);
        let mid = at(centre).0;
        if mid[0] < 0.0 || mid[1] < 0.0 || mid[0] > w || mid[1] > h {
            return None;
        }
        if self.repeated(l.class, &l.name, (mid[0], mid[1]), LINE_REPEAT) {
            return None;
        }
        // Read from left to right: walk the line backwards where it runs to the left.
        let reversed = end[0] < start[0];
        let half = px * 0.42;
        let mut placed: Vec<([f32; 2], [f32; 2], text::Glyph)> = Vec::with_capacity(glyphs.len());
        let (mut previous, mut lo, mut hi) = (None::<f32>, f32::MAX, f32::MIN);
        for (pen, g) in glyphs {
            let c = pen + g.advance / 2.0;
            let s = if reversed { centre + width / 2.0 - c } else { centre - width / 2.0 + c };
            let (p, mut d) = at(s);
            if reversed {
                d = [-d[0], -d[1]];
            }
            let angle = d[1].atan2(d[0]);
            if let Some(prev) = previous {
                let turn =
                    (angle - prev + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
                if turn.abs() > MAX_BEND {
                    return None;
                }
            }
            previous = Some(angle);
            lo = lo.min(angle);
            hi = hi.max(angle);
            if hi - lo > MAX_TOTAL_BEND {
                return None;
            }
            let b = [p[0] - half, p[1] - half, p[0] + half, p[1] + half];
            if b[0] < 0.0 || b[1] < 0.0 || b[2] > w || b[3] > h || self.grid.hits(&b, self.ratio) {
                return None;
            }
            placed.push((p, d, *g));
        }
        let mut out = Vec::with_capacity(placed.len() * 6);
        let baseline = px * 0.35;
        for (p, d, g) in placed {
            self.grid.insert([p[0] - half, p[1] - half, p[0] + half, p[1] + half]);
            if g.w == 0 || g.h == 0 {
                continue;
            }
            let normal = [-d[1], d[0]];
            let (xl0, yl0) = (g.dx - g.advance / 2.0, baseline + g.dy);
            let (xl1, yl1) = (xl0 + g.w as f32, yl0 + g.h as f32);
            let lean = slant(look);
            let corner = |x: f32, y: f32| {
                let x = x + (baseline - y) * lean;
                [p[0] + x * d[0] + y * normal[0], p[1] + x * d[1] + y * normal[1]]
            };
            let corners = [corner(xl0, yl0), corner(xl1, yl0), corner(xl0, yl1), corner(xl1, yl1)];
            text::quad_at(&mut out, corners, g, look.color, look.halo);
        }
        self.remember(l.class, &l.name, (mid[0], mid[1]));
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_finds_overlaps() {
        let mut g = Grid::new(500.0, 300.0, 48.0);
        g.insert([100.0, 100.0, 180.0, 120.0]);
        assert!(g.hits(&[170.0, 110.0, 200.0, 130.0], 0.0));
        assert!(!g.hits(&[190.0, 110.0, 220.0, 130.0], 0.0));
        assert!(g.hits(&[190.0, 110.0, 220.0, 130.0], 12.0));
        // Boxes reaching outside the screen go into the border cells.
        g.insert([-50.0, -50.0, 10.0, 10.0]);
        assert!(g.hits(&[-10.0, -10.0, 0.0, 0.0], 0.0));
    }

    /// A label fades in over frames, then out where it was (moved with its anchor), then is gone; the first frame
    /// and a reset show labels at once.
    #[test]
    fn labels_fade_in_and_out() {
        let camera = Camera {
            x: 0.5,
            y: 0.5,
            zoom: 10.0,
            pitch: 0.0,
            bearing: 0.0,
            width: 400,
            height: 300,
            pixel_ratio: 1.0,
            elevation: 0.0,
            exaggeration: 1.0,
            pixel_aspect: 1.0,
            wrap: false,
        };
        let quad = |x: f32| {
            vec![TextVertex { pos: [x, 150.0], uv: [0.0; 2], color: [0, 0, 0, 255], halo: [255, 255, 255, 200] }; 6]
        };
        let placed = |out: &[TextVertex]| {
            let world = (0.5, 0.5, 0.0);
            let (x, y) = camera.to_screen_at(world.0, world.1, world.2).unwrap();
            vec![Placed {
                key: key(Class::City, "A", (0.5, 0.5)),
                range: 0..out.len(),
                world,
                at: (x as f32, y as f32),
            }]
        };
        let mut fades = Fades::new(200.0);
        // First frame: at once.
        let mut out = quad(200.0);
        assert!(!fades.apply(&camera, placed(&out), &mut out, 0.0));
        assert_eq!(out[0].color[3], 255);
        fades.last = out;
        // Gone from the placement: fades out at its anchor.
        let mut out = Vec::new();
        assert!(fades.apply(&camera, Vec::new(), &mut out, 50.0));
        assert_eq!(out.len(), 6);
        assert!((out[0].color[3] as i32 - 191).abs() <= 1 && (out[0].halo[3] as i32 - 150).abs() <= 1);
        assert_eq!(out[0].pos, [200.0, 150.0]);
        fades.last = out;
        // Back again: fades in from where it was (0.75 + 0.25: done).
        let mut out = quad(200.0);
        assert!(!fades.apply(&camera, placed(&out), &mut out, 50.0));
        assert_eq!(out[0].color[3], 255);
        fades.last = out;
        let mut out = Vec::new();
        assert!(fades.apply(&camera, Vec::new(), &mut out, 100.0));
        fades.last = out;
        let mut out = Vec::new();
        assert!(!fades.apply(&camera, Vec::new(), &mut out, 150.0));
        assert!(out.is_empty());
        // New after the first frame: from nothing; after a reset: at once.
        let mut out = quad(200.0);
        assert!(fades.apply(&camera, placed(&out), &mut out, 0.0));
        assert_eq!(out[0].color[3], 0);
        fades.reset();
        let mut out = quad(200.0);
        assert!(!fades.apply(&camera, placed(&out), &mut out, 0.0));
        assert_eq!(out[0].color[3], 255);
        // Off: nothing fades.
        fades.duration_ms = 0.0;
        let mut out = Vec::new();
        assert!(!fades.apply(&camera, Vec::new(), &mut out, 10.0));
    }

    #[test]
    fn layers() {
        assert_eq!(layer(Class::RoadName), LABELS_ROADS);
        assert_eq!(layer(Class::City), LABELS_PLACES);
        assert_eq!(layer(Class::HouseNumber), LABELS_HOUSE_NUMBERS);
        assert_eq!(
            LABELS_ALL,
            LABELS_PLACES | LABELS_ROADS | LABELS_WATER | LABELS_POIS | LABELS_HOUSE_NUMBERS | LABELS_STATIONS
        );
        // Stations: with points of interest (as before 0.3.1) or alone; the other points of interest only with theirs.
        let shown = |mask: u32, class: Class| mask & layer(class) != 0;
        assert!(shown(LABELS_POIS, Class::Station) && shown(31, Class::Station));
        assert!(shown(LABELS_STATIONS, Class::Station));
        assert!(!shown(LABELS_STATIONS, Class::Poi) && !shown(LABELS_STATIONS, Class::AreaName));
        assert!(!shown(LABELS_ALL & !LABELS_POIS & !LABELS_STATIONS, Class::Station));
        assert!(shown(LABELS_ALL & !LABELS_POIS, Class::Station) && !shown(LABELS_ALL & !LABELS_POIS, Class::Poi));
    }
}
