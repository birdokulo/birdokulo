// SPDX-License-Identifier: MIT
//! Raster layers of the host: XYZ tiles in Web Mercator that the host supplies as RGBA pixels, asked for like the
//! map's own tiles ([`crate::Map::raster_requests`]), kept on the GPU (least recently used go first) and drawn on
//! the ground, a loaded parent standing in for a child that is still on its way.

use std::collections::HashMap;

use birdokulo_map_format::TileId;

/// Raster tiles kept per layer.
pub const CACHE: usize = 256;
/// Tiles asked for at once per layer.
pub const IN_FLIGHT: usize = 12;
/// Largest side of a raster tile in pixels.
pub const MAX_SIDE: u32 = 4096;

#[derive(Debug)]
pub enum Slot {
    Requested,
    Missing,
    Ready { group: wgpu::BindGroup, last_used: u64 },
}

/// A raster layer's tiles and the meshes they are drawn on.
#[derive(Debug)]
pub struct Raster {
    /// The levels the host has tiles for; above `max_level` they are stretched.
    pub min_level: u8,
    pub max_level: u8,
    pub tiles: HashMap<TileId, Slot>,
    pub in_flight: usize,
    /// Per drawn square: the terrain revision its heights are from, the grid, the frame it was last drawn in.
    pub meshes: HashMap<TileId, (u64, wgpu::Buffer, u64)>,
}

impl Raster {
    pub fn new(min_level: u8, max_level: u8) -> Raster {
        let max_level = max_level.min(22);
        Raster {
            min_level: min_level.min(max_level),
            max_level,
            tiles: HashMap::new(),
            in_flight: 0,
            meshes: HashMap::new(),
        }
    }

    /// Forgets every tile (the host's source changed): they are asked for again.
    pub fn clear(&mut self) {
        self.tiles.clear();
        self.in_flight = 0;
    }

    pub fn settle(&mut self, id: TileId) {
        if matches!(self.tiles.get(&id), Some(Slot::Requested)) {
            self.in_flight = self.in_flight.saturating_sub(1);
        }
    }

    /// Drops the least recently used tiles and meshes beyond the cache's size.
    pub fn evict(&mut self, frame: u64) {
        if self.tiles.len() > CACHE {
            let mut old: Vec<(u64, TileId)> = self
                .tiles
                .iter()
                .filter_map(|(id, s)| match s {
                    Slot::Ready { last_used, .. } => Some((*last_used, *id)),
                    Slot::Missing => Some((0, *id)),
                    Slot::Requested => None,
                })
                .filter(|(used, _)| used + 2 < frame)
                .collect();
            old.sort();
            let excess = self.tiles.len() - CACHE;
            for (_, id) in old.into_iter().take(excess) {
                self.tiles.remove(&id);
            }
        }
        if self.meshes.len() > CACHE {
            self.meshes.retain(|_, m| m.2 + 2 >= frame);
        }
    }

    /// The tile to draw for a square: itself or its nearest loaded ancestor (up to 6 levels up), with the transform
    /// from the square's units to the texture.
    pub fn source(&mut self, square: TileId, frame: u64) -> Option<(wgpu::BindGroup, [f32; 4])> {
        let mut t = square;
        loop {
            if let Some(Slot::Ready { group, last_used }) = self.tiles.get_mut(&t) {
                *last_used = frame;
                let k = (1u64 << (square.z - t.z)) as f64;
                let off = [square.x as f64 / k - t.x as f64, square.y as f64 / k - t.y as f64];
                return Some((group.clone(), [(1.0 / k) as f32, (1.0 / k) as f32, off[0] as f32, off[1] as f32]));
            }
            if square.z - t.z >= 6 {
                return None;
            }
            t = t.parent()?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_are_ordered_and_capped() {
        let r = Raster::new(9, 30);
        assert_eq!((r.min_level, r.max_level), (9, 22));
        let r = Raster::new(12, 5);
        assert_eq!((r.min_level, r.max_level), (5, 5));
    }
}
