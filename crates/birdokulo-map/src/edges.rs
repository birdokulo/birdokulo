// SPDX-License-Identifier: MIT
//! The outline edges of a tile's buildings, found when the tile is uploaded: edges where two faces meet at an angle
//! (the eaves, a wall's corners, a roof's ridge) and the free edges of a face (a roof without walls), but not those
//! that lie on the ground (the foot of a wall) or inside a plane (the diagonal of a wall). The renderer draws them
//! as thin lines over the same vertices, so a block of houses reads as houses, not as one lump.
//!
//! The tile format shares a vertex between the faces of one building that meet in it, so an edge is a pair of
//! vertex indices and needs no new vertices.

use birdokulo_map_format::BUILDING_VERTEX_LEN;

/// Faces whose normals differ by more than this (cosine of 28°) meet at an edge worth drawing; facets of a round
/// tower (16 or more of them, at most 22.5° apart) do not.
const CREASE_COS: f32 = 0.883;

/// Vertex position in metres (x, y from tile units by `units_per_metre`, height from decimetres).
fn position(vertices: &[u8], i: u32, units_per_metre: f32) -> [f32; 3] {
    let at = i as usize * BUILDING_VERTEX_LEN;
    let x = i16::from_le_bytes([vertices[at], vertices[at + 1]]) as f32;
    let y = i16::from_le_bytes([vertices[at + 2], vertices[at + 3]]) as f32;
    let h = u16::from_le_bytes([vertices[at + 4], vertices[at + 5]]) as f32 * 0.1;
    [x / units_per_metre, y / units_per_metre, h]
}

fn normal(a: [f32; 3], b: [f32; 3], c: [f32; 3]) -> [f32; 3] {
    let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
    let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
    let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
    if l > 0.0 { [n[0] / l, n[1] / l, n[2] / l] } else { [0.0, 0.0, 0.0] }
}

/// Index pairs (a line list over the building vertices) of the edges to draw. `indices` holds `index_len`-byte
/// indices, three per triangle, all checked against the vertex count by the format crate.
pub fn outline(vertices: &[u8], indices: &[u8], index_len: usize, units_per_metre: f32) -> Vec<u32> {
    let index = |k: usize| -> u32 {
        let at = k * index_len;
        if index_len == 2 {
            u16::from_le_bytes([indices[at], indices[at + 1]]) as u32
        } else {
            u32::from_le_bytes([indices[at], indices[at + 1], indices[at + 2], indices[at + 3]])
        }
    };
    let triangles = indices.len() / index_len / 3;
    let mut normals = Vec::with_capacity(triangles);
    // (edge key: low index << 32 | high index, triangle): sorted, so that the faces of an edge come together.
    let mut sides: Vec<(u64, u32)> = Vec::with_capacity(triangles * 3);
    for t in 0..triangles {
        let [a, b, c] = [index(t * 3), index(t * 3 + 1), index(t * 3 + 2)];
        normals.push(normal(
            position(vertices, a, units_per_metre),
            position(vertices, b, units_per_metre),
            position(vertices, c, units_per_metre),
        ));
        for (p, q) in [(a, b), (b, c), (c, a)] {
            let (lo, hi) = if p < q { (p, q) } else { (q, p) };
            sides.push(((lo as u64) << 32 | hi as u64, t as u32));
        }
    }
    sides.sort_unstable();
    let on_ground = |i: u32| {
        let at = i as usize * BUILDING_VERTEX_LEN + 4;
        vertices[at] == 0 && vertices[at + 1] == 0
    };
    let mut out = Vec::new();
    let mut k = 0;
    while k < sides.len() {
        let key = sides[k].0;
        let mut end = k + 1;
        while end < sides.len() && sides[end].0 == key {
            end += 1;
        }
        let (a, b) = ((key >> 32) as u32, key as u32);
        let first = normals[sides[k].1 as usize];
        // A free edge, or faces that meet at an angle. Faces of opposite winding on one plane (both sides of a
        // thin wall) count as one plane.
        let crease = end - k == 1
            || sides[k + 1..end].iter().any(|&(_, t)| {
                let n = normals[t as usize];
                (first[0] * n[0] + first[1] * n[1] + first[2] * n[2]).abs() < CREASE_COS
            });
        if crease && !(on_ground(a) && on_ground(b)) {
            out.extend([a, b]);
        }
        k = end;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Time on a real tile: `BIRDOKULO_TILE=<…/14/x/y.bmt> cargo test --release -p birdokulo-map outline_time -- --ignored
    /// --nocapture` (compressed or not).
    #[test]
    #[ignore]
    fn outline_time() {
        let path = std::env::var("BIRDOKULO_TILE").expect("BIRDOKULO_TILE");
        let raw = std::fs::read(&path).unwrap();
        let bytes = birdokulo_map_format::decompress(&raw).unwrap();
        let view = birdokulo_map_format::TileView::parse(&bytes).unwrap();
        let t = std::time::Instant::now();
        let edges = outline(
            &bytes[view.building_vertices.clone()],
            &bytes[view.building_indices.clone()],
            view.index_len,
            crate::gpu::units_per_metre(view.id) as f32,
        );
        let triangles = view.building_indices.len() / view.index_len / 3;
        eprintln!("{triangles} triangles, {} edges in {:.1?}", edges.len() / 2, t.elapsed());
    }

    fn vertex(out: &mut Vec<u8>, x: i16, y: i16, dm: u16) {
        out.extend(x.to_le_bytes());
        out.extend(y.to_le_bytes());
        out.extend(dm.to_le_bytes());
        out.extend([8, 0]);
    }

    /// A box 10 × 10 m, 10 m high, at 1 unit per metre: 4 eaves and 4 corners, no foot, no diagonals.
    #[test]
    fn box_has_eaves_and_corners() {
        let mut v = Vec::new();
        let ring = [(0, 0), (10, 0), (10, 10), (0, 10)];
        for (x, y) in ring {
            vertex(&mut v, x, y, 0);
        }
        for (x, y) in ring {
            vertex(&mut v, x, y, 100);
        }
        let mut ix: Vec<u16> = Vec::new();
        for i in 0..4u16 {
            let j = (i + 1) % 4;
            ix.extend([i, j, j + 4, i, j + 4, i + 4]);
        }
        ix.extend([4, 5, 6, 4, 6, 7]);
        let bytes: Vec<u8> = ix.iter().flat_map(|i| i.to_le_bytes()).collect();
        let mut edges: Vec<(u32, u32)> = outline(&v, &bytes, 2, 1.0).chunks(2).map(|e| (e[0], e[1])).collect();
        edges.sort_unstable();
        let mut want = vec![(4, 5), (5, 6), (6, 7), (4, 7), (0, 4), (1, 5), (2, 6), (3, 7)];
        want.sort_unstable();
        assert_eq!(edges, want);
    }
}
