// SPDX-License-Identifier: MIT
//! Cache and memory limits a host may set, what the map holds, and giving memory back under pressure
//! (`docs/map.md`, "Memory"). The defaults are those of 0.2: 400 tiles in the cache, 160 drawn at once, no byte
//! limit.

use crate::{Map, Slot};

/// Tiles kept before the least recently used go (the default of [`Limits::cache_tiles`]).
pub const DEFAULT_CACHE_TILES: usize = 400;
/// Tiles drawn at once, at most (the default of [`Limits::max_tiles`]).
pub const DEFAULT_MAX_TILES: usize = 160;

/// What the map may hold.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    /// Tiles kept in the cache (loaded or known to be empty), at least 16.
    pub cache_tiles: usize,
    /// Bytes the loaded tiles may take (GPU buffers and the CPU copies of labels and terrain); 0: no limit.
    pub cache_bytes: u64,
    /// Tiles drawn at once, 16 to 1024; fewer is cheaper when the map is tilted (far tiles go first).
    pub max_tiles: usize,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits { cache_tiles: DEFAULT_CACHE_TILES, cache_bytes: 0, max_tiles: DEFAULT_MAX_TILES }
    }
}

/// What the map holds now (bytes are estimates from the buffer sizes; drivers add their own overhead).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MemoryReport {
    /// Tiles loaded (with buffers), known to be empty, and being fetched.
    pub tiles_loaded: usize,
    pub tiles_empty: usize,
    pub tiles_in_flight: usize,
    /// Bytes of the loaded tiles: GPU buffers (vertices, indices, outlines, dash distances) and their CPU parts
    /// (labels, terrain, occlusion heights).
    pub tile_bytes: u64,
    /// Bytes of what every map has whatever it shows: frame attachments (multisampled colour and depth), the shadow
    /// map, the glyph atlas (GPU texture and its CPU copy), uniform and text buffers.
    pub fixed_bytes: u64,
}

/// How hard [`Map::trim_memory`] trims.
pub mod trim {
    /// Drop the loaded tiles the last frame did not draw (the app went to the background, the system asks for
    /// memory). Tiles known to be empty stay known.
    pub const UNUSED_TILES: u32 = 1;
    /// Drop every tile, also those on screen and those known to be empty: the next frame fetches what it needs
    /// again (the system is about to end the app). The fixed part (attachments, shadow map, glyph atlas) stays.
    pub const EVERYTHING: u32 = 2;
}

impl Map {
    /// Sets the cache and drawing limits (values out of range are clamped; see [`Limits`]). Takes effect with the
    /// next tile loaded or frame drawn; returns the limits in effect.
    pub fn set_limits(&mut self, limits: Limits) -> Limits {
        self.limits = Limits {
            cache_tiles: limits.cache_tiles.max(16),
            cache_bytes: limits.cache_bytes,
            max_tiles: limits.max_tiles.clamp(16, 1024),
        };
        self.dirty = true;
        self.evict();
        self.limits
    }

    pub fn limits(&self) -> Limits {
        self.limits
    }

    /// What the map holds now.
    pub fn memory(&self) -> MemoryReport {
        let mut r =
            MemoryReport { fixed_bytes: self.gpu.fixed_bytes() + self.atlas.pixels.len() as u64, ..Default::default() };
        for slot in self.tiles.values() {
            match slot {
                Slot::Ready(t) => {
                    r.tiles_loaded += 1;
                    r.tile_bytes += t.bytes;
                }
                Slot::Empty => r.tiles_empty += 1,
                Slot::Requested => r.tiles_in_flight += 1,
            }
        }
        r
    }

    /// Gives memory back ([`trim::UNUSED_TILES`] or [`trim::EVERYTHING`]); returns the bytes freed (as
    /// [`MemoryReport`] counts them). Tiles being fetched stay asked for. A frame is due afterwards.
    pub fn trim_memory(&mut self, level: u32) -> u64 {
        if level == 0 {
            return 0;
        }
        let before = self.memory();
        let frame = self.frame;
        self.tiles.retain(|_, slot| match slot {
            Slot::Requested => true,
            Slot::Empty => level < trim::EVERYTHING,
            Slot::Ready(t) => level < trim::EVERYTHING && t.last_used >= frame,
        });
        self.dirty = true;
        let after = self.memory();
        (before.tile_bytes + before.fixed_bytes).saturating_sub(after.tile_bytes + after.fixed_bytes)
    }

    /// Bytes of the loaded tiles.
    pub(crate) fn tile_bytes(&self) -> u64 {
        self.tiles.values().map(|s| if let Slot::Ready(t) = s { t.bytes } else { 0 }).sum()
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    #[test]
    fn limits_and_trimming() {
        let Ok((d, q, _)) = crate::offscreen::device() else { return };
        let mut m = Map::new(d, q, crate::offscreen::FORMAT, 400, 300, 1.0, 14);
        assert_eq!(m.limits(), Limits::default());
        let l = m.set_limits(Limits { cache_tiles: 1, cache_bytes: 0, max_tiles: 5000 });
        assert_eq!((l.cache_tiles, l.max_tiles), (16, 1024));
        let r = m.memory();
        assert_eq!(r.tiles_loaded, 0);
        assert!(r.fixed_bytes > 16 << 20, "{r:?}");
        m.set_view(13.4, 52.5, 10.0);
        let wanted = m.requests();
        for id in &wanted {
            m.tile_missing(*id);
        }
        assert_eq!(m.memory().tiles_empty, wanted.len());
        assert_eq!(m.trim_memory(trim::UNUSED_TILES), 0);
        assert_eq!(m.memory().tiles_empty, wanted.len());
        m.trim_memory(trim::EVERYTHING);
        assert_eq!(m.memory().tiles_empty, 0);
    }
}
