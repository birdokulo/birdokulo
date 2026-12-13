// SPDX-License-Identifier: MIT
//! Laying flat geometry on a terrain grid ([`TerrainGrid`]): lines get points and triangles are cut where the
//! terrain under them bends, so that a client lifting each vertex onto the terrain does not cut through hills or
//! float over valleys. The preparation does this when it writes tiles with terrain (`build --terrain`); the engine
//! does the same when it lays a base tile without terrain under the terrain of a 3D add-on (0.2.2, `Map::add_addon`).
//! Moved here from `birdokulo-map-prep` (its own code) in 0.2.2 so both share it.

use std::collections::HashMap;

use crate::{Class, FillVertex, LineVertex, TERRAIN_STEP, TerrainGrid, Tile};

/// A point in tile units, as the tiles store it.
pub type Q = [i16; 2];

/// Where a segment crosses an edge or a diagonal of the terrain grid (`TerrainGrid`), as fractions of its length.
pub fn crossings(a: [f64; 2], b: [f64; 2]) -> Vec<f64> {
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
pub fn departure(tri: &[[f64; 2]; 3], t: &TerrainGrid) -> f64 {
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
pub fn triangles_on_terrain(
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

/// Earth's circumference at the equator in metres (Web Mercator sphere).
const CIRCUMFERENCE: f64 = 40_075_016.686;

/// How far (metres) fills and lines of a tile may depart from its terrain, as the preparation cuts them: about a
/// pixel at the largest scale the tile is drawn at (512 pixels across), at least a metre; a metre at the highest
/// level, which is overzoomed.
pub fn tolerance(id: crate::TileId, max_zoom: u8) -> f64 {
    if id.z >= max_zoom {
        return 1.0;
    }
    let n = (1u64 << id.z) as f64;
    let lat = (std::f64::consts::PI * (1.0 - 2.0 * (id.y as f64 + 0.5) / n)).sinh().atan();
    let metres_per_unit = CIRCUMFERENCE * lat.cos() / (n * crate::EXTENT as f64);
    (metres_per_unit * crate::EXTENT as f64 / 512.0).max(1.0)
}

/// Lays a tile's fills and lines, written without terrain, on `terrain`: triangles are cut and lines get points
/// where the terrain bends by more than `tolerance` metres (as [`triangles_on_terrain`] and [`split_on_terrain`]).
/// Fills keep their order and classes; lines keep the strip layout of the preparation (two vertices per point,
/// indices `a, b, c, b, d, c` per segment), the extrusion of a new point taken between its neighbours'. Segments in
/// another layout are kept as they are. Buildings and labels are not touched.
pub fn drape_tile(tile: &mut Tile, terrain: &TerrainGrid, tolerance: f64) {
    drape_fills(tile, terrain, tolerance);
    drape_lines(tile, terrain, tolerance);
}

fn drape_fills(tile: &mut Tile, terrain: &TerrainGrid, tolerance: f64) {
    let vertices = std::mem::take(&mut tile.fill_vertices);
    let indices = std::mem::take(&mut tile.fill_indices);
    let tris = indices.as_chunks::<3>().0;
    let valid = |t: &[u32; 3]| t.iter().all(|i| (*i as usize) < vertices.len());
    let mut k = 0;
    while k < tris.len() {
        if !valid(&tris[k]) {
            k += 1;
            continue;
        }
        // A run of triangles of one class, cut together (their shared points stay shared).
        let class: Class = vertices[tris[k][0] as usize].class;
        let mut end = k;
        while end < tris.len() && valid(&tris[end]) && vertices[tris[end][0] as usize].class == class {
            end += 1;
        }
        let mut local: HashMap<u32, usize> = HashMap::new();
        let mut coords: Vec<[f64; 2]> = Vec::new();
        let mut triangles: Vec<usize> = Vec::with_capacity((end - k) * 3);
        for t in &tris[k..end] {
            for i in t {
                let id = *local.entry(*i).or_insert_with(|| {
                    let v = vertices[*i as usize];
                    coords.push([v.x as f64, v.y as f64]);
                    coords.len() - 1
                });
                triangles.push(id);
            }
        }
        let (points, triangles) = triangles_on_terrain(&coords, &triangles, terrain, tolerance);
        let base = tile.fill_vertices.len() as u32;
        tile.fill_vertices.extend(points.iter().map(|p| FillVertex { x: p[0] as i16, y: p[1] as i16, class }));
        tile.fill_indices.extend(triangles.into_iter().map(|i| base + i as u32));
        k = end;
    }
}

fn drape_lines(tile: &mut Tile, terrain: &TerrainGrid, tolerance: f64) {
    let vertices = std::mem::take(&mut tile.line_vertices);
    let indices = std::mem::take(&mut tile.line_indices);
    let n = vertices.len();
    let segments = indices.as_chunks::<6>().0;
    let strip_like = |s: &[u32; 6]| {
        let (a, c) = (s[0] as usize, s[2] as usize);
        a % 2 == 0
            && c == a + 2
            && c + 1 < n
            && s[1] as usize == a + 1
            && s[3] as usize == a + 1
            && s[4] as usize == c + 1
            && s[5] as usize == c
    };
    let mut out_v: Vec<LineVertex> = Vec::with_capacity(n);
    let mut out_i: Vec<u32> = Vec::with_capacity(indices.len());
    let mut k = 0;
    while k < segments.len() {
        let s = &segments[k];
        if !strip_like(s) {
            // Kept as it is, with its own copies of the vertices it uses.
            if s.iter().all(|i| (*i as usize) < n) {
                let base = out_v.len() as u32;
                out_v.extend(s.iter().map(|i| vertices[*i as usize]));
                out_i.extend((0..6u32).map(|j| base + j));
            }
            k += 1;
            continue;
        }
        // A line: consecutive segments, each starting where the one before ended.
        let mut points: Vec<usize> = vec![s[0] as usize];
        let mut end = k;
        while end < segments.len() && strip_like(&segments[end]) && segments[end][0] as usize == *points.last().unwrap()
        {
            points.push(segments[end][2] as usize);
            end += 1;
        }
        let base = out_v.len() as u32;
        out_v.push(vertices[points[0]]);
        out_v.push(vertices[points[0] + 1]);
        for w in points.windows(2) {
            let (a, c) = (vertices[w[0]], vertices[w[1]]);
            let (b, d) = (vertices[w[0] + 1], vertices[w[1] + 1]);
            let split = split_on_terrain(&[[a.x, a.y], [c.x, c.y]], terrain, tolerance);
            let (ax, ay) = (a.x as f64, a.y as f64);
            let (dx, dy) = (c.x as f64 - ax, c.y as f64 - ay);
            let len2 = (dx * dx + dy * dy).max(1e-9);
            for q in &split[1..split.len() - 1] {
                let f = (((q[0] as f64 - ax) * dx + (q[1] as f64 - ay) * dy) / len2).clamp(0.0, 1.0);
                let mix = |u: i8, v: i8| (u as f64 + (v as f64 - u as f64) * f).round() as i8;
                out_v.push(LineVertex { x: q[0], y: q[1], ex: mix(a.ex, c.ex), ey: mix(a.ey, c.ey), class: a.class });
                out_v.push(LineVertex { x: q[0], y: q[1], ex: mix(b.ex, d.ex), ey: mix(b.ey, d.ey), class: b.class });
            }
            out_v.push(c);
            out_v.push(d);
        }
        let count = (out_v.len() as u32 - base) / 2;
        for i in 0..count - 1 {
            let (a, b, c, d) = (base + 2 * i, base + 2 * i + 1, base + 2 * i + 2, base + 2 * i + 3);
            out_i.extend_from_slice(&[a, b, c, b, d, c]);
        }
        k = end;
    }
    tile.line_vertices = out_v;
    tile.line_indices = out_i;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TERRAIN_SIZE;

    fn strip(tile: &mut Tile, points: &[Q], class: u8) {
        let base = tile.line_vertices.len() as u32;
        for p in points {
            tile.line_vertices.push(LineVertex { x: p[0], y: p[1], ex: 0, ey: 63, class });
            tile.line_vertices.push(LineVertex { x: p[0], y: p[1], ex: 0, ey: -63, class });
        }
        for i in 0..points.len() as u32 - 1 {
            let (a, b, c, d) = (base + 2 * i, base + 2 * i + 1, base + 2 * i + 2, base + 2 * i + 3);
            tile.line_indices.extend_from_slice(&[a, b, c, b, d, c]);
        }
    }

    #[test]
    fn draped_lines_keep_the_strip_layout() {
        let ridge: Vec<f64> =
            (0..TERRAIN_SIZE * TERRAIN_SIZE).map(|i| if i % TERRAIN_SIZE == 1 { 10.0 } else { 0.0 }).collect();
        let t = TerrainGrid::from_metres(&ridge).unwrap();
        let mut tile = Tile::default();
        strip(&mut tile, &[[0, 100], [512, 100], [512, 200]], 25);
        strip(&mut tile, &[[3000, 3000], [3100, 3000]], 26);
        drape_tile(&mut tile, &t, 0.5);
        // The first line got a point on the ridge (x = 256): 4 points, 3 segments; the second is unchanged.
        let xs: Vec<i16> = tile.line_vertices.iter().step_by(2).map(|v| v.x).collect();
        assert_eq!(xs, vec![0, 256, 512, 512, 3000, 3100]);
        assert_eq!(tile.line_indices.len(), (3 + 1) * 6);
        for s in tile.line_indices.as_chunks::<6>().0 {
            let a = s[0];
            assert_eq!(s, &[a, a + 1, a + 2, a + 1, a + 3, a + 2]);
        }
        assert!(tile.line_vertices.iter().all(|v| v.ey.abs() == 63));
    }

    #[test]
    fn draped_fills_cover_the_same_area_per_class() {
        let bumps: Vec<f64> = (0..TERRAIN_SIZE * TERRAIN_SIZE).map(|i| ((i * 7) % 5) as f64).collect();
        let t = TerrainGrid::from_metres(&bumps).unwrap();
        let mut tile = Tile::default();
        for (class, y) in [(Class::Forest, 0i16), (Class::Water, 256)] {
            let base = tile.fill_vertices.len() as u32;
            for (x, dy) in [(0, 0), (512, 0), (512, 256), (0, 256)] {
                tile.fill_vertices.push(FillVertex { x, y: y + dy, class });
            }
            tile.fill_indices.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
        }
        drape_tile(&mut tile, &t, 0.1);
        let area = |class: Class| -> f64 {
            tile.fill_indices
                .as_chunks::<3>()
                .0
                .iter()
                .filter(|tri| tile.fill_vertices[tri[0] as usize].class == class)
                .map(|tri| {
                    let p = tri.map(|i| tile.fill_vertices[i as usize]);
                    let (a, b, c) = (p[0], p[1], p[2]);
                    ((b.x as f64 - a.x as f64) * (c.y as f64 - a.y as f64)
                        - (c.x as f64 - a.x as f64) * (b.y as f64 - a.y as f64))
                        .abs()
                        / 2.0
                })
                .sum()
        };
        assert!((area(Class::Forest) - 512.0 * 256.0).abs() < 1e-6);
        assert!((area(Class::Water) - 512.0 * 256.0).abs() < 1e-6);
        assert!(tile.fill_indices.len() > 12);
        // Forest first, as before.
        assert_eq!(tile.fill_vertices[tile.fill_indices[0] as usize].class, Class::Forest);
        for tri in tile.fill_indices.as_chunks::<3>().0 {
            let p = tri.map(|i| tile.fill_vertices[i as usize]).map(|v| [v.x as f64, v.y as f64]);
            assert!(departure(&p, &t) <= 0.1 + 1e-6);
        }
    }
}
