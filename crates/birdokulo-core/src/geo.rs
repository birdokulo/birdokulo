// SPDX-License-Identifier: AGPL-3.0-or-later
//! The geo file (`.birdogeo`, spec § 5.8, § 7.4): what lies around any point, beside the index and independent of its
//! layout – the areas a point lies in (postcode, municipality, county, state, country, protected areas), the streets
//! and roads with their crossings and kilometre markers, and, where asked for, the outlines of buildings.
//!
//! A boundary that two areas share is kept once ([`Edge`]): neighbours meet without gaps, and whether a point lies in
//! an area is a count of crossings over its edges, most of them settled by their box. Areas, names and markers are
//! held in memory; streets, crossings and buildings are read from the file cell by cell when needed.

use std::collections::{BTreeMap, HashMap};

use crate::{
    frozen::ReadAt,
    index::Bbox,
    normalize::{distance, key, tolerance},
    reverse::{PER_DEGREE, cell, cell_at, cell_key, metres, ring_cells},
};

/// The first bytes of a geo file; the last is its layout.
pub const MAGIC: &[u8; 8] = b"BIRDG\x00\x00\x01";
/// The layout this version writes and reads.
pub const LAYOUT: u8 = 1;

/// Sections: offset and length in bytes, as u64 each, after the magic.
const SECTIONS: usize = 13;
const META: usize = 0;
const STRINGS: usize = 1;
const NAMES: usize = 2;
const AREAS: usize = 3;
const AREA_EDGES: usize = 4;
const EDGES: usize = 5;
const POINTS: usize = 6;
const MARKERS: usize = 7;
const CROSSINGS: usize = 8;
const ROAD_CELLS: usize = 9;
const ROADS: usize = 10;
const BUILDING_CELLS: usize = 11;
const BUILDINGS: usize = 12;

const HEADER: usize = 8 + SECTIONS * 16;
/// Cells of the areas' grid per degree.
const AREA_CELLS: f64 = 10.0;

/// Why a geo file could not be opened.
#[derive(Debug, thiserror::Error)]
pub enum GeoError {
    /// Not a geo file.
    #[error("not a geo file of birdokulo")]
    NotOne,
    /// A geo file of another layout.
    #[error("a geo file of layout {0}, this version reads layout {LAYOUT}: build it again (birdokulo geo)")]
    Version(u8),
    /// Damaged.
    #[error("the geo file is damaged: {0}")]
    Damaged(&'static str),
    /// Reading failed.
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// What an area is, from the largest to the smallest; protected areas last.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum AreaKind {
    /// A country (`admin_level=2`).
    Country,
    /// A state (*Bundesland*, 4).
    State,
    /// An administrative region (*Regierungsbezirk*, 5).
    Region,
    /// A county (*Landkreis*) or a city that is one (*kreisfreie Stadt*, 6).
    County,
    /// A municipality (8).
    Municipality,
    /// A borough, a locality (9 to 11).
    District,
    /// A postcode's area.
    Postcode,
    /// A national park.
    NationalPark,
    /// Any other protected area: a nature reserve, a landscape reserve …
    Protected,
}

impl AreaKind {
    const ALL: [AreaKind; 9] = [
        AreaKind::Country,
        AreaKind::State,
        AreaKind::Region,
        AreaKind::County,
        AreaKind::Municipality,
        AreaKind::District,
        AreaKind::Postcode,
        AreaKind::NationalPark,
        AreaKind::Protected,
    ];

    /// Its name in answers: `county`, `national_park` …
    pub fn name(self) -> &'static str {
        match self {
            AreaKind::Country => "country",
            AreaKind::State => "state",
            AreaKind::Region => "region",
            AreaKind::County => "county",
            AreaKind::Municipality => "municipality",
            AreaKind::District => "district",
            AreaKind::Postcode => "postcode",
            AreaKind::NationalPark => "national_park",
            AreaKind::Protected => "protected_area",
        }
    }
}

/// Units of 1e-7 degrees, as OpenStreetMap stores coordinates: latitude, longitude.
pub type Fixed = (i32, i32);

/// A coordinate in degrees as [`Fixed`].
pub fn fixed(lat: f64, lon: f64) -> Fixed {
    ((lat * 1e7).round() as i32, (lon * 1e7).round() as i32)
}

fn degrees(p: Fixed) -> (f64, f64) {
    (f64::from(p.0) / 1e7, f64::from(p.1) / 1e7)
}

/// A box: south, west, north, east.
type Box4 = [i32; 4];

fn box_of(points: &[Fixed]) -> Box4 {
    points.iter().fold([i32::MAX, i32::MAX, i32::MIN, i32::MIN], |b, p| {
        [b[0].min(p.0), b[1].min(p.1), b[2].max(p.0), b[3].max(p.1)]
    })
}

fn join_boxes(a: Box4, b: Box4) -> Box4 {
    [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
}

fn in_box(b: &Box4, p: Fixed) -> bool {
    (b[0]..=b[2]).contains(&p.0) && (b[1]..=b[3]).contains(&p.1)
}

/// An area as it is found.
#[derive(Debug, Clone, PartialEq)]
pub struct Area {
    /// What it is.
    pub kind: AreaKind,
    /// OpenStreetMap's `admin_level`; 0 where it has none.
    pub level: u8,
    /// Its name; a postcode's digits.
    pub name: String,
    /// Its official key (*Amtlicher Gemeindeschlüssel*: 8 digits of a municipality, 5 of a county), an ISO 3166 code
    /// for a state or country; for a protected area what it is called by law ("Naturschutzgebiet"). May be empty.
    pub key: String,
    /// A point inside it, near its middle.
    pub at: Fixed,
    /// Square kilometres.
    pub size: f32,
    edges: (u32, u32),
    bbox: Box4,
}

impl Area {
    /// Its box in degrees.
    pub fn bbox(&self) -> Bbox {
        let [s, w, n, e] = self.bbox.map(|v| f64::from(v) / 1e7);
        Bbox { west: w, south: s, east: e, north: n }
    }

    /// The point inside it, in degrees.
    pub fn centre(&self) -> (f64, f64) {
        degrees(self.at)
    }
}

/// A line that bounds one or more areas.
#[derive(Debug, Clone, Copy)]
struct Edge {
    first: u32,
    count: u32,
    bbox: Box4,
}

/// Whether a ray from the point to the east crosses the line an odd number of times.
fn crosses(points: &[Fixed], bbox: &Box4, at: Fixed) -> bool {
    let (lat, lon) = at;
    if bbox[0] > lat || bbox[2] <= lat || bbox[3] < lon {
        return false;
    }
    let above = |p: &Fixed| p.0 > lat;
    if bbox[1] > lon {
        // All of it to the east: only the side its ends lie on counts.
        return matches!((points.first(), points.last()), (Some(a), Some(b)) if above(a) != above(b));
    }
    let mut odd = false;
    for w in points.windows(2) {
        let (a, b) = (w[0], w[1]);
        if above(&a) != above(&b) {
            let (ya, xa, yb, xb) = (f64::from(a.0), f64::from(a.1), f64::from(b.0), f64::from(b.1));
            if f64::from(lon) < (xb - xa) * (f64::from(lat) - ya) / (yb - ya) + xa {
                odd = !odd;
            }
        }
    }
    odd
}

/// What kind of street or road a line is, as its place in this list.
pub const CLASSES: [&str; 23] = [
    "motorway",
    "motorway_link",
    "trunk",
    "trunk_link",
    "primary",
    "primary_link",
    "secondary",
    "secondary_link",
    "tertiary",
    "tertiary_link",
    "unclassified",
    "residential",
    "living_street",
    "pedestrian",
    "service",
    "road",
    "busway",
    "track",
    "cycleway",
    "footway",
    "path",
    "bridleway",
    "steps",
];

/// The nearest street or road to a point.
#[derive(Debug, Clone, PartialEq)]
pub struct Road {
    /// Its name; may be empty where it has a number only.
    pub name: String,
    /// Its number (`A 9`, `B 96`); may be empty.
    pub number: String,
    /// OpenStreetMap's `highway`: `motorway`, `residential`, `track` …
    pub class: &'static str,
    /// Metres from the point to its line.
    pub distance: f64,
    /// The nearest point on it, in degrees.
    pub at: (f64, f64),
    /// The kilometre of a motorway, estimated between its markers.
    pub kilometre: Option<f64>,
}

/// A crossing of two streets.
#[derive(Debug, Clone, PartialEq)]
pub struct Crossing {
    /// The two names as OpenStreetMap writes them, in the order asked for.
    pub names: (String, String),
    /// Where, in degrees.
    pub at: (f64, f64),
}

/// A place on a motorway by its kilometre.
#[derive(Debug, Clone, PartialEq)]
pub struct Kilometre {
    /// The road's number, `A 9`.
    pub number: String,
    /// The kilometre.
    pub kilometre: f64,
    /// Where, in degrees.
    pub at: (f64, f64),
    /// Whether a marker stands there; else it lies between two.
    pub exact: bool,
}

/// What follows a road's number in the name its estimated kilometres are kept under: beside the markers and not among
/// them, so that 0.4.0, which knows only markers, reads the file and passes them over (layout 1 unchanged).
const ESTIMATED: &str = " estimated";

#[derive(Debug, Clone, Copy)]
struct Marker {
    name: u32,
    kilometre: f32,
    at: Fixed,
}

#[derive(Debug, Clone, Copy)]
struct CellAt {
    cell: u64,
    from: u64,
    len: u32,
}

/// An open geo file.
pub struct Geo {
    file: Box<dyn ReadAt + Send + Sync>,
    meta: BTreeMap<String, String>,
    strings: String,
    /// Names of streets and numbers of roads, by key: the name and its key as offset and length in `strings`.
    names: Vec<[u32; 4]>,
    areas: Vec<Area>,
    area_edges: Vec<u32>,
    edges: Vec<Edge>,
    points: Vec<Fixed>,
    markers: Vec<Marker>,
    /// Cells of a tenth of a degree → the areas whose box touches them.
    grid: HashMap<(i32, i32), Vec<u32>>,
    /// The key of an area's name → areas; for a name with a word for its kind ("Landkreis Leer") also the rest.
    by_name: BTreeMap<String, Vec<u32>>,
    counties: HashMap<String, u32>,
    crossings: (u64, u64),
    roads: (Vec<CellAt>, u64),
    buildings: (Vec<CellAt>, u64),
}

impl std::fmt::Debug for Geo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Geo").field("areas", &self.areas.len()).field("meta", &self.meta).finish_non_exhaustive()
    }
}

/// What a geo file holds, in numbers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Size {
    /// Areas.
    pub areas: usize,
    /// Names of streets and numbers of roads.
    pub streets: usize,
    /// Crossings of two streets.
    pub crossings: usize,
    /// Kilometre markers of motorways.
    pub markers: usize,
    /// Whether it holds the outlines of buildings.
    pub buildings: bool,
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}
fn i32_at(b: &[u8], at: usize) -> i32 {
    u32_at(b, at) as i32
}
fn u64_at(b: &[u8], at: usize) -> u64 {
    u64::from(u32_at(b, at)) | (u64::from(u32_at(b, at + 4)) << 32)
}
fn box_at(b: &[u8], at: usize) -> Box4 {
    [i32_at(b, at), i32_at(b, at + 4), i32_at(b, at + 8), i32_at(b, at + 12)]
}

const NAME: usize = 16;
const AREA: usize = 4 + 16 + 8 + 4 + 8 + 16;
const EDGE: usize = 8 + 16;
const MARKER: usize = 16;
const CROSSING: usize = 16;
const CELL: usize = 20;

/// Words that say what an area is, in front of or behind its name: "Landkreis Leer" is found by "Leer" too.
const KIND_WORDS: [&str; 10] = [
    "landkreis",
    "kreis",
    "region",
    "regierungsbezirk",
    "freistaat",
    "nationalpark",
    "naturpark",
    "naturschutzgebiet",
    "landschaftsschutzgebiet",
    "biosphaerenreservat",
];

/// A name's key without the word for its kind, if it has one and something is left.
fn without_kind(name: &str) -> Option<String> {
    let k = key(name);
    KIND_WORDS
        .iter()
        .filter_map(|w| k.strip_prefix(w).or_else(|| k.strip_suffix(w)))
        .find(|rest| rest.len() >= 3)
        .map(str::to_owned)
}

impl Geo {
    /// Opens a geo file of `len` bytes: areas, names and markers are read into memory and checked; streets, crossings
    /// and buildings stay in the file.
    pub fn open(file: Box<dyn ReadAt + Send + Sync>, len: u64) -> Result<Self, GeoError> {
        if len < HEADER as u64 {
            return Err(GeoError::NotOne);
        }
        let mut head = vec![0u8; HEADER];
        file.read_exact_at(&mut head, 0)?;
        if head[..7] != MAGIC[..7] {
            return Err(GeoError::NotOne);
        }
        if head[7] != LAYOUT {
            return Err(GeoError::Version(head[7]));
        }
        let sections: Vec<(u64, u64)> =
            (0..SECTIONS).map(|i| (u64_at(&head, 8 + i * 16), u64_at(&head, 16 + i * 16))).collect();
        if sections.iter().any(|(at, n)| at.checked_add(*n).is_none_or(|end| end > len)) {
            return Err(GeoError::Damaged("a section lies outside the file"));
        }
        let read = |i: usize, item: usize| -> Result<Vec<u8>, GeoError> {
            let (at, n) = sections[i];
            if !(n as usize).is_multiple_of(item) {
                return Err(GeoError::Damaged("a section is cut off"));
            }
            let mut bytes = vec![0u8; n as usize];
            file.read_exact_at(&mut bytes, at)?;
            Ok(bytes)
        };
        let text = |i| String::from_utf8(read(i, 1)?).map_err(|_| GeoError::Damaged("text that is no UTF-8"));
        let meta = text(META)?
            .lines()
            .filter_map(|l| l.split_once('='))
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect::<BTreeMap<_, _>>();
        let strings = text(STRINGS)?;
        let slice = |at: u32, n: u32| {
            strings.get(at as usize..at as usize + n as usize).ok_or(GeoError::Damaged("a name outside the text"))
        };
        let names: Vec<[u32; 4]> = read(NAMES, NAME)?
            .as_chunks::<NAME>()
            .0
            .iter()
            .map(|b| [u32_at(b, 0), u32_at(b, 4), u32_at(b, 8), u32_at(b, 12)])
            .collect();
        for n in &names {
            slice(n[0], n[1])?;
            slice(n[2], n[3])?;
        }
        let points: Vec<Fixed> =
            read(POINTS, 8)?.as_chunks::<8>().0.iter().map(|b| (i32_at(b, 0), i32_at(b, 4))).collect();
        let edges: Vec<Edge> = read(EDGES, EDGE)?
            .as_chunks::<EDGE>()
            .0
            .iter()
            .map(|b| Edge { first: u32_at(b, 0), count: u32_at(b, 4), bbox: box_at(b, 8) })
            .collect();
        if edges.iter().any(|e| u64::from(e.first) + u64::from(e.count) > points.len() as u64) {
            return Err(GeoError::Damaged("an edge outside the points"));
        }
        let area_edges: Vec<u32> = read(AREA_EDGES, 4)?.as_chunks::<4>().0.iter().map(|b| u32_at(b, 0)).collect();
        if area_edges.iter().any(|e| *e as usize >= edges.len()) {
            return Err(GeoError::Damaged("an area with an unknown edge"));
        }
        let mut areas = Vec::new();
        for b in read(AREAS, AREA)?.as_chunks::<AREA>().0 {
            let kind = *AreaKind::ALL.get(usize::from(b[0])).ok_or(GeoError::Damaged("an unknown kind of area"))?;
            let first = u32_at(b, 20);
            let count = u32_at(b, 24);
            if u64::from(first) + u64::from(count) > area_edges.len() as u64 {
                return Err(GeoError::Damaged("an area outside the edges"));
            }
            areas.push(Area {
                kind,
                level: b[1],
                name: slice(u32_at(b, 4), u32_at(b, 8))?.to_owned(),
                key: slice(u32_at(b, 12), u32_at(b, 16))?.to_owned(),
                edges: (first, count),
                size: f32::from_bits(u32_at(b, 28)),
                at: (i32_at(b, 32), i32_at(b, 36)),
                bbox: box_at(b, 40),
            });
        }
        let markers: Vec<Marker> = read(MARKERS, MARKER)?
            .as_chunks::<MARKER>()
            .0
            .iter()
            .map(|b| Marker {
                name: u32_at(b, 0),
                kilometre: f32::from_bits(u32_at(b, 4)),
                at: (i32_at(b, 8), i32_at(b, 12)),
            })
            .collect();
        if markers.iter().any(|m| m.name as usize >= names.len()) {
            return Err(GeoError::Damaged("a marker of an unknown road"));
        }
        let cells = |i: usize, data: usize| -> Result<(Vec<CellAt>, u64), GeoError> {
            let cells: Vec<CellAt> = read(i, CELL)?
                .as_chunks::<CELL>()
                .0
                .iter()
                .map(|b| CellAt { cell: u64_at(b, 0), from: u64_at(b, 8), len: u32_at(b, 16) })
                .collect();
            let (at, n) = sections[data];
            if cells.iter().any(|c| c.from.checked_add(u64::from(c.len)).is_none_or(|end| end > n)) {
                return Err(GeoError::Damaged("a cell outside its section"));
            }
            Ok((cells, at))
        };
        let roads = cells(ROAD_CELLS, ROADS)?;
        let buildings = cells(BUILDING_CELLS, BUILDINGS)?;
        let mut grid: HashMap<(i32, i32), Vec<u32>> = HashMap::new();
        let mut by_name: BTreeMap<String, Vec<u32>> = BTreeMap::new();
        let mut counties = HashMap::new();
        for (i, a) in areas.iter().enumerate() {
            let b = a.bbox();
            let c = |v: f64| (v * AREA_CELLS).floor() as i32;
            for y in c(b.south)..=c(b.north) {
                for x in c(b.west)..=c(b.east) {
                    grid.entry((y, x)).or_default().push(i as u32);
                }
            }
            if a.kind == AreaKind::County && a.key.len() >= 5 {
                counties.insert(a.key[..5].to_owned(), i as u32);
            }
            let k = key(&a.name);
            if !k.is_empty() {
                by_name.entry(k).or_default().push(i as u32);
            }
            if let Some(rest) = without_kind(&a.name) {
                by_name.entry(rest).or_default().push(i as u32);
            }
        }
        let crossings = (sections[CROSSINGS].0, sections[CROSSINGS].1 / CROSSING as u64);
        Ok(Geo {
            file,
            meta,
            strings,
            names,
            areas,
            area_edges,
            edges,
            points,
            markers,
            grid,
            by_name,
            counties,
            crossings,
            roads,
            buildings,
        })
    }

    /// What the file says about itself: `date` of its data, `source`.
    pub fn meta(&self) -> &BTreeMap<String, String> {
        &self.meta
    }

    /// What it holds.
    pub fn size(&self) -> Size {
        Size {
            areas: self.areas.len(),
            streets: self.names.len(),
            crossings: self.crossings.1 as usize,
            markers: self.markers.iter().filter(|m| !self.name(m.name).ends_with(ESTIMATED)).count(),
            buildings: !self.buildings.0.is_empty(),
        }
    }

    fn contains(&self, area: &Area, at: Fixed) -> bool {
        if !in_box(&area.bbox, at) {
            return false;
        }
        let (first, count) = (area.edges.0 as usize, area.edges.1 as usize);
        self.area_edges[first..first + count].iter().fold(false, |odd, id| {
            let e = &self.edges[*id as usize];
            odd != crosses(&self.points[e.first as usize..(e.first + e.count) as usize], &e.bbox, at)
        })
    }

    /// The areas a point lies in, the larger kinds first, of one kind the smallest first.
    pub fn areas_at(&self, lat: f64, lon: f64) -> Vec<&Area> {
        let cell = ((lat * AREA_CELLS).floor() as i32, (lon * AREA_CELLS).floor() as i32);
        let at = fixed(lat, lon);
        let ids = self.grid.get(&cell).map_or(&[][..], Vec::as_slice);
        let mut found: Vec<&Area> =
            ids.iter().map(|i| &self.areas[*i as usize]).filter(|a| self.contains(a, at)).collect();
        found.sort_by(|a, b| a.kind.cmp(&b.kind).then(a.size.total_cmp(&b.size)));
        found
    }

    /// A county by the first five digits of a municipality key.
    pub fn county(&self, municipality_key: &str) -> Option<&Area> {
        self.counties.get(municipality_key.get(..5)?).map(|i| &self.areas[*i as usize])
    }

    /// The areas of a name, with the typing errors in it and whether the whole name was asked for (not only without
    /// the word for its kind). Without an exact one: with `complete`, those whose name starts so; with `typos`, those
    /// closest within the tolerance.
    pub fn areas_named(&self, name: &str, complete: bool, typos: bool) -> Vec<(&Area, usize, bool)> {
        let wanted = key(name);
        if wanted.chars().count() < 3 {
            return Vec::new();
        }
        let give = |ids: &[u32], errors: usize, whole: bool| -> Vec<(&Area, usize, bool)> {
            ids.iter()
                .map(|i| &self.areas[*i as usize])
                .map(|a| (a, errors, whole && (errors > 0 || key(&a.name) == wanted)))
                .collect()
        };
        if let Some(ids) = self.by_name.get(&wanted) {
            return give(ids, 0, true);
        }
        // "Landkreis Uckermark" where the area is called "Uckermark" – only areas of a kind the word can mean.
        if let Some(ids) = without_kind(name).and_then(|rest| self.by_name.get(&rest)) {
            let county = wanted.contains("kreis") || wanted.starts_with("region");
            let mut found = give(ids, 0, true);
            found.retain(|(a, ..)| if county { a.kind == AreaKind::County } else { a.kind >= AreaKind::NationalPark });
            if !found.is_empty() {
                return found.into_iter().map(|(a, e, _)| (a, e, true)).collect();
            }
        }
        if complete && wanted.chars().count() >= 4 {
            let starts: Vec<u32> = self
                .by_name
                .range(wanted.clone()..)
                .take_while(|(k, _)| k.starts_with(&wanted))
                .take(20)
                .flat_map(|(_, ids)| ids.iter().copied())
                .collect();
            if !starts.is_empty() {
                return give(&starts, 1, false);
            }
        }
        // A postcode is what it is: no neighbour for a wrong digit.
        if !typos || wanted.bytes().all(|b| b.is_ascii_digit()) || wanted.chars().count() < 6 {
            return Vec::new();
        }
        let mut best: (usize, Vec<u32>) = (tolerance(&wanted) + 1, Vec::new());
        for (k, ids) in &self.by_name {
            match distance(&wanted, k, tolerance(&wanted)) {
                Some(d) if d < best.0 => best = (d, ids.clone()),
                Some(d) if d == best.0 => best.1.extend(ids),
                _ => {}
            }
        }
        give(&best.1, best.0, true)
    }

    fn name(&self, id: u32) -> &str {
        self.names.get(id as usize).map_or("", |n| &self.strings[n[0] as usize..(n[0] + n[1]) as usize])
    }

    fn name_key(&self, id: usize) -> &str {
        let n = self.names[id];
        &self.strings[n[2] as usize..(n[2] + n[3]) as usize]
    }

    /// The names with a key: neighbours in the list, which is sorted by key.
    fn names_of(&self, wanted: &str) -> std::ops::Range<u32> {
        let (mut lo, mut hi) = (0, self.names.len());
        while lo < hi {
            let mid = (lo + hi) / 2;
            if self.name_key(mid) < wanted { lo = mid + 1 } else { hi = mid }
        }
        let mut end = lo;
        while end < self.names.len() && self.name_key(end) == wanted {
            end += 1;
        }
        lo as u32..end as u32
    }

    fn cell_bytes(&self, of: &(Vec<CellAt>, u64), cell: u64) -> Vec<u8> {
        let Ok(i) = of.0.binary_search_by_key(&cell, |c| c.cell) else { return Vec::new() };
        let c = of.0[i];
        let mut bytes = vec![0u8; c.len as usize];
        // A file that cannot be read any more gives nothing rather than a crash, as the index does.
        match self.file.read_exact_at(&mut bytes, of.1 + c.from) {
            Ok(()) => bytes,
            Err(_) => Vec::new(),
        }
    }

    /// The street or road nearest to a point within `radius` metres; with `number`, only the road of that number.
    pub fn road(&self, lat: f64, lon: f64, radius: f64, number: Option<&str>) -> Option<Road> {
        let (row, column) = cell_at(lat, lon);
        let side = 111_320.0 / PER_DEGREE * lat.to_radians().cos().clamp(0.01, 1.0);
        let mut best: Option<Nearest> = None;
        for ring in 0i64.. {
            let reach = (ring - 1).max(0) as f64 * side;
            if (ring > 0 && reach > radius) || best.is_some_and(|b| ring > 0 && b.0 <= reach) {
                break;
            }
            for (r, c) in ring_cells(row, column, ring) {
                let cell = cell_key(r, c);
                let bytes = self.cell_bytes(&self.roads, cell);
                let mut read = Reader::new(&bytes, cell);
                while let Some((name, no, class)) = read.road() {
                    let Some(points) = read.line() else { break };
                    if number.is_some_and(|n| no == 0 || self.name(no - 1) != n) {
                        continue;
                    }
                    let (d, at) = nearest_on(&points, lat, lon);
                    if d <= radius && best.is_none_or(|b| d < b.0) {
                        best = Some((d, at, name, no, class));
                    }
                }
            }
        }
        let (d, at, name, no, class) = best?;
        let text = |id: u32| if id == 0 { String::new() } else { self.name(id - 1).to_owned() };
        let number = text(no);
        let class = CLASSES.get(usize::from(class)).copied().unwrap_or("road");
        let kilometre = (class == "motorway").then(|| self.kilometre_at(&number, at)).flatten();
        Some(Road { name: text(name), number, class, distance: (d * 10.0).round() / 10.0, at, kilometre })
    }

    /// The markers of a road, and those with the kilometres estimated between them; both by kilometre.
    fn markers_of(&self, number: &str) -> (Vec<Marker>, Vec<Marker>) {
        let ids = self.names_of(&key(number));
        let estimated = self.names_of(&key(&format!("{number}{ESTIMATED}")));
        let mut all: Vec<Marker> =
            self.markers.iter().filter(|m| ids.contains(&m.name) || estimated.contains(&m.name)).copied().collect();
        all.sort_by(|a, b| a.kilometre.total_cmp(&b.kilometre));
        (all.iter().filter(|m| ids.contains(&m.name)).copied().collect(), all)
    }

    /// The kilometre at a point of a motorway: between the nearest marker and the next one beyond the point.
    fn kilometre_at(&self, number: &str, at: (f64, f64)) -> Option<f64> {
        let mut near: Vec<(f64, Marker)> = self
            .markers_of(number)
            .1
            .into_iter()
            .map(|m| (metres(at, degrees(m.at)), m))
            .filter(|(d, _)| *d <= 3000.0)
            .collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (d0, m0) = *near.first()?;
        let round = |km: f64| (km * 10.0).round() / 10.0;
        if d0 < 60.0 {
            return Some(round(f64::from(m0.kilometre)));
        }
        for (d1, m1) in &near[1..] {
            let (between, km) = (metres(degrees(m0.at), degrees(m1.at)), f64::from(m1.kilometre - m0.kilometre));
            // The point lies between two markers whose distance is what their kilometres say.
            if km.abs() >= 0.1 && plausible(between, km) && d0 <= between && *d1 <= between {
                return Some(round(f64::from(m0.kilometre) + km * d0 / (d0 + d1)));
            }
        }
        None
    }

    /// Where a kilometre of a motorway lies: at its marker, or between two; more than one place where the road counts
    /// more than once.
    pub fn kilometre(&self, number: &str, kilometre: f64) -> Vec<Kilometre> {
        let (standing, markers) = self.markers_of(number);
        let Some(first) = standing.first() else { return Vec::new() };
        let number = self.name(first.name).to_owned();
        let mut found: Vec<Kilometre> = Vec::new();
        let mut add = |at: (f64, f64), exact: bool| {
            if !found.iter().any(|k| metres(k.at, at) < 2000.0) {
                found.push(Kilometre { number: number.clone(), kilometre, at, exact });
            }
        };
        for (of, exact) in [(&standing, true), (&markers, false)] {
            for m in of.iter().filter(|m| (f64::from(m.kilometre) - kilometre).abs() < 0.05) {
                add(degrees(m.at), exact);
            }
        }
        // Between a marker below and the closest above it that belongs to the same count.
        let below = markers.iter().rev().filter(|m| (kilometre - 5.0..kilometre).contains(&f64::from(m.kilometre)));
        for a in below {
            let next = markers
                .iter()
                .filter(|m| (kilometre..=kilometre + 5.0).contains(&f64::from(m.kilometre)))
                .find(|b| plausible(metres(degrees(a.at), degrees(b.at)), f64::from(b.kilometre - a.kilometre)));
            let Some(b) = next else { continue };
            let t = (kilometre - f64::from(a.kilometre)) / f64::from(b.kilometre - a.kilometre).max(1e-6);
            let (p, q) = (degrees(a.at), degrees(b.at));
            let at = (p.0 + (q.0 - p.0) * t, p.1 + (q.1 - p.1) * t);
            // On the road, not on the straight line between the markers.
            let at = self.road(at.0, at.1, 1500.0, Some(&number)).map_or(at, |r| r.at);
            add(at, false);
        }
        found
    }

    /// The crossings of two streets, by their names in any spelling the normalisation knows.
    pub fn crossings(&self, a: &str, b: &str) -> Vec<Crossing> {
        let mut found = Vec::new();
        for x in self.names_of(&key(a)) {
            for y in self.names_of(&key(b)) {
                let pair = (x.min(y), x.max(y));
                let mut i = self.first_crossing(pair);
                while let Some((p, at)) = self.crossing(i).filter(|(p, _)| *p == pair) {
                    debug_assert_eq!(p, pair);
                    found.push(Crossing { names: (self.name(x).to_owned(), self.name(y).to_owned()), at: degrees(at) });
                    i += 1;
                }
            }
        }
        found
    }

    fn crossing(&self, i: u64) -> Option<((u32, u32), Fixed)> {
        if i >= self.crossings.1 {
            return None;
        }
        let mut b = [0u8; CROSSING];
        self.file.read_exact_at(&mut b, self.crossings.0 + i * CROSSING as u64).ok()?;
        Some(((u32_at(&b, 0), u32_at(&b, 4)), (i32_at(&b, 8), i32_at(&b, 12))))
    }

    fn first_crossing(&self, pair: (u32, u32)) -> u64 {
        let (mut lo, mut hi) = (0, self.crossings.1);
        while lo < hi {
            let mid = (lo + hi) / 2;
            if self.crossing(mid).is_some_and(|(p, _)| p < pair) { lo = mid + 1 } else { hi = mid }
        }
        lo
    }

    /// The outline of the building a point lies in; the smallest where several do.
    pub fn building(&self, lat: f64, lon: f64) -> Option<Outline> {
        let cell = cell(lat, lon);
        let bytes = self.cell_bytes(&self.buildings, cell);
        let mut read = Reader::new(&bytes, cell);
        let mut best: Option<(i64, Vec<Fixed>)> = None;
        while let Some(points) = read.line() {
            let bbox = box_of(&points);
            let at = fixed(lat, lon);
            if in_box(&bbox, at) && crosses(&points, &bbox, at) {
                let size = i64::from(bbox[2] - bbox[0]) * i64::from(bbox[3] - bbox[1]);
                if best.as_ref().is_none_or(|(s, _)| size < *s) {
                    best = Some((size, points));
                }
            }
        }
        best.map(|(_, points)| Outline(points))
    }
}

/// Whether two markers are as far apart as their kilometres say: a road bends, but not to half its length.
fn plausible(between: f64, kilometres: f64) -> bool {
    let along = kilometres.abs() * 1000.0;
    between <= along * 1.05 + 150.0 && between >= along * 0.6 - 150.0
}

/// The outline of a building: a closed ring.
#[derive(Debug, Clone, PartialEq)]
pub struct Outline(Vec<Fixed>);

/// How far outside its outline an address point may lie and still belong to the building: entrances are mapped on the
/// wall.
const AT_WALL: f64 = 1.5;

impl Outline {
    /// Whether a point lies in the building or on its wall.
    pub fn holds(&self, lat: f64, lon: f64) -> bool {
        crosses(&self.0, &box_of(&self.0), fixed(lat, lon)) || nearest_on(&self.0, lat, lon).0 <= AT_WALL
    }

    /// The largest distance from a point to a corner, in metres.
    pub fn reach(&self, lat: f64, lon: f64) -> f64 {
        self.0.iter().map(|p| metres((lat, lon), degrees(*p))).fold(0.0, f64::max)
    }
}

/// The nearest point on a line, and how far it is, in metres: on a plane around the point.
fn nearest_on(points: &[Fixed], lat: f64, lon: f64) -> (f64, (f64, f64)) {
    let (my, mx) = (111_195.0, 111_195.0 * lat.to_radians().cos());
    let xy = |p: Fixed| {
        let (la, lo) = degrees(p);
        ((lo - lon) * mx, (la - lat) * my)
    };
    let mut best = (f64::MAX, (0.0, 0.0));
    for w in points.windows(2) {
        let (a, b) = (xy(w[0]), xy(w[1]));
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let l2 = dx * dx + dy * dy;
        let t = if l2 > 0.0 { (-(a.0 * dx + a.1 * dy) / l2).clamp(0.0, 1.0) } else { 0.0 };
        let p = (a.0 + t * dx, a.1 + t * dy);
        let d = (p.0 * p.0 + p.1 * p.1).sqrt();
        if d < best.0 {
            best = (d, p);
        }
    }
    (best.0, (lat + best.1.1 / my, lon + best.1.0 / mx))
}

/// Lines in a cell are written in units of 1e-6 degrees (0.1 m), the first point from the cell's corner, the others
/// from the one before.
const UNIT: i32 = 10;

fn corner(cell: u64) -> (i64, i64) {
    let unit = |v: u64, offset: f64| ((v as f64 - offset * PER_DEGREE) / PER_DEGREE * 1e6).round() as i64;
    (unit(cell >> 32, 90.0), unit(cell & 0xffff_ffff, 180.0))
}

fn put(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push(v as u8 | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

fn put_line(out: &mut Vec<u8>, cell: u64, points: &[Fixed]) {
    put(out, points.len() as u64);
    let mut last = corner(cell);
    for p in points {
        let round = |v: i32| (f64::from(v) / f64::from(UNIT)).round() as i64;
        let at = (round(p.0), round(p.1));
        for d in [at.0 - last.0, at.1 - last.1] {
            put(out, ((d << 1) ^ (d >> 63)) as u64);
        }
        last = at;
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
    cell: u64,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8], cell: u64) -> Self {
        Reader { bytes, at: 0, cell }
    }

    fn number(&mut self) -> Option<u64> {
        let (mut v, mut shift) = (0u64, 0);
        loop {
            let b = *self.bytes.get(self.at)?;
            self.at += 1;
            v |= u64::from(b & 0x7f) << shift;
            if b & 0x80 == 0 {
                return Some(v);
            }
            shift += 7;
            if shift > 63 {
                return None;
            }
        }
    }

    fn road(&mut self) -> Option<(u32, u32, u8)> {
        let (name, number, class) = (self.number()?, self.number()?, self.number()?);
        Some((name as u32, number as u32, class as u8))
    }

    fn line(&mut self) -> Option<Vec<Fixed>> {
        let n = self.number()? as usize;
        let mut last = corner(self.cell);
        let mut points = Vec::with_capacity(n.min(4096));
        for _ in 0..n {
            let mut d = [0i64; 2];
            for v in &mut d {
                let z = self.number()?;
                *v = (z >> 1) as i64 ^ -((z & 1) as i64);
            }
            last = (last.0.checked_add(d[0])?, last.1.checked_add(d[1])?);
            points.push((i32::try_from(last.0 * i64::from(UNIT)).ok()?, i32::try_from(last.1 * i64::from(UNIT)).ok()?));
        }
        Some(points)
    }
}

/// The cosine of a latitude in degrees, for what decides the bytes of the file: `f64::cos` is the platform's, and its
/// last digit differs between macOS and Linux – enough to move a rounded centroid. Sums and products round the same
/// everywhere, so the same data gives the same file.
pub fn cos_of(lat: f64) -> f64 {
    let x = lat * (std::f64::consts::PI / 180.0);
    // Its Taylor series to x^24, from the last term inwards; the rest is below 1e-20 up to the poles.
    (1..=12).rev().fold(1.0, |sum, k| 1.0 - x * x / f64::from((2 * k - 1) * (2 * k)) * sum)
}

/// Leaves out the points of a line that lie within `tolerance` metres of the line without them (Douglas–Peucker);
/// its ends stay, so that lines that meet still meet.
pub fn simplify(points: &[Fixed], tolerance: f64) -> Vec<Fixed> {
    if points.len() < 3 {
        return points.to_vec();
    }
    let mx = cos_of(degrees(points[0]).0);
    let to = tolerance / 111_195.0 * 1e7;
    let xy = |p: Fixed| (f64::from(p.1) * mx, f64::from(p.0));
    let mut keep = vec![false; points.len()];
    let last = points.len() - 1;
    (keep[0], keep[last]) = (true, true);
    let mut stack = vec![(0, last)];
    while let Some((from, end)) = stack.pop() {
        let (a, b) = (xy(points[from]), xy(points[end]));
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let l2 = dx * dx + dy * dy;
        let mut far = (0.0, from);
        for (i, point) in points.iter().enumerate().take(end).skip(from + 1) {
            let p = xy(*point);
            let t = if l2 > 0.0 { (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / l2).clamp(0.0, 1.0) } else { 0.0 };
            let (ex, ey) = (p.0 - a.0 - t * dx, p.1 - a.1 - t * dy);
            let d = (ex * ex + ey * ey).sqrt();
            if d > far.0 {
                far = (d, i);
            }
        }
        if far.0 > to {
            keep[far.1] = true;
            stack.push((from, far.1));
            stack.push((far.1, end));
        }
    }
    points.iter().zip(keep).filter_map(|(p, k)| k.then_some(*p)).collect()
}

/// An area for the [`Builder`].
#[derive(Debug, Clone)]
pub struct NewArea {
    /// What it is.
    pub kind: AreaKind,
    /// OpenStreetMap's `admin_level`, or 0.
    pub level: u8,
    /// Its name.
    pub name: String,
    /// See [`Area::key`].
    pub key: String,
    /// Its closed rings, each the edges it consists of in order, and whether an edge runs backwards.
    pub rings: Vec<Vec<(u32, bool)>>,
}

/// A geo file being built.
#[derive(Debug, Default)]
pub struct Builder {
    meta: BTreeMap<String, String>,
    strings: String,
    known: HashMap<String, (u32, u32)>,
    names: Vec<String>,
    name_ids: HashMap<String, u32>,
    areas: Vec<Area>,
    area_edges: Vec<u32>,
    edges: Vec<Edge>,
    points: Vec<Fixed>,
    markers: Vec<Marker>,
    crossings: Vec<((u32, u32), Fixed)>,
    roads: BTreeMap<u64, Vec<u8>>,
    /// Roads as (cell, name, number, class, line): names are numbered only once all are known.
    lines: Vec<(u32, u32, u8, Vec<Fixed>)>,
    buildings: BTreeMap<u64, Vec<u8>>,
}

impl Builder {
    /// An empty one.
    pub fn new() -> Self {
        Self::default()
    }

    /// Notes something about the file: `date`, `source`.
    pub fn note(&mut self, what: &str, value: &str) {
        self.meta.insert(what.to_owned(), value.replace('\n', " "));
    }

    /// Adds a line that bounds areas; its number is what [`NewArea::rings`] names.
    pub fn edge(&mut self, points: &[Fixed]) -> u32 {
        let first = self.points.len() as u32;
        self.points.extend_from_slice(points);
        self.edges.push(Edge { first, count: points.len() as u32, bbox: box_of(points) });
        self.edges.len() as u32 - 1
    }

    /// Adds an area; false where it encloses nothing.
    pub fn area(&mut self, new: NewArea) -> bool {
        let rings: Vec<Vec<Fixed>> = new
            .rings
            .iter()
            .map(|ring| {
                let mut points: Vec<Fixed> = Vec::new();
                for (id, back) in ring {
                    let e = self.edges[*id as usize];
                    let line = &self.points[e.first as usize..(e.first + e.count) as usize];
                    if *back { points.extend(line.iter().rev()) } else { points.extend(line) }
                }
                points
            })
            .collect();
        let ids: Vec<u32> = new.rings.iter().flatten().map(|(id, _)| *id).collect();
        let bbox = ids
            .iter()
            .map(|id| self.edges[*id as usize].bbox)
            .fold([i32::MAX, i32::MAX, i32::MIN, i32::MIN], join_boxes);
        // The size: a ring in another is a hole.
        let shapes: Vec<(f64, Fixed)> = rings.iter().filter_map(|r| shape(r)).collect();
        let holes: Vec<bool> = rings
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let inside = |other: &Vec<Fixed>| crosses(other, &box_of(other), r[0]);
                rings.len() > 1 && rings.iter().enumerate().filter(|(j, o)| *j != i && inside(o)).count() % 2 == 1
            })
            .collect();
        if shapes.len() != rings.len() || shapes.is_empty() {
            return false;
        }
        let size: f64 = shapes.iter().zip(&holes).map(|((a, _), hole)| if *hole { -a } else { *a }).sum();
        let largest = shapes.iter().max_by(|a, b| a.0.total_cmp(&b.0)).map_or((0, 0), |s| s.1);
        let first = self.area_edges.len() as u32;
        self.area_edges.extend(&ids);
        let refs: Vec<&Vec<Fixed>> = rings.iter().collect();
        self.areas.push(Area {
            kind: new.kind,
            level: new.level,
            name: new.name,
            key: new.key,
            at: inner_point(&refs, largest),
            size: size.max(0.0) as f32,
            edges: (first, ids.len() as u32),
            bbox,
        });
        true
    }

    /// The number of a street's name or a road's number.
    pub fn name(&mut self, name: &str) -> u32 {
        if let Some(id) = self.name_ids.get(name) {
            return *id;
        }
        let id = self.names.len() as u32;
        self.names.push(name.to_owned());
        self.name_ids.insert(name.to_owned(), id);
        id
    }

    /// Adds a street or road: the numbers of its name and its number (from [`Builder::name`]), its class – its place in
    /// [`CLASSES`] – and its line.
    pub fn road(&mut self, name: Option<u32>, number: Option<u32>, class: u8, points: Vec<Fixed>) {
        if points.len() > 1 {
            self.lines.push((name.map_or(0, |n| n + 1), number.map_or(0, |n| n + 1), class, points));
        }
    }

    /// Adds a crossing of two streets.
    pub fn crossing(&mut self, a: u32, b: u32, at: Fixed) {
        self.crossings.push(((a, b), at));
    }

    /// Adds a kilometre marker of a road.
    pub fn marker(&mut self, number: u32, kilometre: f32, at: Fixed) {
        self.markers.push(Marker { name: number, kilometre, at });
    }

    /// Adds a kilometre estimated where no marker stands, on the road.
    pub fn estimated(&mut self, number: u32, kilometre: f32, at: Fixed) {
        let name = format!("{}{ESTIMATED}", self.names[number as usize]);
        let name = self.name(&name);
        self.marker(name, kilometre, at);
    }

    /// Adds a building: a closed ring.
    pub fn building(&mut self, points: &[Fixed]) {
        let b = box_of(points);
        let (south, west) = degrees((b[0], b[1]));
        let (north, east) = degrees((b[2], b[3]));
        let ((r0, c0), (r1, c1)) = (cell_at(south, west), cell_at(north, east));
        for r in r0..=r1 {
            for c in c0..=c1 {
                let cell = cell_key(r, c);
                put_line(self.buildings.entry(cell).or_default(), cell, points);
            }
        }
    }

    /// What it holds so far.
    pub fn size(&self) -> Size {
        Size {
            areas: self.areas.len(),
            streets: self.names.len(),
            crossings: self.crossings.len(),
            markers: self.markers.len(),
            buildings: !self.buildings.is_empty(),
        }
    }

    fn string(&mut self, text: &str) -> (u32, u32) {
        if let Some(at) = self.known.get(text) {
            return *at;
        }
        let at = (self.strings.len() as u32, text.len() as u32);
        self.strings.push_str(text);
        self.known.insert(text.to_owned(), at);
        at
    }

    /// Writes the file; returns its bytes.
    pub fn write(mut self, out: &mut impl std::io::Write) -> std::io::Result<u64> {
        // Names sorted by key, then as written; everything that names one follows.
        let mut order: Vec<(String, u32)> = self.names.iter().enumerate().map(|(i, n)| (key(n), i as u32)).collect();
        order.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| self.names[a.1 as usize].cmp(&self.names[b.1 as usize])));
        let mut new_id = vec![0u32; order.len()];
        for (new, (_, old)) in order.iter().enumerate() {
            new_id[*old as usize] = new as u32;
        }
        let mut sections: Vec<Vec<u8>> = vec![Vec::new(); SECTIONS];
        for (k, old) in &order {
            let name = std::mem::take(&mut self.names[*old as usize]);
            let (a, b) = (self.string(&name), self.string(k));
            for v in [a.0, a.1, b.0, b.1] {
                sections[NAMES].extend(v.to_le_bytes());
            }
        }
        for (name, number, class, points) in std::mem::take(&mut self.lines) {
            let id = |v: u32| if v == 0 { 0 } else { u64::from(new_id[v as usize - 1]) + 1 };
            for (cell, line) in cut(&points) {
                let out = self.roads.entry(cell).or_default();
                put(out, id(name));
                put(out, id(number));
                put(out, u64::from(class));
                put_line(out, cell, &line);
            }
        }
        for (k, v) in &self.meta {
            sections[META].extend(format!("{k}={v}\n").bytes());
        }
        for a in std::mem::take(&mut self.areas) {
            let (name, k) = (self.string(&a.name), self.string(&a.key));
            let s = &mut sections[AREAS];
            s.extend([a.kind as u8, a.level, 0, 0]);
            for v in [name.0, name.1, k.0, k.1, a.edges.0, a.edges.1, a.size.to_bits()] {
                s.extend(v.to_le_bytes());
            }
            for v in [a.at.0, a.at.1].into_iter().chain(a.bbox) {
                s.extend(v.to_le_bytes());
            }
        }
        sections[AREA_EDGES] = self.area_edges.iter().flat_map(|e| e.to_le_bytes()).collect();
        for e in &self.edges {
            sections[EDGES].extend(e.first.to_le_bytes());
            sections[EDGES].extend(e.count.to_le_bytes());
            sections[EDGES].extend(e.bbox.iter().flat_map(|v| v.to_le_bytes()));
        }
        sections[POINTS] = self.points.iter().flat_map(|p| [p.0.to_le_bytes(), p.1.to_le_bytes()]).flatten().collect();
        for m in &mut self.markers {
            m.name = new_id[m.name as usize];
        }
        self.markers
            .sort_by(|a, b| a.name.cmp(&b.name).then(a.kilometre.total_cmp(&b.kilometre)).then(a.at.cmp(&b.at)));
        for m in &self.markers {
            sections[MARKERS].extend(m.name.to_le_bytes());
            sections[MARKERS].extend(m.kilometre.to_bits().to_le_bytes());
            sections[MARKERS].extend(m.at.0.to_le_bytes());
            sections[MARKERS].extend(m.at.1.to_le_bytes());
        }
        for (pair, _) in &mut self.crossings {
            let (a, b) = (new_id[pair.0 as usize], new_id[pair.1 as usize]);
            *pair = (a.min(b), a.max(b));
        }
        self.crossings.sort_unstable();
        // Where two streets meet at several nodes close by – the lanes of a dual carriageway – it is one crossing.
        let mut kept: Vec<((u32, u32), Fixed)> = Vec::new();
        for c in self.crossings {
            let near = kept.iter().rev().take_while(|k| k.0 == c.0).any(|k| metres(degrees(k.1), degrees(c.1)) < 80.0);
            if !near {
                kept.push(c);
            }
        }
        for ((a, b), at) in kept {
            sections[CROSSINGS].extend(a.to_le_bytes());
            sections[CROSSINGS].extend(b.to_le_bytes());
            sections[CROSSINGS].extend(at.0.to_le_bytes());
            sections[CROSSINGS].extend(at.1.to_le_bytes());
        }
        for (cells, data, of) in [(ROAD_CELLS, ROADS, &self.roads), (BUILDING_CELLS, BUILDINGS, &self.buildings)] {
            for (cell, bytes) in of {
                let from = sections[data].len() as u64;
                sections[data].extend(bytes);
                sections[cells].extend(cell.to_le_bytes());
                sections[cells].extend(from.to_le_bytes());
                sections[cells].extend((bytes.len() as u32).to_le_bytes());
            }
        }
        sections[STRINGS] = self.strings.into_bytes();
        out.write_all(MAGIC)?;
        let mut at = HEADER as u64;
        for s in &sections {
            out.write_all(&at.to_le_bytes())?;
            out.write_all(&(s.len() as u64).to_le_bytes())?;
            at += s.len() as u64;
        }
        for s in &sections {
            out.write_all(s)?;
        }
        Ok(at)
    }
}

/// A line cut into the cells its segments touch: per cell the runs of segments whose box touches it.
fn cut(points: &[Fixed]) -> Vec<(u64, Vec<Fixed>)> {
    let mut open: BTreeMap<u64, (usize, Vec<Fixed>)> = BTreeMap::new();
    let mut done = Vec::new();
    for (i, w) in points.windows(2).enumerate() {
        let b = box_of(w);
        let ((south, west), (north, east)) = (degrees((b[0], b[1])), degrees((b[2], b[3])));
        let ((r0, c0), (r1, c1)) = (cell_at(south, west), cell_at(north, east));
        for r in r0..=r1 {
            for c in c0..=c1 {
                let run = open.entry(cell_key(r, c)).or_insert_with(|| (i, vec![w[0]]));
                if run.0 != i {
                    done.push((cell_key(r, c), std::mem::replace(&mut run.1, vec![w[0]])));
                }
                run.1.push(w[1]);
                run.0 = i + 1;
            }
        }
    }
    done.extend(open.into_iter().map(|(cell, (_, line))| (cell, line)));
    done
}

/// A closed ring's size in square kilometres and its centroid; none for a ring that encloses nothing.
fn shape(ring: &[Fixed]) -> Option<(f64, Fixed)> {
    let first = *ring.first()?;
    if ring.len() < 4 {
        return None;
    }
    let mx = cos_of(degrees(first).0);
    let (mut twice, mut cx, mut cy) = (0.0, 0.0, 0.0);
    let xy = |p: Fixed| (f64::from(p.1 - first.1) * mx, f64::from(p.0 - first.0));
    for w in ring.windows(2) {
        let (a, b) = (xy(w[0]), xy(w[1]));
        let cross = a.0 * b.1 - b.0 * a.1;
        twice += cross;
        cx += (a.0 + b.0) * cross;
        cy += (a.1 + b.1) * cross;
    }
    if twice.abs() < 1.0 {
        return None;
    }
    let (cx, cy) = (cx / (3.0 * twice), cy / (3.0 * twice));
    let km = 111.195 / 1e7;
    Some((twice.abs() / 2.0 * km * km, (first.0 + cy as i32, first.1 + (cx / mx) as i32)))
}

/// A point inside the rings: the one wanted if it is, else the middle of the longest stretch inside at its latitude.
fn inner_point(rings: &[&Vec<Fixed>], wanted: Fixed) -> Fixed {
    let inside = |p: Fixed| rings.iter().fold(false, |odd, r| odd != crosses(r, &box_of(r), p));
    if inside(wanted) {
        return wanted;
    }
    let mut at: Vec<f64> = Vec::new();
    for w in rings.iter().flat_map(|r| r.windows(2)) {
        let (a, b) = (w[0], w[1]);
        if (a.0 > wanted.0) != (b.0 > wanted.0) {
            let t = (f64::from(wanted.0) - f64::from(a.0)) / (f64::from(b.0) - f64::from(a.0));
            at.push(f64::from(a.1) + t * (f64::from(b.1) - f64::from(a.1)));
        }
    }
    at.sort_by(f64::total_cmp);
    let longest = at.as_chunks::<2>().0.iter().max_by(|a, b| (a[1] - a[0]).total_cmp(&(b[1] - b[0])));
    longest.map_or(wanted, |s| (wanted.0, ((s[0] + s[1]) / 2.0) as i32))
}

/// A street nearest so far: metres, the point on it, its name, its number, its class.
type Nearest = (f64, (f64, f64), u32, u32, u8);

#[cfg(test)]
mod tests {
    use super::*;

    fn open(builder: Builder) -> Geo {
        let mut bytes = Vec::new();
        let n = builder.write(&mut bytes).unwrap();
        assert_eq!(n, bytes.len() as u64);
        Geo::open(Box::new(bytes), n).unwrap()
    }

    /// Two squares side by side that share their middle edge, the right one with a hole.
    fn two() -> Builder {
        let mut b = Builder::new();
        let p = |lat: f64, lon: f64| fixed(lat, lon);
        let middle = b.edge(&[p(52.0, 13.1), p(52.05, 13.12), p(52.1, 13.1)]);
        let left = b.edge(&[p(52.1, 13.1), p(52.1, 13.0), p(52.0, 13.0), p(52.0, 13.1)]);
        let right = b.edge(&[p(52.0, 13.1), p(52.0, 13.2), p(52.1, 13.2), p(52.1, 13.1)]);
        let hole = b.edge(&[p(52.04, 13.15), p(52.06, 13.15), p(52.06, 13.17), p(52.04, 13.17), p(52.04, 13.15)]);
        let area =
            |name: &str, key: &str, kind, rings| NewArea { kind, level: 6, name: name.into(), key: key.into(), rings };
        assert!(b.area(area("Landkreis Links", "12001", AreaKind::County, vec![vec![(middle, false), (left, false)]])));
        assert!(b.area(area(
            "Rechts",
            "12002",
            AreaKind::County,
            vec![vec![(middle, true), (right, false)], vec![(hole, false)]]
        )));
        assert!(b.area(area("12345", "", AreaKind::Postcode, vec![vec![(hole, false)]])));
        b
    }

    #[test]
    fn a_point_lies_in_its_areas() {
        let geo = open(two());
        let names = |lat, lon| geo.areas_at(lat, lon).iter().map(|a| a.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(52.05, 13.05), ["Landkreis Links"]);
        assert_eq!(names(52.05, 13.115), ["Landkreis Links"], "the shared edge bends to the right");
        assert_eq!(names(52.05, 13.125), ["Rechts"]);
        assert_eq!(names(52.05, 13.16), ["12345"], "the hole is not in the county");
        assert!(names(52.2, 13.05).is_empty());
        assert_eq!(geo.county("12001234").map(|a| a.name.as_str()), Some("Landkreis Links"));
        for area in &geo.areas {
            assert!(geo.contains(area, area.at), "{} holds its own point", area.name);
        }
        // 0.1° × 0.1° minus the hole: about 7.6 × 10⁻³ of a square degree.
        assert!((60.0..80.0).contains(&geo.areas[1].size), "{}", geo.areas[1].size);
    }

    #[test]
    fn areas_are_found_by_name() {
        let geo = open(two());
        let find = |q, complete, typos| {
            geo.areas_named(q, complete, typos).iter().map(|(a, e, w)| (a.name.clone(), *e, *w)).collect::<Vec<_>>()
        };
        let left = "Landkreis Links".to_owned();
        assert_eq!(find("landkreis links", false, false), [(left.clone(), 0, true)]);
        assert_eq!(find("Links", false, false), [(left.clone(), 0, false)]);
        assert_eq!(find("Landkreis Rechts", false, false), [("Rechts".to_owned(), 0, true)]);
        assert_eq!(find("Landkr", true, false), [(left.clone(), 1, false)]);
        assert_eq!(find("Landkreis Linsk", false, true), [(left, 2, true)]);
        assert!(find("12346", false, true).is_empty(), "no typing errors in a postcode");
        assert_eq!(find("12345", false, true).len(), 1);
    }

    #[test]
    fn roads_crossings_and_kilometres() {
        let mut b = Builder::new();
        let (a9, haupt, neben) = (b.name("A 9"), b.name("Hauptstraße"), b.name("Nebenweg"));
        b.road(None, Some(a9), 0, vec![fixed(52.0, 13.0), fixed(52.09, 13.0)]);
        b.road(Some(haupt), None, 11, vec![fixed(52.0, 13.01), fixed(52.0, 13.05)]);
        b.road(Some(neben), None, 11, vec![fixed(51.99, 13.02), fixed(52.01, 13.02)]);
        b.crossing(neben, haupt, fixed(52.0, 13.02));
        b.crossing(neben, haupt, fixed(52.0001, 13.02));
        for i in 0..10 {
            b.marker(a9, i as f32, fixed(52.0 + f64::from(i) / 111.195, 13.0));
        }
        let geo = open(b);
        let road = geo.road(52.03, 13.002, 500.0, None).unwrap();
        assert_eq!((road.number.as_str(), road.class), ("A 9", "motorway"));
        assert!((136.0..138.0).contains(&road.distance), "{}", road.distance);
        assert_eq!(road.kilometre, Some(3.3));
        assert_eq!(geo.road(52.0004, 13.04, 500.0, None).unwrap().name, "Hauptstraße");
        assert!(geo.road(53.0, 13.0, 500.0, None).is_none());
        let crossings = geo.crossings("Haupt-Str.", "nebenweg");
        assert_eq!(crossings.len(), 1, "two nodes close by are one crossing");
        assert_eq!(crossings[0].names, ("Hauptstraße".into(), "Nebenweg".into()));
        assert!(geo.crossings("Hauptstraße", "A 9").is_empty());
        let km = geo.kilometre("a9", 3.0);
        assert_eq!((km.len(), km[0].exact, km[0].number.as_str()), (1, true, "A 9"));
        let km = geo.kilometre("A 9", 4.5);
        assert_eq!((km.len(), km[0].exact), (1, false));
        assert!((km[0].at.0 - (52.0 + 4.5 / 111.195)).abs() < 1e-4, "{:?}", km[0]);
        assert!(geo.kilometre("A 9", 40.0).is_empty());
        assert!(geo.kilometre("A 10", 3.0).is_empty());
        // Estimated kilometres are found, but do not pass for markers.
        let mut b = Builder::new();
        let a9 = b.name("A 9");
        b.road(None, Some(a9), 0, vec![fixed(52.0, 13.0), fixed(52.2, 13.0)]);
        b.marker(a9, 10.0, fixed(52.0, 13.0));
        for i in 21..=30 {
            b.estimated(a9, i as f32 / 2.0, fixed(52.0 + f64::from(i - 20) * 0.5 / 111.195, 13.0));
        }
        let geo = open(b);
        assert_eq!(geo.size().markers, 1);
        let km = geo.kilometre("A9", 14.0);
        assert_eq!((km.len(), km[0].exact, km[0].number.as_str()), (1, false, "A 9"));
        assert!(geo.kilometre("A9", 10.0)[0].exact);
        assert_eq!(geo.road(52.0 + 3.2 / 111.195, 13.0, 50.0, None).unwrap().kilometre, Some(13.2));
    }

    #[test]
    fn a_building_holds_its_addresses() {
        let mut b = Builder::new();
        let ring = [(52.0, 13.0), (52.0, 13.001), (52.0005, 13.001), (52.0005, 13.0), (52.0, 13.0)];
        b.building(&ring.map(|(a, o)| fixed(a, o)));
        let geo = open(b);
        let outline = geo.building(52.0002, 13.0005).unwrap();
        assert!(outline.holds(52.0004, 13.0009) && outline.holds(52.0, 13.0005), "inside and on the wall");
        assert!(!outline.holds(52.0006, 13.0005));
        assert!(geo.building(52.0006, 13.0005).is_none());
    }

    #[test]
    fn damaged_files_are_refused() {
        let mut bytes = Vec::new();
        two().write(&mut bytes).unwrap();
        let open = |b: Vec<u8>| {
            let n = b.len() as u64;
            Geo::open(Box::new(b), n)
        };
        assert!(matches!(open(bytes[..bytes.len() - 1].to_vec()), Err(GeoError::Damaged(_))));
        assert!(matches!(open(vec![0; 400]), Err(GeoError::NotOne)));
        let mut other = bytes.clone();
        other[7] = 9;
        assert!(matches!(open(other), Err(GeoError::Version(9))));
        // Any byte changed: an error or an answer, never a panic.
        for i in (8..bytes.len()).step_by(3) {
            let mut b = bytes.clone();
            b[i] ^= 0xff;
            if let Ok(geo) = open(b) {
                let _ = (geo.areas_at(52.05, 13.05).len(), geo.road(52.05, 13.05, 500.0, None));
            }
        }
    }

    #[test]
    fn the_cosine_is_right_and_everywhere_the_same() {
        for i in -900..=900 {
            let lat = f64::from(i) / 10.0;
            assert!((cos_of(lat) - lat.to_radians().cos()).abs() < 1e-15, "{lat}");
        }
        // The bits themselves: a platform that rounds otherwise shows here.
        assert_eq!(
            [47.5, 52.1, 54.9].map(|v| cos_of(v).to_bits()),
            [0x3fe59e6f5ae6a0a7, 0x3fe3a8396f9aefd6, 0x3fe266716a11bb57]
        );
    }

    #[test]
    fn lines_are_simplified_and_cut() {
        let line: Vec<Fixed> = (0..=100).map(|i| fixed(52.0, 13.0 + f64::from(i) * 0.001)).collect();
        assert_eq!(simplify(&line, 1.0).len(), 2);
        let pieces = cut(&line);
        assert!(pieces.len() >= 10);
        assert!(pieces.iter().all(|(_, l)| l.len() > 1));
    }
}
