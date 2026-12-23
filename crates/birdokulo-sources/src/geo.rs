// SPDX-License-Identifier: AGPL-3.0-or-later
//! The geo file (spec § 5.8, § 7.4) from OpenStreetMap extracts (`.osm.pbf`): administrative boundaries, postcode and
//! protected areas, streets and roads with their crossings, the kilometre markers of motorways, and – where asked for –
//! the outlines of buildings.
//!
//! Boundaries are simplified by a few metres, line by line, so that areas that share a line still share it. An area
//! whose boundary is not closed in the extract – it lies partly outside – is left out rather than guessed.
//! `admin_level=7` (*Verbandsgemeinde*, *Samtgemeinde*) is not read; "Küstengewässer" are no municipality and no county.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};

use birdokulo_core::geo::{AreaKind, Builder, CLASSES, Fixed, NewArea, cos_of, fixed, simplify};
use osmpbf::{Element, ElementReader, RelMemberType};

use crate::{kilometres::Motorway, osm::OsmError};

/// How far a simplified boundary, a street and a building may lie from the one mapped, in metres.
const BOUNDARY: f64 = 5.0;
const STREET: f64 = 2.0;
const BUILDING: f64 = 0.3;

/// What reading found.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Counts {
    /// Areas with a closed boundary.
    pub areas: usize,
    /// Areas left out: their boundary is not closed in the extract.
    pub open: usize,
    /// Lines of streets and roads.
    pub roads: usize,
    /// Kilometre markers that stand at a motorway.
    pub markers: usize,
    /// Kilometres estimated along the road where no marker stands.
    pub estimated: usize,
    /// Buildings.
    pub buildings: usize,
}

/// The coordinates of the nodes asked for, set from several threads.
struct Nodes {
    ids: Vec<i64>,
    at: Vec<AtomicU64>,
}

const UNKNOWN: u64 = u64::MAX;

impl Nodes {
    fn new(mut ids: Vec<i64>) -> Self {
        ids.sort_unstable();
        ids.dedup();
        ids.shrink_to_fit();
        let at = ids.iter().map(|_| AtomicU64::new(UNKNOWN)).collect();
        Nodes { ids, at }
    }

    fn set(&self, id: i64, lat: f64, lon: f64) {
        if let Ok(i) = self.ids.binary_search(&id) {
            let p = fixed(lat, lon);
            self.at[i].store((u64::from(p.0 as u32) << 32) | u64::from(p.1 as u32), Ordering::Relaxed);
        }
    }

    fn get(&self, id: i64) -> Option<Fixed> {
        let v = self.at[self.ids.binary_search(&id).ok()?].load(Ordering::Relaxed);
        (v != UNKNOWN).then_some(((v >> 32) as u32 as i32, v as u32 as i32))
    }

    fn line(&self, refs: &[i64]) -> Vec<Fixed> {
        refs.iter().filter_map(|id| self.get(*id)).collect()
    }
}

struct Boundary {
    id: i64,
    kind: AreaKind,
    level: u8,
    name: String,
    key: String,
    ways: Vec<i64>,
}

struct Way {
    id: i64,
    name: String,
    number: String,
    class: u8,
    refs: Vec<i64>,
}

#[derive(Default)]
struct Found {
    boundaries: Vec<Boundary>,
    /// Closed ways that are protected areas.
    closed: Vec<(Boundary, Vec<i64>)>,
    ways: Vec<Way>,
    buildings: Vec<(i64, Vec<i64>)>,
    /// Buildings mapped as relations: their outer ways.
    building_ways: Vec<(i64, Vec<i64>)>,
}

impl Found {
    fn join(mut self, mut other: Found) -> Found {
        self.boundaries.append(&mut other.boundaries);
        self.closed.append(&mut other.closed);
        self.ways.append(&mut other.ways);
        self.buildings.append(&mut other.buildings);
        self.building_ways.append(&mut other.building_ways);
        self
    }
}

/// What area a set of tags describes: its kind, level, name and key.
fn area(tags: &HashMap<&str, &str>) -> Option<(AreaKind, u8, String, String)> {
    let get = |k: &str| tags.get(k).map(|v| v.trim()).filter(|v| !v.is_empty());
    let digits = |v: &str| v.bytes().all(|b| b.is_ascii_digit());
    match get("boundary") {
        Some("administrative") => {
            let level: u8 = get("admin_level")?.parse().ok()?;
            let kind = match level {
                2 => AreaKind::Country,
                4 => AreaKind::State,
                5 => AreaKind::Region,
                6 => AreaKind::County,
                8 => AreaKind::Municipality,
                9..=11 => AreaKind::District,
                _ => return None,
            };
            let name = get("name")?;
            if name.starts_with("Küstengewässer") {
                return None;
            }
            let key = match kind {
                // An area two countries share has no code, and is no country.
                AreaKind::Country => get("ISO3166-1:alpha2").or_else(|| get("ISO3166-1"))?.to_owned(),
                AreaKind::State => get("ISO3166-2").unwrap_or_default().to_owned(),
                AreaKind::County | AreaKind::Municipality => {
                    let ags = get("de:amtlicher_gemeindeschluessel")
                        .map(|k| k.replace(' ', ""))
                        .filter(|k| digits(k) && (k.len() == 8 || (k.len() == 5 && kind == AreaKind::County)));
                    let regional = || {
                        // State, region, county (5), association (4), municipality (3): the key without the 4.
                        let k = get("de:regionalschluessel")?.replace(' ', "");
                        let county = kind == AreaKind::County && k.len() >= 5 && digits(&k);
                        let whole = k.len() == 12 && digits(&k);
                        if whole && kind == AreaKind::Municipality {
                            Some(format!("{}{}", &k[..5], &k[9..]))
                        } else {
                            county.then(|| k[..5].to_owned())
                        }
                    };
                    ags.or_else(regional).unwrap_or_default()
                }
                _ => String::new(),
            };
            Some((kind, level, name.to_owned(), key))
        }
        Some("postal_code") => {
            let code = get("postal_code").or_else(|| get("ref"))?;
            Some((AreaKind::Postcode, 0, code.to_owned(), String::new()))
        }
        boundary => {
            let reserve = get("leisure") == Some("nature_reserve");
            let kind = match boundary {
                Some("national_park") => AreaKind::NationalPark,
                Some("protected_area") if get("protection_title") == Some("Nationalpark") => AreaKind::NationalPark,
                Some("protected_area") => AreaKind::Protected,
                _ if reserve => AreaKind::Protected,
                _ => return None,
            };
            let title = get("protection_title").unwrap_or_default();
            Some((kind, 0, get("name")?.to_owned(), title.to_owned()))
        }
    }
}

fn text(tags: &HashMap<&str, &str>, k: &str) -> String {
    tags.get(k).map_or(String::new(), |v| v.trim().to_owned())
}

/// A building, but not one that only covers something.
fn building(tags: &HashMap<&str, &str>) -> bool {
    tags.get("building").is_some_and(|b| !matches!(*b, "no" | "roof" | "carport" | "ruins"))
}

fn collect(element: &Element, buildings: bool) -> Found {
    let mut found = Found::default();
    match element {
        Element::Way(w) => {
            // Most ways are neither: looked at without a map of their tags.
            if !w.tags().any(|(k, _)| matches!(k, "highway" | "boundary" | "leisure") || (buildings && k == "building"))
            {
                return found;
            }
            let tags: HashMap<&str, &str> = w.tags().collect();
            let closed = |refs: &[i64]| refs.len() > 3 && refs.first() == refs.last();
            if let Some(class) = tags.get("highway").and_then(|h| CLASSES.iter().position(|c| c == h)) {
                let (name, number) = (text(&tags, "name"), text(&tags, "ref"));
                if !(name.is_empty() && number.is_empty()) {
                    found.ways.push(Way { id: w.id(), name, number, class: class as u8, refs: w.refs().collect() });
                }
                return found;
            }
            // A way may be both: a hut that is a nature reserve of its own.
            let area = area(&tags).filter(|a| a.0 >= AreaKind::NationalPark);
            let building = buildings && building(&tags);
            if area.is_none() && !building {
                return found;
            }
            let refs: Vec<i64> = w.refs().collect();
            if !closed(&refs) {
                return found;
            }
            if let Some((kind, level, name, key)) = area {
                let b = Boundary { id: w.id(), kind, level, name, key, ways: Vec::new() };
                found.closed.push((b, refs.clone()));
            }
            if building {
                found.buildings.push((w.id(), refs));
            }
        }
        Element::Relation(r) => {
            let tags: HashMap<&str, &str> = r.tags().collect();
            let ways = |outer_only: bool| -> Vec<i64> {
                let mut seen = HashSet::new();
                r.members()
                    .filter(|m| m.member_type == RelMemberType::Way)
                    .filter(|m| {
                        let role = m.role().unwrap_or("");
                        matches!(role, "" | "outer") || (!outer_only && matches!(role, "inner" | "enclave" | "exclave"))
                    })
                    .map(|m| m.member_id)
                    .filter(|id| seen.insert(*id))
                    .collect()
            };
            if let Some((kind, level, name, key)) = area(&tags) {
                found.boundaries.push(Boundary { id: r.id(), kind, level, name, key, ways: ways(false) });
            } else if buildings && tags.get("type") == Some(&"multipolygon") && building(&tags) {
                found.building_ways.push((r.id(), ways(true)));
            }
        }
        _ => {}
    }
    found
}

/// The closed rings a set of lines makes, each the lines in order and whether one runs backwards – and whether every
/// line is part of one.
fn rings(ends: &[(u32, i64, i64)]) -> (Vec<Vec<(u32, bool)>>, bool) {
    let mut at: HashMap<i64, Vec<usize>> = HashMap::new();
    for (i, (_, a, b)) in ends.iter().enumerate() {
        at.entry(*a).or_default().push(i);
        at.entry(*b).or_default().push(i);
    }
    let mut used = vec![false; ends.len()];
    let (mut out, mut whole) = (Vec::new(), true);
    for start in 0..ends.len() {
        if used[start] {
            continue;
        }
        used[start] = true;
        let (id, first, mut end) = ends[start];
        let mut ring = vec![(id, false)];
        while end != first {
            let Some(next) = at.get(&end).into_iter().flatten().copied().find(|i| !used[*i]) else { break };
            used[next] = true;
            let (id, a, b) = ends[next];
            ring.push((id, a != end));
            end = if a == end { b } else { a };
        }
        if end == first { out.push(ring) } else { whole = false }
    }
    (out, whole)
}

/// Reads an extract into the builder, in three passes: ways and relations, the ways of boundaries, coordinates.
pub fn read(path: &Path, buildings: bool, to: &mut Builder) -> Result<Counts, OsmError> {
    let mut counts = Counts::default();
    let mut found =
        ElementReader::from_path(path)?.par_map_reduce(|e| collect(&e, buildings), Found::default, Found::join)?;
    // The threads give them in any order; the file is to be the same every time.
    found.boundaries.sort_by_key(|b| b.id);
    found.closed.sort_by_key(|(b, _)| b.id);
    found.ways.sort_by_key(|w| w.id);
    found.buildings.sort_unstable_by_key(|b| b.0);
    found.building_ways.sort_unstable_by_key(|b| b.0);

    let wanted: HashSet<i64> = found
        .boundaries
        .iter()
        .flat_map(|b| &b.ways)
        .chain(found.building_ways.iter().flat_map(|(_, w)| w))
        .copied()
        .collect();
    let members: HashMap<i64, Vec<i64>> = ElementReader::from_path(path)?
        .par_map_reduce(
            |e| match &e {
                Element::Way(w) if wanted.contains(&w.id()) => vec![(w.id(), w.refs().collect::<Vec<i64>>())],
                _ => Vec::new(),
            },
            Vec::new,
            |mut a, mut b| {
                a.append(&mut b);
                a
            },
        )?
        .into_iter()
        .collect();
    let mut ids: Vec<i64> = members.values().flatten().copied().collect();
    ids.extend(found.ways.iter().flat_map(|w| &w.refs));
    ids.extend(found.closed.iter().flat_map(|(_, r)| r));
    ids.extend(found.buildings.iter().flat_map(|(_, r)| r));
    let nodes = Nodes::new(ids);
    // Coordinates, and on the way the kilometre markers.
    let mut stones = ElementReader::from_path(path)?.par_map_reduce(
        |e| {
            let stone = |id: i64, mut tags: Box<dyn Iterator<Item = (&str, &str)> + '_>, lat: f64, lon: f64| {
                let mut all: Vec<(&str, &str)> = Vec::new();
                all.extend(&mut tags);
                let get = |k: &str| all.iter().find(|(key, _)| *key == k).map(|(_, v)| *v);
                (get("highway") == Some("milestone"))
                    .then(|| get("distance").or_else(|| get("railway:position")))
                    .flatten()
                    .and_then(|d| d.trim().trim_end_matches("km").trim().replace(',', ".").parse::<f32>().ok())
                    .filter(|km| (0.0..1500.0).contains(km))
                    .map(|km| (id, km, fixed(lat, lon)))
            };
            let found = match &e {
                Element::Node(n) => {
                    nodes.set(n.id(), n.lat(), n.lon());
                    stone(n.id(), Box::new(n.tags()), n.lat(), n.lon())
                }
                Element::DenseNode(n) => {
                    nodes.set(n.id(), n.lat(), n.lon());
                    stone(n.id(), Box::new(n.tags()), n.lat(), n.lon())
                }
                _ => None,
            };
            found.into_iter().collect::<Vec<_>>()
        },
        Vec::new,
        |mut a, mut b| {
            a.append(&mut b);
            a
        },
    )?;
    stones.sort_unstable_by_key(|s| s.0);

    areas(&found, &members, &nodes, to, &mut counts);
    roads(&found.ways, &nodes, &stones, to, &mut counts);
    for (_, refs) in &found.buildings {
        add_building(&nodes.line(refs), to, &mut counts);
    }
    for (_, ways) in &found.building_ways {
        let lines: Vec<&Vec<i64>> = ways.iter().filter_map(|id| members.get(id)).filter(|r| r.len() > 1).collect();
        let ends: Vec<(u32, i64, i64)> =
            lines.iter().enumerate().map(|(i, r)| (i as u32, r[0], r[r.len() - 1])).collect();
        for ring in rings(&ends).0 {
            let mut refs: Vec<i64> = Vec::new();
            for (i, back) in ring {
                let line = lines[i as usize];
                if back { refs.extend(line.iter().rev()) } else { refs.extend(line) }
            }
            refs.dedup();
            add_building(&nodes.line(&refs), to, &mut counts);
        }
    }
    Ok(counts)
}

fn add_building(points: &[Fixed], to: &mut Builder, counts: &mut Counts) {
    if points.len() > 3 && points.first() == points.last() {
        // Halves, since a closed line has no two ends to hold on to.
        let half = points.len() / 2;
        let mut ring = simplify(&points[..=half], BUILDING);
        ring.extend(&simplify(&points[half..], BUILDING)[1..]);
        to.building(&ring);
        counts.buildings += 1;
    }
}

fn areas(found: &Found, members: &HashMap<i64, Vec<i64>>, nodes: &Nodes, to: &mut Builder, counts: &mut Counts) {
    // Each way once, whatever number of areas it bounds.
    let mut edges: HashMap<i64, (u32, i64, i64)> = HashMap::new();
    for b in &found.boundaries {
        let mut ends = Vec::new();
        let mut known = !b.ways.is_empty();
        for id in &b.ways {
            let Some(refs) = members.get(id).filter(|r| r.len() > 1 && r.iter().all(|n| nodes.get(*n).is_some()))
            else {
                known = false;
                break;
            };
            let edge = *edges.entry(*id).or_insert_with(|| {
                let line = nodes.line(refs);
                (to.edge(&simplified(&line)), refs[0], refs[refs.len() - 1])
            });
            ends.push(edge);
        }
        let (rings, whole) = if known { rings(&ends) } else { (Vec::new(), false) };
        let new = NewArea { kind: b.kind, level: b.level, name: b.name.clone(), key: b.key.clone(), rings };
        if whole && to.area(new) { counts.areas += 1 } else { counts.open += 1 }
    }
    // Protected areas mapped as a relation and as its outer way too are one.
    let named: HashSet<&str> =
        found.boundaries.iter().filter(|b| b.kind >= AreaKind::NationalPark).map(|b| b.name.as_str()).collect();
    for (b, refs) in &found.closed {
        if named.contains(b.name.as_str()) || refs.iter().any(|n| nodes.get(*n).is_none()) {
            continue;
        }
        let edge = to.edge(&simplified(&nodes.line(refs)));
        let new = NewArea {
            kind: b.kind,
            level: b.level,
            name: b.name.clone(),
            key: b.key.clone(),
            rings: vec![vec![(edge, false)]],
        };
        if to.area(new) { counts.areas += 1 } else { counts.open += 1 }
    }
}

/// A boundary line simplified; a closed one in two halves.
fn simplified(line: &[Fixed]) -> Vec<Fixed> {
    if line.first() != line.last() {
        return simplify(line, BOUNDARY);
    }
    let half = line.len() / 2;
    let mut out = simplify(&line[..=half], BOUNDARY);
    out.extend(&simplify(&line[half..], BOUNDARY)[1..]);
    // A tiny ring keeps its points: simplified it would enclose nothing.
    if out.len() < 4 { line.to_vec() } else { out }
}

/// Whether a class of street makes crossings one would name: no slip roads, no tracks and footpaths.
fn meets(class: u8) -> bool {
    let name = CLASSES[usize::from(class)];
    !name.ends_with("_link") && class <= 16
}

/// A piece of a motorway: its number and its two ends.
type Piece = (u32, Fixed, Fixed);

fn roads(ways: &[Way], nodes: &Nodes, stones: &[(i64, f32, Fixed)], to: &mut Builder, counts: &mut Counts) {
    let mut ids: Vec<[Option<u32>; 2]> = Vec::with_capacity(ways.len());
    // Motorways by cells of 0.01°, for the markers beside them.
    let cell = |p: Fixed| (p.0.div_euclid(100_000), p.1.div_euclid(100_000));
    let mut motorways: HashMap<(i32, i32), Vec<Piece>> = HashMap::new();
    let mut measured: BTreeMap<u32, Motorway> = BTreeMap::new();
    for w in ways {
        // Several numbers on one road ("A 9;A 72"): the first names it.
        let number = w.number.split(';').next().unwrap_or("").trim();
        let name = (!w.name.is_empty()).then(|| to.name(&w.name));
        let number = (!number.is_empty()).then(|| to.name(number));
        ids.push([name, number]);
        let line = nodes.line(&w.refs);
        if let (0, Some(number)) = (w.class, number) {
            let points: Vec<(i64, Fixed)> = w.refs.iter().filter_map(|n| Some((*n, nodes.get(*n)?))).collect();
            measured.entry(number).or_default().line(&points);
            for s in line.windows(2) {
                let (a, b) = (cell(s[0]), cell(s[1]));
                for y in a.0.min(b.0)..=a.0.max(b.0) {
                    for x in a.1.min(b.1)..=a.1.max(b.1) {
                        motorways.entry((y, x)).or_default().push((number, s[0], s[1]));
                    }
                }
            }
        }
        to.road(name, number, w.class, simplify(&line, STREET));
        counts.roads += 1;
    }
    // Where two streets share a node: (node, way), sorted, so that a node's ways follow each other.
    let mut at: Vec<(i64, u32)> = ways
        .iter()
        .enumerate()
        .filter(|(_, w)| meets(w.class))
        .flat_map(|(i, w)| w.refs.iter().map(move |n| (*n, i as u32)))
        .collect();
    at.sort_unstable();
    for group in at.chunk_by(|a, b| a.0 == b.0).filter(|g| g.len() > 1) {
        let mut pairs: HashSet<(u32, u32)> = HashSet::new();
        for (i, a) in group.iter().enumerate() {
            for b in &group[i + 1..] {
                let (x, y) = (ids[a.1 as usize], ids[b.1 as usize]);
                // The same street going on is no crossing.
                if x[0].is_some() && x[0] == y[0]
                    || (x[0].is_none() || y[0].is_none()) && x[1].is_some() && x[1] == y[1]
                {
                    continue;
                }
                for p in x.iter().flatten().filter(|p| !y.contains(&Some(**p))) {
                    for q in y.iter().flatten().filter(|q| !x.contains(&Some(**q))) {
                        pairs.insert((*p.min(q), *p.max(q)));
                    }
                }
            }
        }
        let mut pairs: Vec<_> = pairs.into_iter().collect();
        pairs.sort_unstable();
        if let Some(p) = nodes.get(group[0].0) {
            for (a, b) in pairs {
                to.crossing(a, b, p);
            }
        }
    }
    for (_, km, p) in stones {
        let c = cell(*p);
        let mut best: Option<(f64, u32)> = None;
        for y in c.0 - 1..=c.0 + 1 {
            for x in c.1 - 1..=c.1 + 1 {
                for (number, a, b) in motorways.get(&(y, x)).into_iter().flatten() {
                    let d = metres_to(*p, *a, *b);
                    if best.is_none_or(|(e, _)| d < e) {
                        best = Some((d, *number));
                    }
                }
            }
        }
        if let Some((_, number)) = best.filter(|(d, _)| *d <= MARKER) {
            to.marker(number, *km, *p);
            counts.markers += 1;
            if let Some(road) = measured.get_mut(&number) {
                road.marker(f64::from(*km), *p);
            }
        }
    }
    for (number, road) in &measured {
        for (km, p) in road.estimated() {
            to.estimated(*number, km as f32, p);
            counts.estimated += 1;
        }
    }
}

/// How far from a motorway's line a marker stands at most, in metres.
const MARKER: f64 = 40.0;

/// Metres from a point to a segment, on a plane.
fn metres_to(p: Fixed, a: Fixed, b: Fixed) -> f64 {
    let m = 111_195.0 / 1e7;
    let mx = m * cos_of(f64::from(p.0) / 1e7);
    let xy = |q: Fixed| (f64::from(q.1 - p.1) * mx, f64::from(q.0 - p.0) * m);
    let (a, b) = (xy(a), xy(b));
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let l2 = dx * dx + dy * dy;
    let t = if l2 > 0.0 { (-(a.0 * dx + a.1 * dy) / l2).clamp(0.0, 1.0) } else { 0.0 };
    ((a.0 + t * dx).powi(2) + (a.1 + t * dy).powi(2)).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind(tags: &[(&'static str, &'static str)]) -> Option<(AreaKind, u8, String, String)> {
        area(&tags.iter().copied().collect())
    }

    #[test]
    fn tags_say_what_an_area_is() {
        let county = [
            ("boundary", "administrative"),
            ("admin_level", "6"),
            ("name", "Uckermark"),
            ("de:regionalschluessel", "12073"),
        ];
        assert_eq!(kind(&county), Some((AreaKind::County, 6, "Uckermark".into(), "12073".into())));
        let town = [
            ("boundary", "administrative"),
            ("admin_level", "8"),
            ("name", "Musterstadt"),
            ("de:regionalschluessel", "091725401132"),
        ];
        assert_eq!(kind(&town).unwrap().3, "09172132");
        assert!(kind(&[("boundary", "administrative"), ("admin_level", "7"), ("name", "x")]).is_none());
        assert!(kind(&[("boundary", "administrative"), ("admin_level", "2"), ("name", "A - B")]).is_none());
        assert_eq!(kind(&[("boundary", "postal_code"), ("postal_code", "12345")]).unwrap().2, "12345");
        let reserve = kind(&[("leisure", "nature_reserve"), ("name", "Moor")]).unwrap();
        assert_eq!(reserve.0, AreaKind::Protected);
    }

    #[test]
    fn lines_join_into_rings() {
        let (found, whole) = rings(&[(0, 1, 2), (1, 3, 2), (2, 3, 1), (3, 9, 9)]);
        assert!(whole);
        assert_eq!(found, [vec![(0, false), (1, true), (2, false)], vec![(3, false)]]);
        assert!(!rings(&[(0, 1, 2), (1, 2, 3)]).1);
    }
}
