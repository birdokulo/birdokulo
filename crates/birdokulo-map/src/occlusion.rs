// SPDX-License-Identifier: MIT
//! Labels hidden behind buildings and hills (`docs/map.md`, "Labels"): a label whose anchor cannot be seen from the
//! camera is not drawn. Each tile with buildings keeps a coarse grid of their heights (computed once at upload: per
//! cell the highest roof of the building triangles covering its centre or with a corner in it); per frame the ray from a label's anchor towards the camera is walked over the terrain and that grid.
//!
//! The anchor itself is taken on top of whatever stands there (a house number on its house is not hidden by its own
//! walls), so only things between the anchor and the camera hide it.

use std::collections::HashMap;

use birdokulo_map_format::{BUILDING_VERTEX_LEN, EXTENT, TerrainGrid, TileId};

use crate::Camera;

/// Cells per tile side of the height grid (at z14 in Germany a cell is about 15 m).
pub const CELLS: usize = 96;
/// Samples along a ray, at most, and the first step in metres (steps grow by `GROWTH` each).
const SAMPLES: usize = 48;
const FIRST_STEP_METRES: f64 = 6.0;
const GROWTH: f64 = 1.12;
/// Nothing in the data stands higher than this above its ground (metres; the tallest building in Germany is about
/// 260 m).
const TALLEST: f64 = 400.0;

/// The highest roof per cell of a tile, in metres above the ground.
#[derive(Clone, Debug)]
pub struct Roofs {
    heights: Vec<u8>,
}

impl Roofs {
    /// From a tile's building vertices and triangles (as in the file); none without buildings.
    pub fn from_buildings(vertices: &[u8], indices: &[u8], index_len: usize) -> Option<Roofs> {
        if vertices.is_empty() || indices.is_empty() {
            return None;
        }
        let vertex = |i: usize| -> Option<(f32, f32, f32)> {
            let b = vertices.get(i * BUILDING_VERTEX_LEN..i * BUILDING_VERTEX_LEN + 6)?;
            let x = i16::from_le_bytes([b[0], b[1]]) as f32;
            let y = i16::from_le_bytes([b[2], b[3]]) as f32;
            Some((x, y, u16::from_le_bytes([b[4], b[5]]) as f32 * 0.1))
        };
        let index = |k: usize| -> Option<usize> {
            let b = indices.get(k * index_len..(k + 1) * index_len)?;
            Some(if index_len == 2 {
                u16::from_le_bytes([b[0], b[1]]) as usize
            } else {
                u32::from_le_bytes(b.try_into().ok()?) as usize
            })
        };
        let mut heights = vec![0u8; CELLS * CELLS];
        let cell = EXTENT as f32 / CELLS as f32;
        let to_cell = |v: f32| ((v / cell).floor().max(0.0) as usize).min(CELLS - 1);
        let a3 = |p: (f32, f32, f32)| (p.0, p.1);
        for t in 0..indices.len() / index_len / 3 {
            let (Some(a), Some(b), Some(c)) = (index(t * 3), index(t * 3 + 1), index(t * 3 + 2)) else { break };
            let (Some(a), Some(b), Some(c)) = (vertex(a), vertex(b), vertex(c)) else { continue };
            let top = a.2.max(b.2).max(c.2).ceil().min(255.0) as u8;
            if top == 0 {
                continue;
            }
            let (x0, x1) = (to_cell(a.0.min(b.0).min(c.0)), to_cell(a.0.max(b.0).max(c.0)));
            let (y0, y1) = (to_cell(a.1.min(b.1).min(c.1)), to_cell(a.1.max(b.1).max(c.1)));
            // Cells whose centre lies in the triangle, and the cells of its corners.
            let side =
                |p: (f32, f32), q: (f32, f32), r: (f32, f32)| (q.0 - p.0) * (r.1 - p.1) - (q.1 - p.1) * (r.0 - p.0);
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let m = ((x as f32 + 0.5) * cell, (y as f32 + 0.5) * cell);
                    let (s0, s1, s2) = (side(a3(a), a3(b), m), side(a3(b), a3(c), m), side(a3(c), a3(a), m));
                    let inside = (s0 >= 0.0 && s1 >= 0.0 && s2 >= 0.0) || (s0 <= 0.0 && s1 <= 0.0 && s2 <= 0.0);
                    let corner = [a, b, c].iter().any(|p| to_cell(p.0) == x && to_cell(p.1) == y);
                    if inside || corner {
                        let h = &mut heights[y * CELLS + x];
                        *h = (*h).max(top);
                    }
                }
            }
        }
        heights.iter().any(|h| *h > 0).then_some(Roofs { heights })
    }

    /// Metres above the ground at a point in tile units.
    pub fn at(&self, u: f64, v: f64) -> f64 {
        let c = |p: f64| ((p / EXTENT as f64 * CELLS as f64).floor().max(0.0) as usize).min(CELLS - 1);
        self.heights[c(v) * CELLS + c(u)] as f64
    }

    pub fn bytes(&self) -> u64 {
        self.heights.len() as u64
    }
}

/// What stands on the ground, from the tiles a frame draws.
#[derive(Debug)]
pub struct Surface<'a> {
    tiles: HashMap<TileId, (Option<&'a TerrainGrid>, Option<&'a Roofs>)>,
    /// Zoom levels present, highest first.
    levels: Vec<u8>,
    /// Terrain exaggeration and how far buildings have risen (0 to 1; 0 in 2D).
    exaggeration: f64,
    buildings: f64,
}

impl<'a> Surface<'a> {
    pub fn new(
        tiles: impl Iterator<Item = (TileId, Option<&'a TerrainGrid>, Option<&'a Roofs>)>,
        exaggeration: f64,
        buildings: f64,
    ) -> Surface<'a> {
        let tiles: HashMap<_, _> = tiles.map(|(id, t, r)| (id, (t, r))).collect();
        let mut levels: Vec<u8> = tiles.keys().map(|id| id.z).collect();
        levels.sort_unstable_by(|a, b| b.cmp(a));
        levels.dedup();
        Surface { tiles, levels, exaggeration, buildings }
    }

    /// Whether anything can hide a label at all (terrain flat and no buildings standing: nothing).
    pub fn can_hide(&self) -> bool {
        self.exaggeration > 0.0 || self.buildings > 0.0
    }

    /// Height of the terrain and of what stands on it at a world point, in metres (exaggerated terrain, buildings
    /// as far as they have risen), from the drawn tile of the highest level that holds the point.
    fn height(&self, x: f64, y: f64) -> (f64, f64) {
        for z in &self.levels {
            let n = (1u64 << z) as f64;
            let (tx, ty) = ((x * n).floor(), (y * n).floor());
            if tx < 0.0 || ty < 0.0 || tx >= n || ty >= n {
                continue;
            }
            if let Some((terrain, roofs)) = self.tiles.get(&TileId::new(*z, tx as u32, ty as u32)) {
                let (u, v) = ((x * n - tx) * EXTENT as f64, (y * n - ty) * EXTENT as f64);
                let ground = terrain.map_or(0.0, |t| t.at(u, v) * self.exaggeration);
                let roof = roofs.map_or(0.0, |r| r.at(u, v) * self.buildings);
                return (ground, roof);
            }
        }
        (0.0, 0.0)
    }

    /// Whether the point `(x, y)` (world units) on the ground is hidden from the camera.
    pub fn hidden(&self, camera: &Camera, x: f64, y: f64) -> bool {
        let (ground, roof) = self.height(x, y);
        let start = ground + roof;
        // The camera over the ground (world units) and its height in metres.
        let (cx, cy, ch) = camera.position();
        let lat = std::f64::consts::FRAC_PI_2 - 2.0 * (std::f64::consts::PI * (2.0 * y - 1.0)).exp().atan();
        let metres_per_world = crate::EARTH_CIRCUMFERENCE * lat.cos();
        let eye = ch * metres_per_world + camera.elevation;
        let (dx, dy) = ((cx - x) * metres_per_world, (cy - y) * metres_per_world);
        let horizontal = dx.hypot(dy);
        if horizontal < 1.0 || eye <= start {
            return false;
        }
        let rise = (eye - start) / horizontal;
        let mut s = FIRST_STEP_METRES;
        let mut step = FIRST_STEP_METRES;
        for _ in 0..SAMPLES {
            if s >= horizontal {
                break;
            }
            let ray = start + rise * s;
            if self.exaggeration <= 0.0 && ray > TALLEST {
                break;
            }
            let k = s / horizontal;
            let (g, r) = self.height(x + (cx - x) * k, y + (cy - y) * k);
            if g + r > ray {
                return true;
            }
            step *= GROWTH;
            s += step;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roofs_from_one_building() {
        // One triangle at 20 m over the cells around (1000, 1000).
        let mut v = Vec::new();
        for (x, y) in [(1000i16, 1000i16), (1100, 1000), (1000, 1100)] {
            v.extend_from_slice(&x.to_le_bytes());
            v.extend_from_slice(&y.to_le_bytes());
            v.extend_from_slice(&200u16.to_le_bytes());
            v.extend_from_slice(&[8, 0]);
        }
        let i: Vec<u8> = [0u16, 1, 2].iter().flat_map(|k| k.to_le_bytes()).collect();
        let r = Roofs::from_buildings(&v, &i, 2).unwrap();
        assert_eq!(r.at(1050.0, 1050.0), 20.0);
        assert_eq!(r.at(3000.0, 3000.0), 0.0);
        assert!(Roofs::from_buildings(&v, &[], 2).is_none());
        assert!(Roofs::from_buildings(&v[..10], &i, 2).is_none());
    }
}
