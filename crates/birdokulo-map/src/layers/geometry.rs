// SPDX-License-Identifier: MIT
//! Lines and polygons of a host layer, cut into buckets (the tile of level [`BUCKET_ZOOM`] under the middle of each
//! feature's box): coordinates relative to the bucket in its tile units (`f32`, exact enough at every zoom, and the
//! camera's matrix for that tile is built in `f64`), polygons triangulated (holes included), lines and
//! outlines as segments the shader widens on the screen.
//!
//! In 3D a bucket is draped on the terrain (since 0.3.0, [`Bucket::drape`]): its triangles and segments are cut
//! along the terrain's grid – the cells of the finest terrain tiles and their diagonals, which hold the grids of every
//! coarser level too – so that every vertex lifted onto the ground lies where the ground bends, and nothing runs
//! straight through a hill.

use std::collections::BTreeMap;

use birdokulo_map_format::{EXTENT, TERRAIN_SIZE, TileId};

/// Level of the tiles features are grouped by.
pub const BUCKET_ZOOM: u8 = 10;

/// A feature of a host layer: its points (`Layer::xy`, pairs) and, for lines and polygons, its rings or parts
/// (`Layer::ends`, the end of each in points).
#[derive(Clone, Debug)]
pub struct Feature {
    pub id: u64,
    pub token: u32,
    pub points: std::ops::Range<u32>,
    pub parts: std::ops::Range<u32>,
}

/// GPU buffers of a bucket (created when first drawn).
#[derive(Debug)]
pub struct BucketGpu {
    pub fill_geometry: Option<wgpu::Buffer>,
    pub fill_style: Option<wgpu::Buffer>,
    pub fill_index: Option<wgpu::Buffer>,
    pub segment_geometry: Option<wgpu::Buffer>,
    pub segment_style: Option<wgpu::Buffer>,
    /// The layer's style revision and terrain revision the buffers hold.
    pub style_rev: u64,
    pub height_rev: u64,
}

#[derive(Debug)]
pub struct Bucket {
    pub tile: TileId,
    /// World box of its features (`x0, y0, x1, y1`).
    pub bbox: [f64; 4],
    /// Indices of its features in the layer.
    pub features: Vec<u32>,
    /// Triangles: vertices in tile units, the feature of each vertex, indices.
    pub fill: Vec<[f32; 2]>,
    pub fill_feature: Vec<u32>,
    pub fill_index: Vec<u32>,
    /// Segments in tile units and the feature of each; the first segment of each feature in `features` order.
    pub segments: Vec<[f32; 4]>,
    pub segment_feature: Vec<u32>,
    /// Ends of segments that are cuts of a draped bucket, not joints (bit 0 the start, bit 1 the end): not
    /// lengthened by the shader, so that a translucent line does not overlap itself there. Empty: none.
    pub segment_cuts: Vec<u8>,
    /// Ground heights (metres, true) of fill vertices and segment ends, for `heights_rev`.
    pub fill_height: Vec<f32>,
    pub segment_height: Vec<[f32; 2]>,
    pub heights_rev: u64,
    /// Whether any of its vertices lies on terrain (at `heights_rev`): only then is it draped.
    pub terrain: bool,
    pub gpu: Option<BucketGpu>,
    /// The bucket cut along the terrain's grid, for 3D (built when first drawn there; [`Bucket::drape`]).
    pub draped: Option<Box<Bucket>>,
}

/// Cells of the terrain grid a feature's box spans at most per side when draped: larger features are cut along a
/// coarser grid (a power of two of the finest), so that a polygon of a country does not become millions of
/// triangles.
pub const MAX_DRAPE_CELLS: f64 = 256.0;

impl Bucket {
    /// Tile units of this bucket → world coordinates.
    pub fn to_world(&self, u: f32, v: f32) -> (f64, f64) {
        let n = (1u64 << self.tile.z) as f64;
        let e = EXTENT as f64;
        ((self.tile.x as f64 + u as f64 / e) / n, (self.tile.y as f64 + v as f64 / e) / n)
    }
}

impl Bucket {
    /// The bucket draped on the terrain: cut along the terrain's grid – the cells (and their diagonals, as
    /// `TerrainGrid::at` splits them) of the terrain of tiles of level `finest`, or of a coarser level for features
    /// spanning more than [`MAX_DRAPE_CELLS`] of them – where the ground departs from the straight edge or the flat
    /// triangle by more than `tolerance` metres; heights from `ground` (tile units of the bucket → true metres).
    /// A segment gets the points where it crosses the grid, the worst first, recursively, while the ground departs
    /// from the straight line by more than the tolerance (as the preparation cuts the map's own lines); a triangle
    /// is clipped into the cells it covers (columns, rows, diagonal) and kept whole where no corner of a piece
    /// departs from its plane by more than the tolerance.
    pub fn drape(&self, finest: u8, tolerance: f32, mut ground: impl FnMut(f64, f64) -> f32) -> Bucket {
        let finest_step =
            EXTENT as f64 / (TERRAIN_SIZE - 1) as f64 / (finest.saturating_sub(self.tile.z) as f64).exp2();
        // The box of each feature (tile units), from its vertices and segments.
        let mut boxes: std::collections::HashMap<u32, [f64; 4]> = std::collections::HashMap::new();
        let mut grow = |fi: u32, x: f32, y: f32| {
            let b = boxes.entry(fi).or_insert([f64::MAX, f64::MAX, f64::MIN, f64::MIN]);
            let (x, y) = (x as f64, y as f64);
            *b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
        };
        for (p, fi) in self.fill.iter().zip(&self.fill_feature) {
            grow(*fi, p[0], p[1]);
        }
        for (s, fi) in self.segments.iter().zip(&self.segment_feature) {
            grow(*fi, s[0], s[1]);
            grow(*fi, s[2], s[3]);
        }
        let mut steps: std::collections::HashMap<u32, f64> = std::collections::HashMap::new();
        let mut step_of = |fi: u32| {
            *steps.entry(fi).or_insert_with(|| {
                let b = boxes.get(&fi).copied().unwrap_or([0.0; 4]);
                let size = (b[2] - b[0]).max(b[3] - b[1]).max(0.0);
                let mut step = finest_step;
                while size / step > MAX_DRAPE_CELLS {
                    step *= 2.0;
                }
                step
            })
        };
        let mut out = Bucket {
            tile: self.tile,
            bbox: self.bbox,
            features: self.features.clone(),
            fill: Vec::with_capacity(self.fill.len()),
            fill_feature: Vec::with_capacity(self.fill.len()),
            fill_index: Vec::with_capacity(self.fill_index.len()),
            segments: Vec::with_capacity(self.segments.len()),
            segment_feature: Vec::with_capacity(self.segments.len()),
            segment_cuts: Vec::with_capacity(self.segments.len()),
            fill_height: Vec::with_capacity(self.fill.len()),
            segment_height: Vec::with_capacity(self.segments.len()),
            heights_rev: u64::MAX,
            terrain: true,
            gpu: None,
            draped: None,
        };
        let tolerance = tolerance as f64;
        let mut pieces: Vec<Poly> = Vec::new();
        let mut heights: Vec<f64> = Vec::new();
        for tri in self.fill_index.as_chunks::<3>().0 {
            let fi = self.fill_feature[tri[0] as usize];
            let step = step_of(fi);
            let corner = |i: u32| {
                let p = self.fill[i as usize];
                [p[0] as f64, p[1] as f64]
            };
            let t = [corner(tri[0]), corner(tri[1]), corner(tri[2])];
            let th = t.map(|p| ground(p[0], p[1]) as f64);
            pieces.clear();
            clip_triangle(t, step, |poly| pieces.push(*poly));
            // The plane through the corners: is any piece's corner further from it than the tolerance?
            let plane = Plane::new(t, th);
            heights.clear();
            let mut flat = true;
            for poly in &pieces {
                for p in &poly.0[..poly.1] {
                    let h = ground(p[0], p[1]) as f64;
                    flat &= plane.is_none_or(|plane| (plane.at(*p) - h).abs() <= tolerance);
                    heights.push(h);
                }
            }
            if flat || pieces.is_empty() {
                let base = out.fill.len() as u32;
                for (p, h) in t.iter().zip(th) {
                    out.fill.push([p[0] as f32, p[1] as f32]);
                    out.fill_height.push(h as f32);
                }
                out.fill_feature.extend([fi; 3]);
                out.fill_index.extend_from_slice(&[base, base + 1, base + 2]);
                continue;
            }
            let mut h = heights.iter();
            for poly in &pieces {
                let base = out.fill.len() as u32;
                for p in &poly.0[..poly.1] {
                    out.fill.push([p[0] as f32, p[1] as f32]);
                    out.fill_height.push(*h.next().expect("a height per corner") as f32);
                }
                out.fill_feature.extend(std::iter::repeat_n(fi, poly.1));
                for k in 1..poly.1 as u32 - 1 {
                    out.fill_index.extend_from_slice(&[base, base + k, base + k + 1]);
                }
            }
        }
        let mut cuts: Vec<f64> = Vec::new();
        let mut profile: Vec<(f64, f64)> = Vec::new();
        let mut kept: Vec<bool> = Vec::new();
        for (i, s) in self.segments.iter().enumerate() {
            let fi = self.segment_feature[i];
            let step = step_of(fi);
            let joints = self.segment_cuts.get(i).copied().unwrap_or(0);
            let (a, b) = ([s[0] as f64, s[1] as f64], [s[2] as f64, s[3] as f64]);
            let at = |t: f64| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
            cuts.clear();
            crossings(a, b, step, &mut cuts);
            profile.clear();
            profile.push((0.0, ground(a[0], a[1]) as f64));
            for &t in &cuts {
                let p = at(t);
                profile.push((t, ground(p[0], p[1]) as f64));
            }
            profile.push((1.0, ground(b[0], b[1]) as f64));
            kept.clear();
            kept.resize(profile.len(), false);
            let last = profile.len() - 1;
            (kept[0], kept[last]) = (true, true);
            simplify(&profile, 0, last, tolerance, &mut kept);
            let mut from = 0;
            for to in (1..profile.len()).filter(|&k| kept[k]) {
                let (p, q) = (at(profile[from].0), at(profile[to].0));
                let start = if from == 0 { joints & 1 } else { 1 };
                let end = if to == last { joints & 2 } else { 2 };
                out.segments.push([p[0] as f32, p[1] as f32, q[0] as f32, q[1] as f32]);
                out.segment_feature.push(fi);
                out.segment_cuts.push(start | end);
                out.segment_height.push([profile[from].1 as f32, profile[to].1 as f32]);
                from = to;
            }
        }
        out
    }
}

/// Marks the points of a height profile (`(t, metres)`) between two kept ones that keep it within `tolerance` of
/// the straight line: the worst first, recursively (Douglas–Peucker on the heights).
fn simplify(profile: &[(f64, f64)], a: usize, b: usize, tolerance: f64, kept: &mut [bool]) {
    if b <= a + 1 {
        return;
    }
    let ((ta, ha), (tb, hb)) = (profile[a], profile[b]);
    let mut worst = (0.0, a);
    for (k, &(t, h)) in profile.iter().enumerate().take(b).skip(a + 1) {
        let line = ha + (hb - ha) * (t - ta) / (tb - ta).max(1e-12);
        let off = (h - line).abs();
        if off > worst.0 {
            worst = (off, k);
        }
    }
    if worst.0 > tolerance {
        kept[worst.1] = true;
        simplify(profile, a, worst.1, tolerance, kept);
        simplify(profile, worst.1, b, tolerance, kept);
    }
}

/// The plane through three points with heights; none for a degenerate triangle.
#[derive(Clone, Copy)]
struct Plane {
    origin: [f64; 2],
    h: f64,
    dx: f64,
    dy: f64,
}

impl Plane {
    fn new(t: [[f64; 2]; 3], h: [f64; 3]) -> Option<Plane> {
        let (ux, uy, uh) = (t[1][0] - t[0][0], t[1][1] - t[0][1], h[1] - h[0]);
        let (vx, vy, vh) = (t[2][0] - t[0][0], t[2][1] - t[0][1], h[2] - h[0]);
        let det = ux * vy - uy * vx;
        (det.abs() > 1e-12).then(|| Plane {
            origin: t[0],
            h: h[0],
            dx: (uh * vy - vh * uy) / det,
            dy: (vh * ux - uh * vx) / det,
        })
    }

    fn at(&self, p: [f64; 2]) -> f64 {
        self.h + self.dx * (p[0] - self.origin[0]) + self.dy * (p[1] - self.origin[1])
    }
}

/// Where a segment crosses the grid of `step` (lines of constant x, y and x − y): its parameters in `0..1`, sorted,
/// without the ends and without repeats.
fn crossings(a: [f64; 2], b: [f64; 2], step: f64, out: &mut Vec<f64>) {
    let mut lines = |va: f64, vb: f64| {
        if (vb - va).abs() < 1e-9 {
            return;
        }
        let (lo, hi) = (va.min(vb), va.max(vb));
        let mut k = (lo / step).floor() + 1.0;
        while k * step < hi {
            out.push((k * step - va) / (vb - va));
            k += 1.0;
        }
    };
    lines(a[0], b[0]);
    lines(a[1], b[1]);
    lines(a[0] - a[1], b[0] - b[1]);
    out.retain(|t| *t > 1e-6 && *t < 1.0 - 1e-6);
    out.sort_by(f64::total_cmp);
    out.dedup_by(|x, y| (*x - *y).abs() < 1e-6);
}

/// A convex polygon of at most 10 corners (a triangle clipped by five half-planes has at most 8), without
/// allocating.
type Poly = ([[f64; 2]; 10], usize);

/// The part of a convex polygon where `n · p ≥ d`.
fn clip(poly: &Poly, n: [f64; 2], d: f64) -> Poly {
    let mut out: Poly = ([[0.0; 2]; 10], 0);
    let side = |p: &[f64; 2]| n[0] * p[0] + n[1] * p[1] - d;
    let corners = &poly.0[..poly.1];
    for (i, p) in corners.iter().enumerate() {
        let q = &corners[(i + 1) % corners.len()];
        let (sp, sq) = (side(p), side(q));
        if sp >= 0.0 && out.1 < 10 {
            out.0[out.1] = *p;
            out.1 += 1;
        }
        if (sp >= 0.0) != (sq >= 0.0) && out.1 < 10 {
            let t = sp / (sp - sq);
            out.0[out.1] = [p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t];
            out.1 += 1;
        }
    }
    out
}

/// Twice the area of a polygon (by its winding).
fn area2(poly: &Poly) -> f64 {
    let c = &poly.0[..poly.1];
    (0..c.len())
        .map(|i| {
            let (p, q) = (c[i], c[(i + 1) % c.len()]);
            p[0] * q[1] - q[0] * p[1]
        })
        .sum()
}

/// The range of cells of `step` that `lo..hi` touches.
fn cells(lo: f64, hi: f64, step: f64) -> std::ops::RangeInclusive<i64> {
    let first = (lo / step).floor() as i64;
    first..=((hi / step).ceil() as i64 - 1).max(first)
}

/// A triangle cut into the cells of the grid of `step` and their diagonals (x − y constant): each convex piece
/// (at least a triangle, not degenerate) handed to `emit`. Columns first, then rows within each column: the work
/// grows with the cells a triangle covers, not with its box.
fn clip_triangle(tri: [[f64; 2]; 3], step: f64, mut emit: impl FnMut(&Poly)) {
    let mut corners = [[0.0; 2]; 10];
    corners[..3].copy_from_slice(&tri);
    let tri: Poly = (corners, 3);
    let min_area = step * step * 1e-9;
    let span = |poly: &Poly, k: usize| {
        let c = &poly.0[..poly.1];
        (c.iter().map(|p| p[k]).fold(f64::MAX, f64::min), c.iter().map(|p| p[k]).fold(f64::MIN, f64::max))
    };
    let (x0, x1) = span(&tri, 0);
    for i in cells(x0, x1, step) {
        let (l, r) = (i as f64 * step, (i + 1) as f64 * step);
        let column = clip(&clip(&tri, [1.0, 0.0], l), [-1.0, 0.0], -r);
        if column.1 < 3 {
            continue;
        }
        let (y0, y1) = span(&column, 1);
        for j in cells(y0, y1, step) {
            let (t, b) = (j as f64 * step, (j + 1) as f64 * step);
            let cell = clip(&clip(&column, [0.0, 1.0], t), [0.0, -1.0], -b);
            if cell.1 < 3 {
                continue;
            }
            // The cell's diagonal: x − l = y − t.
            let d = l - t;
            for half in [clip(&cell, [1.0, -1.0], d), clip(&cell, [-1.0, 1.0], -d)] {
                if half.1 >= 3 && area2(&half).abs() > min_area {
                    emit(&half);
                }
            }
        }
    }
}

/// The box of a range of points.
pub fn bbox(xy: &[f64], points: std::ops::Range<u32>) -> [f64; 4] {
    let mut b = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    for p in xy[points.start as usize * 2..points.end as usize * 2].as_chunks::<2>().0 {
        b = [b[0].min(p[0]), b[1].min(p[1]), b[2].max(p[0]), b[3].max(p[1])];
    }
    b
}

/// The parts of a feature as point ranges.
pub fn parts<'a>(f: &'a Feature, ends: &'a [u32]) -> impl Iterator<Item = std::ops::Range<u32>> + 'a {
    let mut start = f.points.start;
    ends[f.parts.start as usize..f.parts.end as usize].iter().map(move |&end| {
        let r = start..end;
        start = end;
        r
    })
}

/// Buckets of a layer's lines (`polygons` false) or polygons.
pub fn build(features: &[Feature], xy: &[f64], ends: &[u32], polygons: bool) -> Vec<Bucket> {
    let n = (1u64 << BUCKET_ZOOM) as f64;
    let mut groups: BTreeMap<(u32, u32), Vec<u32>> = BTreeMap::new();
    for (i, f) in features.iter().enumerate() {
        if f.points.is_empty() {
            continue;
        }
        let b = bbox(xy, f.points.clone());
        let key = |v: f64| ((v * n).floor().clamp(0.0, n - 1.0)) as u32;
        groups.entry((key((b[0] + b[2]) / 2.0), key((b[1] + b[3]) / 2.0))).or_default().push(i as u32);
    }
    groups
        .into_iter()
        .map(|((x, y), list)| {
            let tile = TileId::new(BUCKET_ZOOM, x, y);
            let e = EXTENT as f64;
            let local = |wx: f64, wy: f64| [((wx * n - x as f64) * e) as f32, ((wy * n - y as f64) * e) as f32];
            let mut bucket = Bucket {
                tile,
                bbox: [f64::MAX, f64::MAX, f64::MIN, f64::MIN],
                features: list.clone(),
                fill: Vec::new(),
                fill_feature: Vec::new(),
                fill_index: Vec::new(),
                segments: Vec::new(),
                segment_feature: Vec::new(),
                segment_cuts: Vec::new(),
                fill_height: Vec::new(),
                segment_height: Vec::new(),
                heights_rev: u64::MAX,
                terrain: false,
                gpu: None,
                draped: None,
            };
            let mut flat: Vec<f64> = Vec::new();
            let mut holes: Vec<usize> = Vec::new();
            for &fi in &list {
                let f = &features[fi as usize];
                let b = bbox(xy, f.points.clone());
                bucket.bbox = [
                    bucket.bbox[0].min(b[0]),
                    bucket.bbox[1].min(b[1]),
                    bucket.bbox[2].max(b[2]),
                    bucket.bbox[3].max(b[3]),
                ];
                flat.clear();
                holes.clear();
                for part in parts(f, ends) {
                    let pts = &xy[part.start as usize * 2..part.end as usize * 2];
                    let mut count = pts.len() / 2;
                    // A closed ring repeats its first point; the triangles and the outline do not need it.
                    if polygons && count > 1 && pts[0] == pts[pts.len() - 2] && pts[1] == pts[pts.len() - 1] {
                        count -= 1;
                    }
                    if count < 2 {
                        continue;
                    }
                    let ring: Vec<[f32; 2]> = (0..count).map(|k| local(pts[k * 2], pts[k * 2 + 1])).collect();
                    let closing = if polygons && count > 2 { count } else { count - 1 };
                    for k in 0..closing {
                        let (a, b) = (ring[k], ring[(k + 1) % count]);
                        bucket.segments.push([a[0], a[1], b[0], b[1]]);
                        bucket.segment_feature.push(fi);
                    }
                    if polygons && count > 2 {
                        if !flat.is_empty() {
                            holes.push(flat.len() / 2);
                        }
                        flat.extend(ring.iter().flat_map(|p| [p[0] as f64, p[1] as f64]));
                    }
                }
                if polygons && flat.len() >= 6 {
                    // Triangulated in tile units relative to the bucket (f64): the same numbers the shader gets.
                    if let Some(tri) = birdokulo_map_format::triangulate(&flat, &holes) {
                        let base = bucket.fill.len() as u32;
                        bucket.fill.extend(flat.as_chunks::<2>().0.iter().map(|p| [p[0] as f32, p[1] as f32]));
                        bucket.fill_feature.extend(std::iter::repeat_n(fi, flat.len() / 2));
                        bucket.fill_index.extend(tri.iter().map(|i| base + *i as u32));
                    }
                }
            }
            bucket
        })
        .collect()
}

/// Whether a world point lies in a polygon feature (even-odd over all its rings: holes are outside).
pub fn polygon_contains(f: &Feature, xy: &[f64], ends: &[u32], x: f64, y: f64) -> bool {
    let mut inside = false;
    for part in parts(f, ends) {
        let pts = &xy[part.start as usize * 2..part.end as usize * 2];
        let n = pts.len() / 2;
        if n < 3 {
            continue;
        }
        let mut j = n - 1;
        for i in 0..n {
            let (ax, ay, bx, by) = (pts[i * 2], pts[i * 2 + 1], pts[j * 2], pts[j * 2 + 1]);
            if (ay > y) != (by > y) && x < (bx - ax) * (y - ay) / (by - ay) + ax {
                inside = !inside;
            }
            j = i;
        }
    }
    inside
}

/// Distance from a point to a segment.
pub fn segment_distance(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len = dx * dx + dy * dy;
    let t = if len > 0.0 { (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len).clamp(0.0, 1.0) } else { 0.0 };
    (p.0 - a.0 - t * dx).hypot(p.1 - a.1 - t * dy)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn polygons_with_holes_and_lines() {
        // A square with a square hole, closed rings, near Berlin.
        let (x0, y0) = birdokulo_map_format::lon_lat_to_world(13.40, 52.52);
        let d = 1e-5;
        let ring = |o: f64, s: f64| -> Vec<f64> {
            vec![x0 + o, y0 + o, x0 + o + s, y0 + o, x0 + o + s, y0 + o + s, x0 + o, y0 + o + s, x0 + o, y0 + o]
        };
        let mut xy = ring(0.0, 4.0 * d);
        xy.extend(ring(d, 2.0 * d));
        let features = [Feature { id: 7, token: 0, points: 0..10, parts: 0..2 }];
        let ends = [5, 10];
        let buckets = build(&features, &xy, &ends, true);
        assert_eq!(buckets.len(), 1);
        let b = &buckets[0];
        // 8 corners, 8 triangles around the hole, 8 outline segments.
        assert_eq!(b.fill.len(), 8);
        assert_eq!(b.fill_index.len(), 8 * 3);
        assert_eq!(b.segments.len(), 8);
        let (wx, wy) = b.to_world(b.fill[0][0], b.fill[0][1]);
        assert!((wx - x0).abs() < 1e-9 && (wy - y0).abs() < 1e-9);
        assert!(polygon_contains(&features[0], &xy, &ends, x0 + 0.5 * d, y0 + 0.5 * d));
        assert!(!polygon_contains(&features[0], &xy, &ends, x0 + 2.0 * d, y0 + 2.0 * d));
        assert!(!polygon_contains(&features[0], &xy, &ends, x0 - 0.5 * d, y0));
        let lines = build(&[Feature { id: 1, token: 0, points: 0..5, parts: 0..1 }], &xy, &[5], false);
        assert_eq!(lines[0].segments.len(), 4);
        assert!(lines[0].fill.is_empty());
        assert!((segment_distance((0.0, 1.0), (-1.0, 0.0), (1.0, 0.0)) - 1.0).abs() < 1e-12);
        assert!((segment_distance((3.0, 0.0), (-1.0, 0.0), (1.0, 0.0)) - 2.0).abs() < 1e-12);
    }

    /// Draped on a ridge, a line and a triangle are cut where the ground bends; on flat ground they stay whole.
    #[test]
    fn draped_where_the_ground_bends() {
        let tile = TileId::new(BUCKET_ZOOM, 550, 335);
        let bucket = |fill: Vec<[f32; 2]>, segments: Vec<[f32; 4]>| Bucket {
            tile,
            bbox: [0.0; 4],
            features: vec![0],
            fill_feature: vec![0; fill.len()],
            fill_index: (0..fill.len() as u32).collect(),
            fill,
            segment_feature: vec![0; segments.len()],
            segments,
            segment_cuts: Vec::new(),
            fill_height: Vec::new(),
            segment_height: Vec::new(),
            heights_rev: u64::MAX,
            terrain: false,
            gpu: None,
            draped: None,
        };
        // A ridge along x = 2048, 100 m high, its foot 192 units on either side (on the grid of z14 terrain: cells
        // of 16 units).
        let ridge = |x: f64, _: f64| (100.0 - (x - 2048.0).abs() / 1.92).max(0.0) as f32;
        let b =
            bucket(vec![[1000.0, 1000.0], [3000.0, 1000.0], [2000.0, 3000.0]], vec![[1000.0, 2000.0, 3000.0, 2000.0]]);
        let d = b.drape(14, 2.0, ridge);
        // The line: cut at the ridge's foot and top only (straight between), inner ends not lengthened.
        assert_eq!(d.segments.len(), 4, "{:?}", d.segments);
        assert_eq!(d.segment_cuts, [2, 3, 3, 1]);
        let xs: Vec<f32> = d.segments.iter().map(|s| s[2]).collect();
        assert_eq!(xs, [1856.0, 2048.0, 2240.0, 3000.0]);
        assert!(d.segment_height[1][1] == 100.0 && d.segment_height[0][0] == 0.0);
        // The triangle: in pieces covering the same area, each corner on the ground.
        let area = |b: &Bucket| -> f64 {
            b.fill_index
                .as_chunks::<3>()
                .0
                .iter()
                .map(|t| {
                    let [p, q, r] = t.map(|i| b.fill[i as usize]);
                    ((q[0] - p[0]) as f64 * (r[1] - p[1]) as f64 - (r[0] - p[0]) as f64 * (q[1] - p[1]) as f64).abs()
                })
                .sum()
        };
        assert!(d.fill_index.len() > 3 * 100);
        assert!((area(&d) - area(&b)).abs() < area(&b) * 1e-6);
        for (p, h) in d.fill.iter().zip(&d.fill_height) {
            assert!((h - ridge(p[0] as f64, p[1] as f64)).abs() < 1e-3);
        }
        // Flat ground: nothing cut.
        let flat = b.drape(14, 2.0, |_, _| 35.0);
        assert_eq!((flat.fill.len(), flat.segments.len()), (3, 1));
        assert_eq!(flat.segment_cuts, [0]);
        // A feature larger than the grid's limit is cut along a coarser one (cells and diagonals: twice the cells).
        let wide = bucket(Vec::new(), vec![[0.0, 2000.0, 4096.0 * 4.0, 2000.0]]);
        let w = wide.drape(14, 0.0, |x, _| (x / 16.0).sin() as f32 * 50.0);
        assert_eq!(w.segments.len(), 2 * MAX_DRAPE_CELLS as usize);
    }
}
