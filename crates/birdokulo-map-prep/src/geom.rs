// SPDX-License-Identifier: AGPL-3.0-or-later
//! Geometry for tiling: simplification, clipping to rectangles, line meshes and triangulation.

use std::collections::HashMap;

use birdokulo_map_format::{Class, EXTRUDE_SCALE, FillVertex, LineVertex, TERRAIN_STEP, TerrainGrid, Tile};

pub type P = [f64; 2];

/// Douglas–Peucker simplification (iterative, keeps first and last point).
pub fn simplify(points: &[P], tolerance: f64) -> Vec<P> {
    if points.len() <= 2 || tolerance <= 0.0 {
        return points.to_vec();
    }
    let mut keep = vec![false; points.len()];
    keep[0] = true;
    keep[points.len() - 1] = true;
    let mut stack = vec![(0usize, points.len() - 1)];
    let t2 = tolerance * tolerance;
    while let Some((a, b)) = stack.pop() {
        if b <= a + 1 {
            continue;
        }
        let (mut best, mut best_d) = (0, -1.0);
        for i in a + 1..b {
            let d = segment_distance2(points[i], points[a], points[b]);
            if d > best_d {
                best = i;
                best_d = d;
            }
        }
        if best_d > t2 {
            keep[best] = true;
            stack.push((a, best));
            stack.push((best, b));
        }
    }
    points.iter().zip(keep).filter(|(_, k)| *k).map(|(p, _)| *p).collect()
}

fn segment_distance2(p: P, a: P, b: P) -> f64 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0.0 { (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len2).clamp(0.0, 1.0) } else { 0.0 };
    let (x, y) = (a[0] + t * dx - p[0], a[1] + t * dy - p[1]);
    x * x + y * y
}

/// Signed area of a ring (shoelace; positive when clockwise in y-down coordinates).
pub fn ring_area(ring: &[P]) -> f64 {
    let mut a = 0.0;
    for i in 0..ring.len() {
        let (p, q) = (ring[i], ring[(i + 1) % ring.len()]);
        a += p[0] * q[1] - q[0] * p[1];
    }
    a / 2.0
}

pub fn point_in_ring(p: P, ring: &[P]) -> bool {
    let mut inside = false;
    let mut j = ring.len().wrapping_sub(1);
    for i in 0..ring.len() {
        let (a, b) = (ring[i], ring[j]);
        if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0] {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// Points inside a polygon (outer ring, then holes; even-odd): on horizontal lines at 30, 50 and 70 % of its
/// height, the middle of the widest stretch inside. Unlike the centroid they never fall into a courtyard or beside
/// an L-shaped outline.
pub fn interior_points(rings: &[Vec<P>]) -> Vec<P> {
    let Some(outer) = rings.first().filter(|r| r.len() >= 3) else { return Vec::new() };
    let (y0, y1) = outer.iter().fold((f64::MAX, f64::MIN), |(a, b), p| (a.min(p[1]), b.max(p[1])));
    let mut out = Vec::new();
    for t in [0.5, 0.3, 0.7] {
        let y = y0 + (y1 - y0) * t;
        let mut xs: Vec<f64> = Vec::new();
        for r in rings {
            for i in 0..r.len() {
                let (a, b) = (r[i], r[(i + 1) % r.len()]);
                if (a[1] > y) != (b[1] > y) {
                    xs.push(a[0] + (y - a[1]) * (b[0] - a[0]) / (b[1] - a[1]));
                }
            }
        }
        xs.sort_by(f64::total_cmp);
        if let Some(w) = xs.as_chunks::<2>().0.iter().max_by(|a, b| (a[1] - a[0]).total_cmp(&(b[1] - b[0]))) {
            out.push([(w[0] + w[1]) / 2.0, y]);
        }
    }
    out
}

#[derive(Clone, Copy, Debug)]
pub struct Rect {
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
}

impl Rect {
    pub fn bbox(points: &[P]) -> Rect {
        let mut r = Rect { x0: f64::MAX, y0: f64::MAX, x1: f64::MIN, y1: f64::MIN };
        for p in points {
            r.x0 = r.x0.min(p[0]);
            r.y0 = r.y0.min(p[1]);
            r.x1 = r.x1.max(p[0]);
            r.y1 = r.y1.max(p[1]);
        }
        r
    }
}

/// Clips a polyline to a rectangle (Liang–Barsky per segment); returns the pieces inside.
pub fn clip_line(points: &[P], r: Rect) -> Vec<Vec<P>> {
    let mut out: Vec<Vec<P>> = Vec::new();
    let mut current: Vec<P> = Vec::new();
    for w in points.windows(2) {
        match clip_segment(w[0], w[1], r) {
            Some((a, b, a_moved, b_moved)) => {
                if current.is_empty() || a_moved {
                    if current.len() >= 2 {
                        out.push(std::mem::take(&mut current));
                    }
                    current.clear();
                    current.push(a);
                }
                current.push(b);
                if b_moved {
                    if current.len() >= 2 {
                        out.push(std::mem::take(&mut current));
                    }
                    current.clear();
                }
            }
            None => {
                if current.len() >= 2 {
                    out.push(std::mem::take(&mut current));
                }
                current.clear();
            }
        }
    }
    if current.len() >= 2 {
        out.push(current);
    }
    out
}

fn clip_segment(a: P, b: P, r: Rect) -> Option<(P, P, bool, bool)> {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    for (p, q) in [(-dx, a[0] - r.x0), (dx, r.x1 - a[0]), (-dy, a[1] - r.y0), (dy, r.y1 - a[1])] {
        if p == 0.0 {
            if q < 0.0 {
                return None;
            }
        } else {
            let t = q / p;
            if p < 0.0 {
                if t > t1 {
                    return None;
                }
                t0 = t0.max(t);
            } else {
                if t < t0 {
                    return None;
                }
                t1 = t1.min(t);
            }
        }
    }
    let pa = [a[0] + t0 * dx, a[1] + t0 * dy];
    let pb = [a[0] + t1 * dx, a[1] + t1 * dy];
    Some((pa, pb, t0 > 0.0, t1 < 1.0))
}

/// Clips a ring to a rectangle (Sutherland–Hodgman). Concave rings may get edges along the border; for fills that
/// is harmless.
pub fn clip_ring(ring: &[P], r: Rect) -> Vec<P> {
    let mut poly = ring.to_vec();
    type Inside = fn(P, Rect) -> bool;
    type Cross = fn(P, P, Rect) -> P;
    let edges: [(Inside, Cross); 4] = [
        (|p, r| p[0] >= r.x0, |a, b, r| lerp_x(a, b, r.x0)),
        (|p, r| p[0] <= r.x1, |a, b, r| lerp_x(a, b, r.x1)),
        (|p, r| p[1] >= r.y0, |a, b, r| lerp_y(a, b, r.y0)),
        (|p, r| p[1] <= r.y1, |a, b, r| lerp_y(a, b, r.y1)),
    ];
    for (inside, cross) in edges {
        if poly.is_empty() {
            break;
        }
        let input = std::mem::take(&mut poly);
        let mut prev = *input.last().unwrap();
        for &p in &input {
            match (inside(p, r), inside(prev, r)) {
                (true, true) => poly.push(p),
                (true, false) => {
                    poly.push(cross(prev, p, r));
                    poly.push(p);
                }
                (false, true) => poly.push(cross(prev, p, r)),
                (false, false) => {}
            }
            prev = p;
        }
    }
    poly
}

fn lerp_x(a: P, b: P, x: f64) -> P {
    let t = (x - a[0]) / (b[0] - a[0]);
    [x, a[1] + t * (b[1] - a[1])]
}

fn lerp_y(a: P, b: P, y: f64) -> P {
    let t = (y - a[1]) / (b[1] - a[1]);
    [a[0] + t * (b[0] - a[0]), y]
}

/// Quantised tile-local point.
pub type Q = [i16; 2];

pub fn quantize(points: &[P], ox: f64, oy: f64, scale: f64) -> Vec<Q> {
    let mut out: Vec<Q> = Vec::with_capacity(points.len());
    for p in points {
        let q = [
            ((p[0] - ox) * scale).round().clamp(-32768.0, 32767.0) as i16,
            ((p[1] - oy) * scale).round().clamp(-32768.0, 32767.0) as i16,
        ];
        if out.last() != Some(&q) {
            out.push(q);
        }
    }
    out
}

/// Appends a line as a strip of quads: two vertices per point, moved apart by the (mitred) normal.
pub fn push_line(tile: &mut Tile, class: u8, pts: &[Q]) {
    if pts.len() < 2 {
        return;
    }
    let base = tile.line_vertices.len() as u32;
    let f = |q: Q| [q[0] as f32, q[1] as f32];
    let dir = |a: Q, b: Q| {
        let (a, b) = (f(a), f(b));
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let len = (dx * dx + dy * dy).sqrt().max(1e-6);
        [dx / len, dy / len]
    };
    let n = pts.len();
    for i in 0..n {
        let normal = if i == 0 {
            let d = dir(pts[0], pts[1]);
            [-d[1], d[0]]
        } else if i == n - 1 {
            let d = dir(pts[n - 2], pts[n - 1]);
            [-d[1], d[0]]
        } else {
            let (d1, d2) = (dir(pts[i - 1], pts[i]), dir(pts[i], pts[i + 1]));
            let (n1, n2) = ([-d1[1], d1[0]], [-d2[1], d2[0]]);
            let m = [n1[0] + n2[0], n1[1] + n2[1]];
            let len = (m[0] * m[0] + m[1] * m[1]).sqrt();
            if len < 1e-3 {
                n1
            } else {
                let m = [m[0] / len, m[1] / len];
                let miter = (1.0 / (m[0] * n1[0] + m[1] * n1[1]).max(0.5)).min(2.0);
                [m[0] * miter, m[1] * miter]
            }
        };
        let ex = (normal[0] * EXTRUDE_SCALE).round().clamp(-127.0, 127.0) as i8;
        let ey = (normal[1] * EXTRUDE_SCALE).round().clamp(-127.0, 127.0) as i8;
        let [x, y] = pts[i];
        tile.line_vertices.push(LineVertex { x, y, ex, ey, class });
        tile.line_vertices.push(LineVertex { x, y, ex: -ex, ey: -ey, class });
    }
    for i in 0..n as u32 - 1 {
        let (a, b, c, d) = (base + 2 * i, base + 2 * i + 1, base + 2 * i + 2, base + 2 * i + 3);
        tile.line_indices.extend_from_slice(&[a, b, c, b, d, c]);
    }
}

/// Where a segment crosses an edge or a diagonal of the terrain grid (`TerrainGrid`), as fractions of its length.
fn crossings(a: [f64; 2], b: [f64; 2]) -> Vec<f64> {
    let s = TERRAIN_STEP as f64;
    let mut ts: Vec<f64> = Vec::new();
    // x = k·s, y = k·s and x − y = k·s.
    for (va, vb) in [(a[0], b[0]), (a[1], b[1]), (a[0] - a[1], b[0] - b[1])] {
        if (vb - va).abs() < 1e-9 {
            continue;
        }
        let (lo, hi) = (va.min(vb), va.max(vb));
        let mut k = (lo / s).floor() + 1.0;
        while k * s < hi {
            ts.push((k * s - va) / (vb - va));
            k += 1.0;
        }
    }
    ts.sort_by(f64::total_cmp);
    ts
}

/// Adds points to a line where the terrain under it bends by more than `tolerance` metres away from the straight
/// segment between its points (at the grid's edges and diagonals, the worst first), so that it follows the
/// terrain.
pub fn split_on_terrain(pts: &[Q], terrain: &TerrainGrid, tolerance: f64) -> Vec<Q> {
    fn refine(a: [f64; 2], b: [f64; 2], t: &TerrainGrid, tolerance: f64, out: &mut Vec<Q>, depth: u32) {
        let (ha, hb) = (t.at(a[0], a[1]), t.at(b[0], b[1]));
        let worst = crossings(a, b)
            .into_iter()
            .map(|f| {
                let p = [a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f];
                ((t.at(p[0], p[1]) - (ha + (hb - ha) * f)).abs(), p)
            })
            .max_by(|x, y| x.0.total_cmp(&y.0));
        if let Some((dev, p)) = worst
            && dev > tolerance
            && depth < 64
        {
            refine(a, p, t, tolerance, out, depth + 1);
            let q = [p[0].round() as i16, p[1].round() as i16];
            if out.last() != Some(&q) {
                out.push(q);
            }
            refine(p, b, t, tolerance, out, depth + 1);
        }
    }
    let f = |q: Q| [q[0] as f64, q[1] as f64];
    let mut out: Vec<Q> = Vec::with_capacity(pts.len());
    for w in pts.windows(2) {
        if out.last() != Some(&w[0]) {
            out.push(w[0]);
        }
        refine(f(w[0]), f(w[1]), terrain, tolerance, &mut out, 0);
    }
    if let Some(last) = pts.last()
        && out.last() != Some(last)
    {
        out.push(*last);
    }
    out
}

/// How far (metres) the terrain under a triangle departs from the plane through the terrain at its corners: at
/// the grid points inside it and where its edges cross the grid's edges and diagonals.
fn departure(tri: &[[f64; 2]; 3], t: &TerrainGrid) -> f64 {
    let h = tri.map(|p| t.at(p[0], p[1]));
    let (p0, p1, p2) = (tri[0], tri[1], tri[2]);
    let det = (p1[0] - p0[0]) * (p2[1] - p0[1]) - (p2[0] - p0[0]) * (p1[1] - p0[1]);
    if det.abs() < 1e-9 {
        return 0.0;
    }
    // Barycentric coordinates; the plane's height is their mix of the corner heights.
    let plane = |p: [f64; 2]| -> Option<f64> {
        let u = ((p[0] - p0[0]) * (p2[1] - p0[1]) - (p2[0] - p0[0]) * (p[1] - p0[1])) / det;
        let v = ((p1[0] - p0[0]) * (p[1] - p0[1]) - (p[0] - p0[0]) * (p1[1] - p0[1])) / det;
        (u >= -1e-9 && v >= -1e-9 && u + v <= 1.0 + 1e-9).then(|| h[0] + (h[1] - h[0]) * u + (h[2] - h[0]) * v)
    };
    let mut worst: f64 = 0.0;
    let mut check = |p: [f64; 2]| {
        if let Some(z) = plane(p) {
            worst = worst.max((t.at(p[0], p[1]) - z).abs());
        }
    };
    for k in 0..3 {
        let (a, b) = (tri[k], tri[(k + 1) % 3]);
        for f in crossings(a, b) {
            check([a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f]);
        }
    }
    let s = TERRAIN_STEP as f64;
    let lo = |k: usize| (tri.iter().map(|p| p[k]).fold(f64::MAX, f64::min) / s).ceil() as i64;
    let hi = |k: usize| (tri.iter().map(|p| p[k]).fold(f64::MIN, f64::max) / s).floor() as i64;
    for j in lo(1)..=hi(1) {
        for i in lo(0)..=hi(0) {
            check([i as f64 * s, j as f64 * s]);
        }
    }
    worst
}

/// Clips a convex polygon to the half-plane `n · p >= c`.
fn clip_half(poly: &[[f64; 2]], n: [f64; 2], c: f64) -> Vec<[f64; 2]> {
    let inside = |p: &[f64; 2]| n[0] * p[0] + n[1] * p[1] - c;
    let mut out = Vec::with_capacity(poly.len() + 2);
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
        let (da, db) = (inside(&a), inside(&b));
        if da >= 0.0 {
            out.push(a);
        }
        if (da >= 0.0) != (db >= 0.0) {
            let t = da / (da - db);
            out.push([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]);
        }
    }
    out
}

/// Cuts triangles (tile units) into pieces under which the terrain departs from a plane by at most `tolerance`
/// metres: a quadtree over the grid's cells, each block halved only where needed, down to the two triangles of a
/// cell (where the terrain is exactly planar).
fn triangles_on_terrain(
    coords: &[[f64; 2]],
    triangles: &[usize],
    terrain: &TerrainGrid,
    tolerance: f64,
) -> (Vec<[f64; 2]>, Vec<usize>) {
    struct Out {
        points: Vec<[f64; 2]>,
        triangles: Vec<usize>,
        index: HashMap<[i16; 2], usize>,
    }
    impl Out {
        fn id(&mut self, p: [f64; 2]) -> usize {
            let q = [p[0].round() as i16, p[1].round() as i16];
            *self.index.entry(q).or_insert_with(|| {
                self.points.push([q[0] as f64, q[1] as f64]);
                self.points.len() - 1
            })
        }
        /// A convex polygon as a fan; triangles that collapse when rounded are left out.
        fn fan(&mut self, poly: &[[f64; 2]]) {
            let ids: Vec<usize> = poly.iter().map(|p| self.id(*p)).collect();
            for k in 1..ids.len().saturating_sub(1) {
                let (a, b, c) = (ids[0], ids[k], ids[k + 1]);
                let (pa, pb, pc) = (self.points[a], self.points[b], self.points[c]);
                let area = (pb[0] - pa[0]) * (pc[1] - pa[1]) - (pc[0] - pa[0]) * (pb[1] - pa[1]);
                if a != b && b != c && a != c && area.abs() > 1e-9 {
                    self.triangles.extend([a, b, c]);
                }
            }
        }
    }
    /// A convex polygon inside the block of `size` cells at cell `(i, j)`.
    fn piece(poly: &[[f64; 2]], (i, j, size): (i64, i64, i64), t: &TerrainGrid, tol: f64, out: &mut Out) {
        if poly.len() < 3 {
            return;
        }
        let flat = (1..poly.len() - 1).all(|k| departure(&[poly[0], poly[k], poly[k + 1]], t) <= tol);
        if flat {
            out.fan(poly);
            return;
        }
        let s = TERRAIN_STEP as f64;
        if size == 1 {
            // One cell: its two triangles, above and below the diagonal.
            let (x0, y0) = (i as f64 * s, j as f64 * s);
            for side in [1.0, -1.0] {
                out.fan(&clip_half(poly, [side, -side], side * (x0 - y0)));
            }
            return;
        }
        let half = size / 2;
        for (di, dj) in [(0, 0), (half, 0), (0, half), (half, half)] {
            let (x0, y0) = ((i + di) as f64 * s, (j + dj) as f64 * s);
            let w = half as f64 * s;
            let mut part = poly.to_vec();
            for (n, c) in [([1.0, 0.0], x0), ([-1.0, 0.0], -(x0 + w)), ([0.0, 1.0], y0), ([0.0, -1.0], -(y0 + w))] {
                part = clip_half(&part, n, c);
                if part.len() < 3 {
                    break;
                }
            }
            piece(&part, (i + di, j + dj, half), t, tol, out);
        }
    }
    let s = TERRAIN_STEP as f64;
    let mut out = Out { points: Vec::new(), triangles: Vec::new(), index: HashMap::new() };
    for tri in triangles.as_chunks::<3>().0 {
        let tri = [coords[tri[0]], coords[tri[1]], coords[tri[2]]];
        let lo = |k: usize| (tri.iter().map(|p| p[k]).fold(f64::MAX, f64::min) / s).floor() as i64;
        let hi = |k: usize| (tri.iter().map(|p| p[k]).fold(f64::MIN, f64::max) / s).ceil() as i64;
        let size = (hi(0) - lo(0)).max(hi(1) - lo(1)).max(1) as u64;
        piece(&tri, (lo(0), lo(1), size.next_power_of_two() as i64), terrain, tolerance, &mut out);
    }
    (out.points, out.triangles)
}

/// Triangulates a polygon (outer ring and holes, tile-local) with earcut and appends it; with a terrain grid and a
/// tolerance (metres), cut along the grid where the terrain under it bends (see [`split_on_terrain`]).
pub fn push_polygon(tile: &mut Tile, class: Class, rings: &[Vec<Q>], terrain: Option<(&TerrainGrid, f64)>) {
    let mut coords: Vec<f64> = Vec::new();
    let mut holes: Vec<usize> = Vec::new();
    for (i, ring) in rings.iter().enumerate() {
        let mut ring = ring.as_slice();
        if ring.len() > 1 && ring.first() == ring.last() {
            ring = &ring[..ring.len() - 1];
        }
        if ring.len() < 3 {
            if i == 0 {
                return;
            }
            continue;
        }
        if i > 0 {
            holes.push(coords.len() / 2);
        }
        for q in ring {
            coords.push(q[0] as f64);
            coords.push(q[1] as f64);
        }
    }
    let Ok(triangles) = earcutr::earcut(&coords, &holes, 2) else { return };
    if triangles.is_empty() {
        return;
    }
    let (points, triangles) = if let Some((grid, tolerance)) = terrain {
        triangles_on_terrain(coords.as_chunks::<2>().0, &triangles, grid, tolerance)
    } else {
        (coords.as_chunks::<2>().0.to_vec(), triangles)
    };
    let base = tile.fill_vertices.len() as u32;
    for c in &points {
        tile.fill_vertices.push(FillVertex { x: c[0] as i16, y: c[1] as i16, class });
    }
    tile.fill_indices.extend(triangles.into_iter().map(|i| base + i as u32));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interior_points_of_an_l_and_a_courtyard() {
        // An L: its centroid (about 1.17, 1.17) is outside.
        let l = vec![[0.0, 0.0], [3.0, 0.0], [3.0, 1.0], [1.0, 1.0], [1.0, 3.0], [0.0, 3.0]];
        let points = interior_points(std::slice::from_ref(&l));
        assert_eq!(points.len(), 3);
        assert!(points.iter().all(|p| point_in_ring(*p, &l)));
        // A block with a courtyard: no point in the hole.
        let outer = vec![[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0]];
        let hole = vec![[1.0, 1.0], [3.0, 1.0], [3.0, 3.0], [1.0, 3.0]];
        let points = interior_points(&[outer.clone(), hole.clone()]);
        assert!(points.iter().all(|p| point_in_ring(*p, &outer) && !point_in_ring(*p, &hole)));
    }

    #[test]
    fn simplify_keeps_corners() {
        let line = [[0.0, 0.0], [1.0, 0.01], [2.0, 0.0], [2.0, 2.0]];
        assert_eq!(simplify(&line, 0.1), vec![[0.0, 0.0], [2.0, 0.0], [2.0, 2.0]]);
    }

    #[test]
    fn clip_line_splits() {
        let r = Rect { x0: 0.0, y0: 0.0, x1: 10.0, y1: 10.0 };
        let pieces = clip_line(&[[-5.0, 5.0], [5.0, 5.0], [5.0, 15.0], [8.0, 15.0], [8.0, 5.0]], r);
        assert_eq!(pieces.len(), 2);
        assert_eq!(pieces[0], vec![[0.0, 5.0], [5.0, 5.0], [5.0, 10.0]]);
        assert_eq!(pieces[1], vec![[8.0, 10.0], [8.0, 5.0]]);
    }

    #[test]
    fn clip_ring_square() {
        let r = Rect { x0: 0.0, y0: 0.0, x1: 10.0, y1: 10.0 };
        let ring = [[-5.0, -5.0], [15.0, -5.0], [15.0, 15.0], [-5.0, 15.0]];
        assert!((ring_area(&clip_ring(&ring, r)).abs() - 100.0).abs() < 1e-9);
    }

    #[test]
    fn polygon_triangulates() {
        let mut tile = Tile::default();
        push_polygon(&mut tile, Class::Water, &[vec![[0, 0], [10, 0], [10, 10], [0, 10]]], None);
        assert_eq!(tile.fill_indices.len(), 6);
        push_line(&mut tile, Class::Minor as u8, &[[0, 0], [10, 0], [10, 10]]);
        assert_eq!(tile.line_vertices.len(), 6);
        assert_eq!(tile.line_indices.len(), 12);
    }

    #[test]
    fn lines_split_on_the_terrain_grid() {
        use birdokulo_map_format::TERRAIN_SIZE;
        // A ridge along x = 256 (sample column 1): a line across it bends there, and only there; on flat ground
        // (or within the tolerance) it stays straight.
        let ridge: Vec<f64> =
            (0..TERRAIN_SIZE * TERRAIN_SIZE).map(|i| if i % TERRAIN_SIZE == 1 { 10.0 } else { 0.0 }).collect();
        let t = TerrainGrid::from_metres(&ridge).unwrap();
        assert_eq!(split_on_terrain(&[[0, 100], [512, 100]], &t, 0.5), vec![[0, 100], [256, 100], [512, 100]]);
        assert_eq!(split_on_terrain(&[[0, 100], [512, 100]], &t, 20.0), vec![[0, 100], [512, 100]]);
        let flat = TerrainGrid::from_metres(&vec![3.0; TERRAIN_SIZE * TERRAIN_SIZE]).unwrap();
        assert_eq!(split_on_terrain(&[[0, 100], [4000, 3000]], &flat, 0.1).len(), 2);
    }

    #[test]
    fn fills_split_on_the_terrain_grid() {
        // Two cells over a bumpy grid: the area kept.
        use birdokulo_map_format::TERRAIN_SIZE;
        let bumps: Vec<f64> = (0..TERRAIN_SIZE * TERRAIN_SIZE).map(|i| ((i * 7) % 5) as f64).collect();
        let t = TerrainGrid::from_metres(&bumps).unwrap();
        let mut tile = Tile::default();
        push_polygon(&mut tile, Class::Water, &[vec![[0, 0], [512, 0], [512, 256], [0, 256]]], Some((&t, 0.1)));
        let p = |i: u32| {
            let v = tile.fill_vertices[i as usize];
            [v.x as f64, v.y as f64]
        };
        // Every piece lies on the terrain within the tolerance; the bumps needed many.
        for tri in tile.fill_indices.as_chunks::<3>().0 {
            assert!(departure(&tri.map(p), &t) <= 0.1, "{:?}", tri.map(p));
        }
        assert!(tile.fill_indices.len() >= 12);
        let area: f64 = tile
            .fill_indices
            .as_chunks::<3>()
            .0
            .iter()
            .map(|t| {
                let (a, b, c) = (p(t[0]), p(t[1]), p(t[2]));
                ((b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1])).abs() / 2.0
            })
            .sum();
        assert!((area - 512.0 * 256.0).abs() < 1e-6);
        // Flat ground: the two triangles of earcut stay.
        let flat = TerrainGrid::from_metres(&vec![3.0; TERRAIN_SIZE * TERRAIN_SIZE]).unwrap();
        let mut tile = Tile::default();
        push_polygon(&mut tile, Class::Water, &[vec![[0, 0], [512, 0], [512, 256], [0, 256]]], Some((&flat, 0.1)));
        assert_eq!(tile.fill_indices.len(), 6);
    }
}
