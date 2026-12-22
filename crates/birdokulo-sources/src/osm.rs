// SPDX-License-Identifier: AGPL-3.0-or-later
//! Addresses from an OpenStreetMap extract (`.osm.pbf`, e.g. from Geofabrik): nodes and ways with `addr:housenumber`
//! and `addr:street`; a way's coordinate is the mean of its nodes. `addr:city` is the place, `addr:suburb` (else
//! `addr:hamlet`) the district. Where `addr:city` is missing – common in Brandenburg – the place is the municipality
//! (`boundary=administrative`, `admin_level=8`; a city outside any district, *kreisfreie Stadt*, is level 6; in a city
//! state the state, level 4) the address lies in.
//! Relations of `type=multipolygon` (buildings, sites mapped as areas) are addresses too, at the centroid of their
//! outer rings (0.2.2). OPEN: `addr:place` without a street, districts from boundaries (level 9/10) where
//! `addr:suburb` is missing.
//!
//! Every address also gets the official key of the municipality it lies in (`de:amtlicher_gemeindeschluessel` of the
//! boundary), so that two places of one name stay two places (spec § 7.2).
//!
//! **Named places** (spec § 5.6): nodes and ways with a `name` and one of the tags in [`CATEGORIES`] – shops, sights,
//! offices, stations … –, with their address where they have one; without `addr:city`, the place is the municipality
//! they lie in, as for addresses. Since 0.2.2 also relations: `type=multipolygon` at the area-weighted centroid of
//! their outer rings, and `type=site` or `type=public_transport` (a station's stop area) at the centroid of their
//! member ways' rings or, where these do not close, the mean of their members' nodes. Each gets an **importance**
//! (0 to 100) from what OpenStreetMap says of it: a Wikidata entry 40, a Wikipedia article 20, and its area – from a thousand square metres 5, a hectare 10, ten hectares 20, a square kilometre 30.
//! Limits: a relation whose members lie partly outside the extract is placed by those inside; relations of relations
//! (a site of sites) are placed by their direct members only. A relation tagged like one of its own ways (the same
//! name and category) is one named place since 0.2.3, not two. A station's category of Deutsche Bahn
//! (`railway:station_category`) adds to its importance since 0.2.3: 1 30, 2 20, 3 10.

use std::{collections::HashMap, path::Path};

use birdokulo_core::{FORMER_NAME, Record};
use osmpbf::{Element, ElementReader, RelMemberType};

/// City states: their municipality is the state (admin_level 4); a level-8 boundary inside is not a place.
const CITY_STATES: [&str; 3] = ["Berlin", "Hamburg", "Bremen"];

/// What reading an extract found.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Counts {
    /// Addresses read.
    pub read: usize,
    /// Objects with a house number but no street or no place.
    pub skipped: usize,
    /// Named places read (spec § 5.6); one with an address counts here and in `read`.
    pub named: usize,
    /// Ways left out because a relation they belong to is the same named place (0.2.3).
    pub duplicates: usize,
    /// Former street names read (0.3.1): each `old_name` of a street once per municipality.
    pub former: usize,
}

/// The tags that make a named object a named place, in the order that names its category where it has several
/// (`tourism=museum` before `amenity=arts_centre`): every value, except those listed – things that are rarely looked
/// for by name, or only by those who put them there.
pub const CATEGORIES: [(&str, &[&str]); 15] = [
    ("tourism", &["information", "picnic_site"]),
    ("historic", &["boundary_stone", "milestone", "wayside_cross", "wayside_shrine"]),
    (
        "amenity",
        &[
            "bench",
            "waste_basket",
            "waste_disposal",
            "recycling",
            "vending_machine",
            "parking_space",
            "parking_entrance",
            "bicycle_parking",
            "motorcycle_parking",
            "grit_bin",
            "hunting_stand",
            "post_box",
            "telephone",
            "drinking_water",
            "shelter",
            "letter_box",
            "loading_dock",
            "clock",
            "charging_station",
        ],
    ),
    ("shop", &["vacant"]),
    ("leisure", &["picnic_table", "swimming_pool", "firepit", "slipway"]),
    ("office", &["vacant"]),
    ("craft", &[]),
    ("healthcare", &[]),
    // These keys only with the values listed: a tower or a station, not every pipeline or platform.
    ("man_made", &[]),
    ("railway", &[]),
    ("aeroway", &[]),
    ("landuse", &[]),
    // Since 0.4 – what lies outside towns: peaks, lakes, woods, islands, the names of fields.
    ("natural", &[]),
    ("waterway", &[]),
    ("place", &[]),
];

/// The values of [`CATEGORIES`]' last seven keys that count. `landuse=recreation_ground`: a large open space for the
/// public that is not tagged as a park – the Tempelhofer Feld in Berlin (0.2.3).
const ONLY: [(&str, &[&str]); 7] = [
    ("man_made", &["tower", "lighthouse", "windmill", "watermill", "water_tower", "observatory"]),
    ("railway", &["station", "halt"]),
    ("aeroway", &["aerodrome", "terminal"]),
    ("landuse", &["recreation_ground", "forest"]),
    (
        "natural",
        &[
            "peak",
            "volcano",
            "saddle",
            "ridge",
            "gorge",
            "valley",
            "cave_entrance",
            "sinkhole",
            "water",
            "spring",
            "bay",
            "cape",
            "beach",
            "glacier",
            "cliff",
            "rock",
            "stone",
            "wood",
            "heath",
            "wetland",
            "mountain_range",
        ],
    ),
    ("waterway", &["waterfall"]),
    ("place", &["island", "islet", "archipelago", "locality"]),
];

/// The values of `highway` that are streets with houses, whose `old_name` is a former street name (0.3.1) – not a bus
/// stop or a motorway.
const STREETS: [&str; 14] = [
    "primary",
    "secondary",
    "tertiary",
    "unclassified",
    "residential",
    "living_street",
    "pedestrian",
    "service",
    "road",
    "trunk",
    "footway",
    "path",
    "cycleway",
    "track",
];

/// What a station's category of Deutsche Bahn (`railway:station_category`, 1 the biggest to 7) adds to its
/// importance (spec § 5.6, 0.2.3): the size of a station, so that "Hauptbahnhof" alone is a big one.
fn station_importance(category: &str) -> u8 {
    match category {
        "1" => 30,
        "2" => 20,
        "3" => 10,
        _ => 0,
    }
}

/// The category of a named object (`key=value`), if it is a named place.
fn category<'a>(tags: impl Iterator<Item = (&'a str, &'a str)>) -> Option<String> {
    let mut best: Option<(usize, &str, &str)> = None;
    for (k, v) in tags {
        let Some(rank) = CATEGORIES.iter().position(|(key, _)| *key == k) else { continue };
        let excluded = CATEGORIES[rank].1.contains(&v) || v == "no";
        let only = ONLY.iter().find(|(key, _)| *key == k).is_none_or(|(_, values)| values.contains(&v));
        if !excluded && only && best.is_none_or(|(r, _, _)| rank < r) {
            best = Some((rank, k, v));
        }
    }
    best.map(|(_, k, v)| format!("{k}={v}"))
}

/// Why an extract could not be read.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct OsmError(#[from] osmpbf::Error);

#[derive(Debug, Default)]
struct Address {
    street: String,
    housenumber: String,
    postcode: String,
    place: String,
    district: String,
    /// A named place's name and category; empty for an address alone.
    name: String,
    category: String,
    /// What the tags say of its importance (spec § 5.6); its area is added where it has one.
    importance: u8,
}

/// The address and, for a named place, name and category of an object: none if it is neither, an error for a house
/// number without a street on an object without a name.
fn address<'a>(tags: impl Iterator<Item = (&'a str, &'a str)> + Clone) -> Option<Result<Address, ()>> {
    let mut a = Address::default();
    let mut hamlet = String::new();
    let (mut highway, mut old_name) = (false, String::new());
    for (k, v) in tags.clone() {
        match k {
            "addr:housenumber" => a.housenumber = v.to_owned(),
            "addr:street" => a.street = v.to_owned(),
            "addr:postcode" => a.postcode = v.to_owned(),
            "addr:city" => a.place = v.to_owned(),
            "addr:suburb" => a.district = v.to_owned(),
            "addr:hamlet" => hamlet = v.to_owned(),
            "name" => a.name = v.trim().to_owned(),
            "wikidata" => a.importance += 40,
            "wikipedia" => a.importance += 20,
            "railway:station_category" => a.importance += station_importance(v),
            "highway" => highway = STREETS.contains(&v),
            "old_name" => old_name = v.trim().to_owned(),
            _ => {}
        }
    }
    // A street with a former name (0.3.1, spec § 5.3): the former name as a named place of its own category that
    // leads to the street's name today. Several former names stay in one, separated by semicolons, as tagged.
    if highway && !a.name.is_empty() && !old_name.is_empty() && a.housenumber.is_empty() {
        return Some(Ok(Address {
            street: std::mem::take(&mut a.name),
            name: old_name,
            category: FORMER_NAME.to_owned(),
            ..Address::default()
        }));
    }
    if a.district.is_empty() {
        a.district = hamlet;
    }
    if !a.name.is_empty()
        && let Some(category) = category(tags)
    {
        a.category = category;
        if a.street.is_empty() {
            a.housenumber.clear();
        }
        return Some(Ok(a));
    }
    a.name.clear();
    a.importance = 0;
    if a.housenumber.is_empty() {
        return None;
    }
    Some(if a.street.is_empty() { Err(()) } else { Ok(a) })
}

/// Whether a way is the same named place as a relation it belongs to – the same name and category; if so, the relation
/// takes the way's address where it has none, and the higher importance of their tags.
fn absorb(relation: &mut Address, way: &mut Address) -> bool {
    if relation.name != way.name || relation.category != way.category {
        return false;
    }
    if relation.street.is_empty() && !way.street.is_empty() {
        relation.street = std::mem::take(&mut way.street);
        relation.housenumber = std::mem::take(&mut way.housenumber);
        relation.postcode = std::mem::take(&mut way.postcode);
    }
    for (mine, theirs) in [(&mut relation.place, &mut way.place), (&mut relation.district, &mut way.district)] {
        if mine.is_empty() {
            *mine = std::mem::take(theirs);
        }
    }
    relation.importance = relation.importance.max(way.importance);
    true
}

fn record(a: Address, area: String, lat: f64, lon: f64) -> Record {
    Record {
        source: "osm".to_owned(),
        street: a.street,
        housenumber: a.housenumber,
        postcode: a.postcode,
        place: a.place,
        district: a.district,
        area,
        lon: (lon * 1e7).round() / 1e7,
        lat: (lat * 1e7).round() / 1e7,
        name: a.name,
        category: a.category,
        importance: a.importance.min(100),
    }
}

/// The records of a street's former names (0.3.1): one per name of its `old_name` (separated by semicolons), each
/// once per street and municipality – `seen` holds those given – and none that is the street's name today.
fn former_names(
    a: &Address,
    area: &str,
    lat: f64,
    lon: f64,
    seen: &mut std::collections::HashSet<(String, String, String)>,
) -> Vec<Record> {
    let mut out = Vec::new();
    for name in a.name.split(';').map(str::trim).filter(|n| !n.is_empty() && *n != a.street) {
        if seen.insert((name.to_owned(), a.street.clone(), area.to_owned())) {
            let one = Address {
                name: name.to_owned(),
                street: a.street.clone(),
                place: a.place.clone(),
                category: FORMER_NAME.to_owned(),
                ..Address::default()
            };
            out.push(record(one, area.to_owned(), lat, lon));
        }
    }
    out
}

/// What an area adds to a named place's importance (spec § 5.6), by square metres.
fn area_importance(square_metres: f64) -> u8 {
    match square_metres {
        a if a >= 1e6 => 30,
        a if a >= 1e5 => 20,
        a if a >= 1e4 => 10,
        a if a >= 1e3 => 5,
        _ => 0,
    }
}

/// The area of a closed ring in square metres and its centroid (latitude, longitude): on a plane through its first
/// point – a few metres off for a site of kilometres, which is enough for ranking and for a point to show.
fn ring_area(ring: &[(f64, f64)]) -> Option<(f64, (f64, f64))> {
    let &(lat0, lon0) = ring.first()?;
    let (mx, my) = (111_320.0 * lat0.to_radians().cos(), 110_540.0);
    let xy: Vec<(f64, f64)> = ring.iter().map(|(la, lo)| ((lo - lon0) * mx, (la - lat0) * my)).collect();
    let (mut twice, mut cx, mut cy) = (0.0, 0.0, 0.0);
    for w in xy.windows(2) {
        let ((x0, y0), (x1, y1)) = (w[0], w[1]);
        let cross = x0 * y1 - x1 * y0;
        twice += cross;
        cx += (x0 + x1) * cross;
        cy += (y0 + y1) * cross;
    }
    if twice.abs() < 1e-9 {
        return None;
    }
    let (cx, cy) = (cx / (3.0 * twice), cy / (3.0 * twice));
    Some((twice.abs() / 2.0, (lat0 + cy / my, lon0 + cx / mx)))
}

/// Where a relation lies, and its area: the area-weighted centroid of the rings its ways close to, else the mean of
/// all the points of its members. None where none of its members is known.
fn relation_point(ways: &[Vec<i64>], nodes: &[i64], at: &Nodes) -> Option<((f64, f64), f64)> {
    let rings: Vec<Vec<(f64, f64)>> = rings(ways.to_vec())
        .into_iter()
        .map(|ring| ring.iter().filter_map(|id| at.get(*id)).collect::<Vec<_>>())
        .filter(|ring| ring.len() > 3 && ring.first() == ring.last())
        .collect();
    let (mut area, mut lat, mut lon) = (0.0, 0.0, 0.0);
    for (a, (la, lo)) in rings.iter().filter_map(|ring| ring_area(ring)) {
        area += a;
        lat += la * a;
        lon += lo * a;
    }
    if area > 0.0 {
        return Some(((lat / area, lon / area), area));
    }
    let points: Vec<(f64, f64)> = ways.iter().flatten().chain(nodes).filter_map(|id| at.get(*id)).collect();
    let n = points.len() as f64;
    (n > 0.0).then(|| {
        let (la, lo) = points.iter().fold((0.0, 0.0), |(a, b), (la, lo)| (a + la, b + lo));
        ((la / n, lo / n), 0.0)
    })
}

/// A municipality's boundary: its name and rings (outer and inner; a point inside an odd number of them is inside).
struct Boundary {
    name: String,
    /// The municipality's official key, or empty.
    area: String,
    /// 0 municipality, 1 kreisfreie Stadt, 2 city state, 3 a county – for land that belongs to no municipality.
    rank: u8,
    rings: Vec<Vec<(f64, f64)>>,
    bbox: (f64, f64, f64, f64),
}

impl Boundary {
    fn contains(&self, lat: f64, lon: f64) -> bool {
        let (s, w, n, e) = self.bbox;
        if lat < s || lat > n || lon < w || lon > e {
            return false;
        }
        let mut inside = false;
        for ring in &self.rings {
            let mut j = ring.len() - 1;
            for i in 0..ring.len() {
                let ((yi, xi), (yj, xj)) = (ring[i], ring[j]);
                if (yi > lat) != (yj > lat) && lon < (xj - xi) * (lat - yi) / (yj - yi) + xi {
                    inside = !inside;
                }
                j = i;
            }
        }
        inside
    }
}

/// The rank of a county's boundary: since 0.4 the place of a named place outside every municipality (*gemeindefreies
/// Gebiet* – forests, lakes, mountains); an address there is still left out, as it names no place.
const COUNTY: u8 = 3;

/// Boundaries by cells of a tenth of a degree, so that a point is tested only against those whose box covers it.
struct Grid(HashMap<(i32, i32), Vec<usize>>);

const CELL: f64 = 10.0;

impl Grid {
    fn new(boundaries: &[Boundary]) -> Self {
        let mut cells: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
        for (i, b) in boundaries.iter().enumerate() {
            let (s, w, n, e) = b.bbox;
            for y in (s * CELL).floor() as i32..=(n * CELL).floor() as i32 {
                for x in (w * CELL).floor() as i32..=(e * CELL).floor() as i32 {
                    cells.entry((y, x)).or_default().push(i);
                }
            }
        }
        Grid(cells)
    }

    fn near(&self, lat: f64, lon: f64) -> impl Iterator<Item = usize> + '_ {
        let cell = ((lat * CELL).floor() as i32, (lon * CELL).floor() as i32);
        self.0.get(&cell).into_iter().flatten().copied()
    }
}

/// Joins the ways of a boundary into closed rings; ways that do not close are dropped.
fn rings(mut ways: Vec<Vec<i64>>) -> Vec<Vec<i64>> {
    let mut rings = Vec::new();
    while let Some(mut ring) = ways.pop() {
        while ring.len() > 1 && ring.first() != ring.last() {
            let end = *ring.last().unwrap_or(&0);
            let Some(at) = ways.iter().position(|w| w.first() == Some(&end) || w.last() == Some(&end)) else { break };
            let mut next = ways.swap_remove(at);
            if next.first() != Some(&end) {
                next.reverse();
            }
            ring.extend_from_slice(&next[1..]);
        }
        if ring.len() > 3 && ring.first() == ring.last() {
            rings.push(ring);
        }
    }
    rings
}

fn node(element: &Element) -> Option<(i64, f64, f64)> {
    match element {
        Element::Node(n) => Some((n.id(), n.lat(), n.lon())),
        Element::DenseNode(n) => Some((n.id(), n.lat(), n.lon())),
        _ => None,
    }
}

/// The coordinates of the nodes asked for: sorted ids and, beside them, latitude and longitude in units of 1e-7
/// degrees, as OpenStreetMap stores them. For all of Germany a hash map took several gigabytes more.
struct Nodes {
    ids: Vec<i64>,
    at: Vec<(i32, i32)>,
}

/// No coordinate yet.
const UNKNOWN: (i32, i32) = (i32::MIN, i32::MIN);

impl Nodes {
    fn new(mut ids: Vec<i64>) -> Self {
        ids.sort_unstable();
        ids.dedup();
        ids.shrink_to_fit();
        let at = vec![UNKNOWN; ids.len()];
        Nodes { ids, at }
    }

    fn set(&mut self, id: i64, lat: f64, lon: f64) {
        if let Ok(i) = self.ids.binary_search(&id) {
            self.at[i] = ((lat * 1e7).round() as i32, (lon * 1e7).round() as i32);
        }
    }

    fn get(&self, id: i64) -> Option<(f64, f64)> {
        let i = self.ids.binary_search(&id).ok()?;
        let (lat, lon) = self.at[i];
        (self.at[i] != UNKNOWN).then(|| (f64::from(lat) / 1e7, f64::from(lon) / 1e7))
    }
}

/// Reads an extract in four passes – addressed ways and boundaries, the boundaries' ways, the coordinates of all
/// those ways' nodes, then the addressed nodes; `emit` gets each address once the boundaries are known.
pub fn read(path: &Path, mut emit: impl FnMut(Record)) -> Result<Counts, OsmError> {
    let mut counts = Counts::default();
    // Addressed ways: the address, where its nodes end in `refs`, and its id.
    let mut ways: Vec<(Address, usize, i64)> = Vec::new();
    let mut refs: Vec<i64> = Vec::new();
    // Boundaries: name, official key and member ways.
    let mut boundaries: Vec<(String, String, u8, Vec<i64>)> = Vec::new();
    // Relations that are addresses or named places: the address, the member ways and nodes.
    let mut relations: Vec<(Address, Vec<i64>, Vec<i64>)> = Vec::new();
    ElementReader::from_path(path)?.for_each(|element| match &element {
        Element::Node(_) | Element::DenseNode(_) => {}
        Element::Way(w) => match address(w.tags()) {
            Some(Ok(a)) => {
                refs.extend(w.refs());
                ways.push((a, refs.len(), w.id()));
            }
            Some(Err(())) => counts.skipped += 1,
            None => {}
        },
        Element::Relation(r) => {
            // A multipolygon, a site or a station's stop area that is an address or a named place (spec § 5.6).
            let kind = r.tags().find(|(k, _)| *k == "type").map(|(_, v)| v);
            if matches!(kind, Some("multipolygon" | "site" | "public_transport")) {
                match address(r.tags()) {
                    Some(Ok(a)) if kind == Some("multipolygon") || !a.name.is_empty() => {
                        let outer = |role: &str| kind != Some("multipolygon") || role.is_empty() || role == "outer";
                        let mut ways = Vec::new();
                        let mut nodes = Vec::new();
                        for m in r.members() {
                            let role = m.role().unwrap_or("");
                            match m.member_type {
                                RelMemberType::Way if outer(role) => ways.push(m.member_id),
                                RelMemberType::Node if kind != Some("multipolygon") => nodes.push(m.member_id),
                                _ => {}
                            }
                        }
                        relations.push((a, ways, nodes));
                    }
                    Some(Err(())) => counts.skipped += 1,
                    _ => {}
                }
                return;
            }
            let tags: HashMap<&str, &str> = r.tags().collect();
            let area = tags
                .get("de:amtlicher_gemeindeschluessel")
                .filter(|k| k.len() == 8 && k.bytes().all(|b| b.is_ascii_digit()))
                .map_or(String::new(), |k| (*k).to_owned());
            // The rank says which wins where boundaries overlap: the smallest.
            let rank = match tags.get("admin_level") {
                Some(&"8") => Some(0),
                // A district (Landkreis) has a five-digit key; a kreisfreie Stadt an eight-digit one.
                Some(&"6") if !area.is_empty() => Some(1),
                Some(&"4") if tags.get("name").is_some_and(|n| CITY_STATES.contains(n)) => Some(2),
                Some(&"6") => Some(COUNTY),
                _ => None,
            };
            if tags.get("boundary") == Some(&"administrative")
                && let Some(rank) = rank
                && let Some(name) = tags.get("name")
            {
                let members = r
                    .members()
                    .filter(|m| m.member_type == RelMemberType::Way && m.role().is_ok_and(|r| r != "subarea"))
                    .map(|m| m.member_id)
                    .collect();
                boundaries.push(((*name).to_owned(), area, rank, members));
            }
        }
    })?;
    let mut member_ways: HashMap<i64, Vec<i64>> = boundaries
        .iter()
        .flat_map(|(_, _, _, ids)| ids)
        .chain(relations.iter().flat_map(|(_, ways, _)| ways))
        .map(|id| (*id, Vec::new()))
        .collect();
    ElementReader::from_path(path)?.for_each(|element| {
        if let Element::Way(w) = &element
            && let Some(refs) = member_ways.get_mut(&w.id())
        {
            *refs = w.refs().collect();
        }
    })?;
    refs.shrink_to_fit();
    ways.shrink_to_fit();
    let relation_nodes = relations.iter().flat_map(|(_, _, nodes)| nodes);
    let mut wanted =
        Nodes::new(refs.iter().chain(member_ways.values().flatten()).chain(relation_nodes).copied().collect());
    ElementReader::from_path(path)?.for_each(|element| {
        if let Some((id, lat, lon)) = node(&element) {
            wanted.set(id, lat, lon);
        }
    })?;
    let boundaries: Vec<Boundary> = boundaries
        .into_iter()
        .filter_map(|(name, area, rank, ids)| {
            let members = ids.iter().filter_map(|id| member_ways.get(id)).filter(|r| !r.is_empty()).cloned().collect();
            let rings: Vec<Vec<(f64, f64)>> = rings(members)
                .into_iter()
                .map(|ring| ring.iter().filter_map(|id| wanted.get(*id)).collect())
                .filter(|ring: &Vec<(f64, f64)>| ring.len() > 3)
                .collect();
            let points = rings.iter().flatten();
            let bbox = points.fold((f64::MAX, f64::MAX, f64::MIN, f64::MIN), |(s, w, n, e), (la, lo)| {
                (s.min(*la), w.min(*lo), n.max(*la), e.max(*lo))
            });
            (!rings.is_empty()).then_some(Boundary { name, area, rank, rings, bbox })
        })
        .collect();
    let grid = Grid::new(&boundaries);
    // Former names already given: (former name, street, municipality key) – a street is mapped as many ways.
    let mut former: std::collections::HashSet<(String, String, String)> = std::collections::HashSet::new();
    let mut place = |mut a: Address, lat: f64, lon: f64, emit: &mut dyn FnMut(Record)| {
        // A municipality first, then a kreisfreie Stadt, the city state last.
        let found = grid.near(lat, lon).map(|i| &boundaries[i]).filter(|b| b.contains(lat, lon)).min_by_key(|b| b.rank);
        let area = found.map_or(String::new(), |b| b.area.clone());
        if a.place.is_empty() {
            match found {
                Some(b) if b.rank != COUNTY => a.place = b.name.clone(),
                Some(b) if !a.name.is_empty() => {
                    a.place = b.name.clone();
                    a.housenumber.clear();
                }
                _ => {
                    counts.skipped += 1;
                    return;
                }
            }
        }
        if a.category == FORMER_NAME {
            for r in former_names(&a, &area, lat, lon, &mut former) {
                counts.former += 1;
                emit(r);
            }
            return;
        }
        if !a.name.is_empty() {
            counts.named += 1;
        }
        if !a.housenumber.is_empty() {
            counts.read += 1;
        }
        emit(record(a, area, lat, lon));
    };
    let mut unlocated = 0;
    let mut skipped = 0;
    ElementReader::from_path(path)?.for_each(|element| {
        let (found, lat, lon) = match &element {
            Element::Node(n) => (address(n.tags()), n.lat(), n.lon()),
            Element::DenseNode(n) => (address(n.tags()), n.lat(), n.lon()),
            _ => return,
        };
        match found {
            Some(Ok(a)) => place(a, lat, lon, &mut emit),
            Some(Err(())) => skipped += 1,
            None => {}
        }
    })?;
    // A relation tagged like one of its own ways – a park mapped as a multipolygon whose outer way carries the same
    // name and category – is one named place, not two: the way's address and importance go to the relation.
    let mut named_members: HashMap<i64, usize> = HashMap::new();
    for (r, (a, ways, _)) in relations.iter().enumerate() {
        if !a.name.is_empty() {
            for id in ways {
                named_members.entry(*id).or_insert(r);
            }
        }
    }
    let mut start = 0;
    for (mut a, end, id) in ways {
        let way = &refs[start..end];
        start = end;
        if !a.name.is_empty()
            && let Some(&r) = named_members.get(&id)
            && absorb(&mut relations[r].0, &mut a)
        {
            counts.duplicates += 1;
            continue;
        }
        // A closed way names its first node twice.
        let closed = way.len() > 1 && way.first() == way.last();
        let nodes = if closed { &way[1..] } else { way };
        let points: Vec<(f64, f64)> = nodes.iter().filter_map(|id| wanted.get(*id)).collect();
        if points.is_empty() {
            unlocated += 1;
            continue;
        }
        if closed && !a.name.is_empty() {
            let ring: Vec<(f64, f64)> = way.iter().filter_map(|id| wanted.get(*id)).collect();
            let area = ring_area(&ring).map_or(0.0, |(area, _)| area);
            a.importance = a.importance.saturating_add(area_importance(area));
        }
        let n = points.len() as f64;
        let (lat, lon) = points.iter().fold((0.0, 0.0), |(a, b), (la, lo)| (a + la, b + lo));
        place(a, lat / n, lon / n, &mut emit);
    }
    for (mut a, ways, nodes) in relations {
        let members: Vec<Vec<i64>> =
            ways.iter().filter_map(|id| member_ways.get(id)).filter(|r| !r.is_empty()).cloned().collect();
        let Some(((lat, lon), area)) = relation_point(&members, &nodes, &wanted) else {
            unlocated += 1;
            continue;
        };
        if !a.name.is_empty() {
            a.importance = a.importance.saturating_add(area_importance(area));
        }
        place(a, lat, lon, &mut emit);
    }
    counts.skipped += unlocated + skipped;
    Ok(counts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn former_street_names() {
        let tags = |list: &'static [(&'static str, &'static str)]| list.iter().copied();
        let street: &[_] =
            &[("highway", "residential"), ("name", "Platz der Menschenrechte"), ("old_name", "Trammplatz")];
        let a = address(tags(street)).unwrap().unwrap();
        assert_eq!((a.name.as_str(), a.street.as_str()), ("Trammplatz", "Platz der Menschenrechte"));
        assert_eq!(a.category, FORMER_NAME);
        // A bus stop's former name is no street's, and a street without one is nothing.
        let stop: &[_] = &[("highway", "bus_stop"), ("name", "Markt"), ("old_name", "Altmarkt")];
        assert!(address(tags(stop)).is_none());
        assert!(address(tags(&[("highway", "residential"), ("name", "Weg")])).is_none());
        // Several former names, each once per street and municipality; today's name is no former one.
        let mut seen = std::collections::HashSet::new();
        let several = Address {
            name: "Adolf-Hitler-Platz; Kaiserplatz;Platz der Republik".into(),
            street: "Platz der Republik".into(),
            place: "Musterstadt".into(),
            category: FORMER_NAME.into(),
            ..Address::default()
        };
        let records = former_names(&several, "12345678", 52.0, 13.0, &mut seen);
        let names: Vec<&str> = records.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["Adolf-Hitler-Platz", "Kaiserplatz"]);
        assert!(records.iter().all(|r| r.street == "Platz der Republik" && r.housenumber.is_empty()));
        assert!(former_names(&several, "12345678", 52.001, 13.0, &mut seen).is_empty(), "another way of the street");
        assert_eq!(former_names(&several, "87654321", 50.0, 9.0, &mut seen).len(), 2, "a namesake elsewhere");
    }

    #[test]
    fn named_places_and_their_category() {
        let tags = |list: &'static [(&'static str, &'static str)]| list.iter().copied();
        let tower = address(tags(&[("name", "Fernsehturm"), ("man_made", "tower"), ("tourism", "attraction")]));
        let tower = tower.unwrap().unwrap();
        assert_eq!((tower.name.as_str(), tower.category.as_str()), ("Fernsehturm", "tourism=attraction"));
        let shop = address(tags(&[
            ("name", "Bäckerei Krume"),
            ("shop", "bakery"),
            ("addr:street", "Markt"),
            ("addr:housenumber", "3"),
        ]))
        .unwrap()
        .unwrap();
        assert_eq!((shop.category.as_str(), shop.housenumber.as_str()), ("shop=bakery", "3"));
        // Not a named place: no name, an excluded value, a key only with some values.
        assert!(address(tags(&[("amenity", "cafe")])).is_none());
        assert!(address(tags(&[("name", "Bank"), ("amenity", "bench")])).is_none());
        assert!(address(tags(&[("name", "Leitung"), ("man_made", "pipeline")])).is_none());
        // Nature (0.4): peaks, islands and waterfalls, but no tree, river or town.
        for (key, value, category) in [
            ("natural", "peak", "natural=peak"),
            ("natural", "water", "natural=water"),
            ("place", "island", "place=island"),
            ("waterway", "waterfall", "waterway=waterfall"),
        ] {
            let found = address([("name", "Watzmann"), (key, value)].into_iter()).unwrap().unwrap();
            assert_eq!(found.category, category);
        }
        for (key, value) in [("natural", "tree"), ("waterway", "river"), ("place", "town")] {
            assert!(address([("name", "Linde"), (key, value)].into_iter()).is_none(), "{key}={value}");
        }
        // A number without a street is no address, but the named place stays.
        let named = address(tags(&[("name", "Kiosk"), ("shop", "kiosk"), ("addr:housenumber", "1")]));
        assert!(named.unwrap().unwrap().housenumber.is_empty());
        assert!(address(tags(&[("addr:housenumber", "1")])).unwrap().is_err());
    }

    #[test]
    fn importance_from_tags_and_area() {
        let tags = |list: &'static [(&'static str, &'static str)]| list.iter().copied();
        let station = address(tags(&[
            ("name", "Leipzig Hauptbahnhof"),
            ("railway", "station"),
            ("public_transport", "station"),
            ("wikidata", "Q1"),
            ("wikipedia", "de:Leipzig Hauptbahnhof"),
        ]))
        .unwrap()
        .unwrap();
        assert_eq!((station.category.as_str(), station.importance), ("railway=station", 60));
        let bar = address(tags(&[("name", "Hauptbahnhof"), ("amenity", "bar")])).unwrap().unwrap();
        assert_eq!(bar.importance, 0);
        // An address alone has none, whatever its tags say.
        let house = address(tags(&[("addr:street", "A"), ("addr:housenumber", "1"), ("wikidata", "Q2")]));
        assert_eq!(house.unwrap().unwrap().importance, 0);
        assert_eq!([500.0, 5e3, 5e4, 5e5, 5e6].map(area_importance), [0, 5, 10, 20, 30]);
    }

    #[test]
    fn open_spaces_and_station_categories() {
        let tags = |list: &'static [(&'static str, &'static str)]| list.iter().copied();
        let feld = address(tags(&[("name", "Tempelhofer Feld"), ("landuse", "recreation_ground"), ("wikidata", "Q1")]));
        let feld = feld.unwrap().unwrap();
        assert_eq!((feld.category.as_str(), feld.importance), ("landuse=recreation_ground", 40));
        assert!(address(tags(&[("name", "Acker"), ("landuse", "farmland")])).is_none(), "only recreation grounds");
        let station = |category: &str| {
            let list =
                [("name", "Berlin Hauptbahnhof"), ("railway", "station"), ("railway:station_category", category)];
            address(list.iter().copied()).unwrap().unwrap().importance
        };
        assert_eq!(["1", "2", "3", "4", "x"].map(station), [30, 20, 10, 0, 0]);
    }

    #[test]
    fn a_relation_and_its_own_way_are_one_named_place() {
        let named =
            |name: &str, category: &str| Address { name: name.into(), category: category.into(), ..Address::default() };
        let mut relation = named("Tempelhofer Feld", "landuse=recreation_ground");
        relation.importance = 40;
        let mut way = named("Tempelhofer Feld", "landuse=recreation_ground");
        (way.street, way.housenumber, way.postcode, way.importance) =
            ("Tempelhofer Damm".into(), "1".into(), "12101".into(), 60);
        assert!(absorb(&mut relation, &mut way));
        assert_eq!(
            (relation.street.as_str(), relation.housenumber.as_str(), relation.importance),
            ("Tempelhofer Damm", "1", 60)
        );
        // Another name or another category: two named places.
        assert!(!absorb(&mut relation, &mut named("Tempelhofer Feld Court", "landuse=recreation_ground")));
        assert!(!absorb(&mut relation, &mut named("Tempelhofer Feld", "leisure=park")));
        // The relation's own address stays.
        let mut other = named("Tempelhofer Feld", "landuse=recreation_ground");
        other.street = "Columbiadamm".into();
        assert!(absorb(&mut relation, &mut other));
        assert_eq!(relation.street, "Tempelhofer Damm");
    }

    #[test]
    fn areas_and_centroids() {
        // A square of about 111 m by 111 m at the equator, closed.
        let d = 0.001;
        let square = [(0.0, 0.0), (0.0, d), (d, d), (d, 0.0), (0.0, 0.0)];
        let (area, (lat, lon)) = ring_area(&square).unwrap();
        assert!((area - 111.32 * 110.54).abs() < 1.0, "{area}");
        assert!((lat - d / 2.0).abs() < 1e-9 && (lon - d / 2.0).abs() < 1e-9);
        assert!(ring_area(&square[..2]).is_none(), "no area");
        // A relation of two ways that close to the square, and one of a node alone.
        let mut at = Nodes::new(vec![1, 2, 3, 4, 9]);
        for (id, (la, lo)) in [1, 2, 3, 4].into_iter().zip(square) {
            at.set(id, la, lo);
        }
        at.set(9, 1.0, 2.0);
        let ((lat, lon), area) = relation_point(&[vec![1, 2, 3], vec![3, 4, 1]], &[], &at).unwrap();
        assert!((lat - d / 2.0).abs() < 1e-7 && (lon - d / 2.0).abs() < 1e-7 && area > 12_000.0);
        assert_eq!(relation_point(&[vec![1, 2]], &[9], &at).map(|(_, a)| a), Some(0.0), "open: the mean");
        assert!(relation_point(&[vec![7, 8]], &[], &at).is_none());
    }

    #[test]
    fn rings_join_and_points_fall_inside() {
        let joined = rings(vec![vec![1, 2, 3], vec![5, 4, 3], vec![5, 1]]);
        assert_eq!(joined.len(), 1);
        assert_eq!(joined[0].len(), 6);
        let square = vec![(0.0, 0.0), (0.0, 1.0), (1.0, 1.0), (1.0, 0.0), (0.0, 0.0)];
        let hole = vec![(0.4, 0.4), (0.4, 0.6), (0.6, 0.6), (0.6, 0.4), (0.4, 0.4)];
        let b = Boundary {
            name: "x".into(),
            area: String::new(),
            rank: 0,
            rings: vec![square, hole],
            bbox: (0.0, 0.0, 1.0, 1.0),
        };
        assert!(b.contains(0.2, 0.2));
        assert!(!b.contains(0.5, 0.5), "in the hole");
        assert!(!b.contains(1.5, 0.5));
        let grid = Grid::new(std::slice::from_ref(&b));
        assert_eq!(grid.near(0.2, 0.2).collect::<Vec<_>>(), vec![0]);
        assert_eq!(grid.near(5.0, 5.0).count(), 0);
    }
}
