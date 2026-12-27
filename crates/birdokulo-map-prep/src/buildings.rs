// SPDX-License-Identifier: AGPL-3.0-or-later
//! 3D buildings: footprints from OpenStreetMap extruded to their height, and the meshes of LoD2 models
//! (`crate::lod2`), both turned into the building section of a tile.
//!
//! OpenStreetMap buildings are read after the other tiles are written, in strips of longitude (`build`), and added
//! to the z14 tiles. Outlines (`building=*`) and parts (`building:part=*`, also when `building=*` is set too) come
//! from closed ways and from multipolygon relations; an outline whose parts cover it is left out.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::Instant;

use birdokulo_map_format::{BuildingVertex, Class, NO_COLOUR, Tile, TileId, lon_lat_to_world, palette_index};
use kernoid_runtime::error::{Context, Result};
use osmpbf::{BlobDecode, BlobReader, Element, RelMemberType};
use rayon::prelude::*;

use crate::geom::{P, Q, interior_points, point_in_ring, ring_area};
use crate::osm::each_block;
use crate::roofs::{Form, mesh};

/// Earth's circumference at the equator in metres (Web Mercator sphere).
pub const CIRCUMFERENCE: f64 = 40_075_016.686;
/// Height of a storey in metres, for `building:levels`.
const LEVEL_HEIGHT: f32 = 3.0;

/// A building ready to be cut into tiles.
#[derive(Debug)]
pub struct Building {
    /// Centre of the footprint (world coordinates); the building goes into the tile that holds it.
    pub centre: P,
    /// Footprint area in square metres (larger buildings win when a tile is over its budget).
    pub area: f64,
    /// Bit of `birdokulo_map_format::SOURCES` the building needs named (0: OpenStreetMap only).
    pub source: u32,
    /// A `building:part` (drawn as it is; an outline it covers is left out).
    pub part: bool,
    /// The building's use (a building class of the tile format).
    pub class: Class,
    /// `building:colour` as a palette index, or `NO_COLOUR`.
    pub colour: u8,
    pub kind: Kind,
}

#[derive(Debug)]
pub enum Kind {
    /// An OpenStreetMap footprint (outer ring, then holes; world coordinates) between two heights in metres.
    /// `guessed`: the height is a default by type, not from the tags.
    Extruded { rings: Vec<Vec<P>>, height: f32, min_height: f32, guessed: bool, form: Form },
    /// The triangulated surfaces of a LoD2 model.
    Mesh(Surfaces),
}

/// The planar surfaces of a LoD2 model, triangulated, in one block (a band of Germany holds half a million models:
/// one allocation per surface and 64-bit coordinates took gigabytes).
#[derive(Debug, Default)]
pub struct Surfaces {
    /// World x, y relative to the building's centre, and metres above its ground.
    pub points: Vec<[f32; 3]>,
    /// Indices into `points`, three per triangle.
    pub triangles: Vec<u32>,
    /// Per surface: whether a roof, its unit normal (x east, y south, z up) and its first point – only for checks
    /// (the client tells roofs from walls and shades by the geometry).
    #[allow(dead_code)]
    pub parts: Vec<SurfaceInfo>,
}

#[derive(Debug)]
#[allow(dead_code)]
pub struct SurfaceInfo {
    pub roof: bool,
    pub normal: [f32; 3],
    pub first: u32,
}

/// Metres per world unit at a world y (Web Mercator scale).
pub fn metres_per_world(y: f64) -> f64 {
    let lat = (std::f64::consts::PI * (1.0 - 2.0 * y)).sinh().atan();
    CIRCUMFERENCE * lat.cos()
}

/// A length in metres from an OSM value such as `12`, `12.5 m`, `12,5`, `40 ft`, `40'` or `12'6"`.
pub fn metres(value: &str) -> Option<f32> {
    let v = value.trim();
    let number = |s: &str| -> Option<f32> {
        let n: String = s.trim().chars().take_while(|c| c.is_ascii_digit() || *c == '.' || *c == ',').collect();
        n.replace(',', ".").parse::<f32>().ok()
    };
    let m = if let Some((feet, rest)) = v.split_once('\'') {
        let inches = rest.trim().trim_end_matches('"').trim();
        number(feet)? * 0.3048 + if inches.is_empty() { 0.0 } else { number(inches)? * 0.0254 }
    } else if let Some(feet) = v.strip_suffix("ft").or_else(|| v.strip_suffix("feet")) {
        number(feet)? * 0.3048
    } else if let Some(km) = v.strip_suffix("km") {
        number(km)? * 1000.0
    } else {
        let n: String = v.chars().take_while(|c| c.is_ascii_digit() || *c == '.' || *c == ',').collect();
        let rest = v[n.len()..].trim();
        if !(rest.is_empty() || rest == "m") {
            return None;
        }
        number(&n)?
    };
    Some(m).filter(|h| h.is_finite() && *h >= 0.0 && *h < 1000.0)
}

/// An sRGB colour from an OSM value (`#rgb`, `#rrggbb` or a common colour name).
fn colour(value: &str) -> Option<[u8; 3]> {
    let v = value.trim().to_ascii_lowercase();
    if let Some(hex) = v.strip_prefix('#') {
        let d = |s: &str| u8::from_str_radix(s, 16).ok();
        return match hex.len() {
            6 => Some([d(&hex[0..2])?, d(&hex[2..4])?, d(&hex[4..6])?]),
            3 => Some([d(&hex[0..1])? * 17, d(&hex[1..2])? * 17, d(&hex[2..3])? * 17]),
            _ => None,
        };
    }
    Some(match v.replace([' ', '_'], "").as_str() {
        "white" => [255, 255, 255],
        "black" => [0, 0, 0],
        "grey" | "gray" => [128, 128, 128],
        "lightgrey" | "lightgray" => [211, 211, 211],
        "darkgrey" | "darkgray" => [100, 100, 100],
        "silver" => [192, 192, 192],
        "red" => [200, 40, 30],
        "darkred" | "maroon" => [128, 0, 0],
        "brown" => [140, 80, 40],
        "beige" => [235, 225, 195],
        "cream" | "ivory" => [250, 245, 225],
        "tan" => [210, 180, 140],
        "yellow" => [240, 210, 60],
        "orange" => [230, 140, 40],
        "green" => [70, 140, 60],
        "darkgreen" => [30, 90, 40],
        "blue" => [50, 90, 180],
        "lightblue" => [170, 200, 230],
        "darkblue" | "navy" => [20, 40, 110],
        "pink" => [240, 180, 190],
        "salmon" => [250, 128, 114],
        "terracotta" => [190, 90, 60],
        "sandstone" => [215, 190, 150],
        _ => return None,
    })
}

/// What the tags say about a building's look: heights, shape, use and colour.
#[derive(Clone, Copy, Debug)]
struct Attrs {
    height: f32,
    min_height: f32,
    guessed: bool,
    form: Form,
    class: Class,
    colour: u8,
    part: bool,
}

fn attrs(tags: &HashMap<&str, &str>, part: bool) -> Attrs {
    let (height, min_height, guessed) = heights(tags);
    let colour = tags.get("building:colour").and_then(|v| colour(v)).map(palette_index).unwrap_or(NO_COLOUR);
    Attrs { height, min_height, guessed, form: Form::from_tags(tags, metres), class: use_of(tags), colour, part }
}

/// The use of an OpenStreetMap building: from `building=*` (or `building:part=*`), else from what is mapped on the
/// building itself (`amenity`, `shop`, `office`, `tourism`, `craft`).
pub fn use_of(tags: &HashMap<&str, &str>) -> Class {
    let value = tags.get("building").filter(|v| **v != "yes").or_else(|| tags.get("building:part")).copied();
    let by_value = match value.unwrap_or("yes") {
        "residential" | "house" | "detached" | "semidetached_house" | "terrace" | "apartments" | "bungalow"
        | "dormitory" | "farm" | "houseboat" | "static_caravan" | "cabin" => Class::BuildingResidential,
        "commercial" | "retail" | "office" | "supermarket" | "kiosk" | "hotel" | "shop" => Class::BuildingCommercial,
        "industrial" | "warehouse" | "manufacture" | "factory" | "works" | "service" | "storage_tank" | "digester"
        | "transformer_tower" | "water_tower" => Class::BuildingIndustrial,
        "public" | "civic" | "government" | "school" | "university" | "college" | "kindergarten" | "hospital"
        | "fire_station" | "sports_hall" | "sports_centre" | "stadium" | "museum" | "townhall" | "library"
        | "grandstand" | "pavilion" | "theatre" | "castle" | "palace" | "bunker" => Class::BuildingPublic,
        "church" | "chapel" | "cathedral" | "mosque" | "synagogue" | "temple" | "shrine" | "monastery"
        | "religious" | "presbytery" | "basilica" => Class::BuildingReligious,
        "train_station" | "transportation" | "parking" | "hangar" | "terminal" => Class::BuildingTransport,
        "garage" | "garages" | "carport" | "shed" | "hut" | "roof" | "barn" | "stable" | "cowshed" | "sty"
        | "greenhouse" | "farm_auxiliary" | "silo" | "boathouse" | "outbuilding" | "allotment_house" => {
            Class::BuildingOutbuilding
        }
        _ => Class::Building,
    };
    if by_value != Class::Building {
        return by_value;
    }
    match tags.get("amenity").copied() {
        Some("place_of_worship" | "monastery") => return Class::BuildingReligious,
        Some(
            "school" | "university" | "college" | "kindergarten" | "hospital" | "clinic" | "townhall" | "library"
            | "theatre" | "fire_station" | "police" | "courthouse" | "community_centre" | "arts_centre"
            | "public_building",
        ) => return Class::BuildingPublic,
        Some("parking") => return Class::BuildingTransport,
        Some("restaurant" | "cafe" | "bank" | "fast_food" | "pub" | "bar" | "pharmacy" | "cinema" | "marketplace") => {
            return Class::BuildingCommercial;
        }
        _ => {}
    }
    if tags.contains_key("shop") || tags.contains_key("office") || tags.get("tourism") == Some(&"hotel") {
        return Class::BuildingCommercial;
    }
    if tags.contains_key("craft") {
        return Class::BuildingIndustrial;
    }
    Class::Building
}

/// Height and minimum height (metres) from the tags: `height`, else `building:levels` (+ `roof:levels`) × 3 m,
/// else a default by building type (then `true`: guessed).
fn heights(tags: &HashMap<&str, &str>) -> (f32, f32, bool) {
    let levels = |key: &str| tags.get(key).and_then(|v| metres(v));
    let min_height = tags
        .get("min_height")
        .and_then(|v| metres(v))
        .or_else(|| levels("building:min_level").map(|l| l * LEVEL_HEIGHT));
    let height = tags
        .get("height")
        .and_then(|v| metres(v))
        .or_else(|| levels("building:levels").map(|l| (l + levels("roof:levels").unwrap_or(0.0)) * LEVEL_HEIGHT));
    let default = match tags.get("building").copied().unwrap_or("yes") {
        "garage" | "garages" | "shed" | "carport" | "hut" | "kiosk" | "roof" => 3.0,
        "house" | "detached" | "semidetached_house" | "bungalow" | "farm_auxiliary" => 7.0,
        _ => 9.0,
    };
    let min_height = min_height.unwrap_or(0.0);
    let guessed = height.is_none();
    let height = height.unwrap_or(default).max(min_height + 1.0);
    (height, min_height, guessed)
}

/// A building from rings in world coordinates, or none if it is degenerate.
fn extruded(rings: Vec<Vec<P>>, a: &Attrs) -> Option<Building> {
    let outer = rings.first()?;
    if outer.len() < 4 {
        return None;
    }
    let n = (outer.len() - 1) as f64;
    let centre = outer[..outer.len() - 1].iter().fold([0.0, 0.0], |a, p| [a[0] + p[0] / n, a[1] + p[1] / n]);
    let m = metres_per_world(centre[1]);
    let area = ring_area(outer).abs() * m * m;
    (area >= 4.0).then_some(Building {
        centre,
        area,
        source: 0,
        part: a.part,
        class: a.class,
        colour: a.colour,
        kind: Kind::Extruded { rings, height: a.height, min_height: a.min_height, guessed: a.guessed, form: a.form },
    })
}

/// Fixed-point degrees (× 10⁷), as the PBF stores them.
type Fixed = [i32; 2];
/// A multipolygon member way: id, node ids, points.
type Member = (i64, Vec<i64>, Vec<P>);
/// What one block gives a band: buildings, member ways, ways to read again.
type BandPart = (Vec<Building>, Vec<Member>, Vec<i64>);

/// What a building feature is: an outline, or a part of one (Simple 3D Buildings: an outline whose parts cover it
/// is drawn by its parts).
fn role(tags: &HashMap<&str, &str>) -> Option<bool> {
    let set = |key: &str| tags.get(key).is_some_and(|v| *v != "no");
    if set("building:part") {
        Some(true)
    } else if set("building") {
        Some(false)
    } else {
        None
    }
}

/// A building multipolygon: heights, part or outline, and its member ways (id, outer).
struct Relation {
    attrs: Attrs,
    members: Vec<(i64, bool)>,
}

/// What reading the buildings found (printed, and written to `meta.json`).
#[derive(Debug, Default, Clone, Copy)]
pub struct Stats {
    pub ways: usize,
    pub relations: usize,
    /// Buildings (outlines and parts) that exist only as multipolygon relations.
    pub from_relations: usize,
    pub parts: usize,
    /// Outlines left out because their parts cover them.
    pub covered_outlines: usize,
    /// Buildings with a roof shape or a sphere (not a flat-topped prism).
    pub shaped: usize,
    /// Buildings reaching past their strip's margin, read in a pass of their own.
    pub recovered: usize,
    /// `type=building` relations (they only group outline and parts; the members are read as they are).
    pub building_relations: usize,
    /// Ways that could not be completed (nodes outside the data or the band's margin).
    pub incomplete: usize,
    pub lod2: usize,
    pub replaced_by_lod2: usize,
    /// LoD2 models left out for OpenStreetMap buildings that show more (a sphere, a tower's basket).
    pub lod2_yielded: usize,
    /// Buildings in the tiles, and those left out by the per-tile budget.
    pub drawn: usize,
    pub over_budget: usize,
    pub tiles: usize,
    pub new_tiles: usize,
    pub bytes_added: i64,
    pub bands: usize,
}

fn blocks(path: &Path) -> Result<impl ParallelIterator<Item = osmpbf::PrimitiveBlock>> {
    Ok(indexed_blocks(path)?.map(|(_, block)| block))
}

/// The blocks with their place in the file, for lists that keep the file's order.
fn indexed_blocks(path: &Path) -> Result<impl ParallelIterator<Item = (usize, osmpbf::PrimitiveBlock)>> {
    let reader = BlobReader::from_path(path).with_context(|| format!("opening {}", path.display()))?;
    Ok(reader.enumerate().par_bridge().filter_map(|(i, blob)| match blob.ok()?.decode().ok()? {
        BlobDecode::OsmData(block) => Some((i, block)),
        _ => None,
    }))
}

/// Puts per-block results back into the order of the file.
fn in_order<T>(mut parts: Vec<(usize, T)>) -> impl Iterator<Item = T> {
    parts.sort_unstable_by_key(|p| p.0);
    parts.into_iter().map(|p| p.1)
}

/// Longitude bins (0.01°) for balancing the bands by node count.
const BINS: usize = 36_000;
/// Nodes this far outside a band (degrees of longitude) are kept too, so buildings across its edge are whole.
const MARGIN: f64 = 0.03;

fn bin(lon: f64) -> usize {
    (((lon + 180.0) * 100.0) as usize).min(BINS - 1)
}

/// Reads every building of an `.osm.pbf` file (or only those inside `boxes`, if any), replaces those covered by
/// LoD2 models, and adds them to the z`max_zoom` tiles in `out` (merging with tiles written before).
///
/// Memory stays bounded by working in `bands` strips of longitude with equal numbers of nodes: per strip one pass
/// over the nodes (keeping those in the strip and a margin) and one over the ways. Each building belongs to the
/// strip of its centre.
pub fn build(
    path: &Path,
    out: &Path,
    max_zoom: u8,
    boxes: &[[f64; 4]],
    bands: usize,
    lod2: &[crate::lod2::Unit],
) -> Result<Stats> {
    let mut stats = Stats::default();
    let inside = |lon: f64, lat: f64| {
        boxes.is_empty() || boxes.iter().any(|b| lon >= b[0] && lat >= b[1] && lon <= b[2] && lat <= b[3])
    };
    // Whether a building's centre (world coordinates) lies in the boxes: LoD2 models are kept by it.
    let centre_inside = |c: P| {
        let (lon, lat) = birdokulo_map_format::world_to_lon_lat(c[0], c[1]);
        inside(lon, lat)
    };
    // Whether a LoD2 unit (by its longitudes) can hold a building in the boxes: the others are not read at all.
    let unit_in_boxes = |u: &crate::lod2::Unit| {
        boxes.is_empty()
            || boxes.iter().any(|b| u.lon.0 <= b[2] && u.lon.1 >= b[0] && u.lat.0 <= b[3] && u.lat.1 >= b[1])
    };

    // Pass 1: building multipolygons, and how the nodes spread over longitude.
    let t = Instant::now();
    let (histogram, relations, building_relations) = indexed_blocks(path)?
        .map(|(index, block)| {
            let mut histogram = vec![0u32; BINS];
            let (mut relations, mut grouping) = (Vec::new(), 0usize);
            for element in block.elements() {
                match element {
                    Element::DenseNode(n) if inside(n.lon(), n.lat()) => histogram[bin(n.lon())] += 1,
                    Element::Node(n) if inside(n.lon(), n.lat()) => histogram[bin(n.lon())] += 1,
                    Element::Relation(rel) => {
                        let tags: HashMap<&str, &str> = rel.tags().collect();
                        match tags.get("type").copied() {
                            Some("building") => grouping += 1,
                            Some("multipolygon") => {
                                if let Some(part) = role(&tags) {
                                    let members = rel
                                        .members()
                                        .filter(|m| m.member_type == RelMemberType::Way)
                                        .map(|m| (m.member_id, m.role().unwrap_or("") != "inner"))
                                        .collect();
                                    relations.push(Relation { attrs: attrs(&tags, part), members });
                                }
                            }
                            _ => {}
                        }
                    }
                    _ => {}
                }
            }
            (histogram, vec![(index, relations)], grouping)
        })
        .reduce(
            || (vec![0u32; BINS], Vec::new(), 0),
            |mut a, mut b| {
                for (x, y) in a.0.iter_mut().zip(&b.0) {
                    *x += y;
                }
                a.1.append(&mut b.1);
                (a.0, a.1, a.2 + b.2)
            },
        );
    let relations: Vec<Relation> = in_order(relations).flatten().collect();
    stats.building_relations = building_relations;
    let members: HashSet<i64> = relations.iter().flat_map(|r| r.members.iter().map(|(id, _)| *id)).collect();
    let total: u64 = histogram.iter().map(|n| *n as u64).sum();
    eprintln!(
        "buildings pass 1: {} building multipolygons, {} type=building relations, {} nodes in {:.1?}",
        relations.len(),
        building_relations,
        total,
        t.elapsed()
    );

    // Band edges (degrees of longitude) with about the same number of nodes each.
    let bands = bands.max(1);
    let mut edges = vec![-180.0];
    let mut sum = 0u64;
    for (i, n) in histogram.iter().enumerate() {
        sum += *n as u64;
        if edges.len() < bands && sum * bands as u64 >= total * edges.len() as u64 {
            edges.push((i + 1) as f64 / 100.0 - 180.0);
        }
    }
    edges.push(180.0);
    stats.bands = edges.len() - 1;
    let world_lon = |x: f64| x * 360.0 - 180.0;

    let mut leftovers: Vec<i64> = Vec::new();
    for (band, e) in edges.windows(2).enumerate() {
        let (west, east) = (e[0], e[1]);
        let t = Instant::now();
        let (lo, hi) = (((west - MARGIN) * 1e7) as i64, ((east + MARGIN) * 1e7) as i64);
        let keep =
            |lon: i32, lat: i32| (lo..hi).contains(&(lon as i64)) && inside(lon as f64 * 1e-7, lat as f64 * 1e-7);
        // Pass A: the nodes of the band.
        let mut nodes: Vec<(i64, Fixed)> = Vec::new();
        each_block(
            path,
            |block| {
                let mut nodes = Vec::new();
                for element in block.elements() {
                    match element {
                        Element::DenseNode(n) if keep(n.decimicro_lon(), n.decimicro_lat()) => {
                            nodes.push((n.id(), [n.decimicro_lon(), n.decimicro_lat()]))
                        }
                        Element::Node(n) if keep(n.decimicro_lon(), n.decimicro_lat()) => {
                            nodes.push((n.id(), [n.decimicro_lon(), n.decimicro_lat()]))
                        }
                        _ => {}
                    }
                }
                nodes
            },
            |mut part| nodes.append(&mut part),
        )?;
        nodes.par_sort_unstable_by_key(|n| n.0);
        let node_count = nodes.len();
        let resolve = |refs: &[i64]| -> Option<Vec<P>> {
            refs.iter()
                .map(|id| {
                    let i = nodes.binary_search_by_key(id, |n| n.0).ok()?;
                    let [lon, lat] = nodes[i].1;
                    let (x, y) = lon_lat_to_world(lon as f64 * 1e-7, lat as f64 * 1e-7);
                    Some([x, y])
                })
                .collect()
        };
        let in_band = |centre: P| (west..east).contains(&world_lon(centre[0]));

        // Pass B: building ways and multipolygon members.
        let (mut found, mut rings, mut incomplete): BandPart = Default::default();
        each_block(
            path,
            |block| {
                let (mut found, mut rings, mut incomplete) = (Vec::new(), Vec::new(), Vec::new());
                for element in block.elements() {
                    let Element::Way(way) = element else { continue };
                    if members.contains(&way.id()) {
                        let refs: Vec<i64> = way.refs().collect();
                        if let Some(points) = resolve(&refs) {
                            rings.push((way.id(), refs, points));
                        }
                        continue;
                    }
                    let tags: HashMap<&str, &str> = way.tags().collect();
                    let Some(part) = role(&tags) else { continue };
                    let refs: Vec<i64> = way.refs().collect();
                    if refs.len() < 4 || refs.first() != refs.last() {
                        continue;
                    }
                    let Some(points) = resolve(&refs) else {
                        // Nodes outside the band (and its margin) or missing: if the nodes found lie in the band
                        // itself, the way is read again at the end (`leftovers`).
                        let lons: Vec<i32> = refs
                            .iter()
                            .filter_map(|id| nodes.binary_search_by_key(id, |n| n.0).ok().map(|i| nodes[i].1[0]))
                            .collect();
                        if !lons.is_empty() {
                            let mean = lons.iter().map(|l| *l as f64 * 1e-7).sum::<f64>() / lons.len() as f64;
                            if (west..east).contains(&mean) {
                                incomplete.push(way.id());
                            }
                        }
                        continue;
                    };
                    if let Some(b) = extruded(vec![points], &attrs(&tags, part)).filter(|b| in_band(b.centre)) {
                        found.push(b);
                    }
                }
                (found, rings, incomplete)
            },
            |(mut f, mut r, mut i)| {
                found.append(&mut f);
                rings.append(&mut r);
                incomplete.append(&mut i);
            },
        )?;
        drop(nodes);
        let ways = found.len();
        let ways_by_id: HashMap<i64, (Vec<i64>, Vec<P>)> = rings.into_iter().map(|(id, r, p)| (id, (r, p))).collect();
        let from_relations: Vec<Building> = relations
            .par_iter()
            .filter(|r| r.members.iter().all(|(id, _)| ways_by_id.contains_key(id)))
            .flat_map_iter(|r| relation_buildings(r, &ways_by_id))
            .filter(|b| in_band(b.centre))
            .collect();
        drop(ways_by_id);
        stats.ways += ways;
        stats.from_relations += from_relations.len();
        leftovers.extend(incomplete);
        found.extend(from_relations);
        stats.parts += found.iter().filter(|b| b.part).count();
        stats.covered_outlines += drop_covered_outlines(&mut found);
        stats.shaped +=
            found.iter().filter(|b| matches!(&b.kind, Kind::Extruded { form, .. } if !form.is_flat())).count();

        // LoD2 models of the band (read now, only the units reaching into it) replace the OpenStreetMap buildings
        // they cover.
        let t_lod2 = Instant::now();
        let units: Vec<&crate::lod2::Unit> =
            lod2.iter().filter(|u| u.lon.0 < east && u.lon.1 >= west && unit_in_boxes(u)).collect();
        let lists: Vec<Result<Vec<crate::lod2::Model>>> = units
            .par_iter()
            .map(|u| {
                let keep = |m: &crate::lod2::Model| in_band(m.building.centre) && centre_inside(m.building.centre);
                let (models, _) = crate::lod2::read_unit_where(u, &keep)?;
                Ok(models)
            })
            .collect();
        let mut band_models = Vec::new();
        for l in lists {
            band_models.extend(l?);
        }
        stats.lod2 += band_models.len();
        if !units.is_empty() {
            eprintln!(
                "buildings band {}: {} LoD2 buildings from {} documents in {:.1?}",
                band + 1,
                band_models.len(),
                units.len(),
                t_lod2.elapsed()
            );
        }
        if !band_models.is_empty() {
            let footprints: Vec<Footprint> = band_models.iter().map(Footprint::of).collect();
            let (replaced, keep, uses) = replace_by_lod2(&mut found, &footprints);
            stats.replaced_by_lod2 += replaced;
            stats.lod2_yielded += keep.iter().filter(|k| !**k).count();
            // A model of unknown use takes the use of the OpenStreetMap building it replaces.
            found.extend(band_models.into_iter().zip(keep).zip(uses).filter(|((_, k), _)| *k).map(|((m, _), u)| {
                let mut b = m.building;
                if b.class == Class::Building
                    && let Some(u) = u
                {
                    b.class = u;
                }
                b
            }));
        }
        let osm = found.len();
        let written = write_tiles(out, max_zoom, found)?;
        stats.drawn += written.drawn;
        stats.over_budget += written.over_budget;
        stats.tiles += written.tiles;
        stats.new_tiles += written.new_tiles;
        stats.bytes_added += written.bytes_added;
        eprintln!(
            "buildings band {}/{} ({west:.2}..{east:.2}°): {node_count} nodes, {osm} buildings, {} tiles in {:.1?}",
            band + 1,
            stats.bands,
            written.tiles,
            t.elapsed()
        );
    }
    stats.relations = relations.len();

    // Ways whose nodes reach past their band's margin: read them alone, and draw those no band drew.
    leftovers.sort_unstable();
    leftovers.dedup();
    if !leftovers.is_empty() {
        let t = Instant::now();
        let wanted: HashSet<i64> = leftovers.into_iter().collect();
        let ways: Vec<(Vec<i64>, Attrs)> = blocks(path)?
            .flat_map_iter(|block| {
                let mut ways = Vec::new();
                for element in block.elements() {
                    let Element::Way(way) = element else { continue };
                    if !wanted.contains(&way.id()) {
                        continue;
                    }
                    let tags: HashMap<&str, &str> = way.tags().collect();
                    if let Some(part) = role(&tags) {
                        ways.push((way.refs().collect(), attrs(&tags, part)));
                    }
                }
                ways
            })
            .collect();
        let needed: HashSet<i64> = ways.iter().flat_map(|w| w.0.iter().copied()).collect();
        let nodes: HashMap<i64, Fixed> = blocks(path)?
            .flat_map_iter(|block| {
                let mut nodes = Vec::new();
                for element in block.elements() {
                    let (id, lon, lat) = match element {
                        Element::DenseNode(n) => (n.id(), n.decimicro_lon(), n.decimicro_lat()),
                        Element::Node(n) => (n.id(), n.decimicro_lon(), n.decimicro_lat()),
                        _ => continue,
                    };
                    if needed.contains(&id) {
                        nodes.push((id, [lon, lat]));
                    }
                }
                nodes
            })
            .collect();
        let mut found = Vec::new();
        for (refs, a) in &ways {
            let Some(fixed) = refs.iter().map(|id| nodes.get(id).copied()).collect::<Option<Vec<Fixed>>>() else {
                stats.incomplete += 1;
                continue;
            };
            let points: Vec<P> = fixed
                .iter()
                .map(|[lon, lat]| {
                    let (x, y) = lon_lat_to_world(*lon as f64 * 1e-7, *lat as f64 * 1e-7);
                    [x, y]
                })
                .collect();
            let Some(b) = extruded(vec![points], a) else { continue };
            let lon = world_lon(b.centre[0]);
            let Some(band) = edges.windows(2).position(|e| lon >= e[0] && lon < e[1]) else { continue };
            // Drawn already if the band of its centre held all its nodes.
            let (lo, hi) = (edges[band] - MARGIN, edges[band + 1] + MARGIN);
            let held = fixed.iter().all(|[lon, lat]| {
                let (lon, lat) = (*lon as f64 * 1e-7, *lat as f64 * 1e-7);
                lon >= lo && lon < hi && inside(lon, lat)
            });
            if !held && centre_inside(b.centre) {
                found.push(b);
            }
        }
        stats.recovered += found.len();
        let written = write_tiles(out, max_zoom, found)?;
        stats.drawn += written.drawn;
        stats.over_budget += written.over_budget;
        stats.tiles += written.tiles;
        stats.new_tiles += written.new_tiles;
        stats.bytes_added += written.bytes_added;
        eprintln!(
            "buildings past their strip: {} ways, {} drawn, {} incomplete in {:.1?}",
            ways.len(),
            stats.recovered,
            stats.incomplete,
            t.elapsed()
        );
    }
    Ok(stats)
}

/// The buildings of a multipolygon: its outer rings with the inner rings inside them.
fn relation_buildings(r: &Relation, ways: &HashMap<i64, (Vec<i64>, Vec<P>)>) -> Vec<Building> {
    let ring_refs = |outer: bool| -> Vec<Vec<i64>> {
        r.members.iter().filter(|(_, o)| *o == outer).filter_map(|(id, _)| ways.get(id).map(|w| w.0.clone())).collect()
    };
    let point_of: HashMap<i64, P> = r
        .members
        .iter()
        .filter_map(|(id, _)| ways.get(id))
        .flat_map(|(refs, points)| refs.iter().copied().zip(points.iter().copied()))
        .collect();
    let to_points = |refs: &Vec<i64>| -> Option<Vec<P>> { refs.iter().map(|id| point_of.get(id).copied()).collect() };
    let outers: Vec<Vec<P>> = crate::osm::assemble(ring_refs(true)).iter().filter_map(to_points).collect();
    let inners: Vec<Vec<P>> = crate::osm::assemble(ring_refs(false)).iter().filter_map(to_points).collect();
    let mut polygons: Vec<Vec<Vec<P>>> = outers.into_iter().map(|o| vec![o]).collect();
    for inner in inners {
        if let Some(p) = polygons.iter_mut().find(|p| point_in_ring(inner[0], &p[0])) {
            p.push(inner);
        }
    }
    polygons.into_iter().filter_map(|rings| extruded(rings, &r.attrs)).collect()
}

/// Cells of about 150 m for spatial lookups.
const CELL: f64 = 1.0 / 262_144.0;

fn cell(p: P) -> (i64, i64) {
    ((p[0] / CELL).floor() as i64, (p[1] / CELL).floor() as i64)
}

/// Leaves out outlines whose parts cover at least half of them (Simple 3D Buildings: the parts carry the shape),
/// and gives parts without a height of their own the height of their outline. Returns how many outlines.
fn drop_covered_outlines(buildings: &mut Vec<Building>) -> usize {
    let mut grid: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    for (i, b) in buildings.iter().enumerate().filter(|(_, b)| b.part) {
        grid.entry(cell(b.centre)).or_default().push(i);
    }
    if grid.is_empty() {
        return 0;
    }
    let found: Vec<(bool, Option<f32>, Vec<usize>)> = buildings
        .par_iter()
        .map(|b| {
            let Kind::Extruded { rings, height, guessed, .. } = &b.kind else { return (false, None, Vec::new()) };
            if b.part {
                return (false, None, Vec::new());
            }
            let mut inside = Vec::new();
            let (mut a, mut z) = ((i64::MAX, i64::MAX), (i64::MIN, i64::MIN));
            for p in &rings[0] {
                let c = cell(*p);
                a = (a.0.min(c.0), a.1.min(c.1));
                z = (z.0.max(c.0), z.1.max(c.1));
            }
            let mut area = 0.0;
            for x in a.0..=z.0 {
                for y in a.1..=z.1 {
                    for i in grid.get(&(x, y)).into_iter().flatten() {
                        if point_in_ring(buildings[*i].centre, &rings[0]) {
                            area += buildings[*i].area;
                            inside.push(*i);
                        }
                    }
                }
            }
            (area >= 0.5 * b.area, (!guessed).then_some(*height), inside)
        })
        .collect();
    for (_, height, parts) in &found {
        let Some(h) = height else { continue };
        for i in parts {
            if let Kind::Extruded { height, min_height, guessed, .. } = &mut buildings[*i].kind
                && *guessed
            {
                *height = h.max(*min_height + 1.0);
                *guessed = false;
            }
        }
    }
    let covered: Vec<bool> = found.into_iter().map(|f| f.0).collect();
    let n = covered.iter().filter(|c| **c).count();
    let mut i = 0;
    buildings.retain(|_| {
        i += 1;
        !covered[i - 1]
    });
    n
}

struct Written {
    drawn: usize,
    over_budget: usize,
    tiles: usize,
    new_tiles: usize,
    bytes_added: i64,
}

/// Triangles a tile's buildings may have at most; the smallest buildings are left out above it.
pub const BUILDING_TRIANGLES: usize = 250_000;

/// Puts the buildings into the tiles of zoom `z` that hold their centres, merging with the tiles already there.
fn write_tiles(out: &Path, z: u8, buildings: Vec<Building>) -> Result<Written> {
    let n = (1u64 << z) as f64;
    let key = |b: &Building| ((b.centre[0] * n) as u32, (b.centre[1] * n) as u32);
    let mut order: Vec<((u32, u32), usize)> = buildings.iter().enumerate().map(|(i, b)| (key(b), i)).collect();
    // By tile, then in the order read: the same tiles in every run.
    order.par_sort_unstable();
    let groups: Vec<&[((u32, u32), usize)]> = order.chunk_by(|a, b| a.0 == b.0).collect();
    let results: Vec<Result<(usize, usize, bool, i64)>> = groups
        .par_iter()
        .map(|group| {
            let (x, y) = group[0].0;
            let mut houses: Vec<&Building> = group.iter().map(|(_, i)| &buildings[*i]).collect();
            houses.sort_by(|a, b| b.area.total_cmp(&a.area));
            let id = TileId::new(z, x, y);
            let path = out.join(id.path());
            let (before, mut tile) = match std::fs::read(&path) {
                Ok(bytes) => {
                    let raw = birdokulo_map_format::decompress(&bytes)
                        .and_then(|raw| Tile::decode(&raw))
                        .with_context(|| format!("reading {}", path.display()))?;
                    let (_, tile) = raw;
                    (bytes.len() as i64, tile)
                }
                Err(_) => (0, Tile::default()),
            };
            let (ox, oy) = (x as f64 / n, y as f64 / n);
            let scale = n * birdokulo_map_format::EXTENT as f64;
            let local = |p: P| -> [f64; 2] { [(p[0] - ox) * scale, (p[1] - oy) * scale] };
            let (mut budget, mut drawn) = (BUILDING_TRIANGLES, 0);
            for b in &houses {
                let mut m = building_mesh(b, local, metres_per_world(b.centre[1]) / scale);
                if let Some(t) = &tile.terrain {
                    stand_on(&mut m, t);
                }
                if m.triangles.len() / 3 > budget {
                    continue;
                }
                budget -= push(&mut tile, &m, b.class, b.colour).min(budget);
                drawn += 1;
                tile.flags |= b.source;
            }
            if tile.is_empty() {
                return Ok((0, houses.len(), false, 0));
            }
            let bytes = birdokulo_map_format::compress(&tile.encode(id));
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            std::fs::write(&path, &bytes)?;
            Ok((drawn, houses.len() - drawn, before == 0, bytes.len() as i64 - before))
        })
        .collect();
    let mut w = Written { drawn: 0, over_budget: 0, tiles: 0, new_tiles: 0, bytes_added: 0 };
    for r in results {
        let (drawn, over, new, bytes) = r?;
        w.drawn += drawn;
        w.over_budget += over;
        w.tiles += 1;
        w.new_tiles += new as usize;
        w.bytes_added += bytes;
    }
    Ok(w)
}

/// The ground footprint of a LoD2 model (ring in world coordinates), its area in square metres and its height in
/// metres.
pub struct Footprint {
    pub ring: Vec<P>,
    pub area: f64,
    pub height: f64,
}

impl Footprint {
    pub fn of(m: &crate::lod2::Model) -> Footprint {
        let height = match &m.building.kind {
            Kind::Mesh(surfaces) => surfaces.points.iter().map(|p| p[2] as f64).fold(0.0, f64::max),
            Kind::Extruded { height, .. } => *height as f64,
        };
        Footprint { ring: m.footprint.clone(), area: m.building.area, height }
    }

    /// A tower: at least three times as high as the footprint is wide.
    fn slender(&self) -> bool {
        self.height >= 3.0 * self.area.sqrt()
    }
}

/// Lowest `min_height` in metres of a part that floats (a tower's basket or platform).
const FLOATING: f32 = 3.0;

/// Whether an OpenStreetMap building shows what the LoD2 model `f` of the same place cannot. LoD2 models are walls
/// standing on the ground footprint with planar roofs, so they lose a sphere (`building:shape=sphere`, the Berlin TV
/// tower) and, on a tower, a floating part wider than the shaft (the Stuttgart TV tower's basket, Berlin's Funkturm
/// platform: 1.8 to 11 times the shaft's footprint). Floating parts on buildings that are not slender stay with LoD2
/// (mostly small overhangs), and so do parts far wider than a basket (a stadium roof over a stair tower).
fn beyond_lod2(b: &Building, f: &Footprint) -> bool {
    match &b.kind {
        Kind::Extruded { form, min_height, .. } if b.part => {
            form.sphere || (f.slender() && *min_height >= FLOATING && (1.5 * f.area..=16.0 * f.area).contains(&b.area))
        }
        _ => false,
    }
}

/// Drops OpenStreetMap buildings with a point inside (`interior_points`) in a LoD2 footprint: the model replaces them – unless they show what the model cannot (`beyond_lod2`), then they stay
/// and the model is left out. Returns the number of OpenStreetMap buildings dropped and, per model, whether it is kept
/// and the use of the largest dropped building it covers whose use is known (for models whose own use is not).
pub fn replace_by_lod2(osm: &mut Vec<Building>, footprints: &[Footprint]) -> (usize, Vec<bool>, Vec<Option<Class>>) {
    // A grid of cells with the footprints that touch each.
    let mut grid: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    for (i, f) in footprints.iter().enumerate() {
        let (mut a, mut b) = ((i64::MAX, i64::MAX), (i64::MIN, i64::MIN));
        for p in &f.ring {
            let c = cell(*p);
            a = (a.0.min(c.0), a.1.min(c.1));
            b = (b.0.max(c.0), b.1.max(c.1));
        }
        for x in a.0..=b.0 {
            for y in a.1..=b.1 {
                grid.entry((x, y)).or_default().push(i);
            }
        }
    }
    // Points inside each building: an L-shaped outline or a block with a courtyard has its centre outside itself,
    // where no model would cover it, and would stay beside the models.
    let covering = |b: &Building| -> Vec<usize> {
        let mut points = match &b.kind {
            Kind::Extruded { rings, .. } => interior_points(rings),
            Kind::Mesh(_) => Vec::new(),
        };
        if points.is_empty() {
            points.push(b.centre);
        }
        let mut found: Vec<usize> = points
            .iter()
            .flat_map(|p| {
                grid.get(&cell(*p)).into_iter().flatten().copied().filter(|i| point_in_ring(*p, &footprints[*i].ring))
            })
            .collect();
        found.sort_unstable();
        found.dedup();
        found
    };
    let mut keep = vec![true; footprints.len()];
    // Models can overlap (Berlin splits the Funkturm into its base and its shaft): every model covering such a building
    // gives way, or the one left would still drop it.
    for b in osm.iter() {
        let c = covering(b);
        if c.iter().any(|i| beyond_lod2(b, &footprints[*i])) {
            for i in c {
                keep[i] = false;
            }
        }
    }
    let mut uses: Vec<Option<(f64, Class)>> = vec![None; footprints.len()];
    let before = osm.len();
    osm.retain(|b| {
        let c = covering(b);
        let dropped = !c.iter().all(|i| !keep[*i]);
        if dropped && b.class != Class::Building {
            for i in c.into_iter().filter(|i| keep[*i]) {
                if uses[i].is_none_or(|(area, _)| b.area > area) {
                    uses[i] = Some((b.area, b.class));
                }
            }
        }
        !dropped
    });
    (before - osm.len(), keep, uses.into_iter().map(|u| u.map(|(_, c)| c)).collect())
}

fn decimetres(h: f64) -> u16 {
    (h * 10.0).round().clamp(0.0, 65535.0) as u16
}

/// The mesh of a building in tile units (x, y) and metres; `local` turns world coordinates into tile units,
/// `unit` is metres per tile unit.
pub fn building_mesh(b: &Building, local: impl Fn(P) -> [f64; 2], unit: f64) -> crate::roofs::Mesh {
    match &b.kind {
        Kind::Extruded { rings, height, min_height, form, .. } => {
            let rings: Vec<Vec<[f64; 2]>> = rings
                .iter()
                .map(|r| {
                    let mut q: Vec<[f64; 2]> = r.iter().map(|p| local(*p)).collect();
                    q.dedup();
                    if q.len() > 1 && q.first() == q.last() {
                        q.pop();
                    }
                    q
                })
                .filter(|r| r.len() >= 3)
                .collect();
            if rings.is_empty() {
                return crate::roofs::Mesh::default();
            }
            mesh(&rings, *height as f64, *min_height as f64, form, unit)
        }
        Kind::Mesh(surfaces) => {
            let [cx, cy] = b.centre;
            let points = surfaces
                .points
                .iter()
                .map(|p| {
                    let q = local([cx + p[0] as f64, cy + p[1] as f64]);
                    [q[0], q[1], p[2] as f64]
                })
                .collect();
            crate::roofs::Mesh { points, triangles: surfaces.triangles.clone() }
        }
    }
}

/// Sets a building on the terrain: the client adds the terrain height under every vertex, so the vertices
/// above the ground are raised by the difference to the highest ground under the building – roofs stay level on a
/// slope, walls reach down to the ground everywhere.
pub fn stand_on(m: &mut crate::roofs::Mesh, t: &birdokulo_map_format::TerrainGrid) {
    let top = m.points.iter().map(|p| t.at(p[0], p[1])).fold(f64::MIN, f64::max);
    for p in &mut m.points {
        if p[2] > 0.05 {
            p[2] += top - t.at(p[0], p[1]);
        }
    }
}

/// Appends a mesh to the tile with the building's class and colour; vertices that meet are shared, triangles that
/// collapsed in tile units are left out. Returns the triangles added.
pub fn push(tile: &mut Tile, m: &crate::roofs::Mesh, class: Class, colour: u8) -> usize {
    let mut index: HashMap<(Q, u16), u32> = HashMap::new();
    let ids: Vec<u32> = m
        .points
        .iter()
        .map(|p| {
            let q: Q = [p[0].round().clamp(-32768.0, 32767.0) as i16, p[1].round().clamp(-32768.0, 32767.0) as i16];
            let height = decimetres(p[2]);
            *index.entry((q, height)).or_insert_with(|| {
                tile.building_vertices.push(BuildingVertex { x: q[0], y: q[1], height, class, colour });
                (tile.building_vertices.len() - 1) as u32
            })
        })
        .collect();
    let before = tile.building_indices.len();
    for t in m.triangles.as_chunks::<3>().0 {
        let [a, b, c] = t.map(|i| ids[i as usize]);
        if a != b && b != c && a != c {
            tile.building_indices.extend([a, b, c]);
        }
    }
    (tile.building_indices.len() - before) / 3
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(height: f32, min_height: f32, part: bool) -> Attrs {
        Attrs {
            height,
            min_height,
            guessed: false,
            form: Form::default(),
            class: Class::Building,
            colour: NO_COLOUR,
            part,
        }
    }

    #[test]
    fn buildings_stand_level_on_a_slope() {
        use birdokulo_map_format::{TERRAIN_SIZE, TerrainGrid};
        // Ground rising 1 m per sample eastwards; a box from x = 0 to 256 (one sample apart), 10 m high.
        let ramp: Vec<f64> = (0..TERRAIN_SIZE * TERRAIN_SIZE).map(|i| (i % TERRAIN_SIZE) as f64).collect();
        let t = TerrainGrid::from_metres(&ramp).unwrap();
        let mut m = crate::roofs::Mesh {
            points: vec![[0.0, 0.0, 0.0], [256.0, 0.0, 0.0], [0.0, 0.0, 10.0], [256.0, 0.0, 10.0]],
            triangles: Vec::new(),
        };
        stand_on(&mut m, &t);
        // The client adds the ground: walls start on it, the roof is level at 1 m + 10 m.
        let top: Vec<f64> = m.points.iter().map(|p| p[2] + t.at(p[0], p[1])).collect();
        assert_eq!(top, vec![0.0, 1.0, 11.0, 11.0]);
    }

    #[test]
    fn heights_from_tags() {
        let tags = |pairs: &[(&'static str, &'static str)]| pairs.iter().copied().collect::<HashMap<_, _>>();
        assert_eq!(heights(&tags(&[("building", "yes"), ("height", "12,5 m")])), (12.5, 0.0, false));
        let levels = tags(&[("building", "yes"), ("building:levels", "5"), ("roof:levels", "1")]);
        assert_eq!(heights(&levels), (18.0, 0.0, false));
        assert_eq!(heights(&tags(&[("building", "garage")])), (3.0, 0.0, true));
        assert_eq!(heights(&tags(&[("building", "yes"), ("height", "10"), ("min_height", "4")])), (10.0, 4.0, false));
        let close = |v: &str, m: f32| assert!((metres(v).unwrap() - m).abs() < 1e-3, "{v}");
        close("40 ft", 12.192);
        close("40'", 12.192);
        close("12'6\"", 3.81);
        close("0.2 km", 200.0);
        assert_eq!(metres("ten"), None);
        assert_eq!(metres("12 storeys"), None);
        assert_eq!(colour("#ebeef7"), Some([235, 238, 247]));
        assert_eq!(colour("Light Grey"), Some([211, 211, 211]));
        assert_eq!(colour("#zz0000"), None);
    }

    #[test]
    fn extrusion_shares_vertices() {
        let s = 1e-6;
        let ring = vec![[0.5, 0.5], [0.5, 0.5 + s], [0.5 + s, 0.5 + s], [0.5 + s, 0.5], [0.5, 0.5]];
        let b = extruded(vec![ring], &flat(10.0, 0.0, false)).unwrap();
        let mut tile = Tile::default();
        let m = building_mesh(&b, |p| [((p[0] - 0.5) * 1e9).round(), ((p[1] - 0.5) * 1e9).round()], 1.0);
        assert_eq!(push(&mut tile, &m, Class::Building, NO_COLOUR), 2 + 4 * 2);
        assert_eq!(tile.building_vertices.len(), 8);
        assert_eq!(tile.building_indices.len(), (2 + 4 * 2) * 3);
        assert!(tile.building_vertices.iter().any(|v| v.height == 100));
    }

    #[test]
    fn lod2_gives_way_to_spheres_and_baskets() {
        let square = |x: f64, w: f64| vec![[x, 0.5], [x, 0.5 + w], [x + w, 0.5 + w], [x + w, 0.5], [x, 0.5]];
        let footprint = |x: f64, area: f64, height: f64| Footprint { ring: square(x, 1e-7), area, height };
        let sphere = Attrs { form: Form { sphere: true, ..Form::default() }, ..flat(240.0, 200.0, true) };
        // A tower with a sphere, a plain house next to it; both have LoD2 models.
        let mut osm = vec![
            extruded(vec![square(0.5, 1e-7)], &flat(368.0, 0.0, true)).unwrap(),
            extruded(vec![square(0.5, 1e-7)], &sphere).unwrap(),
            extruded(vec![square(0.6, 1e-7)], &flat(10.0, 0.0, false)).unwrap(),
        ];
        let (dropped, keep, _) =
            replace_by_lod2(&mut osm, &[footprint(0.5, 100.0, 368.0), footprint(0.6, 100.0, 10.0)]);
        assert_eq!((dropped, keep), (1, vec![false, true]));
        assert_eq!(osm.len(), 2);
        // A second model overlapping the tower (its base) gives way as well.
        let (dropped, keep, _) =
            replace_by_lod2(&mut osm, &[footprint(0.5, 100.0, 368.0), footprint(0.5, 300.0, 60.0)]);
        assert_eq!((dropped, keep), (0, vec![false, false]));
        // A floating part twice as wide as the footprint: a basket on a tower, an overhang on a house.
        let basket = extruded(vec![square(0.5, 1e-7)], &flat(150.0, 138.0, true)).unwrap();
        let shaft = |height| Footprint { ring: Vec::new(), area: basket.area / 2.0, height };
        assert!(beyond_lod2(&basket, &shaft(217.0)));
        assert!(!beyond_lod2(&basket, &shaft(2.0 * (basket.area / 2.0).sqrt())));
        assert!(!beyond_lod2(&basket, &Footprint { area: basket.area, ..shaft(217.0) }));
        assert!(!beyond_lod2(&basket, &Footprint { area: basket.area / 20.0, ..shaft(217.0) }));
    }

    #[test]
    fn parts_and_outlines() {
        let tags = |pairs: &[(&'static str, &'static str)]| pairs.iter().copied().collect::<HashMap<_, _>>();
        // The Humboldt Forum: an outline that is also tagged as a part.
        assert_eq!(role(&tags(&[("building", "civic"), ("building:part", "yes")])), Some(true));
        assert_eq!(role(&tags(&[("building", "yes")])), Some(false));
        assert_eq!(role(&tags(&[("building:part", "yes")])), Some(true));
        assert_eq!(role(&tags(&[("building", "no")])), None);
        // An outline covered by its parts is left out; one with a small part stays.
        let square = |x: f64, w: f64| vec![[x, 0.5], [x, 0.5 + w], [x + w, 0.5 + w], [x + w, 0.5], [x, 0.5]];
        let mut b = vec![
            extruded(vec![square(0.5, 1e-6)], &flat(20.0, 0.0, false)).unwrap(),
            extruded(vec![square(0.5, 0.9e-6)], &flat(30.0, 0.0, true)).unwrap(),
            extruded(vec![square(0.6, 1e-6)], &flat(20.0, 0.0, false)).unwrap(),
            extruded(vec![square(0.6, 0.2e-6)], &Attrs { guessed: true, ..flat(9.0, 0.0, true) }).unwrap(),
        ];
        assert_eq!(drop_covered_outlines(&mut b), 1);
        assert_eq!(b.len(), 3);
        // The small part without a height takes its outline's.
        assert!(matches!(b[2].kind, Kind::Extruded { height: 20.0, guessed: false, .. }));
    }
}
