// SPDX-License-Identifier: MIT
//! Layers of the host's own data (`docs/map.md`, "Host layers"): points, lines, polygons (with holes) and raster
//! tiles that the host loads, changes and removes, drawn by the engine among the map's own layers; points clustered
//! per layer, symbols registered by id, short labels that collide with the map's labels, hit testing.
//!
//! Each layer is its own source. Coordinates arrive as plain numbers (degrees, `[lon, lat, …]`) with offsets for
//! parts and rings, ids as `u64`, colours by token through a table – so a host hands over tens of thousands of
//! features without text formats in between.

pub mod cluster;
pub mod draw;
pub mod geometry;
pub mod raster;
pub mod style;
pub mod symbols;

use std::collections::{HashMap, HashSet};
use std::fmt;

use birdokulo_map_format::{EXTENT, TileId, lon_lat_to_world};

use crate::labels::{Fades, HostBox, Placed};
use crate::text;
use crate::theme::StyleError;
use crate::{Camera, Map};
use draw::{Frame, Item, Stage};
use geometry::{BUCKET_ZOOM, Bucket, BucketGpu, Feature};
pub use style::{Anchor, LayerStyle};
pub use symbols::Shape;

/// What a layer holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayerKind {
    Points = 0,
    Lines = 1,
    Polygons = 2,
    Raster = 3,
}

impl LayerKind {
    pub fn from_code(code: u32) -> Option<LayerKind> {
        [LayerKind::Points, LayerKind::Lines, LayerKind::Polygons, LayerKind::Raster].get(code as usize).copied()
    }
}

/// Why a layer call was refused.
#[derive(Clone, Debug, PartialEq)]
pub enum LayerError {
    /// No layer with this id.
    NoLayer(u32),
    /// The call does not fit the layer's kind.
    Kind(LayerKind),
    /// The numbers do not fit together (lengths, offsets, sizes).
    Input(String),
    Style(StyleError),
}

impl fmt::Display for LayerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LayerError::NoLayer(id) => write!(f, "no layer {id}"),
            LayerError::Kind(k) => write!(f, "not for a layer of {k:?}"),
            LayerError::Input(m) => f.write_str(m),
            LayerError::Style(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for LayerError {}

fn input<T>(message: impl Into<String>) -> Result<T, LayerError> {
    Err(LayerError::Input(message.into()))
}

/// What a hit is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HitKind {
    Point = 0,
    Line = 1,
    Polygon = 2,
    Cluster = 3,
}

/// A feature (or cluster) of a host layer at a screen point ([`Map::pick`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub layer: u32,
    /// The feature's id; for a cluster its cluster id ([`Map::cluster_leaves`]).
    pub id: u64,
    pub kind: HitKind,
    /// Points in a cluster (1 for a feature).
    pub count: u32,
    /// The zoom level at which a cluster splits.
    pub expansion_zoom: Option<u8>,
    /// Ids of a cluster's points, at most as many as asked for.
    pub leaves: Vec<u64>,
}

/// A host layer.
#[derive(Debug)]
pub(crate) struct Layer {
    id: u32,
    kind: LayerKind,
    style: LayerStyle,
    selected: HashSet<u64>,
    /// World coordinates, pairs.
    xy: Vec<f64>,
    /// End (in points) of each part or ring.
    ends: Vec<u32>,
    features: Vec<Feature>,
    /// Id → features (rebuilt when stale).
    index: HashMap<u64, Vec<u32>>,
    index_stale: bool,
    labels: HashMap<u64, String>,
    /// Lines and polygons: their buckets (rebuilt when `buckets_stale`).
    buckets: Vec<Bucket>,
    buckets_stale: bool,
    /// Points: clusters (rebuilt when stale), heights of points and clusters and their terrain revision.
    clusters: Option<cluster::Index>,
    clusters_stale: bool,
    heights: Vec<(u64, f32)>,
    /// Points not clustered at the current zoom: by bucket, in buffers of their own (rebuilt when stale).
    point_buckets: Vec<PointBucket>,
    point_buckets_stale: bool,
    /// Points and clusters of the level the layer clusters at now, by bucket (rebuilt with the clusters and when the
    /// level changes).
    cluster_level: Option<ClusterLevel>,
    /// Grows with every change of the look (colours, selection).
    style_rev: u64,
    raster: Option<raster::Raster>,
}

impl Layer {
    fn new(id: u32, kind: LayerKind) -> Layer {
        Layer {
            id,
            kind,
            style: LayerStyle::default(),
            selected: HashSet::new(),
            xy: Vec::new(),
            ends: Vec::new(),
            features: Vec::new(),
            index: HashMap::new(),
            index_stale: false,
            labels: HashMap::new(),
            buckets: Vec::new(),
            buckets_stale: false,
            clusters: None,
            clusters_stale: true,
            heights: Vec::new(),
            point_buckets: Vec::new(),
            point_buckets_stale: true,
            cluster_level: None,
            style_rev: 1,
            raster: (kind == LayerKind::Raster).then(|| raster::Raster::new(0, 22)),
        }
    }

    fn changed(&mut self) {
        self.index_stale = true;
        self.buckets_stale = true;
        self.clusters_stale = true;
        self.point_buckets_stale = true;
        self.heights.clear();
    }

    fn index(&mut self) -> &HashMap<u64, Vec<u32>> {
        if self.index_stale {
            self.index.clear();
            for (i, f) in self.features.iter().enumerate() {
                self.index.entry(f.id).or_default().push(i as u32);
            }
            self.index_stale = false;
        }
        &self.index
    }

    /// Keeps the features `keep` says yes to; returns how many went.
    fn retain(&mut self, keep: impl Fn(&Feature) -> bool) -> usize {
        let before = self.features.len();
        let mut xy = Vec::with_capacity(self.xy.len());
        let mut ends = Vec::with_capacity(self.ends.len());
        let mut features = Vec::with_capacity(self.features.len());
        for f in &self.features {
            if !keep(f) {
                continue;
            }
            let start = (xy.len() / 2) as u32;
            xy.extend_from_slice(&self.xy[f.points.start as usize * 2..f.points.end as usize * 2]);
            let first = ends.len() as u32;
            ends.extend(
                self.ends[f.parts.start as usize..f.parts.end as usize].iter().map(|e| e - f.points.start + start),
            );
            features.push(Feature {
                id: f.id,
                token: f.token,
                points: start..(xy.len() / 2) as u32,
                parts: first..ends.len() as u32,
            });
        }
        (self.xy, self.ends, self.features) = (xy, ends, features);
        self.changed();
        before - self.features.len()
    }

    /// Removes the features with these ids (if any are there).
    fn remove_ids(&mut self, ids: &[u64]) -> usize {
        let index = self.index();
        if !ids.iter().any(|id| index.contains_key(id)) {
            return 0;
        }
        let set: HashSet<u64> = ids.iter().copied().collect();
        self.retain(|f| !set.contains(&f.id))
    }

    /// World coordinates of a point layer's features.
    fn points(&self) -> Vec<(f64, f64)> {
        self.features
            .iter()
            .map(|f| (self.xy[f.points.start as usize * 2], self.xy[f.points.start as usize * 2 + 1]))
            .collect()
    }

    /// The clusters, if the layer clusters and they are up to date.
    fn active_clusters(&self) -> Option<&cluster::Index> {
        if self.style.cluster.is_some() && !self.clusters_stale { self.clusters.as_ref() } else { None }
    }

    /// The stage a layer is drawn in.
    fn stage(&self) -> Stage {
        if self.style.above_labels {
            Stage::Top
        } else if self.kind == LayerKind::Points {
            Stage::Points
        } else {
            Stage::Ground
        }
    }
}

/// The host's layers and symbols, kept by the map.
#[derive(Debug, Default)]
pub(crate) struct Host {
    /// In drawing order (first drawn first, within its stage).
    layers: Vec<Layer>,
    next_id: u32,
    symbols: symbols::Symbols,
    /// Grows whenever a tile with terrain arrives: heights of host features are looked up again.
    pub terrain_rev: u64,
    /// The host labels' fading, per stage (as the map's labels, by the same step: `labels::Fades`).
    fades: [Fades; 3],
}

impl Host {
    fn layer(&mut self, id: u32) -> Result<&mut Layer, LayerError> {
        self.layers.iter_mut().find(|l| l.id == id).ok_or(LayerError::NoLayer(id))
    }

    fn get(&self, id: u32) -> Option<&Layer> {
        self.layers.iter().find(|l| l.id == id)
    }
}

/// Labels at most per frame (candidates, before collisions).
const MAX_HOST_LABELS: usize = 400;

/// For the depth test in 3D, host features are moved this many metres towards the camera (plus 0.3 % of their
/// distance): buildings nearer to a point than this – the house a shop is in, the houses along a street – do not
/// hide it, hills and buildings farther in front do (`layers.wgsl`, `lifted`).
pub const DEPTH_LIFT_METRES: f64 = 60.0;

/// Host lines and polygons are draped on the terrain in 3D (since 0.3.0): cut along the terrain's grid where the
/// ground departs from a straight edge or a flat triangle by more than this (true metres).
pub const DRAPE_TOLERANCE_METRES: f32 = 2.0;

/// Points of a layer in the tile of level [`BUCKET_ZOOM`] under them (in input order), drawn from a buffer of
/// their own: written when the points, their look, the symbols or the terrain change, and projected on the GPU –
/// no work per point and frame on the CPU. The same for the points and clusters of a level a layer clusters at
/// (since 0.3.0), with the clusters' counts as glyphs in a second buffer.
#[derive(Debug)]
struct PointBucket {
    tile: TileId,
    /// World box of its points.
    bbox: [f64; 4],
    /// Its nodes: features, or at a cluster level the level's nodes (features below the number of features,
    /// clusters above; `cluster::Index`).
    nodes: Vec<u32>,
    /// Ground heights (metres, true) of its points, for `heights_rev`.
    heights: Vec<f32>,
    heights_rev: u64,
    buffer: Option<wgpu::Buffer>,
    /// The glyphs of its clusters' counts, and how many.
    glyphs: Option<wgpu::Buffer>,
    glyph_count: u32,
    /// What the buffers hold: the layer's style, the symbols', the heights' revisions, the pixel ratio and the
    /// glyph atlas's generation.
    written: [u64; 5],
}

impl PointBucket {
    /// Nodes (with their world positions) by bucket, in their order.
    fn build(nodes: impl Iterator<Item = (u32, f64, f64)>) -> Vec<PointBucket> {
        let n = (1u64 << BUCKET_ZOOM) as f64;
        let max = (1u32 << BUCKET_ZOOM) - 1;
        let mut by_tile: std::collections::BTreeMap<TileId, (Vec<u32>, [f64; 4])> = std::collections::BTreeMap::new();
        for (node, x, y) in nodes {
            let tile = TileId::new(BUCKET_ZOOM, ((x * n) as u32).min(max), ((y * n) as u32).min(max));
            let (list, b) =
                by_tile.entry(tile).or_insert_with(|| (Vec::new(), [f64::MAX, f64::MAX, f64::MIN, f64::MIN]));
            list.push(node);
            *b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
        }
        by_tile
            .into_iter()
            .map(|(tile, (nodes, bbox))| PointBucket {
                tile,
                bbox,
                heights: vec![0.0; nodes.len()],
                nodes,
                heights_rev: u64::MAX,
                buffer: None,
                glyphs: None,
                glyph_count: 0,
                written: [u64::MAX; 5],
            })
            .collect()
    }
}

/// The points and clusters of a layer at the level it clusters at now.
#[derive(Debug)]
struct ClusterLevel {
    level: usize,
    buckets: Vec<PointBucket>,
    /// Features shown as single points at this level, sorted (their labels are placed).
    singles: Vec<u32>,
}

/// The world position of a node: a cluster's (`clustered`, at or above the number of features) or a feature's.
fn node_xy(l: &Layer, node: u32, clustered: bool) -> (f64, f64) {
    match l.clusters.as_ref() {
        Some(index) if clustered => (index.nodes[node as usize].x, index.nodes[node as usize].y),
        _ => {
            let f = &l.features[node as usize];
            (l.xy[f.points.start as usize * 2], l.xy[f.points.start as usize * 2 + 1])
        }
    }
}

/// One glyph instance (`draw::GLYPH_LEN` bytes, `vs_layer_glyph`) from a quad of six text vertices laid out from
/// the pen's start at (0, 0), which lies `origin` from the point before it is rounded to a pixel (as `text::layout`
/// rounds it on the CPU).
fn put_glyph(out: &mut Vec<u8>, pos: [f32; 3], origin: [f32; 2], quad: &[crate::TextVertex; 6]) {
    let (a, d) = (quad[0], quad[4]);
    put_f32(out, &pos);
    put_f32(out, &origin);
    put_f32(out, &[a.pos[0], a.pos[1], d.pos[0], d.pos[1]]);
    put_f32(out, &[a.uv[0], a.uv[1], d.uv[0], d.uv[1]]);
    out.extend_from_slice(&a.color);
    out.extend_from_slice(&a.halo);
}

/// Tile units of `tile` for a world point.
fn tile_units(tile: TileId, x: f64, y: f64) -> [f32; 2] {
    let n = (1u64 << tile.z) as f64;
    let e = EXTENT as f64;
    [((x * n - tile.x as f64) * e) as f32, ((y * n - tile.y as f64) * e) as f32]
}

/// A point's mode (0 disc, 2 image, 3 shape in its colour), atlas box, fill and outline.
fn point_look(l: &Layer, f: &Feature, symbols: &symbols::Symbols) -> (f32, [f32; 4], [u8; 4], [u8; 4]) {
    let style = &l.style;
    let selected = l.selected.contains(&f.id);
    let fill = if selected { style.selected.color } else { style.token_color(f.token) };
    let stroke = if selected { style.selected.stroke } else { style.stroke };
    match style.token_symbol(f.token).and_then(|id| symbols.get(id)) {
        Some(sym) => (if sym.tint { 3.0 } else { 2.0 }, sym.uv, fill, stroke),
        None => (0.0, [0.0; 4], fill, stroke),
    }
}

/// Half a point's size and its lift (logical pixels); a negative width: the layer's radius at the zoom of the frame.
fn point_size(l: &Layer, f: &Feature, symbols: &symbols::Symbols) -> ([f32; 2], f32) {
    let style = &l.style;
    match style.token_symbol(f.token).and_then(|id| symbols.get(id)) {
        Some(sym) => {
            let half = [sym.size[0] * style.symbol_scale / 2.0, sym.size[1] * style.symbol_scale / 2.0];
            (half, if style.anchor == Anchor::Bottom { half[1] } else { 0.0 })
        }
        None if l.selected.contains(&f.id) => ([style.selected.radius; 2], 0.0),
        None => ([-1.0; 2], 0.0),
    }
}

/// One point instance (`draw::POINT_LEN` bytes, `vs_layer_point`): position in a tile's units and true metres,
/// half its size and its lift in logical pixels (a negative width: the layer's radius), the mode, the atlas box,
/// fill and outline, and the outline's width in logical pixels.
#[allow(clippy::too_many_arguments)]
fn put_point(
    out: &mut Vec<u8>,
    pos: [f32; 3],
    half: [f32; 2],
    lift: f32,
    mode: f32,
    uv: [f32; 4],
    fill: [u8; 4],
    stroke: [u8; 4],
    stroke_width: f32,
) {
    put_f32(out, &pos);
    put_f32(out, &[half[0], half[1], lift, mode]);
    put_f32(out, &uv);
    out.extend_from_slice(&fill);
    out.extend_from_slice(&stroke);
    put_f32(out, &[stroke_width]);
}

/// Projection of world points to the screen (physical pixels) for this frame: [`Camera::to_screen_at`] with the
/// sines computed once.
struct Projector {
    x: f64,
    y: f64,
    s: f64,
    sb: f64,
    cb: f64,
    sp: f64,
    cp: f64,
    d: f64,
    ppm: f64,
    elevation: f64,
    exaggeration: f64,
    w2: f64,
    h2: f64,
}

impl Projector {
    fn new(c: &Camera) -> Projector {
        let (sb, cb, sp, cp) = c.angles();
        Projector {
            x: c.x,
            y: c.y,
            s: c.world_pixels(),
            sb,
            cb,
            sp,
            cp,
            d: c.distance(),
            ppm: c.pixels_per_metre(),
            elevation: c.elevation * c.pixels_per_metre(),
            exaggeration: c.exaggeration,
            w2: c.width as f64 / 2.0,
            h2: c.height as f64 / 2.0,
        }
    }

    /// Eye coordinates (pixels) of a world point at `metres` (true, not exaggerated) above sea level.
    fn eye(&self, wx: f64, wy: f64, metres: f64) -> [f64; 3] {
        let height = metres * self.exaggeration * self.ppm - self.elevation;
        let (x, y) = ((wx - self.x) * self.s, (wy - self.y) * self.s);
        let (xr, yr) = (x * self.cb + y * self.sb, -x * self.sb + y * self.cb);
        [xr, yr * self.cp - height * self.sp, self.d - yr * self.sp - height * self.cp]
    }

    /// A world point at `metres` (true, not exaggerated) above sea level.
    fn screen(&self, wx: f64, wy: f64, metres: f64) -> Option<(f64, f64)> {
        let [ex, ey, ez] = self.eye(wx, wy, metres);
        (ez > self.d * 0.05).then(|| (self.w2 + ex * self.d / ez, self.h2 + ey * self.d / ez))
    }
}

/// Whether a layer whose style asks for the depth test (`depth_test`) is tested this frame: only in 3D (terrain
/// shown); in 2D and with flat footprints nothing is (docs/map.md, "Depth"). Since 0.3.1; before, points, lines,
/// polygons and rasters were tested in 2D too, against the ground and the footprints.
fn depth_tested(c: &Camera, depth_test: bool) -> bool {
    depth_test && c.exaggeration > 0.0
}

/// `Draw::depth` of `layers.wgsl` for a frame: how far points move towards the camera for the depth test (physical
/// pixels; 0 where it is off – `tested` false, see [`depth_tested`]), the camera's distance, the projection's depth
/// factor and near plane (as `Camera::tile_matrix`).
fn depth_params(c: &Camera, tested: bool) -> [f32; 4] {
    let d = c.distance();
    let (near, far) = (d * 0.02, d * 100.0);
    let lift = if tested { DEPTH_LIFT_METRES * c.pixels_per_metre() } else { 0.0 };
    [lift as f32, d as f32, (far / (far - near)) as f32, near as f32]
}

/// A point or cluster as this frame shows it.
#[derive(Clone, Copy, Debug)]
struct Shown {
    /// The point on the screen (physical pixels).
    x: f32,
    y: f32,
    /// In the world, and the height of its ground (true metres).
    wx: f64,
    wy: f64,
    metres: f64,
    /// Half its width and height, and how far it is lifted (anchored at its bottom).
    half: [f32; 2],
    lift: f32,
    /// Its node: a feature index (below the number of features) or a cluster.
    node: u32,
    count: u32,
    /// A disc (hit as a circle), not a symbol.
    round: bool,
}

/// A host label waiting for its place: the layer's stage, text, size and colours, and the point's centre; for
/// fading its key, its point in the world (exaggerated metres) and on the screen.
#[derive(Debug)]
struct PendingLabel {
    stage: Stage,
    text: String,
    px: f32,
    color: [u8; 4],
    halo: [u8; 4],
    centres: [(f32, f32); 2],
    key: u64,
    world: (f64, f64, f64),
    at: (f32, f32),
}

/// A host label's key for fading: its layer, its feature and its text.
fn label_key(layer: u32, id: u64, text: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (layer, id, text).hash(&mut h);
    h.finish()
}

/// A frame of host layers while the map's labels are placed.
#[derive(Debug, Default)]
pub(crate) struct HostFrame {
    frame: Frame,
    pub boxes: Vec<HostBox>,
    labels: Vec<PendingLabel>,
}

fn count_text(n: u32) -> String {
    match n {
        0..1000 => n.to_string(),
        1000..10_000 => format!("{:.1}k", n as f64 / 1000.0),
        _ => format!("{}k", n / 1000),
    }
}

fn put_f32(out: &mut Vec<u8>, values: &[f32]) {
    for v in values {
        out.extend_from_slice(&v.to_le_bytes());
    }
}

/// Checks a list of offsets: `n + 1` values from 0, never falling, ending at `total`.
fn check_offsets(offsets: &[u32], n: usize, total: usize, what: &str) -> Result<(), LayerError> {
    if offsets.len() != n + 1 {
        return input(format!("{what}: expected {} offsets, found {}", n + 1, offsets.len()));
    }
    if offsets[0] != 0 || offsets[n] as usize != total || offsets.windows(2).any(|w| w[0] > w[1]) {
        return input(format!("{what}: offsets must start at 0, never fall and end at {total}"));
    }
    Ok(())
}

impl Map {
    /// A new layer of `kind`, drawn above the other layers of its stage; returns its id (never 0).
    pub fn layer_add(&mut self, kind: LayerKind) -> u32 {
        self.host.next_id += 1;
        let id = self.host.next_id;
        self.host.layers.push(Layer::new(id, kind));
        self.state.dirty = true;
        id
    }

    /// A raster layer whose source has tiles from level `min_level` to `max_level` (stretched above it).
    pub fn raster_add(&mut self, min_level: u8, max_level: u8) -> u32 {
        let id = self.layer_add(LayerKind::Raster);
        if let Ok(l) = self.host.layer(id) {
            l.raster = Some(raster::Raster::new(min_level, max_level));
        }
        id
    }

    pub fn layer_remove(&mut self, layer: u32) -> bool {
        let before = self.host.layers.len();
        self.host.layers.retain(|l| l.id != layer);
        self.state.dirty = true;
        self.host.layers.len() < before
    }

    /// The layers' ids in drawing order.
    pub fn layer_ids(&self) -> Vec<u32> {
        self.host.layers.iter().map(|l| l.id).collect()
    }

    pub fn layer_kind(&self, layer: u32) -> Option<LayerKind> {
        self.host.get(layer).map(|l| l.kind)
    }

    /// Moves a layer to `position` in the drawing order (0: drawn first, below the others of its stage).
    pub fn layer_set_order(&mut self, layer: u32, position: usize) -> bool {
        let Some(i) = self.host.layers.iter().position(|l| l.id == layer) else { return false };
        let l = self.host.layers.remove(i);
        let at = position.min(self.host.layers.len());
        self.host.layers.insert(at, l);
        self.state.dirty = true;
        true
    }

    fn vector_layer(&mut self, layer: u32, kind: LayerKind) -> Result<&mut Layer, LayerError> {
        let l = self.host.layer(layer)?;
        if l.kind != kind {
            return Err(LayerError::Kind(l.kind));
        }
        Ok(l)
    }

    /// Adds points (`lon_lat`: degrees, two per point), replacing features with the same ids. `tokens` (one per
    /// point, or empty: all 0) pick colours and symbols from the layer's tables.
    pub fn layer_set_points(
        &mut self,
        layer: u32,
        ids: &[u64],
        lon_lat: &[f64],
        tokens: &[u32],
    ) -> Result<(), LayerError> {
        let n = ids.len();
        let offsets: Vec<u32> = (0..=n as u32).collect();
        self.set_features(layer, LayerKind::Points, ids, &offsets, &offsets, lon_lat, tokens)
    }

    /// Adds lines: line `i` has the points `offsets[i]..offsets[i + 1]` of `lon_lat` (at least two). Ids may repeat
    /// (a line in several parts); features with these ids are replaced.
    pub fn layer_set_lines(
        &mut self,
        layer: u32,
        ids: &[u64],
        offsets: &[u32],
        lon_lat: &[f64],
        tokens: &[u32],
    ) -> Result<(), LayerError> {
        let rings: Vec<u32> = (0..=ids.len() as u32).collect();
        self.set_features(layer, LayerKind::Lines, ids, &rings, offsets, lon_lat, tokens)
    }

    /// Adds polygons: polygon `i` has the rings `polygon_offsets[i]..polygon_offsets[i + 1]`, ring `r` the points
    /// `ring_offsets[r]..ring_offsets[r + 1]` of `lon_lat`; the first ring is the outline, the others holes (filled
    /// even-odd; closing points optional, winding free). Ids may repeat (a multi-polygon); features with these
    /// ids are replaced.
    pub fn layer_set_polygons(
        &mut self,
        layer: u32,
        ids: &[u64],
        polygon_offsets: &[u32],
        ring_offsets: &[u32],
        lon_lat: &[f64],
        tokens: &[u32],
    ) -> Result<(), LayerError> {
        self.set_features(layer, LayerKind::Polygons, ids, polygon_offsets, ring_offsets, lon_lat, tokens)
    }

    #[allow(clippy::too_many_arguments)]
    fn set_features(
        &mut self,
        layer: u32,
        kind: LayerKind,
        ids: &[u64],
        parts: &[u32],
        rings: &[u32],
        lon_lat: &[f64],
        tokens: &[u32],
    ) -> Result<(), LayerError> {
        let n = ids.len();
        if !lon_lat.len().is_multiple_of(2) {
            return input("coordinates come in pairs (lon, lat)");
        }
        if lon_lat.iter().any(|v| !v.is_finite()) {
            return input("coordinates must be finite numbers");
        }
        if !tokens.is_empty() && tokens.len() != n {
            return input(format!("expected {n} tokens (or none), found {}", tokens.len()));
        }
        let points = lon_lat.len() / 2;
        check_offsets(parts, n, rings.len().saturating_sub(1), "parts")?;
        check_offsets(rings, rings.len().saturating_sub(1), points, "points")?;
        let min_points = match kind {
            LayerKind::Points => 1,
            LayerKind::Lines => 2,
            _ => 3,
        };
        if rings.windows(2).any(|w| ((w[1] - w[0]) as usize) < min_points) {
            return input(format!("each part needs at least {min_points} points"));
        }
        if kind == LayerKind::Points && points != n {
            return input(format!("expected {n} points, found {points}"));
        }
        let l = self.vector_layer(layer, kind)?;
        l.remove_ids(ids);
        let base = (l.xy.len() / 2) as u32;
        let first_part = l.ends.len() as u32;
        l.xy.reserve(lon_lat.len());
        for p in lon_lat.as_chunks::<2>().0 {
            let (x, y) = lon_lat_to_world(p[0], p[1].clamp(-85.05, 85.05));
            l.xy.extend_from_slice(&[x, y]);
        }
        l.ends.extend(rings[1..].iter().map(|e| e + base));
        for i in 0..n {
            let (r0, r1) = (parts[i], parts[i + 1]);
            l.features.push(Feature {
                id: ids[i],
                token: tokens.get(i).copied().unwrap_or(0),
                points: base + rings[r0 as usize]..base + rings[r1 as usize],
                parts: first_part + r0..first_part + r1,
            });
        }
        l.changed();
        self.state.dirty = true;
        Ok(())
    }

    /// Removes the features with these ids; returns how many went.
    pub fn layer_remove_features(&mut self, layer: u32, ids: &[u64]) -> Result<usize, LayerError> {
        let gone = self.host.layer(layer)?.remove_ids(ids);
        self.state.dirty = true;
        Ok(gone)
    }

    /// Removes every feature (and label) of a layer; a raster layer forgets its tiles.
    pub fn layer_clear(&mut self, layer: u32) -> Result<(), LayerError> {
        let l = self.host.layer(layer)?;
        l.retain(|_| false);
        l.labels.clear();
        if let Some(r) = &mut l.raster {
            r.clear();
        }
        self.state.dirty = true;
        Ok(())
    }

    /// Features of a layer.
    pub fn layer_len(&self, layer: u32) -> usize {
        self.host.get(layer).map_or(0, |l| l.features.len())
    }

    /// Changes a layer's look (`docs/map.md`, "Host layers"): keys left out keep their value.
    pub fn layer_set_style(&mut self, layer: u32, json: &str) -> Result<(), LayerError> {
        let l = self.host.layer(layer)?;
        let before = l.style.cluster.clone();
        l.style.apply_json(json).map_err(LayerError::Style)?;
        if l.style.cluster != before {
            l.clusters_stale = true;
            l.heights.clear();
        }
        l.style_rev += 1;
        self.state.dirty = true;
        Ok(())
    }

    pub fn layer_style(&self, layer: u32) -> Option<&LayerStyle> {
        self.host.get(layer).map(|l| &l.style)
    }

    /// The token → colour table (`0xRRGGBBAA` each).
    pub fn layer_set_colors(&mut self, layer: u32, rgba: &[u32]) -> Result<(), LayerError> {
        if rgba.len() > style::MAX_TOKENS {
            return input(format!("at most {} colours", style::MAX_TOKENS));
        }
        let l = self.host.layer(layer)?;
        l.style.colors = rgba.iter().map(|c| style::rgba(*c)).collect();
        l.style_rev += 1;
        self.state.dirty = true;
        Ok(())
    }

    /// The selected features (replacing the selection before): drawn in the layer's selected look.
    pub fn layer_select(&mut self, layer: u32, ids: &[u64]) -> Result<(), LayerError> {
        let l = self.host.layer(layer)?;
        l.selected = ids.iter().copied().collect();
        l.style_rev += 1;
        self.state.dirty = true;
        Ok(())
    }

    pub fn layer_set_visible(&mut self, layer: u32, visible: bool) -> Result<(), LayerError> {
        self.host.layer(layer)?.style.visible = visible;
        self.state.dirty = true;
        Ok(())
    }

    /// Short texts at points (an empty text removes one); a point layer shows them next to its points.
    pub fn layer_set_labels(&mut self, layer: u32, ids: &[u64], texts: &[&str]) -> Result<(), LayerError> {
        if ids.len() != texts.len() {
            return input(format!("expected {} texts, found {}", ids.len(), texts.len()));
        }
        let l = self.host.layer(layer)?;
        for (id, t) in ids.iter().zip(texts) {
            let t: String = t.chars().filter(|c| !c.is_control()).take(64).collect();
            if t.is_empty() {
                l.labels.remove(id);
            } else {
                l.labels.insert(*id, t);
            }
        }
        self.state.dirty = true;
        Ok(())
    }

    /// Moves the point with this id (degrees), without loading the layer again: for a point the user drags. In a
    /// clustered layer the clusters are made again (keep the dragged point in a small layer of its own).
    pub fn layer_move_point(&mut self, layer: u32, id: u64, lon: f64, lat: f64) -> Result<bool, LayerError> {
        if !lon.is_finite() || !lat.is_finite() {
            return input("coordinates must be finite numbers");
        }
        let l = self.vector_layer(layer, LayerKind::Points)?;
        let Some(list) = l.index().get(&id).cloned() else { return Ok(false) };
        let (x, y) = lon_lat_to_world(lon, lat.clamp(-85.05, 85.05));
        for i in list {
            let at = l.features[i as usize].points.start as usize * 2;
            l.xy[at] = x;
            l.xy[at + 1] = y;
            if let Some(h) = l.heights.get_mut(i as usize) {
                h.0 = u64::MAX;
            }
            // Its bucket is written again (positions in the bucket's units hold outside its tile too).
            if let Some(b) = l.point_buckets.iter_mut().find(|b| b.nodes.contains(&i)) {
                b.bbox = [b.bbox[0].min(x), b.bbox[1].min(y), b.bbox[2].max(x), b.bbox[3].max(y)];
                b.heights_rev = u64::MAX;
                b.written = [u64::MAX; 5];
            }
        }
        if l.style.cluster.is_some() {
            l.clusters_stale = true;
            l.heights.clear();
        }
        self.state.dirty = true;
        Ok(true)
    }

    /// The zoom level at which a cluster splits into its parts (from [`Map::pick`]); none for no such cluster.
    pub fn cluster_expansion_zoom(&self, layer: u32, cluster: u64) -> Option<u8> {
        let l = self.host.get(layer)?;
        l.clusters.as_ref()?.expansion_zoom(u32::try_from(cluster).ok()?)
    }

    /// Ids of up to `limit` points of a cluster.
    pub fn cluster_leaves(&self, layer: u32, cluster: u64, limit: usize) -> Vec<u64> {
        let Some(l) = self.host.get(layer) else { return Vec::new() };
        let (Some(index), Ok(node)) = (l.clusters.as_ref(), u32::try_from(cluster)) else { return Vec::new() };
        index.leaves(node, limit).into_iter().filter_map(|i| l.features.get(i as usize).map(|f| f.id)).collect()
    }

    /// Registers an image symbol: `width` × `height` RGBA pixels (straight alpha), `ratio` pixels per logical pixel
    /// (it is drawn `width / ratio` logical pixels wide at any zoom and pitch). The same id replaces.
    pub fn symbol_add_image(
        &mut self,
        id: u32,
        rgba: &[u8],
        width: u32,
        height: u32,
        ratio: f32,
    ) -> Result<(), LayerError> {
        self.host.symbols.add_image(id, rgba, width, height, ratio).map_err(LayerError::Input)?;
        self.state.dirty = true;
        Ok(())
    }

    /// Registers a shape symbol `size` logical pixels across (fill and outline `0xRRGGBBAA`; a fill with alpha 0
    /// takes each feature's colour and the layer's stroke colour).
    pub fn symbol_add_shape(
        &mut self,
        id: u32,
        shape: Shape,
        size: f32,
        fill: u32,
        stroke: u32,
        stroke_width: f32,
    ) -> Result<(), LayerError> {
        self.host
            .symbols
            .add_shape(id, shape, size, style::rgba(fill), style::rgba(stroke), stroke_width)
            .map_err(LayerError::Input)?;
        self.state.dirty = true;
        Ok(())
    }

    pub fn symbol_remove(&mut self, id: u32) -> bool {
        self.state.dirty = true;
        self.host.symbols.remove(id)
    }

    /// Metres per logical pixel at the centre of the view (across the screen: in a tilted view, distances up the
    /// screen are foreshortened). For a scale bar.
    pub fn metres_per_pixel(&self) -> f64 {
        self.state.camera.pixel_ratio / self.state.camera.pixels_per_metre()
    }

    /// Height of the ground at a world point (true metres) for host features, from the loaded tile of the highest
    /// level up to the camera's (tiles above it are rarely there).
    fn host_ground(&self, x: f64, y: f64) -> f32 {
        self.host_terrain(x, y).unwrap_or(0.0)
    }

    /// As [`Map::host_ground`]; none where no loaded tile has terrain.
    fn host_terrain(&self, x: f64, y: f64) -> Option<f32> {
        self.ground_lookup()(x, y)
    }

    /// The tile whose terrain holds a world point: the loaded one of the highest level up to `top`.
    fn terrain_tile(&self, x: f64, y: f64, top: u8) -> Option<(TileId, &birdokulo_map_format::TerrainGrid)> {
        (0..=top).rev().find_map(|z| {
            let n = (1u64 << z) as f64;
            let id = TileId::new(z, (x * n).floor() as u32, (y * n).floor() as u32);
            match self.state.tiles.slots.get(&id) {
                Some(crate::Slot::Ready(t)) => t.terrain.as_ref().map(|g| (id, g)),
                _ => None,
            }
        })
    }

    /// Ground heights (true metres; none where no loaded tile has terrain) for many world points of one region, as
    /// [`Map::host_terrain`]: points in the same tile of the top level share its ancestors, so the tiles are searched
    /// once per such tile, not per point.
    fn ground_lookup(&self) -> impl FnMut(f64, f64) -> Option<f32> + '_ {
        let top = (self.state.camera.zoom.ceil().max(0.0) as u8).min(self.state.max_zoom);
        let n = (1u64 << top) as f64;
        let mut last: Option<(TileId, Option<(TileId, &birdokulo_map_format::TerrainGrid)>)> = None;
        move |x, y| {
            let key = TileId::new(top, (x * n).floor() as u32, (y * n).floor() as u32);
            let found = match last {
                Some((k, found)) if k == key => found,
                _ => {
                    let found = self.terrain_tile(x, y, top);
                    last = Some((key, found));
                    found
                }
            };
            found.map(|(id, g)| {
                let (m, e) = ((1u64 << id.z) as f64, EXTENT as f64);
                g.at((x * m - id.x as f64) * e, (y * m - id.y as f64) * e) as f32
            })
        }
    }

    /// Lifts a bucket's vertices onto the ground for the terrain's revision `terrain`; notes whether any lies on
    /// terrain (`Bucket::terrain`).
    fn lift_bucket(&self, b: &mut Bucket, terrain: u64) {
        let mut found = false;
        let mut lookup = self.ground_lookup();
        let mut ground = |(x, y): (f64, f64)| {
            let h = lookup(x, y);
            found |= h.is_some();
            h.unwrap_or(0.0)
        };
        b.fill_height = b.fill.iter().map(|p| ground(b.to_world(p[0], p[1]))).collect();
        b.segment_height =
            b.segments.iter().map(|s| [ground(b.to_world(s[0], s[1])), ground(b.to_world(s[2], s[3]))]).collect();
        b.terrain = found;
        b.heights_rev = terrain;
        if let Some(g) = &mut b.gpu {
            g.height_rev = u64::MAX;
        }
    }

    /// Raster tiles to fetch now, nearest first: `(layer, tile)`. Answer each with [`Map::raster_loaded`] or
    /// [`Map::raster_missing`].
    pub fn raster_requests(&mut self) -> Vec<(u32, TileId)> {
        let zoom = self.state.camera.zoom;
        let mut out = Vec::new();
        let wanted: Vec<(u32, Vec<TileId>)> = self
            .host
            .layers
            .iter()
            .filter(|l| l.style.shown(zoom))
            .filter_map(|l| l.raster.as_ref().map(|r| (l.id, self.raster_tiles(r))))
            .collect();
        for (layer, tiles) in wanted {
            let Ok(l) = self.host.layer(layer) else { continue };
            let Some(r) = &mut l.raster else { continue };
            for id in tiles {
                if r.in_flight >= raster::IN_FLIGHT {
                    break;
                }
                if let std::collections::hash_map::Entry::Vacant(e) = r.tiles.entry(id) {
                    e.insert(raster::Slot::Requested);
                    r.in_flight += 1;
                    out.push((layer, id));
                }
            }
        }
        out
    }

    /// A raster tile's pixels: `width` × `height` RGBA, straight alpha, rows from the top (any size up to 4096).
    pub fn raster_loaded(
        &mut self,
        layer: u32,
        id: TileId,
        rgba: &[u8],
        width: u32,
        height: u32,
    ) -> Result<(), LayerError> {
        if width == 0 || height == 0 || width > raster::MAX_SIDE || height > raster::MAX_SIDE {
            return input(format!("a raster tile is 1 to {} pixels wide and high", raster::MAX_SIDE));
        }
        if rgba.len() != (width * height * 4) as usize {
            return input(format!("expected {} bytes of RGBA, found {}", width * height * 4, rgba.len()));
        }
        let premultiplied: Vec<u8> = rgba
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| {
                let a = p[3] as u32;
                [(p[0] as u32 * a / 255) as u8, (p[1] as u32 * a / 255) as u8, (p[2] as u32 * a / 255) as u8, p[3]]
            })
            .collect();
        let device = &self.gpu.device;
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("birdokulo-map raster tile"),
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        self.gpu.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &premultiplied,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(width * 4), rows_per_image: None },
            wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        );
        let p = &self.gpu.layers;
        let group = draw::Pipelines::image_group(device, &p.texture_layout, &p.sampler, &texture);
        let frame = self.state.frame;
        let l = self.host.layer(layer)?;
        let Some(r) = &mut l.raster else { return Err(LayerError::Kind(l.kind)) };
        r.settle(id);
        r.tiles.insert(id, raster::Slot::Ready { group, last_used: frame });
        r.evict(frame);
        self.state.dirty = true;
        Ok(())
    }

    /// A raster tile the host does not have (nothing is drawn there; its parent stands in if loaded).
    pub fn raster_missing(&mut self, layer: u32, id: TileId) -> Result<(), LayerError> {
        let l = self.host.layer(layer)?;
        let Some(r) = &mut l.raster else { return Err(LayerError::Kind(l.kind)) };
        r.settle(id);
        r.tiles.insert(id, raster::Slot::Missing);
        self.state.dirty = true;
        Ok(())
    }

    /// The tiles of a raster source covering the screen, nearest first (as the map's own, at the source's levels).
    fn raster_tiles(&self, r: &raster::Raster) -> Vec<TileId> {
        let poly = self.state.footprint();
        if poly.len() < 3 {
            return Vec::new();
        }
        let top = (self.state.camera.zoom.floor().max(0.0) as u8).min(r.max_level);
        let (cx, cy, ch) = self.state.camera.position();
        let near = self.state.camera.distance() / self.state.camera.world_pixels();
        let mut out: Vec<(f64, TileId)> = Vec::new();
        let mut stack = vec![TileId::new(0, 0, 0)];
        while let Some(t) = stack.pop() {
            let n = (1u64 << t.z) as f64;
            let rect = [t.x as f64 / n, t.y as f64 / n, (t.x + 1) as f64 / n, (t.y + 1) as f64 / n];
            if !crate::overlaps(&poly, rect) {
                continue;
            }
            let (dx, dy) = (cx.clamp(rect[0], rect[2]) - cx, cy.clamp(rect[1], rect[3]) - cy);
            let dist = (dx * dx + dy * dy + ch * ch).sqrt();
            let wanted = self.state.camera.zoom - (dist / (near * 1.5)).max(1.0).log2();
            let level = (wanted.floor().max(0.0) as u8).min(top);
            if t.z >= level {
                if t.z >= r.min_level {
                    out.push((dist, t));
                }
            } else {
                for (i, j) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    stack.push(TileId::new(t.z + 1, t.x * 2 + i, t.y * 2 + j));
                }
            }
        }
        out.sort_by(|a, b| a.0.total_cmp(&b.0));
        out.truncate(crate::memory::DEFAULT_MAX_TILES);
        out.into_iter().map(|(_, t)| t).collect()
    }

    /// Whether ground heights matter now (terrain shown and the view close enough to see them).
    fn host_heights(&self) -> bool {
        self.state.camera.exaggeration > 0.0
    }

    /// The points and clusters of a point layer this frame shows (on the screen, with their sizes), in drawing
    /// order. With `refresh`, heights older than the terrain are looked up again.
    fn shown_points(&self, l: &Layer, symbols: &symbols::Symbols, heights: &[(u64, f32)]) -> Vec<Shown> {
        let zoom = self.state.camera.zoom;
        let r = self.state.camera.pixel_ratio as f32;
        let proj = Projector::new(&self.state.camera);
        let (w, h) = (self.state.camera.width as f32, self.state.camera.height as f32);
        let all: Vec<u32>;
        let nodes: &[u32] = match l.active_clusters() {
            Some(index) => match index.level(zoom) {
                Some(level) => level,
                None => {
                    all = (0..l.features.len() as u32).collect();
                    &all
                }
            },
            _ => {
                all = (0..l.features.len() as u32).collect();
                &all
            }
        };
        let mut out = Vec::with_capacity(nodes.len().min(65_536));
        for &node in nodes {
            let (x, y, count) = match l.active_clusters() {
                Some(index) => {
                    let n = &index.nodes[node as usize];
                    (n.x, n.y, n.count)
                }
                _ => {
                    let f = &l.features[node as usize];
                    (l.xy[f.points.start as usize * 2], l.xy[f.points.start as usize * 2 + 1], 1)
                }
            };
            let metres = heights.get(node as usize).map_or(0.0, |h| h.1) as f64;
            let Some((sx, sy)) = proj.screen(x, y, metres) else { continue };
            let (sx, sy) = (sx as f32, sy as f32);
            let mut round = true;
            let (half, lift) = if count > 1 {
                let c = l.style.cluster.as_ref().map_or(26.0, |c| c.size);
                let d = c * r * (1.0 + 0.35 * (count as f32).log10());
                ([d / 2.0; 2], 0.0)
            } else {
                let f = &l.features[node as usize];
                let selected = l.selected.contains(&f.id);
                match l.style.token_symbol(f.token).and_then(|s| symbols.get(s)) {
                    Some(s) => {
                        round = false;
                        let k = r * l.style.symbol_scale;
                        let half = [s.size[0] * k / 2.0, s.size[1] * k / 2.0];
                        (half, if l.style.anchor == Anchor::Bottom { half[1] } else { 0.0 })
                    }
                    None => {
                        let radius = if selected { l.style.selected.radius } else { l.style.radius.at(zoom as f32) };
                        ([radius * r; 2], 0.0)
                    }
                }
            };
            if sx + half[0] < 0.0 || sx - half[0] > w || sy + half[1] < 0.0 || sy - half[1] - 2.0 * lift > h {
                continue;
            }
            out.push(Shown { x: sx, y: sy, wx: x, wy: y, metres, half, lift, node, count, round });
        }
        out
    }

    /// Prepares this frame's host layers: rebuilds what changed, culls, writes geometry, and collects the labels
    /// that are to collide with the map's ([`HostFrame::boxes`]).
    pub(crate) fn host_prepare(&mut self) -> HostFrame {
        let mut host = std::mem::take(&mut self.host);
        let mut out = HostFrame::default();
        let zoom = self.state.camera.zoom;
        let ratio = self.state.camera.pixel_ratio as f32;
        host.symbols.set_ratio(ratio);
        let terrain = host.terrain_rev;
        let heights = self.host_heights();
        let poly = self.state.footprint();
        let frame_no = self.state.frame;
        let mut labels = 0usize;
        for l in &mut host.layers {
            if !l.style.shown(zoom) {
                continue;
            }
            let stage = l.stage();
            match l.kind {
                LayerKind::Raster => self.raster_frame(l, &mut out.frame, stage, terrain, heights, frame_no),
                LayerKind::Lines | LayerKind::Polygons => {
                    self.vector_frame(l, &mut out.frame, stage, &poly, terrain, heights);
                }
                LayerKind::Points => {
                    if l.clusters_stale {
                        l.clusters = l
                            .style
                            .cluster
                            .as_ref()
                            .map(|c| cluster::Index::build(&l.points(), c.radius as f64, c.max_zoom));
                        l.clusters_stale = false;
                        l.cluster_level = None;
                        l.heights.clear();
                    }
                    let nodes = l.clusters.as_ref().map_or(l.features.len(), |c| c.nodes.len());
                    l.heights.resize(nodes.max(l.features.len()), (u64::MAX, 0.0));
                    let level = l.active_clusters().and_then(|index| {
                        let z = zoom.floor().max(0.0) as usize;
                        index.level(zoom).map(|nodes| (z, nodes))
                    });
                    match level {
                        // Not clustered at this zoom: from the layer's own buffers, projected on the GPU.
                        None => {
                            self.point_buckets_frame(l, false, &host.symbols, &mut out, stage, &poly, terrain, heights);
                            self.point_labels(l, &host.symbols, &mut out, stage, &mut labels, terrain, None);
                        }
                        // Clustered: the level's points and clusters, from buffers of their own (since 0.3.0).
                        Some((z, nodes)) => {
                            if l.cluster_level.as_ref().is_none_or(|c| c.level != z) {
                                let index = l.clusters.as_ref().expect("clustered");
                                let buckets = PointBucket::build(
                                    nodes.iter().map(|&n| (n, index.nodes[n as usize].x, index.nodes[n as usize].y)),
                                );
                                let mut singles: Vec<u32> =
                                    nodes.iter().copied().filter(|&n| n < index.leaves).collect();
                                singles.sort_unstable();
                                l.cluster_level = Some(ClusterLevel { level: z, buckets, singles });
                            }
                            self.point_buckets_frame(l, true, &host.symbols, &mut out, stage, &poly, terrain, heights);
                            let singles = l.cluster_level.as_mut().map(|c| std::mem::take(&mut c.singles));
                            self.point_labels(
                                l,
                                &host.symbols,
                                &mut out,
                                stage,
                                &mut labels,
                                terrain,
                                singles.as_deref(),
                            );
                            if let (Some(c), Some(singles)) = (l.cluster_level.as_mut(), singles) {
                                c.singles = singles;
                            }
                        }
                    }
                }
            }
        }
        self.host = host;
        out
    }

    /// A point's label, if it has one, as a candidate among the map's labels; `tested`: left out where hills or
    /// buildings hide its point (the map's label occlusion, `labels.rs`).
    #[allow(clippy::too_many_arguments)]
    fn point_label(
        &mut self,
        l: &Layer,
        f: &Feature,
        s: &Shown,
        out: &mut HostFrame,
        stage: Stage,
        labels: &mut usize,
        tested: bool,
    ) {
        let style = &l.style;
        let Some(text) = l.labels.get(&f.id) else { return };
        if *labels >= MAX_HOST_LABELS || (self.state.camera.zoom as f32) < style.label.min_zoom {
            return;
        }
        *labels += 1;
        let r = self.state.camera.pixel_ratio as f32;
        let px = style.label.size * r;
        let (_, width) = text::shape(&mut self.atlas, text, px, 0.0);
        let cy = s.y - s.lift;
        let gap = 3.0 * r + width / 2.0 + s.half[0];
        let centres = [(s.x + gap, cy), (s.x - gap, cy)];
        let exaggeration = self.state.camera.exaggeration;
        let rect = |(x, y): (f32, f32)| {
            [x - width / 2.0 - 2.0, y + px * 0.35 - px * 0.95, x + width / 2.0 + 2.0, y + px * 0.35 + px * 0.3]
        };
        out.boxes.push(HostBox {
            over: style.label.over,
            options: [rect(centres[0]), rect(centres[1])],
            placed: None,
            world: tested.then_some((s.wx, s.wy)),
        });
        out.labels.push(PendingLabel {
            stage,
            text: text.clone(),
            px,
            color: style.label.color,
            halo: style.label.halo,
            centres,
            key: label_key(l.id, f.id, text),
            world: (s.wx, s.wy, s.metres * exaggeration),
            at: (s.x, s.y),
        });
    }

    /// A point layer's buckets on the screen – of its points, or (`clustered`) of the level it clusters at now –,
    /// written as needed, one draw each, and one for the counts of each bucket's clusters (drawn after every disc
    /// of the layer).
    #[allow(clippy::too_many_arguments)]
    fn point_buckets_frame(
        &mut self,
        l: &mut Layer,
        clustered: bool,
        symbols: &symbols::Symbols,
        out: &mut HostFrame,
        stage: Stage,
        poly: &[(f64, f64)],
        terrain: u64,
        heights: bool,
    ) {
        if poly.len() < 3 {
            return;
        }
        if !clustered && l.point_buckets_stale {
            l.point_buckets =
                PointBucket::build(l.points().into_iter().enumerate().map(|(i, (x, y))| (i as u32, x, y)));
            l.point_buckets_stale = false;
        }
        let r = self.state.camera.pixel_ratio as f32;
        let tested = depth_tested(&self.state.camera, l.style.depth_test);
        let depth = depth_params(&self.state.camera, tested);
        let radius = l.style.radius.at(self.state.camera.zoom as f32) * r;
        // Symbols reach beyond their points: buckets are taken that far around the visible ground.
        let margin = 128.0 * self.state.camera.pixel_ratio / self.state.camera.world_pixels();
        let mut buckets = match (clustered, l.cluster_level.as_mut()) {
            (true, Some(c)) => std::mem::take(&mut c.buckets),
            (true, None) => return,
            (false, _) => std::mem::take(&mut l.point_buckets),
        };
        let cluster = l.style.cluster.clone().unwrap_or_default();
        let mut counts = Vec::new();
        for b in &mut buckets {
            let bbox = [b.bbox[0] - margin, b.bbox[1] - margin, b.bbox[2] + margin, b.bbox[3] + margin];
            if !crate::overlaps(poly, bbox) {
                continue;
            }
            if heights && b.heights_rev != terrain {
                for (k, &node) in b.nodes.iter().enumerate() {
                    let (x, y) = node_xy(l, node, clustered);
                    let h = self.host_ground(x, y);
                    b.heights[k] = h;
                    // Picking projects on the CPU with the same heights.
                    if let Some(slot) = l.heights.get_mut(node as usize) {
                        *slot = (terrain, h);
                    }
                }
                b.heights_rev = terrain;
            }
            let rev = [l.style_rev, symbols.rev, b.heights_rev, r.to_bits() as u64, self.atlas.generation];
            if b.buffer.is_none() || b.written != rev {
                let mut bytes = Vec::with_capacity(b.nodes.len() * draw::POINT_LEN as usize);
                let mut glyphs = Vec::new();
                for (k, &node) in b.nodes.iter().enumerate() {
                    let (x, y) = node_xy(l, node, clustered);
                    let at = tile_units(b.tile, x, y);
                    let pos = [at[0], at[1], b.heights[k]];
                    let count = match l.clusters.as_ref() {
                        Some(index) if clustered => index.nodes[node as usize].count,
                        _ => 1,
                    };
                    if count > 1 {
                        let half = cluster.size * (1.0 + 0.35 * (count as f32).log10()) / 2.0;
                        let mode = if cluster.ring { 1.0 } else { 0.0 };
                        let (fill, stroke) = (cluster.color, [255, 255, 255, 235]);
                        put_point(&mut bytes, pos, [half; 2], 0.0, mode, [0.0; 4], fill, stroke, 2.0);
                        // The count, laid out from (0, 0) (`text::layout` puts the pen's start at x − width / 2 and
                        // the baseline at y + 0.35 px, each rounded): the shader adds the point's place on the
                        // screen, 0.1 px below it as on the CPU before 0.3.0, and rounds as the CPU does.
                        let px = (11.0 + 1.5 * (count as f32).log10()) * r;
                        let label = count_text(count);
                        let (_, width) = text::shape(&mut self.atlas, &label, px, 0.0);
                        let (quads, _) = text::layout(
                            &mut self.atlas,
                            &label,
                            px,
                            0.0,
                            width / 2.0,
                            -0.35 * px,
                            cluster.text,
                            [0; 4],
                        );
                        for quad in quads.as_chunks::<6>().0 {
                            put_glyph(&mut glyphs, pos, [-width / 2.0, 0.45 * px], quad);
                        }
                    } else {
                        let f = &l.features[node as usize];
                        let (mode, uv, fill, stroke) = point_look(l, f, symbols);
                        let (half, lift) = point_size(l, f, symbols);
                        put_point(&mut bytes, pos, half, lift, mode, uv, fill, stroke, l.style.stroke_width);
                    }
                }
                let device = &self.gpu.device;
                let queue = &self.gpu.queue;
                let write = |slot: &mut Option<wgpu::Buffer>, bytes: &[u8], label: &str| match slot {
                    _ if bytes.is_empty() => *slot = None,
                    Some(buffer) if buffer.size() == bytes.len() as u64 => queue.write_buffer(buffer, 0, bytes),
                    _ => *slot = Some(draw::buffer(device, label, bytes, wgpu::BufferUsages::VERTEX)),
                };
                write(&mut b.buffer, &bytes, "birdokulo-map layer points");
                write(&mut b.glyphs, &glyphs, "birdokulo-map layer cluster counts");
                b.glyph_count = (glyphs.len() as u64 / draw::GLYPH_LEN) as u32;
                b.written = rev;
            }
            let Some(buffer) = b.buffer.clone() else { continue };
            let uniform =
                out.frame.uniform(&self.state.camera.tile_matrix(b.tile), [radius, r, 1.0, 0.0], [0.0; 4], depth);
            out.frame.items[stage as usize].push(Item::Points {
                depth: tested,
                uniform,
                buffer,
                range: 0..b.nodes.len() as u32,
            });
            if let Some(glyphs) = &b.glyphs {
                counts.push(Item::Glyphs { depth: tested, uniform, buffer: glyphs.clone(), count: b.glyph_count });
            }
        }
        out.frame.items[stage as usize].extend(counts);
        match (clustered, l.cluster_level.as_mut()) {
            (true, Some(c)) => c.buckets = buckets,
            _ => l.point_buckets = buckets,
        }
    }

    /// Labels of a point layer drawn from its buckets: only the labelled points are projected on the CPU (their
    /// labels collide with the map's on the CPU), in input order (as the points are drawn); with `only` (sorted),
    /// only those features – the single points of a cluster level.
    #[allow(clippy::too_many_arguments)]
    fn point_labels(
        &mut self,
        l: &mut Layer,
        symbols: &symbols::Symbols,
        out: &mut HostFrame,
        stage: Stage,
        labels: &mut usize,
        terrain: u64,
        only: Option<&[u32]>,
    ) {
        if l.labels.is_empty() || *labels >= MAX_HOST_LABELS || (self.state.camera.zoom as f32) < l.style.label.min_zoom
        {
            return;
        }
        l.index();
        let mut order: Vec<u32> = match only {
            // Fewer single points than labels (a cluster level far out): those with a label.
            Some(only) if only.len() < l.labels.len() => {
                only.iter().copied().filter(|&i| l.labels.contains_key(&l.features[i as usize].id)).collect()
            }
            _ => l
                .labels
                .keys()
                .filter_map(|id| l.index.get(id))
                .flatten()
                .copied()
                .filter(|i| only.is_none_or(|o| o.binary_search(i).is_ok()))
                .collect(),
        };
        order.sort_unstable();
        let proj = Projector::new(&self.state.camera);
        let tested = depth_tested(&self.state.camera, l.style.depth_test);
        let r = self.state.camera.pixel_ratio as f32;
        let (w, h) = (self.state.camera.width as f32, self.state.camera.height as f32);
        let heights = self.host_heights();
        for i in order {
            if *labels >= MAX_HOST_LABELS {
                break;
            }
            let f = &l.features[i as usize];
            let (x, y) = (l.xy[f.points.start as usize * 2], l.xy[f.points.start as usize * 2 + 1]);
            // Heights looked up once per terrain revision (as for picking).
            let metres = match l.heights.get(i as usize) {
                _ if !heights => 0.0,
                Some(&(rev, h)) if rev == terrain => h as f64,
                _ => {
                    let h = self.host_ground(x, y);
                    if let Some(slot) = l.heights.get_mut(i as usize) {
                        *slot = (terrain, h);
                    }
                    h as f64
                }
            };
            let Some((sx, sy)) = proj.screen(x, y, metres) else { continue };
            let (sx, sy) = (sx as f32, sy as f32);
            let (half, lift) = point_size(l, f, symbols);
            let half = if half[0] < 0.0 {
                [l.style.radius.at(self.state.camera.zoom as f32) * r; 2]
            } else {
                half.map(|v| v * r)
            };
            let lift = lift * r;
            if sx + half[0] < 0.0 || sx - half[0] > w || sy + half[1] < 0.0 || sy - half[1] - 2.0 * lift > h {
                continue;
            }
            let s = Shown { x: sx, y: sy, wx: x, wy: y, metres, half, lift, node: i, count: 1, round: true };
            self.point_label(l, f, &s, out, stage, labels, tested);
        }
    }

    /// Buckets of a line or polygon layer on the screen: built, lifted onto the terrain and coloured as needed; in 3D
    /// draped – cut along the terrain's grid (`Bucket::drape`, since 0.3.0) –, in 2D as they are.
    fn vector_frame(
        &self,
        l: &mut Layer,
        frame: &mut Frame,
        stage: Stage,
        poly: &[(f64, f64)],
        terrain: u64,
        heights: bool,
    ) {
        if poly.len() < 3 {
            return;
        }
        let polygons = l.kind == LayerKind::Polygons;
        if l.buckets_stale {
            l.buckets = geometry::build(&l.features, &l.xy, &l.ends, polygons);
            l.buckets_stale = false;
        }
        let device = &self.gpu.device;
        let queue = &self.gpu.queue;
        let r = self.state.camera.pixel_ratio as f32;
        let zoom = self.state.camera.zoom as f32;
        let style = &l.style;
        let (width, selected_width) = if polygons {
            (style.stroke_width * r, style.selected.width * r)
        } else {
            (style.width.at(zoom) * r, style.selected.width * r)
        };
        let tested = depth_tested(&self.state.camera, style.depth_test);
        let depth = depth_params(&self.state.camera, tested);
        let mut fills = Vec::new();
        let mut lines = Vec::new();
        let finest = self.state.max_zoom;
        for b in &mut l.buckets {
            if !crate::overlaps(poly, b.bbox) {
                continue;
            }
            if heights && b.heights_rev != terrain {
                self.lift_bucket(b, terrain);
            }
            // On terrain: draped, again when the terrain changes.
            let draped = heights && b.terrain;
            if draped && b.draped.as_ref().is_none_or(|d| d.heights_rev != terrain) {
                let mut lookup = self.ground_lookup();
                let (n, e) = ((1u64 << b.tile.z) as f64, EXTENT as f64);
                let (tx, ty) = (b.tile.x as f64, b.tile.y as f64);
                let mut d = b.drape(finest, DRAPE_TOLERANCE_METRES, |u, v| {
                    lookup((tx + u / e) / n, (ty + v / e) / n).unwrap_or(0.0)
                });
                d.heights_rev = terrain;
                b.draped = Some(Box::new(d));
            }
            let b: &mut Bucket = if draped { b.draped.as_deref_mut().expect("draped") } else { b };
            let fill_geometry = |b: &Bucket| {
                let mut v = Vec::with_capacity(b.fill.len() * 12);
                for (i, p) in b.fill.iter().enumerate() {
                    put_f32(&mut v, &[p[0], p[1], b.fill_height.get(i).copied().unwrap_or(0.0)]);
                }
                v
            };
            let segment_geometry = |b: &Bucket| {
                let mut v = Vec::with_capacity(b.segments.len() * 24);
                for (i, s) in b.segments.iter().enumerate() {
                    let h = b.segment_height.get(i).copied().unwrap_or([0.0; 2]);
                    put_f32(&mut v, &[s[0], s[1], h[0], s[2], s[3], h[1]]);
                }
                v
            };
            let fill_style = |b: &Bucket| -> Vec<u8> {
                b.fill_feature
                    .iter()
                    .flat_map(|fi| {
                        let f = &l.features[*fi as usize];
                        if l.selected.contains(&f.id) { style.selected.color } else { style.token_color(f.token) }
                    })
                    .collect()
            };
            let segment_style = |b: &Bucket| -> Vec<u8> {
                b.segment_feature
                    .iter()
                    .enumerate()
                    .flat_map(|(i, fi)| {
                        let f = &l.features[*fi as usize];
                        let selected = l.selected.contains(&f.id);
                        let c = match (polygons, selected) {
                            (true, true) => style.selected.stroke,
                            (true, false) => style.stroke,
                            (false, true) => style.selected.color,
                            (false, false) => style.token_color(f.token),
                        };
                        // Cuts of a draped line: its ends there are not lengthened (`vs_layer_segment`).
                        let cuts = b.segment_cuts.get(i).copied().unwrap_or(0);
                        let cut = |bit: u8| if cuts & bit != 0 { 255 } else { 0 };
                        [c[0], c[1], c[2], c[3], if selected { 255 } else { 0 }, cut(1), cut(2), 0]
                    })
                    .collect()
            };
            let usage = wgpu::BufferUsages::VERTEX;
            if b.gpu.is_none() {
                let some = |bytes: Vec<u8>, label, usage| {
                    (!bytes.is_empty()).then(|| draw::buffer(device, label, &bytes, usage))
                };
                b.gpu = Some(BucketGpu {
                    fill_geometry: some(fill_geometry(b), "birdokulo-map layer fill", usage),
                    fill_style: some(fill_style(b), "birdokulo-map layer fill colours", usage),
                    fill_index: some(
                        b.fill_index.iter().flat_map(|i| i.to_le_bytes()).collect(),
                        "birdokulo-map layer fill indices",
                        wgpu::BufferUsages::INDEX,
                    ),
                    segment_geometry: some(segment_geometry(b), "birdokulo-map layer segments", usage),
                    segment_style: some(segment_style(b), "birdokulo-map layer segment colours", usage),
                    style_rev: l.style_rev,
                    height_rev: b.heights_rev,
                });
            }
            let Some(g) = &b.gpu else { continue };
            if g.height_rev != b.heights_rev {
                if let Some(buf) = &g.fill_geometry {
                    queue.write_buffer(buf, 0, &fill_geometry(b));
                }
                if let Some(buf) = &g.segment_geometry {
                    queue.write_buffer(buf, 0, &segment_geometry(b));
                }
            }
            if g.style_rev != l.style_rev {
                if let Some(buf) = &g.fill_style {
                    queue.write_buffer(buf, 0, &fill_style(b));
                }
                if let Some(buf) = &g.segment_style {
                    queue.write_buffer(buf, 0, &segment_style(b));
                }
            }
            let heights_rev = b.heights_rev;
            let Some(g) = &mut b.gpu else { continue };
            (g.height_rev, g.style_rev) = (heights_rev, l.style_rev);
            let matrix = self.state.camera.tile_matrix(b.tile);
            if let (Some(geometry), Some(colours), Some(index)) = (&g.fill_geometry, &g.fill_style, &g.fill_index) {
                let uniform = frame.uniform(&matrix, [0.0, 0.0, style.opacity, 0.0], [0.0; 4], depth);
                fills.push(Item::Fill {
                    depth: tested,
                    uniform,
                    geometry: geometry.clone(),
                    style: colours.clone(),
                    index: index.clone(),
                    count: b.fill_index.len() as u32,
                });
            }
            if let (Some(geometry), Some(colours)) = (&g.segment_geometry, &g.segment_style)
                && (width > 0.0 || selected_width > 0.0)
            {
                let uniform = frame.uniform(&matrix, [width, selected_width, 1.0, 0.0], [0.0; 4], depth);
                lines.push(Item::Segments {
                    depth: tested,
                    uniform,
                    geometry: geometry.clone(),
                    style: colours.clone(),
                    count: b.segments.len() as u32,
                });
            }
        }
        frame.items[stage as usize].extend(fills);
        frame.items[stage as usize].extend(lines);
    }

    fn raster_frame(&self, l: &mut Layer, frame: &mut Frame, stage: Stage, terrain: u64, heights: bool, frame_no: u64) {
        let opacity = l.style.opacity;
        let tested = depth_tested(&self.state.camera, l.style.depth_test);
        let depth = depth_params(&self.state.camera, tested);
        let Some(r) = &mut l.raster else { return };
        let tiles = self.raster_tiles(r);
        let rev = if heights { terrain } else { u64::MAX - 1 };
        for id in tiles {
            let Some((group, uv)) = r.source(id, frame_no) else { continue };
            let entry = r.meshes.get_mut(&id);
            let mesh = match entry {
                Some(m) if m.0 == rev => {
                    m.2 = frame_no;
                    m.1.clone()
                }
                _ => {
                    let n = (1u64 << id.z) as f64;
                    let e = EXTENT as f64;
                    let mut v = Vec::with_capacity((draw::GRID * draw::GRID * 12) as usize);
                    for j in 0..draw::GRID {
                        for i in 0..draw::GRID {
                            let (u, w) = (i as f64 * e / 16.0, j as f64 * e / 16.0);
                            let h = if heights {
                                self.host_ground((id.x as f64 + u / e) / n, (id.y as f64 + w / e) / n)
                            } else {
                                0.0
                            };
                            put_f32(&mut v, &[u as f32, w as f32, h]);
                        }
                    }
                    let buffer =
                        draw::buffer(&self.gpu.device, "birdokulo-map raster mesh", &v, wgpu::BufferUsages::VERTEX);
                    r.meshes.insert(id, (rev, buffer.clone(), frame_no));
                    buffer
                }
            };
            let uniform = frame.uniform(&self.state.camera.tile_matrix(id), [0.0, 0.0, opacity, 0.0], uv, depth);
            frame.items[stage as usize].push(Item::Raster { depth: tested, uniform, mesh, group });
        }
        r.evict(frame_no);
    }

    /// Finishes this frame's host layers once the map's labels are placed: the labels that found room, then
    /// everything to the GPU.
    pub(crate) fn host_finish(&mut self, mut f: HostFrame) {
        // Host labels fade as the map's (since 0.3.0): by the step its labels just took, with its duration, at once
        // where they showed at once.
        let (dt, fresh) = self.state.fades.step;
        let duration = self.state.fades.duration_ms;
        let camera = self.state.camera;
        let mut fading = false;
        for stage in 0..3 {
            let mut quads = Vec::new();
            let mut placed = Vec::new();
            for (b, l) in f.boxes.iter().zip(&f.labels).filter(|(_, l)| l.stage as usize == stage) {
                let Some(i) = b.placed else { continue };
                let (x, y) = l.centres[i];
                let start = quads.len();
                let (q, _) = text::layout(&mut self.atlas, &l.text, l.px, 0.0, x, y, l.color, l.halo);
                quads.extend(q);
                placed.push(Placed::new(l.key, start..quads.len(), l.world, l.at));
            }
            let fades = &mut self.host.fades[stage];
            fades.duration_ms = duration;
            if fresh {
                fades.reset();
            }
            fading |= fades.apply(&camera, placed, &mut quads, dt);
            fades.last.clone_from(&quads);
            if !quads.is_empty() {
                let start = f.frame.text.len() as u32;
                f.frame.add_text(quads, 0.0);
                f.frame.items[stage].push(Item::Text { range: start..f.frame.text.len() as u32 });
            }
        }
        // The map keeps animating while they fade (also when its own labels do not).
        self.state.fades.others_fading = fading;
        if fading {
            self.state.motion.set_fading(true);
        }
        self.gpu.layers.upload_symbols(&self.gpu.queue, &mut self.host.symbols);
        self.gpu.layers.upload(&self.gpu.device, &self.gpu.queue, f.frame);
    }

    /// Features of the host's layers at a screen point (logical pixels) within `radius` logical pixels, topmost
    /// first (layers in reverse drawing order, later features first); for clusters up to `max_leaves` of their
    /// points' ids. As the map is drawn now: tilted and turned views included.
    pub fn pick(&self, x: f64, y: f64, radius: f64, max_leaves: usize) -> Vec<Hit> {
        let r = self.state.camera.pixel_ratio;
        let (px, py) = (x * r, y * r);
        let radius = if radius.is_finite() { radius.max(0.0) * r } else { 0.0 };
        let zoom = self.state.camera.zoom;
        let proj = Projector::new(&self.state.camera);
        let mut order: Vec<&Layer> = self.host.layers.iter().filter(|l| l.style.shown(zoom)).collect();
        order.sort_by_key(|l| l.stage() as u8);
        let mut out: Vec<Hit> = Vec::new();
        let mut seen: HashSet<(u32, u64)> = HashSet::new();
        for l in order.into_iter().rev() {
            match l.kind {
                LayerKind::Raster => {}
                LayerKind::Points => {
                    let clustered = l.active_clusters();
                    for s in self.shown_points(l, &self.host.symbols, &l.heights).iter().rev() {
                        let (cx, cy) = (s.x as f64, (s.y - s.lift) as f64);
                        let (hx, hy) = (s.half[0] as f64 + radius, s.half[1] as f64 + radius);
                        if (px - cx).abs() > hx || (py - cy).abs() > hy {
                            continue;
                        }
                        if s.round && (px - cx).hypot(py - cy) > hx {
                            continue;
                        }
                        if s.count > 1
                            && let Some(index) = clustered
                        {
                            out.push(Hit {
                                layer: l.id,
                                id: s.node as u64,
                                kind: HitKind::Cluster,
                                count: s.count,
                                expansion_zoom: index.expansion_zoom(s.node),
                                leaves: index
                                    .leaves(s.node, max_leaves)
                                    .into_iter()
                                    .map(|i| l.features[i as usize].id)
                                    .collect(),
                            });
                        } else {
                            let id = l.features[s.node as usize].id;
                            if seen.insert((l.id, id)) {
                                out.push(Hit {
                                    layer: l.id,
                                    id,
                                    kind: HitKind::Point,
                                    count: 1,
                                    expansion_zoom: None,
                                    leaves: Vec::new(),
                                });
                            }
                        }
                    }
                }
                LayerKind::Lines | LayerKind::Polygons => {
                    let polygons = l.kind == LayerKind::Polygons;
                    let half = if polygons {
                        l.style.stroke_width.max(l.style.selected.width) as f64 * r / 2.0
                    } else {
                        l.style.width.at(zoom as f32).max(l.style.selected.width) as f64 * r / 2.0
                    };
                    let reach = radius + half;
                    // The world box around the point (none above the horizon: test every bucket).
                    let corners = [
                        (px - reach, py - reach),
                        (px + reach, py - reach),
                        (px + reach, py + reach),
                        (px - reach, py + reach),
                    ];
                    let world: Option<Vec<(f64, f64)>> =
                        corners.iter().map(|&(a, b)| self.state.camera.to_world(a, b)).collect();
                    let near = world.map(|w| {
                        w.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, p| {
                            [b[0].min(p.0), b[1].min(p.1), b[2].max(p.0), b[3].max(p.1)]
                        })
                    });
                    let ground = self.state.camera.to_world(px, py);
                    let mut found: Vec<u32> = Vec::new();
                    // Buckets are built when first drawn; after a change not yet drawn, build them here.
                    let built;
                    let buckets = if l.buckets_stale {
                        built = geometry::build(&l.features, &l.xy, &l.ends, polygons);
                        &built
                    } else {
                        &l.buckets
                    };
                    let draped = self.host_heights();
                    for b in buckets {
                        // In 3D as drawn: draped (once drawn so).
                        let b = match &b.draped {
                            Some(d) if draped && b.terrain => d,
                            _ => b,
                        };
                        if let Some(n) = near {
                            let pad = (n[2] - n[0]).max(n[3] - n[1]);
                            if b.bbox[2] < n[0] - pad
                                || b.bbox[0] > n[2] + pad
                                || b.bbox[3] < n[1] - pad
                                || b.bbox[1] > n[3] + pad
                            {
                                continue;
                            }
                        }
                        let mut last = u32::MAX;
                        let mut near_line = false;
                        for (i, s) in b.segments.iter().enumerate() {
                            let fi = b.segment_feature[i];
                            if fi != last {
                                if near_line {
                                    found.push(last);
                                }
                                (last, near_line) = (fi, false);
                            }
                            if near_line {
                                continue;
                            }
                            let h = b.segment_height.get(i).copied().unwrap_or([0.0; 2]);
                            let (a, c) = (b.to_world(s[0], s[1]), b.to_world(s[2], s[3]));
                            if let (Some(sa), Some(sc)) =
                                (proj.screen(a.0, a.1, h[0] as f64), proj.screen(c.0, c.1, h[1] as f64))
                                && geometry::segment_distance((px, py), sa, sc) <= reach
                            {
                                near_line = true;
                            }
                        }
                        if near_line {
                            found.push(last);
                        }
                        if polygons && let Some((gx, gy)) = ground {
                            for &fi in &b.features {
                                if gx >= b.bbox[0]
                                    && gx <= b.bbox[2]
                                    && gy >= b.bbox[1]
                                    && gy <= b.bbox[3]
                                    && geometry::polygon_contains(&l.features[fi as usize], &l.xy, &l.ends, gx, gy)
                                {
                                    found.push(fi);
                                }
                            }
                        }
                    }
                    found.sort_unstable();
                    found.dedup();
                    for fi in found.into_iter().rev() {
                        let id = l.features[fi as usize].id;
                        if seen.insert((l.id, id)) {
                            let kind = if polygons { HitKind::Polygon } else { HitKind::Line };
                            out.push(Hit { layer: l.id, id, kind, count: 1, expansion_zoom: None, leaves: Vec::new() });
                        }
                    }
                }
            }
        }
        out
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;
