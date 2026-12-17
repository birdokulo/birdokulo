// SPDX-License-Identifier: AGPL-3.0-or-later
//! Labels beyond place names: street and river names along their lines, stations, points of interest, house
//! numbers, names of lakes, parks, squares and pedestrian areas.
//!
//! The passes of `osm.rs` hand every tagged way, relation and node to this module; it keeps what a label needs (the
//! name, the kind, the node ids of its geometry) and, once the node positions are known, turns them into
//! [`PointLabel`]s, [`HouseNumber`]s and [`LineLabel`]s. Which zoom level each kind appears at is decided here
//! (`docs/map.md`, "Labels").

use std::collections::{BTreeMap, HashMap};
use std::sync::OnceLock;

use birdokulo_map_format::{Class, Icon};
use rayon::prelude::*;

use crate::geom::{P, PointStore, Points, point_in_ring, ring_area};
use crate::osm::{RefArena, Span, assemble, merge_lines_by, remap};

/// The language of the names (`build --lang de`): `name:<lang>` where a feature has it, else `name`. Set once,
/// before the passes; without it, `name`.
static LANGUAGE_KEY: OnceLock<String> = OnceLock::new();

/// Names in `lang` (an OSM language code such as `de`, `en`, `fr`; letters, digits, `-` and `_`).
pub fn set_language(lang: &str) -> Result<(), String> {
    if lang.is_empty() || !lang.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return Err(format!("not a language code: {lang:?}"));
    }
    LANGUAGE_KEY.set(format!("name:{lang}")).map_err(|_| "the language is already set".to_owned())
}

/// The name of a feature to label: in the chosen language where it has one, else `name`; none if empty.
pub fn name<'a>(tags: &HashMap<&str, &'a str>) -> Option<&'a str> {
    LANGUAGE_KEY
        .get()
        .and_then(|key| tags.get(key.as_str()))
        .filter(|n| !n.is_empty())
        .or_else(|| tags.get("name").filter(|n| !n.is_empty()))
        .copied()
}

/// A label at a point: station, point of interest, lake, park, square.
#[derive(Debug, Clone)]
pub struct PointLabel {
    pub class: Class,
    pub icon: Icon,
    /// Tenths of a zoom level.
    pub min_zoom: u8,
    /// Larger first among labels of the same class.
    pub rank: u32,
    pub point: P,
    pub name: Box<str>,
}

/// A house number: position (world coordinates × 2³²) and up to 7 bytes of text, 16 bytes in all – Germany has
/// 21 million (24 bytes each with room for 15 bytes of text, before 0.3.0). The few longer ones (up to 15 bytes)
/// are kept beside the list ([`HouseNumbers`]).
#[derive(Debug, Clone, Copy, Default)]
pub struct HouseNumber {
    pub xy: [u32; 2],
    /// The text's length, then the text; [`LONG`] for a text kept beside the list.
    text: [u8; 8],
}

/// Marks a house number whose text is kept beside the list.
const LONG: u8 = u8::MAX;

impl HouseNumber {
    pub fn point(&self) -> P {
        [self.xy[0] as f64 / FIXED, self.xy[1] as f64 / FIXED]
    }
}

/// The text of a house number as kept: trimmed, not empty, at most 15 bytes.
fn number_text(text: &str) -> Option<&str> {
    let text = text.trim();
    (!text.is_empty() && text.len() <= 15).then_some(text)
}

/// House numbers in a list of 16 bytes each, the texts longer than 7 bytes beside it by index.
#[derive(Debug, Default)]
pub struct HouseNumbers {
    list: Vec<HouseNumber>,
    /// Index in `list` and text, by index.
    long: Vec<(u32, Box<str>)>,
}

impl HouseNumbers {
    /// Adds a number with a text from [`number_text`].
    fn push(&mut self, point: P, text: &str) {
        let mut n = HouseNumber { xy: [fixed(point[0]), fixed(point[1])], text: [0; 8] };
        if text.len() < n.text.len() {
            n.text[0] = text.len() as u8;
            n.text[1..=text.len()].copy_from_slice(text.as_bytes());
        } else {
            n.text[0] = LONG;
            self.long.push((self.list.len() as u32, text.into()));
        }
        self.list.push(n);
    }

    pub fn append(&mut self, other: &mut HouseNumbers) {
        let offset = self.list.len() as u32;
        self.long.extend(other.long.drain(..).map(|(i, text)| (i + offset, text)));
        self.list.append(&mut other.list);
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn list(&self) -> &[HouseNumber] {
        &self.list
    }

    pub fn text(&self, i: usize) -> &str {
        let n = &self.list[i];
        if n.text[0] == LONG {
            let k = self.long.binary_search_by_key(&(i as u32), |l| l.0).expect("a long house number");
            &self.long[k].1
        } else {
            std::str::from_utf8(&n.text[1..=n.text[0] as usize]).unwrap_or("")
        }
    }

    /// The texts kept beside the list.
    pub fn long(&self) -> usize {
        self.long.len()
    }

    fn reserve_exact(&mut self, n: usize) {
        self.list.reserve_exact(n);
    }
}

const FIXED: f64 = 4_294_967_296.0;

fn fixed(v: f64) -> u32 {
    (v * FIXED).clamp(0.0, FIXED - 1.0) as u32
}

/// A name along a line: a street or a river.
#[derive(Debug)]
pub struct LineLabel {
    pub class: Class,
    pub rank: u8,
    /// Tenths of a zoom level.
    pub min_zoom: u8,
    /// Compact positions (`geom::Points`): about 4 bytes a point instead of 16 – Germany's streets have tens of
    /// millions.
    pub points: Points,
    pub name: Box<str>,
}

/// House numbers are shown from this zoom (tenths).
pub const HOUSE_NUMBER_ZOOM: u8 = 170;

/// Road numbers along their road (`ref`), as names of their own in the street name class: motorways (`A 100`)
/// from z9 and federal roads (`B 1`, the parts of `ref` that start with `B`) from z11, ranked before street names.
/// `A 1;A 61` becomes `A 1 / A 61`. Links are left out.
fn ref_spec(tags: &HashMap<&str, &str>) -> Option<(LineSpec, String)> {
    let (highway, value) = (*tags.get("highway")?, tags.get("ref")?);
    let parts = value.split(';').map(str::trim).filter(|p| !p.is_empty());
    let (parts, spec): (Vec<&str>, LineSpec) = match highway {
        "motorway" => (parts.collect(), (Class::RoadName, REF_RANK_MOTORWAY, 90)),
        "trunk" | "primary" | "secondary" => (
            parts
                .filter(|p| {
                    p.strip_prefix('B').is_some_and(|n| n.trim_start().starts_with(|c: char| c.is_ascii_digit()))
                })
                .collect(),
            (Class::RoadName, REF_RANK_FEDERAL, 110),
        ),
        _ => return None,
    };
    let text = parts.join(" / ");
    (!text.is_empty() && text.len() <= 64).then_some((spec, text))
}

/// Ranks of road numbers: placed before street names (whose rank is their road's class, at most `Trunk`).
pub const REF_RANK_MOTORWAY: u8 = Class::Motorway as u8 + 2;
pub const REF_RANK_FEDERAL: u8 = Class::Motorway as u8 + 1;

/// What a name along a line is: class, rank, minimum zoom (tenths). Motorways are left out (their names are rare;
/// their numbers come from [`ref_spec`]).
fn line_spec(tags: &HashMap<&str, &str>) -> Option<LineSpec> {
    if let Some(h) = tags.get("highway") {
        let (rank, zoom) = match *h {
            "trunk" => (Class::Trunk as u8, 130),
            "primary" => (Class::Primary as u8, 130),
            "secondary" => (Class::Secondary as u8, 135),
            "tertiary" => (Class::Tertiary as u8, 140),
            "residential" | "unclassified" | "living_street" => (Class::Minor as u8, 150),
            "pedestrian" if tags.get("area") != Some(&"yes") => (Class::Minor as u8 - 1, 160),
            _ => return None,
        };
        return Some((Class::RoadName, rank, zoom));
    }
    match tags.get("waterway") {
        Some(&"river") => Some((Class::WaterwayName, Class::River as u8, 120)),
        Some(&"canal") => Some((Class::WaterwayName, Class::Canal as u8, 130)),
        Some(&"stream") => Some((Class::WaterwayName, Class::Stream as u8, 150)),
        _ => None,
    }
}

/// A point label's kind: class, icon, minimum zoom (tenths), rank. For areas (`area: true`) some kinds have their
/// zoom decided by their size later ([`by_area`]).
fn point_spec(tags: &HashMap<&str, &str>) -> Option<PointSpec> {
    let tag = |k: &str| tags.get(k).copied();
    if matches!(tag("railway"), Some("station" | "halt")) {
        let small = tag("railway") == Some("halt")
            || ((matches!(tag("station"), Some("subway" | "light_rail"))
                || tag("subway") == Some("yes")
                || tag("light_rail") == Some("yes"))
                && tag("train") != Some("yes"));
        if small {
            return Some((Class::Station, Icon::Halt, 140, 1));
        }
        // DB station categories 1 (largest) to 7.
        let category = tag("railway:station_category").and_then(|c| c.parse::<u32>().ok()).filter(|c| *c <= 7);
        let zoom = match category {
            Some(1 | 2) => 100,
            Some(3 | 4) => 120,
            Some(_) => 130,
            None => 125,
        };
        return Some((Class::Station, Icon::Station, zoom, 10 - category.unwrap_or(6)));
    }
    if tag("highway") == Some("bus_stop") || tag("railway") == Some("tram_stop") {
        return Some((Class::Poi, Icon::Stop, 165, 1));
    }
    let poi = |icon, zoom, rank| Some((Class::Poi, icon, zoom, rank));
    match tag("amenity") {
        Some("hospital") => return poi(Icon::Hospital, 140, 8),
        Some("townhall") => return poi(Icon::TownHall, 150, 7),
        Some("school") => return poi(Icon::School, 155, 5),
        Some("pharmacy") => return poi(Icon::Pharmacy, 165, 3),
        Some("university" | "college") => return poi(Icon::University, 150, 5),
        Some("theatre" | "cinema" | "arts_centre" | "concert_hall" | "library") => {
            return poi(Icon::Culture, 155, 5);
        }
        Some("police") => return poi(Icon::Police, 165, 3),
        Some("restaurant" | "fast_food" | "biergarten" | "food_court" | "bar" | "pub") => {
            return poi(Icon::Food, 170, 1);
        }
        Some("cafe" | "ice_cream") => return poi(Icon::Cafe, 175, 1),
        Some("place_of_worship") => {
            let icon = if tag("religion") == Some("christian") { Icon::Church } else { Icon::Worship };
            return poi(icon, 155, 4);
        }
        _ => {}
    }
    match tag("tourism") {
        Some("museum") => return poi(Icon::Museum, 150, 6),
        Some("gallery") => return poi(Icon::Culture, 155, 5),
        Some("attraction" | "viewpoint" | "zoo" | "theme_park") => return poi(Icon::Attraction, 150, 6),
        Some("hotel" | "hostel" | "guest_house") => return poi(Icon::Hotel, 165, 3),
        _ => {}
    }
    if matches!(tag("historic"), Some("castle" | "monument")) {
        return poi(Icon::Attraction, 150, 6);
    }
    if matches!(tag("shop"), Some("supermarket" | "department_store" | "mall")) {
        return poi(Icon::Shop, 170, 2);
    }
    if matches!(tag("leisure"), Some("sports_centre" | "stadium" | "swimming_pool")) {
        return poi(Icon::Sport, 160, 2);
    }
    if tag("leisure") == Some("park") {
        return poi(Icon::Park, 150, 2);
    }
    if tag("natural") == Some("water")
        && !matches!(tag("water"), Some("river" | "canal" | "stream" | "ditch" | "drain"))
    {
        return Some((Class::WaterName, Icon::None, 140, 0));
    }
    if tag("place") == Some("square") || (tag("highway") == Some("pedestrian") && tag("area") == Some("yes")) {
        return Some((Class::AreaName, Icon::None, 160, 0));
    }
    None
}

/// Minimum zoom (tenths) of a named area: where it covers about 50 × 50 logical pixels, within the kind's limits.
/// Also the rank: larger areas first.
fn by_area(class: Class, icon: Icon, area: f64) -> (u8, u32) {
    let (lo, hi) = match (class, icon) {
        (Class::WaterName, _) => (100.0, 160.0),
        (Class::Poi, Icon::Park) => (130.0, 160.0),
        (Class::AreaName, _) => (150.0, 170.0),
        _ => return (0, 0),
    };
    // Logical pixels across the world at zoom z: 256 · 2^z.
    let z = 0.5 * (2500.0 / (area.max(1e-30) * 65536.0)).log2();
    ((z * 10.0).clamp(lo, hi).round() as u8, (area * 1e14).min(u32::MAX as f64) as u32)
}

/// A name along a line: class, rank, minimum zoom (tenths).
type LineSpec = (Class, u8, u8);
/// A point label: class, icon, minimum zoom (tenths), rank.
type PointSpec = (Class, Icon, u8, u32);

/// Member ways of a multipolygon: id, whether outer.
type Members = Vec<(i64, bool)>;

/// What the way pass keeps for labels.
#[derive(Debug, Default)]
pub struct WayLabels {
    /// Named lines: (class, rank, min zoom), name, node ids.
    lines: Vec<(LineSpec, Box<str>, Span)>,
    line_refs: RefArena,
    /// Named areas (closed ways): kind, name, node ids.
    areas: Vec<(PointSpec, Box<str>, Span)>,
    area_refs: RefArena,
    /// Multipolygons with a label: kind, name, member ways (id, outer).
    pub multipolygons: Vec<(PointSpec, Box<str>, Members)>,
    /// House numbers on ways, before their position is known: text and two nodes about opposite on the outline.
    numbers: WayNumbers,
}

impl WayLabels {
    /// A tagged way.
    pub fn way(&mut self, tags: &HashMap<&str, &str>, refs: &[i64]) {
        let closed = refs.len() >= 4 && refs.first() == refs.last();
        if closed && let Some(text) = tags.get("addr:housenumber").and_then(|t| number_text(t)) {
            self.numbers.push(refs[0], refs[refs.len() / 2], text);
        }
        if let Some((spec, text)) = ref_spec(tags) {
            self.lines.push((spec, text.into(), self.line_refs.push(refs)));
        }
        let Some(name) = name(tags) else { return };
        if let Some(spec) = line_spec(tags) {
            self.lines.push((spec, name.into(), self.line_refs.push(refs)));
        } else if closed && let Some(spec) = point_spec(tags) {
            self.areas.push((spec, name.into(), self.area_refs.push(refs)));
        }
    }

    /// A multipolygon relation.
    pub fn multipolygon(&mut self, tags: &HashMap<&str, &str>, members: impl FnOnce() -> Vec<(i64, bool)>) {
        let Some(name) = name(tags) else { return };
        if let Some(spec) = point_spec(tags) {
            self.multipolygons.push((spec, name.into(), members()));
        }
    }

    pub fn append(&mut self, other: &mut WayLabels) {
        let offset = self.line_refs.append(&mut other.line_refs);
        self.lines.extend(other.lines.drain(..).map(|(spec, name, span)| (spec, name, span.moved(offset))));
        let offset = self.area_refs.append(&mut other.area_refs);
        self.areas.extend(other.areas.drain(..).map(|(spec, name, span)| (spec, name, span.moved(offset))));
        self.multipolygons.append(&mut other.multipolygons);
        self.numbers.append(&mut other.numbers);
    }

    /// Gives back the room the lists grew into while the blocks were appended.
    pub fn shrink_to_fit(&mut self) {
        self.lines.shrink_to_fit();
        self.line_refs.shrink_to_fit();
        self.areas.shrink_to_fit();
        self.area_refs.shrink_to_fit();
        self.multipolygons.shrink_to_fit();
        self.numbers.shrink_to_fit();
    }

    /// Applies `map` to every node the labels name (`osm.rs` numbers the nodes by their place in the table of
    /// positions once that is read).
    pub fn map_nodes(&mut self, map: &(dyn Fn(i64) -> i64 + Sync)) {
        remap(&mut self.lines, |l| &mut l.2, &mut self.line_refs, map);
        remap(&mut self.areas, |a| &mut a.2, &mut self.area_refs, map);
        self.numbers.map_nodes(map);
    }

    /// Member ways of the multipolygons (the relation pass fetches them).
    pub fn member_ids(&self) -> impl Iterator<Item = i64> + '_ {
        self.multipolygons.iter().flat_map(|(_, _, m)| m.iter().map(|(id, _)| *id))
    }

    /// Every node whose position the labels need.
    pub fn node_ids(&self) -> impl Iterator<Item = i64> + '_ {
        self.lines
            .iter()
            .flat_map(|(_, _, r)| self.line_refs.iter(*r))
            .chain(self.areas.iter().flat_map(|(_, _, r)| self.area_refs.iter(*r)))
            .chain(self.numbers.iter().flat_map(|(a, b, _)| [a, b]))
    }

    pub fn counts(&self) -> (usize, usize, usize, usize) {
        (self.lines.len(), self.areas.len(), self.multipolygons.len(), self.numbers.len)
    }
}

/// House numbers on ways before their position is known, compact: per number the zig-zag varint of its first node
/// id less the first node of the number before, of its second node less its first, the text's length and the
/// text – about 8 bytes a number instead of the 40 of a [`HouseNumber`] beside two node ids (Germany has 17
/// million). In blocks as the extract's blocks gave them (the differences start anew in each), so that they can be
/// read in parallel and their nodes renumbered in place. The texts are those of [`number_text`].
#[derive(Debug, Default)]
pub struct WayNumbers {
    bytes: Vec<u8>,
    /// Where each block starts in `bytes`, its length and its count.
    blocks: Vec<NumberBlock>,
    len: usize,
    /// The first node of the number pushed last (in the current block).
    last: i64,
    /// Whether the next number opens a block (after an append).
    closed: bool,
}

#[derive(Clone, Copy, Debug)]
struct NumberBlock {
    start: u64,
    bytes: u32,
    count: u32,
}

impl WayNumbers {
    fn push(&mut self, a: i64, b: i64, text: &str) {
        if self.blocks.is_empty() || self.closed {
            self.blocks.push(NumberBlock { start: self.bytes.len() as u64, bytes: 0, count: 0 });
            (self.last, self.closed) = (0, false);
        }
        let start = self.bytes.len();
        encode_number(a.wrapping_sub(self.last), b.wrapping_sub(a), text, &mut self.bytes);
        self.last = a;
        let block = self.blocks.last_mut().expect("a block");
        block.bytes += (self.bytes.len() - start) as u32;
        block.count += 1;
        self.len += 1;
    }

    /// Appends another list's blocks.
    fn append(&mut self, other: &mut WayNumbers) {
        let offset = self.bytes.len() as u64;
        self.bytes.append(&mut other.bytes);
        self.blocks.extend(other.blocks.drain(..).map(|b| NumberBlock { start: b.start + offset, ..b }));
        self.len += std::mem::take(&mut other.len);
        self.closed = true;
    }

    fn shrink_to_fit(&mut self) {
        self.bytes.shrink_to_fit();
        self.blocks.shrink_to_fit();
    }

    /// The numbers of a block: first node, second node, text.
    fn block(&self, b: &NumberBlock) -> impl Iterator<Item = (i64, i64, &str)> + '_ {
        let bytes = &self.bytes[b.start as usize..b.start as usize + b.bytes as usize];
        let (mut at, mut last) = (0, 0i64);
        (0..b.count).map(move |_| {
            let a = last.wrapping_add(unzigzag(read_varint(bytes, &mut at)));
            let second = a.wrapping_add(unzigzag(read_varint(bytes, &mut at)));
            let len = bytes[at] as usize;
            let text = std::str::from_utf8(&bytes[at + 1..at + 1 + len]).unwrap_or("");
            at += 1 + len;
            last = a;
            (a, second, text)
        })
    }

    fn iter(&self) -> impl Iterator<Item = (i64, i64, &str)> + '_ {
        self.blocks.iter().flat_map(|b| self.block(b))
    }

    /// Applies `map` to every node, in place: `map` gives each node its rank among the sorted node ids, which lie no
    /// further apart than the ids, so no varint gets longer.
    fn map_nodes(&mut self, map: &(dyn Fn(i64) -> i64 + Sync)) {
        let mut jobs = Vec::with_capacity(self.blocks.len());
        let mut rest = self.bytes.as_mut_slice();
        let mut base = 0u64;
        for b in &mut self.blocks {
            let (_, after) = std::mem::take(&mut rest).split_at_mut((b.start - base) as usize);
            let (mine, after) = after.split_at_mut(b.bytes as usize);
            (rest, base) = (after, b.start + b.bytes as u64);
            jobs.push((b, mine));
        }
        jobs.into_par_iter().for_each(|(b, bytes)| {
            let read = WayNumbers { bytes: bytes.to_vec(), ..WayNumbers::default() };
            let mut out = Vec::with_capacity(bytes.len());
            let mut last = 0i64;
            for (a, second, text) in read.block(&NumberBlock { start: 0, ..*b }) {
                let (a, second) = (map(a), map(second));
                encode_number(a.wrapping_sub(last), second.wrapping_sub(a), text, &mut out);
                last = a;
            }
            assert!(out.len() <= bytes.len(), "a block of house numbers grew when its nodes became ranks");
            bytes[..out.len()].copy_from_slice(&out);
            b.bytes = out.len() as u32;
        });
    }
}

fn encode_number(first: i64, second: i64, text: &str, out: &mut Vec<u8>) {
    for d in [first, second] {
        let mut z = ((d << 1) ^ (d >> 63)) as u64;
        while z >= 0x80 {
            out.push((z as u8) | 0x80);
            z >>= 7;
        }
        out.push(z as u8);
    }
    out.push(text.len() as u8);
    out.extend_from_slice(text.as_bytes());
}

fn unzigzag(z: u64) -> i64 {
    ((z >> 1) as i64) ^ -((z & 1) as i64)
}

fn read_varint(bytes: &[u8], at: &mut usize) -> u64 {
    let (mut v, mut shift) = (0u64, 0);
    loop {
        let b = bytes[*at];
        *at += 1;
        v |= ((b & 0x7f) as u64) << shift;
        if b < 0x80 {
            return v;
        }
        shift += 7;
    }
}

/// What the node pass keeps for labels, per block.
#[derive(Debug, Default)]
pub struct NodeLabels {
    pub points: Vec<PointLabel>,
    pub numbers: HouseNumbers,
}

impl NodeLabels {
    /// A node with tags.
    pub fn node(&mut self, tags: &HashMap<&str, &str>, point: P) {
        if let Some(text) = tags.get("addr:housenumber").and_then(|t| number_text(t)) {
            self.numbers.push(point, text);
        }
        let Some(name) = name(tags) else { return };
        if let Some((class, icon, min_zoom, rank)) = point_spec(tags) {
            // A lake, park or square drawn as a point: its zoom is the kind's middle ground.
            let min_zoom = match by_area(class, icon, 0.0) {
                (0, _) => min_zoom,
                _ => min_zoom.max(150),
            };
            self.points.push(PointLabel { class, icon, min_zoom, rank, point, name: name.into() });
        }
    }

    pub fn append(&mut self, other: &mut NodeLabels) {
        self.points.append(&mut other.points);
        self.numbers.append(&mut other.numbers);
    }
}

/// All labels, with geometry.
#[derive(Debug, Default)]
pub struct Labels {
    pub points: Vec<PointLabel>,
    pub numbers: HouseNumbers,
    pub lines: Vec<LineLabel>,
}

/// A point inside a polygon for its label: the centroid if it lies inside the outer ring (and in no hole), else
/// the middle of the widest stretch inside on the horizontal line through the centroid.
pub fn label_point(rings: &[Vec<P>]) -> Option<P> {
    let outer = rings.first()?;
    let (mut cx, mut cy, mut a) = (0.0, 0.0, 0.0);
    for i in 0..outer.len() {
        let (p, q) = (outer[i], outer[(i + 1) % outer.len()]);
        let cross = p[0] * q[1] - q[0] * p[1];
        a += cross;
        cx += (p[0] + q[0]) * cross;
        cy += (p[1] + q[1]) * cross;
    }
    if a.abs() < 1e-30 {
        return outer.first().copied();
    }
    let c = [cx / (3.0 * a), cy / (3.0 * a)];
    let inside = |p: P| point_in_ring(p, outer) && !rings[1..].iter().any(|h| point_in_ring(p, h));
    if inside(c) {
        return Some(c);
    }
    let mut xs: Vec<f64> = Vec::new();
    for ring in rings {
        for i in 0..ring.len() {
            let (p, q) = (ring[i], ring[(i + 1) % ring.len()]);
            if (p[1] > c[1]) != (q[1] > c[1]) {
                xs.push(p[0] + (c[1] - p[1]) / (q[1] - p[1]) * (q[0] - p[0]));
            }
        }
    }
    xs.sort_by(f64::total_cmp);
    xs.as_chunks::<2>()
        .0
        .iter()
        .max_by(|a, b| (a[1] - a[0]).total_cmp(&(b[1] - b[0])))
        .map(|s| [(s[0] + s[1]) / 2.0, c[1]])
        .or(outer.first().copied())
}

/// Resolves the labels' geometry once node positions are known: joins the ways of a street or river with the same
/// name, places area labels, and adds the multipolygons (`rings` gives the node ids of a relation's member way).
pub fn resolve(
    ways: WayLabels,
    nodes: NodeLabels,
    resolve: &(dyn Fn(&[i64]) -> Option<Vec<P>> + Sync),
    member: &(dyn Fn(i64) -> Option<Vec<i64>> + Sync),
    store: &PointStore,
) -> std::io::Result<Labels> {
    let mut out = Labels { points: nodes.points, numbers: nodes.numbers, lines: Vec::new() };
    let point = |a: i64, b: i64| {
        let p = resolve(&[a, b])?;
        Some([(p[0][0] + p[1][0]) / 2.0, (p[0][1] + p[1][1]) / 2.0])
    };
    // The numbers on ways (tens of millions for a country) go after those on nodes, into one list at its final
    // size, a few blocks at a time; those whose nodes are missing are left out.
    let WayLabels { lines, line_refs, areas, area_refs, multipolygons, numbers: way_numbers } = ways;
    out.numbers.reserve_exact(way_numbers.len);
    for blocks in way_numbers.blocks.chunks(256) {
        let resolved: Vec<HouseNumbers> = blocks
            .par_iter()
            .map(|b| {
                let mut numbers = HouseNumbers::default();
                for (a, b, text) in way_numbers.block(b) {
                    if let Some(p) = point(a, b) {
                        numbers.push(p, text);
                    }
                }
                numbers
            })
            .collect();
        resolved.into_iter().for_each(|mut r| out.numbers.append(&mut r));
    }
    drop(way_numbers);
    let area_label = |(class, icon, zoom, rank): PointSpec, name: &str, rings: &[Vec<P>]| {
        let point = label_point(rings)?;
        let (min_zoom, rank) = match by_area(class, icon, ring_area(&rings[0]).abs()) {
            (0, _) => (zoom, rank),
            by_size => by_size,
        };
        Some(PointLabel { class, icon, min_zoom, rank, point, name: name.into() })
    };
    let area_labels: Vec<PointLabel> = areas
        .par_iter()
        .filter_map(|(spec, name, refs)| area_label(*spec, name, &[resolve(&area_refs.to_vec(*refs))?]))
        .chain(multipolygons.par_iter().filter_map(|(spec, name, members)| {
            let outers: Vec<Vec<i64>> =
                members.iter().filter(|(_, outer)| *outer).filter_map(|(id, _)| member(*id)).collect();
            // The largest outer ring carries the name.
            let ring = assemble(outers)
                .iter()
                .filter_map(|r| resolve(r))
                .max_by(|a, b| ring_area(a).abs().total_cmp(&ring_area(b).abs()))?;
            area_label(*spec, name, &[ring])
        }))
        .collect();
    out.points.extend(area_labels);
    drop(areas);
    drop(area_refs);
    drop(multipolygons);
    // In the order of their keys, so that the labels come out the same in every run.
    let mut groups: BTreeMap<(LineSpec, Box<str>), Vec<Span>> = BTreeMap::new();
    for (spec, name, refs) in lines {
        groups.entry((spec, name)).or_default().push(refs);
    }
    out.lines = groups
        .into_par_iter()
        .map(|(((class, rank, min_zoom), name), ways)| -> std::io::Result<Vec<LineLabel>> {
            let mut out = Vec::new();
            let mut error = Ok(());
            merge_lines_by(
                &ways,
                |s| line_refs.to_vec(*s),
                |refs| {
                    if let Some(points) = resolve(&refs) {
                        match store.put(&points) {
                            Ok(points) => out.push(LineLabel { class, rank, min_zoom, points, name: name.clone() }),
                            Err(e) => error = Err(e),
                        }
                    }
                },
            );
            error.map(|()| out)
        })
        .collect::<std::io::Result<Vec<_>>>()?
        .into_iter()
        .flatten()
        .collect();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tags<'a>(pairs: &[(&'a str, &'a str)]) -> HashMap<&'a str, &'a str> {
        pairs.iter().copied().collect()
    }

    #[test]
    fn names_in_a_language() {
        // The language is global; `xx` is in no other test's tags.
        super::set_language("xx").unwrap();
        assert!(super::set_language("de").is_err() && super::set_language("d e").is_err());
        let tags = HashMap::from([("name", "Frankfurt (Oder)"), ("name:xx", "Frankfurt nad Odrą")]);
        assert_eq!(super::name(&tags), Some("Frankfurt nad Odrą"));
        let tags = HashMap::from([("name", "Cottbus"), ("name:xx", "")]);
        assert_eq!(super::name(&tags), Some("Cottbus"));
        assert_eq!(super::name(&HashMap::from([("name", "")])), None);
    }

    #[test]
    fn kinds() {
        assert_eq!(
            point_spec(&tags(&[("railway", "station"), ("railway:station_category", "1")])),
            Some((Class::Station, Icon::Station, 100, 9))
        );
        assert_eq!(point_spec(&tags(&[("railway", "station"), ("station", "subway")])).map(|s| s.1), Some(Icon::Halt));
        assert_eq!(
            point_spec(&tags(&[("amenity", "place_of_worship"), ("religion", "christian")])).map(|s| s.1),
            Some(Icon::Church)
        );
        assert_eq!(point_spec(&tags(&[("natural", "water"), ("water", "river")])), None);
        assert_eq!(line_spec(&tags(&[("highway", "motorway")])), None);
        assert_eq!(line_spec(&tags(&[("highway", "residential")])), Some((Class::RoadName, Class::Minor as u8, 150)));
    }

    #[test]
    fn road_numbers() {
        let spec = |pairs: &[(&'static str, &'static str)]| ref_spec(&tags(pairs)).map(|(s, t)| (s.1, s.2, t));
        assert_eq!(
            spec(&[("highway", "motorway"), ("ref", "A 1;A 61")]),
            Some((REF_RANK_MOTORWAY, 90, "A 1 / A 61".into()))
        );
        assert_eq!(
            spec(&[("highway", "primary"), ("ref", "B 2;B 5")]),
            Some((REF_RANK_FEDERAL, 110, "B 2 / B 5".into()))
        );
        assert_eq!(spec(&[("highway", "trunk"), ("ref", "B96")]).map(|s| s.2), Some("B96".into()));
        assert_eq!(spec(&[("highway", "primary"), ("ref", "L 40")]), None);
        assert_eq!(spec(&[("highway", "secondary"), ("ref", "L 40;B 101")]).map(|s| s.2), Some("B 101".into()));
        assert_eq!(spec(&[("highway", "secondary"), ("ref", "Bahnhofstraße")]), None);
        assert_eq!(spec(&[("highway", "motorway_link"), ("ref", "A 100")]), None);
        assert_eq!(spec(&[("highway", "residential"), ("ref", "B 1")]), None);
        // A road with a name and a number gets both.
        let mut w = WayLabels::default();
        w.way(&tags(&[("highway", "primary"), ("ref", "B 1"), ("name", "Unter den Linden")]), &[1, 2]);
        assert_eq!(w.counts().0, 2);
    }

    #[test]
    fn zoom_by_area() {
        // The Müggelsee: about 7.4 km² at 52.4° N.
        let side = 2720.0 / (40_075_016.0 * 52.4f64.to_radians().cos());
        let (zoom, _) = by_area(Class::WaterName, Icon::None, side * side);
        assert!((105..=112).contains(&zoom), "{zoom}");
        assert_eq!(by_area(Class::WaterName, Icon::None, 1e-20).0, 160);
    }

    #[test]
    fn label_point_inside_u_shape() {
        // A U open to the top: the centroid falls into the gap.
        let ring = vec![[0.0, 0.0], [1.0, 0.0], [1.0, 3.0], [3.0, 3.0], [3.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0]];
        let p = label_point(std::slice::from_ref(&ring)).unwrap();
        assert!(point_in_ring(p, &ring), "{p:?}");
    }

    #[test]
    fn way_numbers_by_blocks() {
        // Two blocks, as two parts of the way pass; ids far apart and one beyond 2³².
        let mut all = WayNumbers::default();
        let mut part = WayNumbers::default();
        part.push(10, 14, "1");
        part.push(5_000_000_000, 4_999_999_990, "12a");
        all.append(&mut part);
        let mut part = WayNumbers::default();
        part.push(7, 8, "7-9");
        all.append(&mut part);
        all.append(&mut WayNumbers::default());
        all.shrink_to_fit();
        let list = |w: &WayNumbers| w.iter().map(|(a, b, t)| (a, b, t.to_string())).collect::<Vec<_>>();
        let expected = vec![(10, 14, "1".into()), (5_000_000_000, 4_999_999_990, "12a".into()), (7, 8, "7-9".into())];
        assert_eq!((list(&all), all.len, all.blocks.len()), (expected, 3, 2));
        // Ranks in place.
        let ranks = [7, 8, 10, 14, 4_999_999_990, 5_000_000_000];
        all.map_nodes(&|id| ranks.iter().position(|r| *r == id).unwrap() as i64);
        assert_eq!(list(&all), vec![(2, 3, "1".into()), (5, 4, "12a".into()), (0, 1, "7-9".into())]);
    }

    #[test]
    fn house_number_round_trip() {
        assert_eq!(size_of::<HouseNumber>(), 16);
        let mut numbers = HouseNumbers::default();
        numbers.push([0.25, 0.75], number_text(" 12a ").unwrap());
        let mut more = HouseNumbers::default();
        more.push([0.5, 0.5], number_text("1234567").unwrap());
        more.push([0.5, 0.5], number_text("12345678").unwrap());
        more.push([0.5, 0.5], number_text("123456789012345").unwrap());
        numbers.append(&mut more);
        let texts: Vec<&str> = (0..numbers.len()).map(|i| numbers.text(i)).collect();
        assert_eq!(texts, ["12a", "1234567", "12345678", "123456789012345"]);
        assert_eq!(numbers.long(), 2);
        assert!((numbers.list()[0].point()[0] - 0.25).abs() < 1e-9);
        assert!(number_text("1234567890123456").is_none() && number_text("  ").is_none());
    }
}
