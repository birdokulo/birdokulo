// SPDX-License-Identifier: AGPL-3.0-or-later
//! The index and forward geocoding (spec § 5.3, § 5.4). [`Index`] is built in memory from addresses in the
//! intermediate format; written out, it becomes an index file read by [`crate::frozen::Frozen`] (spec § 7.2). The
//! search is the same for both: it reads through [`Store`].

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};

use crate::{
    housenumber::{HouseNumber, HouseNumbers},
    normalize::{distance, key, tolerance},
    query::{Reading, readings},
};

/// One address of a source, in the intermediate format (spec § 7.2).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Record {
    /// `osm`, or the official source (e.g. `be`, `bb`).
    pub source: String,
    /// The street as the source writes it.
    pub street: String,
    /// The house number as the source writes it.
    pub housenumber: String,
    /// Five digits, or empty.
    pub postcode: String,
    /// The place as the source writes it.
    pub place: String,
    /// The district, or empty.
    pub district: String,
    /// The municipality's official key (*Amtlicher Gemeindeschlüssel*, 8 digits), or empty where unknown: two places
    /// of the same name are told apart by it (spec § 7.2).
    pub area: String,
    /// WGS 84.
    pub lon: f64,
    /// WGS 84.
    pub lat: f64,
}

/// How good a result is (spec § 5.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Quality {
    /// The house number exists in a source.
    Exact,
    /// Every house number of a block or list exists.
    Block,
    /// Some house numbers of a block or list exist.
    PartialBlock,
    /// The number does not exist; its coordinate lies between neighbours on the same side.
    Interpolated,
    /// Only the street was found.
    Street,
    /// Only the place or district was found – the query names nothing more.
    Place,
}

/// One result of a search.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Hit {
    /// The address in one line.
    pub label: String,
    /// The street as the source writes it.
    pub street: String,
    /// The house numbers found.
    pub housenumbers: Vec<String>,
    /// House numbers asked for and not found.
    pub missing: Vec<String>,
    /// The postcode, if the found addresses share one.
    pub postcode: Option<String>,
    /// The place.
    pub place: String,
    /// The district, if there is one.
    pub district: Option<String>,
    /// WGS 84.
    pub lat: f64,
    /// WGS 84.
    pub lon: f64,
    /// How good the result is.
    pub quality: Quality,
    /// 0 to 1; the quality is what to check.
    pub score: f64,
    /// Where the found addresses come from; `interpolated` first where the coordinate is estimated from them.
    pub sources: Vec<String>,
    /// What the sources' licences ask an answer to say (spec § 7.3).
    pub attribution: Vec<String>,
    /// How many addresses the place has: for ranking, not part of the answer.
    #[serde(skip)]
    pub place_size: usize,
    /// How the query was matched, so that several layers can choose as one index would.
    #[serde(skip)]
    pub(crate) matched: Matched,
}

/// How a hit was matched: which reading of the query (the same for every layer) and how many typing errors in its
/// place and street.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Matched {
    pub(crate) reading: usize,
    pub(crate) place_errors: usize,
    pub(crate) street_errors: usize,
}

/// One house of a street: a coordinate and its sources. Postcodes and sources are kept once in [`Tables`] and named
/// here by number, which keeps a house small (a state has millions).
#[derive(Debug, Clone)]
pub(crate) struct House {
    /// Index into [`Tables::postcodes`]; 0 is none.
    pub(crate) postcode: u32,
    pub(crate) lon: f64,
    pub(crate) lat: f64,
    /// One bit per entry of [`Tables::sources`].
    pub(crate) sources: u32,
    pub(crate) official: bool,
}

/// The strings many houses share.
#[derive(Debug)]
pub(crate) struct Tables {
    pub(crate) postcodes: Vec<String>,
    postcode_ids: HashMap<String, u32>,
    pub(crate) sources: Vec<String>,
}

impl Default for Tables {
    fn default() -> Self {
        Tables { postcodes: vec![String::new()], postcode_ids: HashMap::new(), sources: Vec::new() }
    }
}

impl Tables {
    fn postcode(&mut self, text: &str) -> u32 {
        if text.is_empty() {
            return 0;
        }
        if let Some(id) = self.postcode_ids.get(text) {
            return *id;
        }
        let id = self.postcodes.len() as u32;
        self.postcodes.push(text.to_owned());
        self.postcode_ids.insert(text.to_owned(), id);
        id
    }

    /// The bit of a source; at most 32 sources.
    fn source(&mut self, name: &str) -> u32 {
        let at = match self.sources.iter().position(|s| s == name) {
            Some(at) => at,
            None => {
                assert!(self.sources.len() < 32, "more than 32 sources");
                self.sources.push(name.to_owned());
                self.sources.len() - 1
            }
        };
        1 << at
    }
}

/// The names of the sources whose bits are set.
pub(crate) fn source_names<'a>(sources: impl IntoIterator<Item = &'a str>, bits: u32) -> Vec<String> {
    sources.into_iter().enumerate().filter(|(i, _)| bits & (1 << i) != 0).map(|(_, s)| s.to_owned()).collect()
}

/// Roughly the distance in metres between two coordinates – enough to tell neighbours from namesakes.
fn metres(a: (f64, f64), b: (f64, f64)) -> f64 {
    let dy = (a.0 - b.0) * 111_320.0;
    let dx = (a.1 - b.1) * 111_320.0 * a.0.to_radians().cos();
    (dx * dx + dy * dy).sqrt()
}

/// How far an address may lie from a house of the same street name and number to count as the same house.
const SAME_HOUSE: f64 = 300.0;

#[derive(Debug, Clone)]
pub(crate) struct Street {
    pub(crate) name: String,
    pub(crate) key: String,
    pub(crate) place: String,
    pub(crate) place_key: String,
    pub(crate) district: String,
    /// The municipality's official key, or empty.
    pub(crate) area: String,
    pub(crate) houses: BTreeMap<HouseNumber, House>,
}

impl Street {
    /// The key of its place for [`Index::place_sizes`]: two places of one name are two places.
    pub(crate) fn place_id(&self) -> String {
        format!("{}\u{1f}{}", self.place_key, self.area)
    }
}

/// Whether two municipality keys can name the same place: equal, or one unknown.
fn same_area(a: &str, b: &str) -> bool {
    a.is_empty() || b.is_empty() || a == b
}

/// Words that alone are no part of a street name worth matching.
const STREET_WORDS: [&str; 12] =
    ["strasse", "weg", "allee", "platz", "chaussee", "damm", "ring", "gasse", "ufer", "markt", "steig", "pfad"];

/// Whether a key is the end of a street's name from a word on – not the whole name, not just "Straße".
fn ends_with(name: &str, name_key: &str, wanted: &str) -> bool {
    if wanted.len() < 6 || STREET_WORDS.contains(&wanted) || !name_key.ends_with(wanted) || name_key == wanted {
        return false;
    }
    let mut words = name.match_indices([' ', '-']).map(|(at, _)| &name[at + 1..]);
    words.any(|rest| key(rest) == wanted)
}

/// A street as the search reads it, from either store; its houses in house-number order.
#[derive(Debug)]
pub(crate) struct StreetView<'a> {
    pub(crate) name: &'a str,
    pub(crate) place: &'a str,
    pub(crate) district: &'a str,
    pub(crate) houses: Vec<(HouseNumber, House)>,
}

impl StreetView<'_> {
    fn has(&self, number: &HouseNumber) -> bool {
        self.houses.binary_search_by(|(n, _)| n.cmp(number)).is_ok()
    }

    fn centre(&self) -> (f64, f64) {
        let n = self.houses.len().max(1) as f64;
        let (lon, lat) = self.houses.iter().fold((0.0, 0.0), |(x, y), (_, h)| (x + h.lon, y + h.lat));
        (lon / n, lat / n)
    }
}

/// What the search reads: the in-memory [`Index`] or an index file. Street ids are positions, lists of them sorted.
pub(crate) trait Store {
    /// The streets with exactly this key.
    fn streets_by_key(&self, key: &str) -> Vec<usize>;
    /// The streets whose key lies within `max` typing errors of `wanted`, with their errors.
    fn streets_within(&self, wanted: &str, max: usize) -> Vec<(usize, usize)>;
    /// The streets of a place or district key.
    fn streets_by_place(&self, key: &str) -> Option<Vec<usize>>;
    /// The streets of the place or district keys closest to `wanted` within `max` errors, with the errors.
    fn places_within(&self, wanted: &str, max: usize) -> Option<(Vec<usize>, usize)>;
    /// The streets with addresses in a postcode.
    fn streets_by_postcode(&self, postcode: &str) -> Option<Vec<usize>>;
    /// A street's name and key, without its houses.
    fn street_name(&self, id: usize) -> (&str, &str);
    /// A street with its houses.
    fn street(&self, id: usize) -> StreetView<'_>;
    /// How many addresses the street's place has, for ranking.
    fn place_size(&self, id: usize) -> usize;
    /// A postcode by its number; 0 is none.
    fn postcode(&self, id: u32) -> &str;
    /// Whether any address has a postcode.
    fn has_postcodes(&self) -> bool;
    /// The sources whose bits are set.
    fn sources(&self, bits: u32) -> Vec<String>;
}

/// Keeps the closest matches: a smaller error replaces, an equal one adds.
pub(crate) fn closest(best: &mut Option<(Vec<usize>, usize)>, ids: impl IntoIterator<Item = usize>, errors: usize) {
    match best {
        Some((found, e)) if *e == errors => found.extend(ids),
        Some((_, e)) if *e < errors => {}
        _ => *best = Some((ids.into_iter().collect(), errors)),
    }
}

/// Forward geocoding over any index.
pub trait Geocoder {
    /// The best `limit` results for free text, the best first.
    fn search(&self, query: &str, limit: usize) -> Vec<Hit>;
    /// How many streets and addresses it holds.
    fn size(&self) -> (usize, usize);
}

/// Streets, places and postcodes, with the keys to find them.
#[derive(Debug, Default)]
pub struct Index {
    pub(crate) streets: Vec<Street>,
    /// (place key, municipality key, district key, street key) → street.
    ids: HashMap<(String, String, String, String), usize>,
    pub(crate) by_key: HashMap<String, Vec<usize>>,
    /// Place and district keys → streets.
    pub(crate) by_place: HashMap<String, Vec<usize>>,
    pub(crate) by_postcode: HashMap<String, Vec<usize>>,
    pub(crate) addresses: usize,
    pub(crate) tables: Tables,
    /// Addresses per place, for ranking: by [`Street::place_id`].
    pub(crate) place_sizes: HashMap<String, usize>,
}

/// The longest query, in characters.
pub const QUERY_MAX: usize = 200;

impl Index {
    /// An empty index.
    pub fn new() -> Self {
        Self::default()
    }

    /// How many streets and addresses it holds.
    pub fn size(&self) -> (usize, usize) {
        (self.streets.len(), self.addresses)
    }

    /// Adds an address. A house number like `79/81` or `7-9` in a source adds each of its houses. Where official data
    /// and OpenStreetMap name the same house, it is kept once with both sources and the official coordinate
    /// (spec § 7.2). An address without a valid house number or street is skipped; the answer says so.
    pub fn add(&mut self, record: &Record) -> bool {
        let Some(numbers) = HouseNumbers::parse(&record.housenumber) else { return false };
        let members = match &numbers {
            HouseNumbers::One(one) => vec![one.clone()],
            HouseNumbers::List(list) => list.clone(),
            HouseNumbers::Block(..) => numbers.required(),
        };
        let street_key = key(&record.street);
        if street_key.is_empty() {
            return false;
        }
        let id_key = (key(&record.place), record.area.clone(), key(&record.district), street_key.clone());
        let id = match self.street_for(&id_key, &members[0], record) {
            Some(id) => id,
            None => {
                let id = self.streets.len();
                self.streets.push(Street {
                    name: record.street.clone(),
                    key: street_key.clone(),
                    place: record.place.clone(),
                    place_key: id_key.0.clone(),
                    district: record.district.clone(),
                    area: record.area.clone(),
                    houses: BTreeMap::new(),
                });
                self.ids.insert(id_key.clone(), id);
                self.by_key.entry(street_key).or_default().push(id);
                self.by_place.entry(id_key.0.clone()).or_default().push(id);
                if let Some(short) = short_place(&record.place) {
                    let short = key(short);
                    if !short.is_empty() && short != id_key.0 {
                        self.by_place.entry(short).or_default().push(id);
                    }
                }
                if !id_key.2.is_empty() {
                    self.by_place.entry(id_key.2.clone()).or_default().push(id);
                }
                id
            }
        };
        if !record.postcode.is_empty() {
            let streets = self.by_postcode.entry(record.postcode.clone()).or_default();
            if !streets.contains(&id) {
                streets.push(id);
            }
        }
        let official = record.source != "osm";
        let source = self.tables.source(&record.source);
        let postcode = self.tables.postcode(&record.postcode);
        let place_id = self.streets[id].place_id();
        let street = &mut self.streets[id];
        for number in members {
            match street.houses.get_mut(&number) {
                Some(house) => {
                    house.sources |= source;
                    if official && !house.official {
                        (house.lon, house.lat, house.official) = (record.lon, record.lat, true);
                    }
                    if house.postcode == 0 {
                        house.postcode = postcode;
                    }
                }
                None => {
                    self.addresses += 1;
                    *self.place_sizes.entry(place_id.clone()).or_default() += 1;
                    let house = House { postcode, lon: record.lon, lat: record.lat, sources: source, official };
                    street.houses.insert(number, house);
                }
            }
        }
        true
    }

    /// The street a record belongs to, if it exists. An OpenStreetMap address, or one without a district, first joins
    /// a street of the same name and place that has the same house number close by – OpenStreetMap's `addr:suburb` is
    /// often missing or names the borough rather than the official locality. Otherwise the street with the same
    /// place, district and name; and a record without district joins the only street of that name in its place.
    fn street_for(
        &self,
        id_key: &(String, String, String, String),
        number: &HouseNumber,
        record: &Record,
    ) -> Option<usize> {
        let (place, area, district, street) = id_key;
        let same = || {
            self.by_key.get(street).into_iter().flatten().copied().filter(|id| {
                let s = &self.streets[*id];
                s.place_key == *place && same_area(&s.area, area)
            })
        };
        if record.source == "osm" || district.is_empty() {
            let near = same().find(|id| {
                self.streets[*id]
                    .houses
                    .get(number)
                    .is_some_and(|h| metres((h.lat, h.lon), (record.lat, record.lon)) < SAME_HOUSE)
            });
            if near.is_some() {
                return near;
            }
        }
        if let Some(id) = self.ids.get(id_key) {
            return Some(*id);
        }
        let mut all = same();
        match (district.is_empty(), all.next(), all.next()) {
            (true, Some(only), None) => Some(only),
            _ => None,
        }
    }

    /// Forward geocoding of free text: the best `limit` results, the best first.
    pub fn search(&self, query: &str, limit: usize) -> Vec<Hit> {
        search(self, query, limit)
    }

    /// The index file (spec § 7.2) of this index.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::new();
        crate::frozen::write(self, &mut bytes).expect("writing to memory does not fail");
        bytes
    }

    /// Writes it as an index file to `out`, without building the file in memory first; returns the bytes written.
    pub fn write_to(&self, out: &mut impl std::io::Write) -> std::io::Result<u64> {
        crate::frozen::write(self, out)
    }
}

impl Geocoder for Index {
    fn search(&self, query: &str, limit: usize) -> Vec<Hit> {
        search(self, query, limit)
    }

    fn size(&self) -> (usize, usize) {
        Index::size(self)
    }
}

impl Store for Index {
    fn streets_by_key(&self, key: &str) -> Vec<usize> {
        self.by_key.get(key).cloned().unwrap_or_default()
    }

    fn streets_within(&self, wanted: &str, max: usize) -> Vec<(usize, usize)> {
        let mut found = Vec::new();
        for (k, ids) in &self.by_key {
            if let Some(d) = distance(wanted, k, max) {
                found.extend(ids.iter().map(|id| (*id, d)));
            }
        }
        found
    }

    fn streets_by_place(&self, key: &str) -> Option<Vec<usize>> {
        self.by_place.get(key).cloned()
    }

    fn places_within(&self, wanted: &str, max: usize) -> Option<(Vec<usize>, usize)> {
        let mut best = None;
        for (k, ids) in &self.by_place {
            if let Some(d) = distance(wanted, k, max) {
                closest(&mut best, ids.iter().copied(), d);
            }
        }
        best
    }

    fn streets_by_postcode(&self, postcode: &str) -> Option<Vec<usize>> {
        self.by_postcode.get(postcode).cloned()
    }

    fn street_name(&self, id: usize) -> (&str, &str) {
        (&self.streets[id].name, &self.streets[id].key)
    }

    fn street(&self, id: usize) -> StreetView<'_> {
        let street = &self.streets[id];
        StreetView {
            name: &street.name,
            place: &street.place,
            district: &street.district,
            houses: street.houses.iter().map(|(n, h)| (n.clone(), h.clone())).collect(),
        }
    }

    fn place_size(&self, id: usize) -> usize {
        self.place_sizes.get(&self.streets[id].place_id()).copied().unwrap_or(0)
    }

    fn postcode(&self, id: u32) -> &str {
        &self.tables.postcodes[id as usize]
    }

    fn has_postcodes(&self) -> bool {
        self.tables.postcodes.len() > 1
    }

    fn sources(&self, bits: u32) -> Vec<String> {
        source_names(self.tables.sources.iter().map(String::as_str), bits)
    }
}

/// Streets by key – exact, else within the typing tolerance – among `among`, or among all. With their errors.
fn streets(store: &impl Store, wanted: &str, among: Option<&[usize]>) -> Vec<(usize, usize)> {
    let found: Vec<_> = store
        .streets_by_key(wanted)
        .into_iter()
        .filter(|id| among.is_none_or(|a| a.binary_search(id).is_ok()))
        .map(|id| (id, 0))
        .collect();
    if !found.is_empty() {
        return found;
    }
    let max = tolerance(wanted);
    match among {
        Some(ids) => {
            let mut found: Vec<_> =
                ids.iter().filter_map(|id| distance(wanted, store.street_name(*id).1, max).map(|d| (*id, d))).collect();
            // A part of the name: "Rathenaustraße" for "Walther-Rathenau-Straße" – counted as one error.
            if found.is_empty() {
                found = ids
                    .iter()
                    .filter(|id| {
                        let (name, name_key) = store.street_name(**id);
                        ends_with(name, name_key, wanted)
                    })
                    .map(|id| (*id, 1))
                    .collect();
            }
            found
        }
        None => store.streets_within(wanted, max),
    }
}

/// The streets of a place or district – exact key, else within the typing tolerance.
fn place(store: &impl Store, wanted: &str) -> Option<(Vec<usize>, usize)> {
    match store.streets_by_place(wanted) {
        Some(ids) => Some((ids, 0)),
        None => store.places_within(wanted, tolerance(wanted)),
    }
}

/// Forward geocoding of free text: the best `limit` results, the best first.
pub(crate) fn search(store: &impl Store, query: &str, limit: usize) -> Vec<Hit> {
    let query: String = query.chars().take(QUERY_MAX).collect();
    let mut hits: Vec<(Hit, usize)> = Vec::new();
    for (n, reading) in readings(&query).iter().enumerate() {
        // The natural readings come first. Where one of them found the house without a typing error, the others –
        // splits not at a comma or the house number – cannot do better; each costs typing-error automata of several
        // milliseconds (a long query had ten readings and took 160 ms).
        if !reading.natural
            && hits.iter().any(|(h, _)| {
                matches!(h.quality, Quality::Exact | Quality::Block)
                    && h.matched.street_errors == 0
                    && h.matched.place_errors == 0
            })
        {
            break;
        }
        for (mut hit, street) in resolve(store, reading) {
            hit.matched.reading = n;
            // One result per street and answer: the best reading wins.
            match hits.iter_mut().find(|(h, s)| *s == street && h.housenumbers == hit.housenumbers) {
                Some((best, _)) if best.score >= hit.score => {}
                Some(best) => *best = (hit, street),
                None => hits.push((hit, street)),
            }
        }
    }
    // Among equally good answers, the bigger place first: without a place, the Bismarckstraße of a city before that
    // of a village (spec § 5.4). Namesakes within one place stay in label order – how many houses a street has says
    // nothing about which one is meant; OPEN: an importance, e.g. from the road class.
    let mut hits: Vec<Hit> = hits.into_iter().map(|(hit, _)| hit).collect();
    hits.extend(places(store, &query));
    rank(&mut hits);
    hits.truncate(limit);
    hits
}

/// Where the street and place answers stand: one step, ordered by score among each other – "Potsdam" is the city
/// before a street of that name in a village, "Falkensee" the town before a "Harkensee" one typing error away.
fn step(quality: Quality) -> Quality {
    if quality == Quality::Place { Quality::Street } else { quality }
}

/// The best first: by quality, score, then the bigger place.
pub(crate) fn rank(hits: &mut [Hit]) {
    hits.sort_by(|a, b| {
        step(a.quality)
            .cmp(&step(b.quality))
            .then(b.score.total_cmp(&a.score))
            .then(b.place_size.cmp(&a.place_size))
            .then(a.label.cmp(&b.label))
    });
}

fn resolve(store: &impl Store, reading: &Reading) -> Vec<(Hit, usize)> {
    let street_key = key(&reading.street);
    if street_key.is_empty() {
        return Vec::new();
    }
    // Narrow down by place and postcode; a place or postcode that does not exist rules the reading out.
    let mut among: Option<Vec<usize>> = None;
    let mut place_errors = 0;
    if !reading.place.is_empty() {
        let Some((mut ids, errors)) = place(store, &key(&reading.place)) else { return Vec::new() };
        ids.sort_unstable();
        ids.dedup();
        among = Some(ids);
        place_errors = errors;
    }
    // A layer without postcodes (most official data, spec § 7.1) answers by the place alone; without a place it
    // cannot tell where the postcode lies and keeps out.
    let postcode = reading.postcode.as_ref().filter(|_| store.has_postcodes() || among.is_none());
    if let Some(postcode) = postcode {
        let Some(mut ids) = store.streets_by_postcode(postcode) else { return Vec::new() };
        ids.sort_unstable();
        among = Some(match among {
            Some(a) => a.into_iter().filter(|id| ids.binary_search(id).is_ok()).collect(),
            None => ids,
        });
    }
    let mut out = Vec::new();
    for (id, errors) in streets(store, &street_key, among.as_deref()) {
        let mut hit = answer(&store.street(id), reading.numbers.as_ref(), store);
        hit.place_size = store.place_size(id);
        hit.matched.place_errors = place_errors;
        hit.matched.street_errors = errors;
        let base = match hit.quality {
            Quality::Exact => 1.0,
            Quality::Block => 0.98,
            Quality::PartialBlock => 0.9,
            Quality::Interpolated => 0.8,
            Quality::Street if reading.numbers.is_none() => 0.75,
            Quality::Street | Quality::Place => 0.6,
        };
        let natural = if reading.natural { 0.0 } else { 0.05 };
        let errors = (errors + place_errors) as f64 * 0.05;
        hit.score = ((base - natural - errors) * 100.0_f64).round().max(0.0) / 100.0;
        out.push((hit, id));
    }
    out
}

/// Parts of one place closer than this, centre to centre, are one place.
const SAME_PLACE: f64 = 15_000.0;
/// How many times bigger a namesake must be for a place known only to OpenStreetMap to count as a mistake.
const STRAY: usize = 100;

/// The addresses of a place found so far.
#[derive(Debug, Default)]
struct PlaceSum {
    place: String,
    district: String,
    size: usize,
    lon: f64,
    lat: f64,
    n: usize,
    bits: u32,
}

impl PlaceSum {
    fn centre(&self) -> (f64, f64) {
        let n = self.n.max(1) as f64;
        (self.lon / n, self.lat / n)
    }

    fn metres(&self, other: &Self) -> f64 {
        let ((x1, y1), (x2, y2)) = (self.centre(), other.centre());
        let lat = (y1 + y2).to_radians() / 2.0;
        let (dx, dy) = ((x1 - x2).to_radians() * lat.cos(), (y1 - y2).to_radians());
        (dx * dx + dy * dy).sqrt() * 6_371_000.0
    }

    fn join(&mut self, other: Self) {
        (self.lon, self.lat, self.n, self.bits) =
            (self.lon + other.lon, self.lat + other.lat, self.n + other.n, self.bits | other.bits);
        self.size += other.size;
    }
}

/// The reading index of place answers in [`Matched`]: apart from every reading of a street.
pub(crate) const PLACE_READING: usize = usize::MAX;

/// At most this many streets of a place give its centre and sources – enough for a mean, quick for Berlin.
const PLACE_SAMPLE: usize = 1000;

/// A query that is only a place or district (and perhaps a postcode): the places it names, each at the mean of its
/// addresses. An exact name scores above a street without a house number (0.75), one typing error below it.
fn places(store: &impl Store, query: &str) -> Vec<Hit> {
    let mut words: Vec<&str> = query.split(|c: char| c.is_whitespace() || c == ',').filter(|w| !w.is_empty()).collect();
    let postcode =
        words.iter().position(|w| w.len() == 5 && w.bytes().all(|b| b.is_ascii_digit())).map(|at| words.remove(at));
    let text = words.join(" ");
    let wanted = key(&text);
    if wanted.is_empty() || text.chars().any(|c| c.is_ascii_digit()) {
        return Vec::new();
    }
    let Some((mut ids, errors)) = place(store, &wanted) else { return Vec::new() };
    if let Some(postcode) = postcode.filter(|_| store.has_postcodes()) {
        let Some(within) = store.streets_by_postcode(postcode) else { return Vec::new() };
        ids.retain(|id| within.binary_search(id).is_ok());
    }
    ids.sort_unstable();
    ids.dedup();
    // Streets of one municipality share its size: a first grouping (OPEN: the municipality key in the index file).
    let mut groups: Vec<((String, String, usize), Vec<usize>)> = Vec::new();
    for id in ids {
        let street = store.street(id);
        let district = if key(street.district) == wanted { street.district.to_owned() } else { String::new() };
        let group = (street.place.to_owned(), district, store.place_size(id));
        match groups.iter_mut().find(|(g, _)| *g == group) {
            Some((_, members)) => members.push(id),
            None => groups.push((group, vec![id])),
        }
    }
    // Each group's addresses (a sample of its streets): sums of coordinates, count, sources.
    let mut found: Vec<PlaceSum> = groups
        .into_iter()
        .map(|((place, district, size), members)| {
            let every = members.len().div_ceil(PLACE_SAMPLE).max(1);
            let mut sum = PlaceSum { place, district, size, ..PlaceSum::default() };
            for &id in members.iter().step_by(every) {
                for (_, house) in store.street(id).houses {
                    (sum.lon, sum.lat, sum.n, sum.bits) =
                        (sum.lon + house.lon, sum.lat + house.lat, sum.n + 1, sum.bits | house.sources);
                }
            }
            sum
        })
        .collect();
    // Groups of one name close together are one place – addresses without a municipality key, a city's parts; the two
    // Altdorf of Baden-Württemberg, 20 km apart, stay two.
    let mut merged = true;
    while merged {
        merged = false;
        'pairs: for i in 0..found.len() {
            for j in i + 1..found.len() {
                let (a, b) = (&found[i], &found[j]);
                if a.place == b.place && a.district == b.district && a.metres(b) <= SAME_PLACE {
                    let b = found.remove(j);
                    found[i].join(b);
                    merged = true;
                    break 'pairs;
                }
            }
        }
    }
    // A few addresses that only OpenStreetMap puts in a place far away – `addr:city=Hamburg` near Lübeck – are a
    // mistake, not a namesake: dropped beside a namesake a hundred times bigger.
    let osm_only = |bits: u32| store.sources(bits) == ["osm"];
    let strays: Vec<bool> = found
        .iter()
        .map(|a| {
            osm_only(a.bits)
                && found.iter().any(|b| b.place == a.place && b.district == a.district && b.size >= a.size * STRAY)
        })
        .collect();
    let mut stray = strays.into_iter();
    found.retain(|_| !stray.next().unwrap_or(false));
    found
        .into_iter()
        .map(|PlaceSum { place, district, size, lon, lat, n, bits }| {
            let n = n.max(1) as f64;
            let sources = store.sources(bits);
            Hit {
                label: if district.is_empty() { place.clone() } else { format!("{district}, {place}") },
                street: String::new(),
                housenumbers: Vec::new(),
                missing: Vec::new(),
                postcode: None,
                district: (!district.is_empty()).then_some(district),
                place,
                lat: lat / n,
                lon: lon / n,
                quality: Quality::Place,
                score: ((0.85 - errors as f64 * 0.15) * 100.0_f64).round().max(0.0) / 100.0,
                attribution: crate::attribution::attributions(&sources),
                sources,
                place_size: size,
                matched: Matched { reading: PLACE_READING, place_errors: errors, street_errors: 0 },
            }
        })
        .collect()
}

/// The answer a street gives to the house numbers asked for.
fn answer(street: &StreetView, numbers: Option<&HouseNumbers>, store: &impl Store) -> Hit {
    // `5-12` on a street with the sub-number 5/12 (Hamburg) asks for that house, not for a block.
    let sub = match numbers {
        Some(HouseNumbers::Block(from, to)) if from.is_plain() && to.is_plain() => {
            Some(HouseNumber { number: from.number, suffix: format!("/{}", to.number) }).filter(|n| street.has(n))
        }
        _ => None,
    }
    .map(HouseNumbers::One);
    let numbers = sub.as_ref().or(numbers);
    let mut hit = Hit {
        label: String::new(),
        street: street.name.to_owned(),
        housenumbers: Vec::new(),
        missing: Vec::new(),
        postcode: None,
        place: street.place.to_owned(),
        district: (!street.district.is_empty()).then(|| street.district.to_owned()),
        lat: 0.0,
        lon: 0.0,
        quality: Quality::Street,
        score: 0.0,
        sources: Vec::new(),
        attribution: Vec::new(),
        place_size: 0,
        matched: Matched::default(),
    };
    let found: Vec<&(HouseNumber, House)> = match numbers {
        Some(wanted) => street.houses.iter().filter(|(n, _)| wanted.contains(n)).collect(),
        None => Vec::new(),
    };
    if let Some(wanted) = numbers.filter(|_| !found.is_empty()) {
        hit.missing = wanted.required().iter().filter(|n| !street.has(n)).map(ToString::to_string).collect();
        hit.quality = match (wanted, hit.missing.is_empty()) {
            (HouseNumbers::One(_), _) => Quality::Exact,
            (_, true) => Quality::Block,
            (_, false) => Quality::PartialBlock,
        };
        let n = found.len() as f64;
        hit.lon = found.iter().map(|(_, h)| h.lon).sum::<f64>() / n;
        hit.lat = found.iter().map(|(_, h)| h.lat).sum::<f64>() / n;
        hit.housenumbers = found.iter().map(|(n, _)| n.to_string()).collect();
        let mut postcodes: Vec<&str> =
            found.iter().map(|(_, h)| store.postcode(h.postcode)).filter(|p| !p.is_empty()).collect();
        postcodes.dedup();
        hit.postcode = (postcodes.len() == 1).then(|| postcodes[0].to_owned());
        let bits = found.iter().fold(0, |bits, (_, house)| bits | house.sources);
        hit.sources = store.sources(bits);
    } else if let Some(HouseNumbers::One(one)) = numbers
        && let Some((lon, lat, postcode, bits)) = interpolate(street, one, store)
    {
        hit.quality = Quality::Interpolated;
        (hit.lon, hit.lat) = (lon, lat);
        hit.housenumbers = vec![one.to_string()];
        hit.postcode = postcode;
        hit.sources = std::iter::once("interpolated".to_owned()).chain(store.sources(bits)).collect();
    }
    if hit.quality == Quality::Street {
        (hit.lon, hit.lat) = street.centre();
        let bits = street.houses.iter().fold(0, |bits, (_, house)| bits | house.sources);
        hit.sources = store.sources(bits);
        if let Some(wanted) = numbers {
            hit.missing = wanted.required().iter().map(ToString::to_string).collect();
        }
    }
    let numbers = match (hit.quality, numbers) {
        (Quality::Street | Quality::Place, _) | (_, None) => String::new(),
        (_, Some(wanted)) => format!(" {wanted}"),
    };
    let postcode = hit.postcode.as_deref().map_or(String::new(), |p| format!("{p} "));
    hit.label = format!("{}{numbers}, {postcode}{}", street.name, street.place);
    hit.attribution = crate::attribution::attributions(&hit.sources);
    hit
}

/// A coordinate between the nearest plain house numbers below and above on the same side.
fn interpolate(
    street: &StreetView,
    wanted: &HouseNumber,
    store: &impl Store,
) -> Option<(f64, f64, Option<String>, u32)> {
    let side = |(n, _): &&(HouseNumber, House)| n.is_plain() && n.number % 2 == wanted.number % 2;
    let (below, a) = street.houses.iter().filter(side).rfind(|(n, _)| n.number < wanted.number)?;
    let (above, b) = street.houses.iter().filter(side).find(|(n, _)| n.number > wanted.number)?;
    let t = f64::from(wanted.number - below.number) / f64::from(above.number - below.number);
    let postcode = (a.postcode == b.postcode && a.postcode != 0).then(|| store.postcode(a.postcode).to_owned());
    Some((a.lon + (b.lon - a.lon) * t, a.lat + (b.lat - a.lat) * t, postcode, a.sources | b.sources))
}

/// The part of a place's name people often leave out: "Lübben (Spreewald)", "Lübbenau/Spreewald", "Frankfurt
/// (Oder)", "Frankfurt am Main", "Mülheim an der Ruhr", "Freiburg im Breisgau" are also found by the first part.
fn short_place(place: &str) -> Option<&str> {
    if let Some(at) = place.find(['(', '/']) {
        return Some(place[..at].trim_end());
    }
    [" am ", " an der ", " an ", " im ", " in der ", " in ", " ob der ", " bei ", " vor der "]
        .iter()
        .filter_map(|joint| place.find(joint))
        .min()
        .map(|at| &place[..at])
}

#[cfg(test)]
mod tests;
