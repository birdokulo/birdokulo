// SPDX-License-Identifier: MIT
//! Lines and polygons of a host layer, cut into buckets (the tile of level [`BUCKET_ZOOM`] under the middle of each
//! feature's box): coordinates relative to the bucket in its tile units (`f32`, exact enough at every zoom, and the
//! camera's matrix for that tile is built in `f64`), polygons triangulated (earcut, holes included), lines and
//! outlines as segments the shader widens on the screen.

use std::collections::BTreeMap;

use birdokulo_map_format::{EXTENT, TileId};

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
    /// Ground heights (metres, true) of fill vertices and segment ends, for `heights_rev`.
    pub fill_height: Vec<f32>,
    pub segment_height: Vec<[f32; 2]>,
    pub heights_rev: u64,
    pub gpu: Option<BucketGpu>,
}

impl Bucket {
    /// Tile units of this bucket → world coordinates.
    pub fn to_world(&self, u: f32, v: f32) -> (f64, f64) {
        let n = (1u64 << self.tile.z) as f64;
        let e = EXTENT as f64;
        ((self.tile.x as f64 + u as f64 / e) / n, (self.tile.y as f64 + v as f64 / e) / n)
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
                fill_height: Vec::new(),
                segment_height: Vec::new(),
                heights_rev: u64::MAX,
                gpu: None,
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
                    // A closed ring repeats its first point; earcut and the outline do not need it.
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
                    if let Ok(tri) = earcutr::earcut(&flat, &holes, 2) {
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
}
