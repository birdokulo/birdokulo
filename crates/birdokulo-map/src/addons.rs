// SPDX-License-Identifier: MIT
//! Split maps (0.2.2, `docs/map.md`, "Split maps: base and 3D add-on"): a 2D base tile set (roads, areas, labels,
//! OpenStreetMap buildings; no terrain) and 3D add-ons laid over it – tile sets of the same format whose
//! `meta.json` says `"layer": "3d"`, holding terrain grids and buildings (LoD2 models, buildings standing on the
//! terrain), built by `birdokulo-map-prep build --addon-of`.
//!
//! For every base tile it requests, the engine also asks for the same tile of each add-on that covers it
//! ([`Map::addon_requests`]). The tile is drawn once the base tile and every add-on tile have arrived or are known
//! to be missing: an add-on's terrain grid replaces the base's flat ground (the base's fills and lines are laid on
//! it, `birdokulo_map_format::drape`), and its buildings replace the base's in every tile of its highest level it
//! has. Labels and everything else come from the base.

use std::collections::HashMap;

use birdokulo_map_format::{self as format, Tile, TileId, drape};

use crate::Map;
use crate::meta::TileSetMeta;

/// An add-on laid over the base.
#[derive(Clone, Debug)]
pub struct Addon {
    pub id: u32,
    pub meta: TileSetMeta,
    /// Where it has tiles (world coordinates `x0, y0, x1, y1`); everywhere if its `meta.json` names no bounds.
    bounds: Option<[f64; 4]>,
    max_zoom: u8,
}

impl Addon {
    fn covers(&self, id: TileId) -> bool {
        if id.z > self.max_zoom {
            return false;
        }
        let Some([x0, y0, x1, y1]) = self.bounds else { return true };
        let n = (1u64 << id.z) as f64;
        let (tx0, ty0, tx1, ty1) = (id.x as f64 / n, id.y as f64 / n, (id.x + 1) as f64 / n, (id.y + 1) as f64 / n);
        !(tx1 < x0 || tx0 > x1 || ty1 < y0 || ty0 > y1)
    }
}

enum Part {
    Waiting,
    Loaded(Vec<u8>),
    Missing,
}

/// A base tile waiting for its add-on tiles (or the other way round).
struct Pending {
    /// `None` while the base tile is fetched; then its bytes, or `None` inside for a missing one.
    base: Option<Option<Vec<u8>>>,
    parts: Vec<(u32, Part)>,
}

#[derive(Default)]
pub(crate) struct Addons {
    list: Vec<Addon>,
    next: u32,
    /// Add-on tiles to fetch, handed out by [`Map::addon_requests`].
    queue: Vec<(u32, TileId)>,
    pending: HashMap<TileId, Pending>,
}

impl Addons {
    /// Whether add-on tiles are still being fetched.
    pub(crate) fn loading(&self) -> bool {
        self.pending.values().any(|p| p.parts.iter().any(|(_, s)| matches!(s, Part::Waiting)))
    }

    /// A base tile is requested: ask for the add-on tiles that go with it.
    pub(crate) fn requested(&mut self, id: TileId) {
        let parts: Vec<(u32, Part)> =
            self.list.iter().filter(|a| a.covers(id)).map(|a| (a.id, Part::Waiting)).collect();
        if parts.is_empty() {
            return;
        }
        self.queue.extend(parts.iter().map(|(a, _)| (*a, id)));
        self.pending.insert(id, Pending { base: None, parts });
    }

    /// Whether the tile waits for add-on tiles; then the base tile's bytes (or its absence) are kept for it.
    pub(crate) fn base_arrived(&mut self, id: TileId, bytes: Option<&[u8]>) -> bool {
        match self.pending.get_mut(&id) {
            Some(p) if p.base.is_none() => {
                p.base = Some(bytes.map(<[u8]>::to_vec));
                true
            }
            _ => false,
        }
    }

    /// The tile when everything it waits for is there: its bytes to draw (`Some(None)`: nothing to draw).
    fn take_ready(&mut self, id: TileId) -> Option<Result<Option<Vec<u8>>, format::Error>> {
        let p = self.pending.get(&id)?;
        if p.base.is_none() || p.parts.iter().any(|(_, s)| matches!(s, Part::Waiting)) {
            return None;
        }
        let p = self.pending.remove(&id)?;
        let base = p.base.flatten();
        let parts: Vec<(&Addon, &[u8])> = p
            .parts
            .iter()
            .filter_map(|(a, s)| match s {
                Part::Loaded(bytes) => self.list.iter().find(|x| x.id == *a).map(|x| (x, bytes.as_slice())),
                _ => None,
            })
            .collect();
        if parts.is_empty() {
            return Some(Ok(base));
        }
        Some(merge(id, base.as_deref(), &parts).map(Some).or_else(|e| match &base {
            // A broken add-on tile: the base alone, and the error said.
            Some(_) => Err(e),
            None => Ok(None),
        }))
    }
}

/// One tile from a base tile (or none) and add-on tiles (compressed or raw, as fetched).
pub fn merge(id: TileId, base: Option<&[u8]>, addons: &[(&Addon, &[u8])]) -> Result<Vec<u8>, format::Error> {
    let mut tile = match base {
        Some(bytes) => Tile::decode(&format::decompress(bytes)?)?.1,
        None => Tile::default(),
    };
    let flat = tile.terrain.is_none();
    let mut terrain = None;
    for (addon, bytes) in addons {
        let (_, add) = Tile::decode(&format::decompress(bytes)?)?;
        if add.terrain.is_some() {
            terrain = add.terrain;
        }
        if !add.building_indices.is_empty() || id.z >= addon.max_zoom {
            tile.building_vertices = add.building_vertices;
            tile.building_indices = add.building_indices;
        }
        tile.flags |= add.flags;
    }
    if let Some(grid) = terrain {
        if flat {
            let max_zoom = addons.iter().map(|(a, _)| a.max_zoom).max().unwrap_or(id.z);
            drape::drape_tile(&mut tile, &grid, drape::tolerance(id, max_zoom));
        }
        tile.terrain = Some(grid);
    }
    Ok(tile.encode(id))
}

impl Map {
    /// Lays a 3D add-on over the tile set (its `meta.json`: `"layer": "3d"`, the engine's tile format). Returns its
    /// id; tiles already loaded are fetched again with it. From now on answer [`Map::addon_requests`] as well.
    pub fn add_addon(&mut self, meta_json: &str) -> Result<u32, String> {
        let meta = TileSetMeta::from_json(meta_json)?;
        if meta.layer.as_deref() != Some("3d") {
            return Err(format!(
                "meta.json: not a 3D add-on (layer {}); a base goes to set_meta",
                meta.layer.as_deref().map_or("missing".to_owned(), |l| format!("\"{l}\""))
            ));
        }
        if let Some(v) = meta.version
            && !format::reads_version(v)
        {
            return Err(format!(
                "tile format version {v} is not supported (this engine reads {})",
                format::supported_versions()
            ));
        }
        self.addons.next += 1;
        let id = self.addons.next;
        let bounds = meta.bounds.map(|[w, s, e, n]| {
            let (x0, y0) = format::lon_lat_to_world(w, n);
            let (x1, y1) = format::lon_lat_to_world(e, s);
            [x0, y0, x1, y1]
        });
        let max_zoom = meta.max_zoom.unwrap_or(self.state.max_zoom);
        self.addons.list.push(Addon { id, meta, bounds, max_zoom });
        self.reload_for_addons();
        Ok(id)
    }

    /// Removes an add-on; false if there is none of that id. Tiles are fetched again without it.
    pub fn remove_addon(&mut self, id: u32) -> bool {
        let before = self.addons.list.len();
        self.addons.list.retain(|a| a.id != id);
        if self.addons.list.len() == before {
            return false;
        }
        self.addons.queue.retain(|(a, _)| *a != id);
        for p in self.addons.pending.values_mut() {
            p.parts.retain(|(a, _)| *a != id);
        }
        self.reload_for_addons();
        let ids: Vec<TileId> = self.addons.pending.keys().copied().collect();
        for tile in ids {
            let _ = self.finish_addon_tile(tile);
        }
        true
    }

    /// The add-ons laid over the map, in the order they were added.
    pub fn addons(&self) -> &[Addon] {
        &self.addons.list
    }

    /// Add-on tiles to fetch now: (add-on id, tile). Answer each with [`Map::addon_loaded`] or
    /// [`Map::addon_missing`]; the base tile they belong to is drawn when all have arrived.
    pub fn addon_requests(&mut self) -> Vec<(u32, TileId)> {
        std::mem::take(&mut self.addons.queue)
    }

    /// A fetched add-on tile (bytes as fetched; checked when the tile is put together).
    pub fn addon_loaded(&mut self, addon: u32, id: TileId, bytes: &[u8]) -> Result<(), format::Error> {
        self.addon_part(addon, id, Part::Loaded(bytes.to_vec()))
    }

    /// An add-on tile that does not exist or could not be fetched.
    pub fn addon_missing(&mut self, addon: u32, id: TileId) {
        let _ = self.addon_part(addon, id, Part::Missing);
    }

    fn addon_part(&mut self, addon: u32, id: TileId, part: Part) -> Result<(), format::Error> {
        let Some(p) = self.addons.pending.get_mut(&id) else { return Ok(()) };
        if let Some((_, slot)) = p.parts.iter_mut().find(|(a, s)| *a == addon && matches!(s, Part::Waiting)) {
            *slot = part;
        }
        self.finish_addon_tile(id)
    }

    /// Draws a tile once its base and add-on tiles are all there.
    pub(crate) fn finish_addon_tile(&mut self, id: TileId) -> Result<(), format::Error> {
        match self.addons.take_ready(id) {
            None => Ok(()),
            Some(Ok(Some(bytes))) => self.install(id, &bytes),
            Some(Ok(None)) => {
                self.state.tiles.slots.insert(id, crate::Slot::Empty);
                self.state.dirty = true;
                Ok(())
            }
            Some(Err(e)) => {
                self.state.tiles.slots.insert(id, crate::Slot::Empty);
                self.state.dirty = true;
                Err(e)
            }
        }
    }

    /// After add-ons change: tiles drawn so far are dropped (fetched again); tiles under way wait for the add-ons.
    fn reload_for_addons(&mut self) {
        self.state.tiles.slots.retain(|_, s| matches!(s, crate::Slot::Requested));
        let under_way: Vec<TileId> = self.state.tiles.slots.keys().copied().collect();
        for id in under_way {
            let covering: Vec<u32> = self.addons.list.iter().filter(|a| a.covers(id)).map(|a| a.id).collect();
            let p = self.addons.pending.entry(id).or_insert(Pending { base: None, parts: Vec::new() });
            for a in covering {
                if !p.parts.iter().any(|(x, _)| *x == a) {
                    p.parts.push((a, Part::Waiting));
                    self.addons.queue.push((a, id));
                }
            }
        }
        self.state.dirty = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use birdokulo_map_format::{BuildingVertex, Class, FillVertex, TERRAIN_SIZE, TerrainGrid};

    fn addon(max_zoom: u8) -> Addon {
        Addon { id: 1, meta: TileSetMeta::default(), bounds: None, max_zoom }
    }

    #[test]
    fn merge_takes_terrain_and_buildings_from_the_addon() {
        let id = TileId::new(14, 8800, 5373);
        let mut base = Tile::default();
        for (x, y) in [(0, 0), (4096, 0), (4096, 4096), (0, 4096)] {
            base.fill_vertices.push(FillVertex { x, y, class: Class::Forest });
        }
        base.fill_indices = vec![0, 1, 2, 0, 2, 3];
        base.building_vertices = vec![BuildingVertex { x: 1, y: 1, height: 30, class: Class::Building, colour: 0 }; 3];
        base.building_indices = vec![0, 1, 2];
        let bumps: Vec<f64> = (0..TERRAIN_SIZE * TERRAIN_SIZE).map(|i| ((i * 7) % 5) as f64 * 10.0).collect();
        let mut add = Tile { terrain: TerrainGrid::from_metres(&bumps), flags: 1 << 16, ..Tile::default() };
        add.building_vertices =
            vec![BuildingVertex { x: 9, y: 9, height: 100, class: Class::BuildingResidential, colour: 0 }; 4];
        add.building_indices = vec![0, 1, 2, 0, 2, 3];
        let a = addon(14);
        let merged = merge(id, Some(&format::compress(&base.encode(id))), &[(&a, &add.encode(id))]).unwrap();
        let (_, t) = Tile::decode(&merged).unwrap();
        assert_eq!(t.building_indices.len(), 6);
        assert_eq!(t.terrain, add.terrain);
        assert_eq!(t.flags, 1 << 16);
        assert!(t.fill_indices.len() > 6, "the forest is cut along the terrain");
        // A lower level without buildings in the add-on keeps the base's.
        let low = TileId::new(13, 4400, 2686);
        let add = Tile { terrain: TerrainGrid::from_metres(&bumps), ..Tile::default() };
        let merged = merge(low, Some(&base.encode(low)), &[(&a, &add.encode(low))]).unwrap();
        assert_eq!(Tile::decode(&merged).unwrap().1.building_indices.len(), 3);
        // Broken add-on bytes are an error.
        assert!(merge(id, Some(&base.encode(id)), &[(&a, b"nonsense")]).is_err());
    }

    #[test]
    fn covers_by_zoom_and_bounds() {
        let (x0, y0) = format::lon_lat_to_world(13.0, 53.0);
        let (x1, y1) = format::lon_lat_to_world(14.0, 52.0);
        let a = Addon { bounds: Some([x0, y0, x1, y1]), ..addon(14) };
        let (x, y) = format::lon_lat_to_world(13.4, 52.5);
        let at = |z: u8| TileId::new(z, (x * (1u64 << z) as f64) as u32, (y * (1u64 << z) as f64) as u32);
        assert!(a.covers(at(14)) && a.covers(at(3)) && !a.covers(at(15)));
        let (x, y) = format::lon_lat_to_world(8.0, 50.0);
        assert!(!a.covers(TileId::new(14, (x * 16384.0) as u32, (y * 16384.0) as u32)));
    }

    #[test]
    fn pending_until_all_parts_arrive() {
        let mut addons = Addons { list: vec![addon(14)], ..Addons::default() };
        let id = TileId::new(14, 1, 1);
        addons.requested(id);
        assert_eq!(addons.queue, vec![(1, id)]);
        assert!(addons.loading());
        assert!(addons.base_arrived(id, None));
        assert!(addons.take_ready(id).is_none());
        addons.pending.get_mut(&id).unwrap().parts[0].1 = Part::Missing;
        assert!(matches!(addons.take_ready(id), Some(Ok(None))));
        assert!(!addons.loading() && addons.pending.is_empty());
    }
}
