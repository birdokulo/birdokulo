// SPDX-License-Identifier: AGPL-3.0-or-later
//! Addresses from an OpenStreetMap extract (`.osm.pbf`, e.g. from Geofabrik): nodes and ways with `addr:housenumber`
//! and `addr:street`; a way's coordinate is the mean of its nodes. `addr:city` is the place, `addr:suburb` (else
//! `addr:hamlet`) the district. Where `addr:city` is missing – common in Brandenburg – the place is the municipality
//! (`boundary=administrative`, `admin_level=8`; a city outside any district, *kreisfreie Stadt*, is level 6; in a city
//! state the state, level 4) the address lies in.
//! OPEN: relations as addresses (buildings as multipolygons), `addr:place` without a street, districts from
//! boundaries (level 9/10) where `addr:suburb` is missing.
//!
//! Every address also gets the official key of the municipality it lies in (`de:amtlicher_gemeindeschluessel` of the
//! boundary), so that two places of one name stay two places (spec § 7.2).
//!
//! **Named places** (spec § 5.6): nodes and ways with a `name` and one of the tags in [`CATEGORIES`] – shops, sights,
//! offices, stations … –, with their address where they have one; without `addr:city`, the place is the municipality
//! they lie in, as for addresses. OPEN: relations (large sites mapped as multipolygons).

use std::{collections::HashMap, path::Path};

use birdokulo_core::Record;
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
}

/// The tags that make a named object a named place, in the order that names its category where it has several
/// (`tourism=museum` before `amenity=arts_centre`): every value, except those listed – things that are rarely looked
/// for by name, or only by those who put them there.
pub const CATEGORIES: [(&str, &[&str]); 11] = [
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
];

/// The values of [`CATEGORIES`]' last three keys that count.
const ONLY: [(&str, &[&str]); 3] = [
    ("man_made", &["tower", "lighthouse", "windmill", "watermill", "water_tower", "observatory"]),
    ("railway", &["station", "halt"]),
    ("aeroway", &["aerodrome", "terminal"]),
];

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
}

/// The address and, for a named place, name and category of an object: none if it is neither, an error for a house
/// number without a street on an object without a name.
fn address<'a>(tags: impl Iterator<Item = (&'a str, &'a str)> + Clone) -> Option<Result<Address, ()>> {
    let mut a = Address::default();
    let mut hamlet = String::new();
    for (k, v) in tags.clone() {
        match k {
            "addr:housenumber" => a.housenumber = v.to_owned(),
            "addr:street" => a.street = v.to_owned(),
            "addr:postcode" => a.postcode = v.to_owned(),
            "addr:city" => a.place = v.to_owned(),
            "addr:suburb" => a.district = v.to_owned(),
            "addr:hamlet" => hamlet = v.to_owned(),
            "name" => a.name = v.trim().to_owned(),
            _ => {}
        }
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
    if a.housenumber.is_empty() {
        return None;
    }
    Some(if a.street.is_empty() { Err(()) } else { Ok(a) })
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
    }
}

/// A municipality's boundary: its name and rings (outer and inner; a point inside an odd number of them is inside).
struct Boundary {
    name: String,
    /// The municipality's official key, or empty.
    area: String,
    /// 0 municipality, 1 kreisfreie Stadt, 2 city state.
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
    // Addressed ways: the address and where its nodes end in `refs`.
    let mut ways: Vec<(Address, usize)> = Vec::new();
    let mut refs: Vec<i64> = Vec::new();
    // Boundaries: name, official key and member ways.
    let mut boundaries: Vec<(String, String, u8, Vec<i64>)> = Vec::new();
    ElementReader::from_path(path)?.for_each(|element| match &element {
        Element::Node(_) | Element::DenseNode(_) => {}
        Element::Way(w) => match address(w.tags()) {
            Some(Ok(a)) => {
                refs.extend(w.refs());
                ways.push((a, refs.len()));
            }
            Some(Err(())) => counts.skipped += 1,
            None => {}
        },
        Element::Relation(r) => {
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
    let mut boundary_ways: HashMap<i64, Vec<i64>> =
        boundaries.iter().flat_map(|(_, _, _, ids)| ids.iter().map(|id| (*id, Vec::new()))).collect();
    ElementReader::from_path(path)?.for_each(|element| {
        if let Element::Way(w) = &element
            && let Some(refs) = boundary_ways.get_mut(&w.id())
        {
            *refs = w.refs().collect();
        }
    })?;
    refs.shrink_to_fit();
    ways.shrink_to_fit();
    let mut wanted = Nodes::new(refs.iter().chain(boundary_ways.values().flatten()).copied().collect());
    ElementReader::from_path(path)?.for_each(|element| {
        if let Some((id, lat, lon)) = node(&element) {
            wanted.set(id, lat, lon);
        }
    })?;
    let boundaries: Vec<Boundary> = boundaries
        .into_iter()
        .filter_map(|(name, area, rank, ids)| {
            let members =
                ids.iter().filter_map(|id| boundary_ways.get(id)).filter(|r| !r.is_empty()).cloned().collect();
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
    let mut place = |mut a: Address, lat: f64, lon: f64, emit: &mut dyn FnMut(Record)| {
        // A municipality first, then a kreisfreie Stadt, the city state last.
        let found = grid.near(lat, lon).map(|i| &boundaries[i]).filter(|b| b.contains(lat, lon)).min_by_key(|b| b.rank);
        let area = found.map_or(String::new(), |b| b.area.clone());
        if a.place.is_empty() {
            match found {
                Some(b) => a.place = b.name.clone(),
                None => {
                    counts.skipped += 1;
                    return;
                }
            }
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
    let mut start = 0;
    for (a, end) in ways {
        let way = &refs[start..end];
        start = end;
        // A closed way names its first node twice.
        let nodes = if way.len() > 1 && way.first() == way.last() { &way[1..] } else { way };
        let points: Vec<(f64, f64)> = nodes.iter().filter_map(|id| wanted.get(*id)).collect();
        if points.is_empty() {
            unlocated += 1;
            continue;
        }
        let n = points.len() as f64;
        let (lat, lon) = points.iter().fold((0.0, 0.0), |(a, b), (la, lo)| (a + la, b + lo));
        place(a, lat / n, lon / n, &mut emit);
    }
    counts.skipped += unlocated + skipped;
    Ok(counts)
}

#[cfg(test)]
mod tests {
    use super::*;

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
        // A number without a street is no address, but the named place stays.
        let named = address(tags(&[("name", "Kiosk"), ("shop", "kiosk"), ("addr:housenumber", "1")]));
        assert!(named.unwrap().unwrap().housenumber.is_empty());
        assert!(address(tags(&[("addr:housenumber", "1")])).unwrap().is_err());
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
