// SPDX-License-Identifier: MIT
//! Dashed lines without a change of the tile format: when a tile is uploaded, the distance along each line (tile
//! units, from where the line enters the tile) is computed from its strip of quads and goes to the GPU as a second
//! vertex stream; the line shader cuts the line into dashes by the class's pattern (`dash` in styles,
//! `docs/map.md`, "Styles and themes").
//!
//! The preparation writes every line as a strip: two vertices per point (`2i`, `2i + 1`), and per segment the
//! indices `a, b, c, b, d, c` with `a = 2i`, `c = 2i + 2` (`birdokulo-map-prep`, `geom::push_line`). A segment whose
//! first point is not the last point of the segment before starts a new line. The pattern restarts where a line is
//! cut at a tile's edge (OPEN: carry the phase over from the neighbour tile).

use birdokulo_map_format::LINE_VERTEX_LEN;

/// Distance along its line of every line vertex, in tile units (`f32`, one per vertex); zero where the indices do
/// not follow the strip layout.
pub fn along(vertices: &[u8], indices: &[u8], index_len: usize) -> Vec<f32> {
    let count = vertices.len() / LINE_VERTEX_LEN;
    let mut out = vec![0.0f32; count];
    let index = |k: usize| -> Option<usize> {
        let b = indices.get(k * index_len..(k + 1) * index_len)?;
        Some(if index_len == 2 {
            u16::from_le_bytes([b[0], b[1]]) as usize
        } else {
            u32::from_le_bytes(b.try_into().ok()?) as usize
        })
    };
    let point = |v: usize| -> Option<(f32, f32)> {
        let b = vertices.get(v * LINE_VERTEX_LEN..v * LINE_VERTEX_LEN + 4)?;
        Some((i16::from_le_bytes([b[0], b[1]]) as f32, i16::from_le_bytes([b[2], b[3]]) as f32))
    };
    let segments = indices.len() / index_len / 6;
    let mut last_end: Option<usize> = None;
    for s in 0..segments {
        let (Some(a), Some(c)) = (index(s * 6), index(s * 6 + 2)) else { break };
        if a % 2 != 0 || c != a + 2 || c >= count {
            last_end = None;
            continue;
        }
        let (Some(p), Some(q)) = (point(a), point(c)) else { break };
        let start = if last_end == Some(a) { out[a] } else { 0.0 };
        let end = start + (q.0 - p.0).hypot(q.1 - p.1);
        out[a] = start;
        out[a + 1] = start;
        out[c] = end;
        if c + 1 < count {
            out[c + 1] = end;
        }
        last_end = Some(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strip(points: &[(i16, i16)], base: u32, verts: &mut Vec<u8>, idx: &mut Vec<u8>) {
        for (x, y) in points {
            for _ in 0..2 {
                verts.extend_from_slice(&x.to_le_bytes());
                verts.extend_from_slice(&y.to_le_bytes());
                verts.extend_from_slice(&[0, 0, 0, 0]);
            }
        }
        for i in 0..points.len() as u32 - 1 {
            let (a, b, c, d) = (base + 2 * i, base + 2 * i + 1, base + 2 * i + 2, base + 2 * i + 3);
            for k in [a, b, c, b, d, c] {
                idx.extend_from_slice(&(k as u16).to_le_bytes());
            }
        }
    }

    #[test]
    fn distances_along_two_lines() {
        let (mut v, mut i) = (Vec::new(), Vec::new());
        strip(&[(0, 0), (30, 40), (30, 50)], 0, &mut v, &mut i);
        strip(&[(100, 100), (100, 110)], 6, &mut v, &mut i);
        assert_eq!(along(&v, &i, 2), vec![0.0, 0.0, 50.0, 50.0, 60.0, 60.0, 0.0, 0.0, 10.0, 10.0]);
        // Indices that do not follow the strip layout leave zeros, and nothing panics.
        assert_eq!(along(&v, &[0, 0, 1, 0, 9, 0, 1, 0, 3, 0, 2, 0], 2), vec![0.0; 10]);
        assert!(along(&v[..5], &i, 2).iter().all(|d| *d == 0.0));
    }
}
