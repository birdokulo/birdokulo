// SPDX-License-Identifier: MIT
//! A tile set in one file (`.bmap`): `meta.json` and every tile, read with HTTP range requests (or from disk), so a
//! static host or object store serves a whole country as one file.
//!
//! ```text
//! header (64 bytes) | root directory | leaf directories … | meta.json | tile data …
//! ```
//!
//! The root directory lists the tiles up to [`LEAF_ZOOM`] and, for each tile of that zoom with tiles below it, a
//! leaf directory with those tiles. A client reads the header and the root once (both in the first
//! [`FIRST_FETCH`] bytes as a rule), then one leaf directory per area it looks at, then the tiles. Identical tiles
//! (empty sea) are stored once. Every number is little-endian.
//!
//! | Offset | Size | Header field |
//! |---|---|---|
//! | 0 | 4 | magic `BMA1` (`FGA1` before 2026-12-12, still read) |
//! | 4 | 2 | archive version (`1`) |
//! | 6 | 2 | tile format version |
//! | 8 | 8 | root directory offset |
//! | 16 | 4 | root directory length |
//! | 20 | 4 | tiles |
//! | 24 | 4 | distinct tiles |
//! | 28 | 1 | leaf zoom |
//! | 29 | 3 | reserved |
//! | 32 | 8 | `meta.json` offset |
//! | 40 | 4 | `meta.json` length |
//! | 44 | 20 | reserved |
//!
//! A directory: `count: u32`, then `count` entries sorted by key, 20 bytes each: `key: u64` (bit 63: a leaf
//! directory, bits 58–62 zoom, 29–57 x, 0–28 y), `offset: u64`, `length: u32`.

use std::collections::HashMap;

use crate::{Error, TileId};

pub const ARCHIVE_MAGIC: [u8; 4] = *b"BMA1";
/// The magic of archives written before the rename (birdokulo, until 2026-12-12); still read, until the next tile
/// format version.
pub const OLD_ARCHIVE_MAGIC: [u8; 4] = *b"FGA1";
pub const ARCHIVE_VERSION: u16 = 1;
pub const ARCHIVE_HEADER_LEN: usize = 64;
/// Tiles of this zoom and above are found through leaf directories.
pub const LEAF_ZOOM: u8 = 8;
/// What a client should fetch first: the header and, as a rule, the root directory.
pub const FIRST_FETCH: usize = 128 * 1024;
const ENTRY_LEN: usize = 20;
const LEAF: u64 = 1 << 63;
/// The largest directory a reader accepts (a few hundred thousand entries).
const MAX_DIRECTORY: usize = 16 << 20;

/// The key of a tile in a directory.
pub fn key(id: TileId) -> u64 {
    ((id.z as u64) << 58) | ((id.x as u64) << 29) | id.y as u64
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    pub key: u64,
    pub offset: u64,
    pub len: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub tile_version: u16,
    pub root: (u64, u32),
    pub tiles: u32,
    pub distinct: u32,
    pub leaf_zoom: u8,
    pub meta: (u64, u32),
}

impl Header {
    pub fn encode(&self) -> [u8; ARCHIVE_HEADER_LEN] {
        let mut h = [0u8; ARCHIVE_HEADER_LEN];
        h[0..4].copy_from_slice(&ARCHIVE_MAGIC);
        h[4..6].copy_from_slice(&ARCHIVE_VERSION.to_le_bytes());
        h[6..8].copy_from_slice(&self.tile_version.to_le_bytes());
        h[8..16].copy_from_slice(&self.root.0.to_le_bytes());
        h[16..20].copy_from_slice(&self.root.1.to_le_bytes());
        h[20..24].copy_from_slice(&self.tiles.to_le_bytes());
        h[24..28].copy_from_slice(&self.distinct.to_le_bytes());
        h[28] = self.leaf_zoom;
        h[32..40].copy_from_slice(&self.meta.0.to_le_bytes());
        h[40..44].copy_from_slice(&self.meta.1.to_le_bytes());
        h
    }

    pub fn parse(bytes: &[u8]) -> Result<Header, Error> {
        if bytes.len() < ARCHIVE_HEADER_LEN {
            return Err(Error::Truncated);
        }
        if bytes[0..4] != ARCHIVE_MAGIC && bytes[0..4] != OLD_ARCHIVE_MAGIC {
            return Err(Error::Magic);
        }
        let u16_at = |i: usize| u16::from_le_bytes([bytes[i], bytes[i + 1]]);
        let u32_at = |i: usize| u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap_or_default());
        let u64_at = |i: usize| u64::from_le_bytes(bytes[i..i + 8].try_into().unwrap_or_default());
        let version = u16_at(4);
        if version != ARCHIVE_VERSION {
            return Err(Error::ArchiveVersion(version));
        }
        Ok(Header {
            tile_version: u16_at(6),
            root: (u64_at(8), u32_at(16)),
            tiles: u32_at(20),
            distinct: u32_at(24),
            leaf_zoom: bytes[28],
            meta: (u64_at(32), u32_at(40)),
        })
    }
}

/// A directory's bytes (entries are sorted here).
pub fn encode_directory(entries: &mut [Entry]) -> Vec<u8> {
    entries.sort_by_key(|e| e.key);
    let mut out = Vec::with_capacity(4 + entries.len() * ENTRY_LEN);
    out.extend_from_slice(&(entries.len() as u32).to_le_bytes());
    for e in entries.iter() {
        out.extend_from_slice(&e.key.to_le_bytes());
        out.extend_from_slice(&e.offset.to_le_bytes());
        out.extend_from_slice(&e.len.to_le_bytes());
    }
    out
}

pub fn parse_directory(bytes: &[u8]) -> Result<Vec<Entry>, Error> {
    if bytes.len() < 4 || bytes.len() > MAX_DIRECTORY {
        return Err(Error::Truncated);
    }
    let n = u32::from_le_bytes(bytes[0..4].try_into().unwrap_or_default()) as usize;
    if bytes.len() != 4 + n * ENTRY_LEN {
        return Err(Error::Truncated);
    }
    let entries: Vec<Entry> = bytes[4..]
        .as_chunks::<ENTRY_LEN>()
        .0
        .iter()
        .map(|e| Entry {
            key: u64::from_le_bytes(e[0..8].try_into().unwrap_or_default()),
            offset: u64::from_le_bytes(e[8..16].try_into().unwrap_or_default()),
            len: u32::from_le_bytes(e[16..20].try_into().unwrap_or_default()),
        })
        .collect();
    if !entries.windows(2).all(|w| w[0].key < w[1].key) {
        return Err(Error::Index);
    }
    Ok(entries)
}

/// Where a tile is, or what to fetch first to find out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lookup {
    /// The tile's bytes.
    Tile { offset: u64, len: u32 },
    /// A leaf directory to fetch and pass to [`Archive::add_directory`] first.
    Directory { offset: u64, len: u32 },
    /// No such tile (nothing there).
    Missing,
}

/// The directories of an archive a client has read so far. It does no I/O itself.
#[derive(Debug)]
pub struct Archive {
    pub header: Header,
    root: Vec<Entry>,
    leaves: HashMap<u64, Vec<Entry>>,
}

impl Archive {
    /// From the header and the root directory's bytes.
    pub fn new(header: Header, root: &[u8]) -> Result<Archive, Error> {
        Ok(Archive { header, root: parse_directory(root)?, leaves: HashMap::new() })
    }

    /// From the first bytes of the file, if they hold the root directory (else: fetch `header.root` and use
    /// [`Archive::new`]). For clients: an archive of tiles in a format they cannot read is refused here, before a
    /// single tile is fetched.
    pub fn from_start(bytes: &[u8]) -> Result<Archive, Error> {
        let header = Header::parse(bytes)?;
        if !crate::reads_version(header.tile_version) {
            return Err(Error::Version(header.tile_version));
        }
        let (offset, len) = (header.root.0 as usize, header.root.1 as usize);
        let root = bytes.get(offset..offset.saturating_add(len)).ok_or(Error::Truncated)?;
        Archive::new(header, root)
    }

    pub fn lookup(&self, id: TileId) -> Lookup {
        let find = |dir: &[Entry], k: u64| dir.binary_search_by_key(&k, |e| e.key).ok().map(|i| dir[i]);
        if id.z < self.header.leaf_zoom {
            return find(&self.root, key(id))
                .map_or(Lookup::Missing, |e| Lookup::Tile { offset: e.offset, len: e.len });
        }
        let shift = id.z - self.header.leaf_zoom;
        let parent = TileId::new(self.header.leaf_zoom, id.x >> shift, id.y >> shift);
        let Some(leaf) = find(&self.root, key(parent) | LEAF) else { return Lookup::Missing };
        match self.leaves.get(&leaf.offset) {
            Some(dir) => find(dir, key(id)).map_or(Lookup::Missing, |e| Lookup::Tile { offset: e.offset, len: e.len }),
            None => Lookup::Directory { offset: leaf.offset, len: leaf.len },
        }
    }

    /// A leaf directory fetched for a [`Lookup::Directory`] at `offset`.
    pub fn add_directory(&mut self, offset: u64, bytes: &[u8]) -> Result<(), Error> {
        if !self.root.iter().any(|e| e.key & LEAF != 0 && e.offset == offset && e.len as usize == bytes.len()) {
            return Err(Error::Index);
        }
        self.leaves.insert(offset, parse_directory(bytes)?);
        Ok(())
    }
}

/// Builds an archive from tiles (any order) and `meta.json`: the bytes before the tile data and where each
/// distinct tile goes. The writer appends the tiles in `order` after the returned head.
#[derive(Debug)]
pub struct Layout {
    pub head: Vec<u8>,
    /// Indices into the given tiles, in the order their bytes follow the head.
    pub order: Vec<usize>,
}

/// `tiles`: id, length and a hash of the bytes (equal hashes and lengths are stored once – use a strong hash).
pub fn layout(tiles: &[(TileId, u32, u128)], meta: &[u8], tile_version: u16) -> Layout {
    // Distinct tiles in key order, each placed once.
    let mut ids: Vec<usize> = (0..tiles.len()).collect();
    ids.sort_by_key(|i| key(tiles[*i].0));
    let mut first: HashMap<(u128, u32), usize> = HashMap::new();
    let mut order = Vec::new();
    let mut relative: Vec<u64> = vec![0; tiles.len()];
    let mut data_len = 0u64;
    for &i in &ids {
        let (_, len, hash) = tiles[i];
        match first.get(&(hash, len)) {
            Some(&j) => relative[i] = relative[j],
            None => {
                first.insert((hash, len), i);
                relative[i] = data_len;
                data_len += len as u64;
                order.push(i);
            }
        }
    }
    // Directories; their size does not depend on the offsets, so lay out with zero base first.
    let leaf_zoom = LEAF_ZOOM;
    let mut root: Vec<Entry> = Vec::new();
    let mut leaves: Vec<(u64, Vec<Entry>)> = Vec::new();
    for &i in &ids {
        let (id, len, _) = tiles[i];
        let e = Entry { key: key(id), offset: relative[i], len };
        if id.z < leaf_zoom {
            root.push(e);
        } else {
            let shift = id.z - leaf_zoom;
            let parent = key(TileId::new(leaf_zoom, id.x >> shift, id.y >> shift)) | LEAF;
            match leaves.last_mut() {
                Some((k, list)) if *k == parent => list.push(e),
                _ => leaves.push((parent, vec![e])),
            }
        }
    }
    // Leaves of one parent can be split by the key order (z first): merge them.
    let mut merged: Vec<(u64, Vec<Entry>)> = Vec::new();
    let mut index: HashMap<u64, usize> = HashMap::new();
    for (k, list) in leaves {
        match index.get(&k) {
            Some(&i) => merged[i].1.extend(list),
            None => {
                index.insert(k, merged.len());
                merged.push((k, list));
            }
        }
    }
    let root_len = 4 + (root.len() + merged.len()) * ENTRY_LEN;
    let leaves_len: usize = merged.iter().map(|(_, l)| 4 + l.len() * ENTRY_LEN).sum();
    let meta_at = (ARCHIVE_HEADER_LEN + root_len + leaves_len) as u64;
    let data_at = meta_at + meta.len() as u64;
    let mut leaf_bytes = Vec::with_capacity(leaves_len);
    let mut leaf_at = (ARCHIVE_HEADER_LEN + root_len) as u64;
    for (k, mut list) in merged {
        for e in &mut list {
            e.offset += data_at;
        }
        let bytes = encode_directory(&mut list);
        root.push(Entry { key: k, offset: leaf_at, len: bytes.len() as u32 });
        leaf_at += bytes.len() as u64;
        leaf_bytes.extend(bytes);
    }
    for e in root.iter_mut().filter(|e| e.key & LEAF == 0) {
        e.offset += data_at;
    }
    let root_bytes = encode_directory(&mut root);
    let header = Header {
        tile_version,
        root: (ARCHIVE_HEADER_LEN as u64, root_bytes.len() as u32),
        tiles: tiles.len() as u32,
        distinct: order.len() as u32,
        leaf_zoom,
        meta: (meta_at, meta.len() as u32),
    };
    let mut head = Vec::with_capacity(data_at as usize);
    head.extend_from_slice(&header.encode());
    head.extend(root_bytes);
    head.extend(leaf_bytes);
    head.extend_from_slice(meta);
    Layout { head, order }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let tiles: Vec<(TileId, Vec<u8>)> = vec![
            (TileId::new(0, 0, 0), b"root".to_vec()),
            (TileId::new(9, 275, 167), b"sea".to_vec()),
            (TileId::new(14, 8800, 5373), b"berlin".to_vec()),
            (TileId::new(14, 8801, 5373), b"sea".to_vec()),
            (TileId::new(10, 550, 335), b"ten".to_vec()),
        ];
        let hash = |b: &[u8]| b.iter().fold(0u128, |h, x| h.wrapping_mul(131).wrapping_add(*x as u128));
        let list: Vec<(TileId, u32, u128)> = tiles.iter().map(|(id, b)| (*id, b.len() as u32, hash(b))).collect();
        let l = layout(&list, b"{}", crate::VERSION);
        let mut file = l.head.clone();
        for i in &l.order {
            file.extend(&tiles[*i].1);
        }
        assert_eq!(l.order.len(), 4);
        // An archive of tiles this crate cannot read is refused up front.
        let old = layout(&list, b"{}", crate::MIN_VERSION - 1);
        assert!(matches!(Archive::from_start(&old.head), Err(Error::Version(v)) if v == crate::MIN_VERSION - 1));
        let mut a = Archive::from_start(&file).unwrap();
        assert_eq!(a.header.tiles, 5);
        let (mo, ml) = a.header.meta;
        assert_eq!(&file[mo as usize..mo as usize + ml as usize], b"{}");
        let read = |a: &mut Archive, id: TileId| -> Option<Vec<u8>> {
            loop {
                match a.lookup(id) {
                    Lookup::Tile { offset, len } => return Some(file[offset as usize..][..len as usize].to_vec()),
                    Lookup::Directory { offset, len } => {
                        a.add_directory(offset, &file[offset as usize..][..len as usize]).unwrap()
                    }
                    Lookup::Missing => return None,
                }
            }
        };
        for (id, bytes) in &tiles {
            assert_eq!(read(&mut a, *id).as_ref(), Some(bytes), "{id:?}");
        }
        assert_eq!(read(&mut a, TileId::new(14, 1, 1)), None);
        assert_eq!(read(&mut a, TileId::new(3, 1, 1)), None);
        // A directory that the root does not point to is refused.
        assert!(a.add_directory(3, &[0, 0, 0, 0]).is_err());
        assert!(Header::parse(b"FGT1").is_err());
    }
}
