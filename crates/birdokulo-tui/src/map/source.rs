// SPDX-License-Identifier: AGPL-3.0-or-later
//! Where the terminal map's tiles come from (`docs/tui.md`, "Data"): an archive (`.bmap`), read at positions, or a
//! tile directory (`z/x/y.bmt` and `meta.json`). Decoded tiles stay in a tile cache of the map engine
//! (`birdokulo_map::TileCache`, the one of the map's `MapState`, as the GPU map keeps its tiles) up to a fixed size,
//! the least recently used out first.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use birdokulo_map::state::Slot;
use birdokulo_map::{CachedTile, Limits, TileCache, TileSetMeta};
use birdokulo_map_format::archive::{Archive, FIRST_FETCH, Header, Lookup};
use birdokulo_map_format::{Tile, TileId, decompress};

/// How many bytes of decoded tiles the cache keeps (a tile of zoom 14 in a city: one to two megabytes).
pub const CACHE_BYTES: u64 = 64 << 20;
/// How many tiles the cache keeps, those known to be missing included.
const CACHE_TILES: usize = 4096;

/// Why a tile set could not be opened.
#[derive(Debug, thiserror::Error)]
pub enum SourceError {
    #[error("{path}: {source}")]
    Io { path: String, source: std::io::Error },
    #[error("{path}: not a tile archive or directory: {reason}")]
    Format { path: String, reason: String },
}

enum Store {
    Dir(PathBuf),
    Archive { file: Mutex<File>, archive: Mutex<Archive> },
}

/// A tile set: its tiles and its `meta.json`.
pub struct TileSource {
    store: Store,
    /// The set's `meta.json`, if it has one that reads.
    pub meta: Option<TileSetMeta>,
}

/// A decoded tile in the cache: the tile, its size (twice its decoded bytes) and when it was last asked for.
#[derive(Debug)]
pub struct Decoded {
    tile: Arc<Tile>,
    bytes: u64,
    last_used: u64,
}

/// How much a tile cache of the terminal map keeps ([`TileCache::evict`]).
pub const CACHE_LIMITS: Limits = Limits { cache_tiles: CACHE_TILES, cache_bytes: CACHE_BYTES, max_tiles: 1024 };

impl CachedTile for Decoded {
    fn bytes(&self) -> u64 {
        self.bytes
    }
    fn last_used(&self) -> u64 {
        self.last_used
    }
    fn set_last_used(&mut self, clock: u64) {
        self.last_used = clock;
    }
    fn labels(&self) -> (&[birdokulo_map_format::LabelView], &[birdokulo_map_format::LineLabelView]) {
        (&self.tile.labels, &self.tile.line_labels)
    }
    fn terrain(&self) -> Option<&birdokulo_map_format::TerrainGrid> {
        self.tile.terrain.as_ref()
    }
}

impl std::fmt::Debug for TileSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TileSource").field("meta", &self.meta.is_some()).finish()
    }
}

fn read_at(file: &mut File, offset: u64, len: usize) -> std::io::Result<Vec<u8>> {
    let mut buf = vec![0; len];
    file.seek(SeekFrom::Start(offset))?;
    file.read_exact(&mut buf)?;
    Ok(buf)
}

impl TileSource {
    /// Opens an archive or a directory.
    pub fn open(path: &Path) -> Result<TileSource, SourceError> {
        let io = |source| SourceError::Io { path: path.display().to_string(), source };
        let format = |reason: String| SourceError::Format { path: path.display().to_string(), reason };
        let (store, meta) = if path.is_dir() {
            let meta = std::fs::read_to_string(path.join("meta.json")).ok();
            (Store::Dir(path.to_path_buf()), meta)
        } else {
            let mut file = File::open(path).map_err(io)?;
            let len = file.metadata().map_err(io)?.len();
            let start = read_at(&mut file, 0, (FIRST_FETCH as u64).min(len) as usize).map_err(io)?;
            let header = Header::parse(&start).map_err(|e| format(e.to_string()))?;
            if !birdokulo_map_format::reads_version(header.tile_version) {
                return Err(format(format!(
                    "tile format {}, this program reads {}",
                    header.tile_version,
                    birdokulo_map_format::supported_versions()
                )));
            }
            let root = read_at(&mut file, header.root.0, header.root.1 as usize).map_err(io)?;
            let archive = Archive::new(header, &root).map_err(|e| format(e.to_string()))?;
            let meta =
                read_at(&mut file, header.meta.0, header.meta.1 as usize).ok().and_then(|b| String::from_utf8(b).ok());
            (Store::Archive { file: Mutex::new(file), archive: Mutex::new(archive) }, meta)
        };
        let meta = meta.and_then(|m| TileSetMeta::from_json(&m).ok());
        Ok(TileSource { store, meta })
    }

    /// The highest zoom with tiles (`meta.json`; 14 without one, as the preparation builds them).
    pub fn max_zoom(&self) -> u8 {
        self.meta.as_ref().and_then(|m| m.max_zoom).unwrap_or(14)
    }

    /// Whether the tile can be there at all: inside the set's bounds.
    fn inside(&self, id: TileId) -> bool {
        let Some([lon0, lat0, lon1, lat1]) = self.meta.as_ref().and_then(|m| m.bounds) else { return true };
        let (x0, y1) = birdokulo_map_format::lon_lat_to_world(lon0, lat0);
        let (x1, y0) = birdokulo_map_format::lon_lat_to_world(lon1, lat1);
        let n = f64::from(1u32 << id.z);
        let (tx0, ty0) = (f64::from(id.x) / n, f64::from(id.y) / n);
        tx0 + 1.0 / n >= x0 && tx0 <= x1 && ty0 + 1.0 / n >= y0 && ty0 <= y1
    }

    fn bytes(&self, id: TileId) -> Option<Vec<u8>> {
        match &self.store {
            Store::Dir(dir) => std::fs::read(dir.join(id.path())).ok(),
            Store::Archive { file, archive } => {
                let mut file = file.lock().ok()?;
                let mut archive = archive.lock().ok()?;
                loop {
                    match archive.lookup(id) {
                        Lookup::Tile { offset, len } => return read_at(&mut file, offset, len as usize).ok(),
                        Lookup::Directory { offset, len } => {
                            let dir = read_at(&mut file, offset, len as usize).ok()?;
                            archive.add_directory(offset, &dir).ok()?;
                        }
                        Lookup::Missing => return None,
                    }
                }
            }
        }
    }

    /// A tile, decoded, from `cache` or the set; `None` where the set has none (remembered as well). `clock`: the
    /// cache's clock, a frame count – tiles used in the last two frames stay, older ones go beyond
    /// [`CACHE_LIMITS`].
    pub fn tile(&self, cache: &mut TileCache<Decoded>, clock: u64, id: TileId) -> Option<Arc<Tile>> {
        match cache.get_mut(id) {
            Some(Slot::Ready(t)) => {
                t.set_last_used(clock);
                return Some(t.tile.clone());
            }
            Some(Slot::Empty) => return None,
            _ => {}
        }
        let decoded = self
            .inside(id)
            .then(|| self.bytes(id))
            .flatten()
            .and_then(|raw| decompress(&raw).ok().map(|b| b.into_owned()))
            .and_then(|b| Tile::decode(&b).ok().map(|(_, t)| (Arc::new(t), b.len())));
        let tile = match decoded {
            Some((tile, n)) => {
                cache.insert_ready(id, Decoded { tile: tile.clone(), bytes: n as u64 * 2, last_used: clock });
                Some(tile)
            }
            None => {
                cache.insert_empty(id);
                None
            }
        };
        cache.evict(&CACHE_LIMITS, clock);
        tile
    }

    /// The attribution: every source the set names, as one line; OpenStreetMap's without a `meta.json`.
    pub fn attribution(&self) -> String {
        let osm = format!("{}, ODbL 1.0", birdokulo_map_format::OPENSTREETMAP.text);
        let Some(meta) = &self.meta else { return osm };
        let mut parts: Vec<String> = Vec::new();
        for (id, info) in meta.source_info() {
            let text = match info {
                Some(s) if s.id == "osm" || s.licence == "ODbL-1.0" => osm.clone(),
                Some(s) if s.licence.is_empty() => s.text.to_string(),
                Some(s) => format!("{}, {}", s.text, s.licence),
                None => id.to_string(),
            };
            if !parts.contains(&text) {
                parts.push(text);
            }
        }
        if parts.is_empty() { osm } else { parts.join(" · ") }
    }

    /// The full attribution, a line each: every source the set names with its licence and where to read it, and the
    /// date of the data where `meta.json` gives one.
    pub fn attribution_lines(&self) -> Vec<String> {
        let osm = &birdokulo_map_format::OPENSTREETMAP;
        let line = |s: &birdokulo_map_format::Source| {
            [s.text, s.licence, s.url].iter().filter(|t| !t.is_empty()).copied().collect::<Vec<_>>().join(" – ")
        };
        let mut lines: Vec<String> = Vec::new();
        let infos = self.meta.as_ref().map(|m| m.source_info()).unwrap_or_default();
        for (id, info) in &infos {
            let text = match info {
                Some(s) => line(s),
                None => id.to_string(),
            };
            if !lines.contains(&text) {
                lines.push(text);
            }
        }
        if lines.is_empty() {
            lines.push(line(osm));
        }
        if let Some(date) = self.meta.as_ref().and_then(|m| m.data_date.as_deref()) {
            lines.push(format!("data as of {date}"));
        }
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_directory_of_tiles_reads_and_caches() {
        let dir = std::env::temp_dir().join(format!("birdokulo-tui-source-{}", std::process::id()));
        let id = TileId::new(3, 4, 2);
        std::fs::create_dir_all(dir.join("3/4")).unwrap();
        let tile = Tile { flags: 0, ..Tile::default() };
        std::fs::write(dir.join(id.path()), tile.encode(id)).unwrap();
        std::fs::write(
            dir.join("meta.json"),
            r#"{"format":"birdokulo-map-tiles","version":8,"maxzoom":12,"sources":[{"id":"osm"}]}"#,
        )
        .unwrap();
        let source = TileSource::open(&dir).unwrap();
        let mut cache = TileCache::default();
        assert_eq!(source.max_zoom(), 12);
        assert!(source.tile(&mut cache, 1, id).is_some());
        assert!(source.tile(&mut cache, 1, TileId::new(3, 5, 2)).is_none());
        assert_eq!(cache.len(), 2);
        assert!(source.attribution().contains("OpenStreetMap"), "{}", source.attribution());
        assert_eq!(
            source.attribution_lines(),
            ["© OpenStreetMap contributors – ODbL-1.0 – https://www.openstreetmap.org/copyright"]
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
