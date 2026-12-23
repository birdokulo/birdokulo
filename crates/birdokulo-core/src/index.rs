// SPDX-License-Identifier: AGPL-3.0-or-later
//! The index and forward geocoding (spec § 5.3, § 5.4). [`Index`] is built in memory from addresses in the
//! intermediate format; written out, it becomes an index file read by [`crate::frozen::Frozen`] (spec § 7.2). The
//! search is the same for both: it reads through [`Store`].

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};

pub use crate::reverse::{Nearby, Reverse};
use crate::{
    housenumber::{HouseNumber, HouseNumbers},
    names::{Locality, Named, NamedView},
    normalize::{distance, key, tolerance},
    query::{Reading, readings},
    region,
};

/// One address or named place of a source, in the intermediate format (spec § 7.2).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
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
    /// The name of a named place – a shop, a sight, an office (spec § 5.6) –, or empty for an address alone. A named
    /// place may have an address too; then the line adds both.
    pub name: String,
    /// What a named place is, as `key=value` of OpenStreetMap (`tourism=attraction`); empty for an address.
    pub category: String,
    /// How important a named place is beyond its category, 0 to 100 (spec § 5.6): what the source says about it –
    /// in OpenStreetMap a Wikidata or Wikipedia entry, a station of public transport, the size of its area. 0 for an
    /// address, and where unknown.
    #[serde(default)]
    pub importance: u8,
}

/// How good a result is (spec § 5.4).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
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
    #[default]
    Place,
    /// A named place – a shop, a sight, an office (spec § 5.6) –, found by its name; its coordinate is the object's.
    Name,
    /// An area of the geo file (spec § 5.8): a county, a state, a postcode, a national park – found by its name, or
    /// what a point with no address near it lies in.
    Area,
    /// A point the query gave as a coordinate (spec § 5.9).
    Point,
    /// The crossing of two streets (spec § 5.9).
    Crossing,
    /// A kilometre of a motorway (spec § 5.9); `kilometre` with a marker there, else estimated between two.
    Kilometre,
}

/// A block of house numbers asked for, machine-readable (spec § 4): its ends and which numbers between them it needs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HouseRange {
    /// The first house number, as birdokulo writes it (`7`, `12a`).
    pub from: String,
    /// The last house number.
    pub to: String,
    /// 2 where both ends are plain numbers on the same side of the street: the block needs every second number
    /// (`7-9`: 7 and 9); 1 otherwise – every number (`7-10` needs its ends) or every letter (`12a-c`: 12a, 12b, 12c).
    pub step: u32,
}

/// One result of a search.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Hit {
    /// The address in one line.
    pub label: String,
    /// The street as the source writes it.
    pub street: String,
    /// The house numbers found.
    pub housenumbers: Vec<String>,
    /// House numbers asked for and not found.
    pub missing: Vec<String>,
    /// The block of house numbers asked for (`7-9`), machine-readable; none for one number or a list.
    pub range: Option<HouseRange>,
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
    /// The municipality's official key (in Germany the *Amtlicher Gemeindeschlüssel*, 8 digits), where the found
    /// addresses share one.
    pub municipality_key: Option<String>,
    /// The state, as an ISO 3166-2 code (`DE-BE`), from the municipality key (spec § 6); for a place of several
    /// municipalities, from the key with the most addresses.
    pub state: Option<String>,
    /// The country, as an ISO 3166-1 code (`DE`), from the municipality key.
    pub country: Option<String>,
    /// The name of a named place (quality [`Quality::Name`]).
    pub name: Option<String>,
    /// What a named place is, as OpenStreetMap's `key=value` (`tourism=attraction`).
    pub category: Option<String>,
    /// How far the address lies from the point of a reverse search, in metres (spec § 5.7).
    pub distance: Option<f64>,
    /// The former name of the street that the query named, where it found today's street by it (spec § 5.3):
    /// "Trammplatz" for Platz der Menschenrechte in Hannover.
    pub former_name: Option<String>,
    /// The county (*Landkreis*, *kreisfreie Stadt*) it lies in, from the geo file (spec § 5.8); none without one.
    pub county: Option<String>,
    /// The county's official key, in Germany 5 digits.
    pub county_key: Option<String>,
    /// Whether `postcode` is not the source's own but that of the postcode area the coordinate lies in (spec § 5.8).
    pub postcode_from_area: bool,
    /// The box of an area (quality [`Quality::Area`]): west, south, east, north in degrees.
    pub bbox: Option<[f64; 4]>,
    /// The properties of an object the operator loaded (spec § 7.5), as JSON.
    pub properties: Option<String>,
    /// How many addresses the place has: for ranking, not part of the answer.
    #[serde(skip)]
    pub place_size: usize,
    /// How prominent a named place is, 0 to 100 (spec § 5.6): for ranking among answers of the same score, not part
    /// of the answer; 0 for everything else.
    #[serde(skip)]
    pub prominence: u8,
    /// How the query was matched, so that several layers can choose as one index would.
    #[serde(skip)]
    pub(crate) matched: Matched,
}

impl Hit {
    /// Sets the municipality key and the state and country it gives; an empty key sets none.
    pub(crate) fn locate(&mut self, municipality_key: &str) {
        self.municipality_key = (!municipality_key.is_empty()).then(|| municipality_key.to_owned());
        self.state = region::state(municipality_key).map(str::to_owned);
        self.country = region::country(municipality_key).map(str::to_owned);
    }
}

/// A rectangle in WGS 84, in degrees.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bbox {
    /// The smallest longitude.
    pub west: f64,
    /// The smallest latitude.
    pub south: f64,
    /// The largest longitude.
    pub east: f64,
    /// The largest latitude.
    pub north: f64,
}

impl Bbox {
    /// Whether a coordinate lies inside, edges included.
    pub fn contains(&self, lat: f64, lon: f64) -> bool {
        (self.south..=self.north).contains(&lat) && (self.west..=self.east).contains(&lon)
    }
}

/// What a search asks besides the query (spec § 6).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Options {
    /// How many results at most.
    pub limit: usize,
    /// A point, as latitude and longitude: among equally good answers the closer one comes first (spec § 5.4).
    pub focus: Option<(f64, f64)>,
    /// Only answers whose coordinate lies inside.
    pub bbox: Option<Bbox>,
    /// Search as you type: the last word of a query in free text may be unfinished – the start of a street or place
    /// name, or after a house number the start of a postcode (spec § 5.5).
    pub complete: bool,
}

impl Options {
    /// At most `limit` results, nothing else asked.
    pub fn limit(limit: usize) -> Self {
        Options { limit, focus: None, bbox: None, complete: false }
    }
}

/// An address asked for in fields rather than free text (spec § 6): no splitting into readings – each field is what
/// it says. Empty fields are not asked for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Structured {
    /// The street.
    pub street: String,
    /// The house number, a block (`7-9`) or a list (`72/74`).
    pub housenumber: String,
    /// Five digits.
    pub postcode: String,
    /// The place or district.
    pub place: String,
}

/// What is searched for.
#[derive(Debug, Clone, Copy)]
pub enum Query<'a> {
    /// Free text, read in every way it can be (spec § 5.2).
    Text(&'a str),
    /// Fields.
    Structured(&'a Structured),
}

/// What an index file says about its data (spec § 7.2): the date of each source's data, as the build was told – a
/// date the build was not told is not known.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Meta {
    /// Source → the date of its data, `YYYY-MM-DD`.
    pub dates: BTreeMap<String, String>,
}

/// How many addresses an index has per state and source (spec § 9): what it covers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Coverage {
    /// Per state, ordered by its code; addresses without a municipality key last.
    pub states: Vec<StateCoverage>,
}

/// The addresses of one state.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StateCoverage {
    /// The ISO 3166-2 code; none for addresses without a municipality key.
    pub state: Option<String>,
    /// The addresses.
    pub addresses: usize,
    /// Of them, those with an official coordinate.
    pub official: usize,
    /// Addresses per source; an address from two sources counts for each.
    pub sources: BTreeMap<String, usize>,
}

impl Coverage {
    /// Adds another index's coverage: an address in both counts twice.
    pub fn add(&mut self, other: Coverage) {
        for theirs in other.states {
            match self.states.iter_mut().find(|s| s.state == theirs.state) {
                Some(ours) => {
                    ours.addresses += theirs.addresses;
                    ours.official += theirs.official;
                    for (source, n) in theirs.sources {
                        *ours.sources.entry(source).or_default() += n;
                    }
                }
                None => self.states.push(theirs),
            }
        }
        self.states.sort_by(|a, b| (a.state.is_none(), &a.state).cmp(&(b.state.is_none(), &b.state)));
    }
}

/// The coverage of any index: every street once.
pub(crate) fn coverage(store: &impl Store) -> Coverage {
    // Per state: addresses, official ones, addresses per source bit.
    type Counts = (usize, usize, BTreeMap<u32, usize>);
    let mut by_state: BTreeMap<Option<&'static str>, Counts> = BTreeMap::new();
    for id in 0..store.street_count() {
        let street = store.street(id);
        let (addresses, official, bits) = by_state.entry(region::state(street.area)).or_default();
        for (_, house) in &street.houses {
            *addresses += 1;
            *official += usize::from(house.official);
            for bit in 0..32 {
                if house.sources & (1 << bit) != 0 {
                    *bits.entry(bit).or_default() += 1;
                }
            }
        }
    }
    let mut coverage = Coverage::default();
    coverage.add(Coverage {
        states: by_state
            .into_iter()
            .map(|(state, (addresses, official, bits))| StateCoverage {
                state: state.map(str::to_owned),
                addresses,
                official,
                sources: bits.into_iter().map(|(bit, n)| (store.sources(1 << bit).concat(), n)).collect(),
            })
            .collect(),
    });
    coverage
}

/// How a hit was matched: which reading of the query (the same for every layer), how many typing errors in its
/// place and street, and whether an unfinished word was completed to reach it (spec § 5.5).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Matched {
    pub(crate) reading: usize,
    pub(crate) place_errors: usize,
    pub(crate) street_errors: usize,
    /// The street or place was reached by completing what was typed, not by its whole name: such a hit comes after
    /// every hit of the same quality matched by a whole name, with or without typing errors (spec § 5.4).
    pub(crate) completed: bool,
    /// Typing errors in the name of the place the answer lies in, wherever they were typed: in the place, or in a
    /// named place's name beside it ("Rathaus Kassl" for "Rathaus Kastl"). Only for ranking (G-1).
    pub(crate) place_typed: usize,
    /// A named place found by only a part of its name, with no place asked for (spec § 5.4, "a word of a name").
    pub(crate) part: bool,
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
    /// The municipality's official key, or empty.
    pub(crate) area: &'a str,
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
    /// A street without its houses – which an index file may have to read from disk.
    fn street_head(&self, id: usize) -> StreetView<'_>;
    /// How many addresses the street's place has, for ranking.
    fn place_size(&self, id: usize) -> usize;
    /// A postcode by its number; 0 is none.
    fn postcode(&self, id: u32) -> &str;
    /// Whether any address has a postcode.
    fn has_postcodes(&self) -> bool;
    /// The sources whose bits are set.
    fn sources(&self, bits: u32) -> Vec<String>;
    /// How many streets there are; their ids are `0..street_count()`.
    fn street_count(&self) -> usize;
    /// The streets whose key starts with `prefix`, from the first `keys` such keys in key order (spec § 5.5).
    fn streets_with_prefix(&self, prefix: &str, keys: usize) -> Vec<usize>;
    /// The streets of the place and district keys that start with `prefix`: of the `keys` such keys whose places are
    /// the biggest, among the first [`PREFIX_SCAN`] in key order.
    fn places_with_prefix(&self, prefix: &str, keys: usize) -> Vec<usize>;
    /// The streets with addresses in a postcode that starts with `prefix`; none if no postcode does.
    fn streets_by_postcode_prefix(&self, prefix: &str) -> Option<Vec<usize>>;
    /// The streets with a house in a cell of the grid (spec § 5.7).
    fn streets_in_cell(&self, cell: u64) -> Vec<usize>;
    /// How many named places there are; their ids are `0..name_count()`.
    fn name_count(&self) -> usize;
    /// A named place.
    fn named(&self, id: usize) -> NamedView<'_>;
    /// The named places with exactly this key – of their whole name or a part of it.
    fn names_by_key(&self, key: &str) -> Vec<usize>;
    /// The named places whose key lies within `max` typing errors of `wanted`, with their errors.
    fn names_within(&self, wanted: &str, max: usize) -> Vec<(usize, usize)>;
    /// The named places in a cell of the grid (spec § 5.7).
    fn names_in_cell(&self, cell: u64) -> Vec<usize>;
    /// The named places whose key starts with `prefix`, from the first `keys` such keys.
    fn names_with_prefix(&self, prefix: &str, keys: usize) -> Vec<usize>;
}

/// The values of the first `keys` keys of a map that start with `prefix`, in key order.
fn with_prefix<'a, V: 'a>(map: impl IntoIterator<Item = (&'a String, &'a V)>, prefix: &str, keys: usize) -> Vec<&'a V> {
    let mut found: Vec<(&String, &V)> = map.into_iter().filter(|(k, _)| k.starts_with(prefix)).collect();
    found.sort_unstable_by(|a, b| a.0.cmp(b.0));
    found.into_iter().take(keys).map(|(_, v)| v).collect()
}

/// How many keys an unfinished place name looks at, in key order, to pick the biggest places of.
pub(crate) const PREFIX_SCAN: usize = 4096;

/// The `keys` items of the biggest size, in their order otherwise: "Lei" is Leipzig, not the first in key order.
pub(crate) fn biggest<T>(items: Vec<T>, keys: usize, size: impl Fn(&T) -> usize) -> Vec<T> {
    if items.len() <= keys {
        return items;
    }
    let mut sized: Vec<(usize, usize, T)> = items.into_iter().enumerate().map(|(i, t)| (size(&t), i, t)).collect();
    sized.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    sized.truncate(keys);
    sized.sort_by_key(|(_, i, _)| *i);
    sized.into_iter().map(|(_, _, t)| t).collect()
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
    /// The best results for a query, the best first (spec § 5).
    fn find(&self, query: &Query, options: &Options) -> Vec<Hit>;
    /// The best `limit` results for free text, the best first.
    fn search(&self, query: &str, limit: usize) -> Vec<Hit> {
        self.find(&Query::Text(query), &Options::limit(limit))
    }
    /// How many streets and addresses it holds.
    fn size(&self) -> (usize, usize);
    /// What it says about its data.
    fn meta(&self) -> Meta;
    /// How many addresses it has per state and source; this reads every address.
    fn coverage(&self) -> Coverage;
    /// The addresses nearest to a point, the nearest first (spec § 5.7).
    fn reverse(&self, lat: f64, lon: f64, options: &Reverse) -> Vec<Hit>;
    /// The named places nearest to a point, the nearest first (spec § 5.7).
    fn nearby(&self, lat: f64, lon: f64, options: &Nearby) -> Vec<Hit>;
    /// How many named places it holds (spec § 5.6).
    fn names(&self) -> usize;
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
    pub(crate) meta: Meta,
    /// Named places (spec § 5.6), their keys, and what they share: categories and localities.
    pub(crate) names: Vec<Named>,
    pub(crate) by_name: HashMap<String, Vec<usize>>,
    /// Cells of the grid → the named places in them (spec § 5.7).
    name_cells: HashMap<u64, Vec<u32>>,
    pub(crate) categories: Vec<String>,
    category_ids: HashMap<String, u32>,
    pub(crate) localities: Vec<Locality>,
    locality_ids: HashMap<(String, String, String), u32>,
    /// Cells of the grid → the streets with a house in them (spec § 5.7).
    pub(crate) cells: HashMap<u64, Vec<usize>>,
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

    /// Adds an address, a named place, or both. A house number like `79/81` or `7-9` in a source adds each of its
    /// houses. Where official data and OpenStreetMap name the same house, it is kept once with both sources and the
    /// official coordinate (spec § 7.2). A record with neither a name nor a valid house number and street is skipped;
    /// the answer says so.
    pub fn add(&mut self, record: &Record) -> bool {
        let named = !record.name.trim().is_empty() && self.add_name(record);
        self.add_address(record) || named
    }

    /// Adds an operator's own object (spec § 7.5): a named place whose address, if it has one, is shown with it but is
    /// none of the index.
    pub fn add_object(&mut self, record: &Record) -> bool {
        self.add_name(record)
    }

    /// Adds a named place (spec § 5.6).
    fn add_name(&mut self, record: &Record) -> bool {
        let keys = crate::names::name_keys(&record.name);
        if keys.is_empty() || record.place.is_empty() {
            return false;
        }
        let id = self.names.len();
        for k in keys {
            self.by_name.entry(k).or_default().push(id);
        }
        // The importance travels with the category (spec § 5.6): one string per category and importance, a few
        // thousand for Germany – the record of a named place stays as it is.
        let stored = crate::names::stored_category(&record.category, record.importance);
        let category = match self.category_ids.get(&stored) {
            Some(id) => *id,
            None => {
                let id = self.categories.len() as u32;
                self.categories.push(stored.clone());
                self.category_ids.insert(stored, id);
                id
            }
        };
        let place = (record.place.clone(), record.district.clone(), record.area.clone());
        let locality = match self.locality_ids.get(&place) {
            Some(id) => *id,
            None => {
                let id = self.localities.len() as u32;
                self.localities.push(Locality {
                    place: record.place.clone(),
                    place_key: key(&record.place),
                    short_key: short_place(&record.place).map(key).unwrap_or_default(),
                    district: record.district.clone(),
                    district_key: key(&record.district),
                    area: record.area.clone(),
                });
                self.locality_ids.insert(place, id);
                id
            }
        };
        let source = self.tables.source(&record.source);
        let postcode = self.tables.postcode(&record.postcode);
        self.name_cells.entry(crate::reverse::cell(record.lat, record.lon)).or_default().push(id as u32);
        self.names.push(Named {
            name: record.name.split_whitespace().collect::<Vec<_>>().join(" "),
            category,
            street: record.street.clone(),
            housenumber: record.housenumber.clone(),
            postcode,
            locality,
            // As the index file keeps them: in units of 1e-7 degrees, OpenStreetMap's own.
            lon: (record.lon * 1e7).round() / 1e7,
            lat: (record.lat * 1e7).round() / 1e7,
            sources: source,
        });
        true
    }

    /// Adds an address.
    fn add_address(&mut self, record: &Record) -> bool {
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
        let cell = crate::reverse::cell(record.lat, record.lon);
        let mut moved = false;
        for number in members {
            match street.houses.get_mut(&number) {
                Some(house) => {
                    house.sources |= source;
                    if official && !house.official {
                        (house.lon, house.lat, house.official) = (record.lon, record.lat, true);
                        moved = true;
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
                    moved = true;
                }
            }
        }
        if moved {
            // Houses of one street mostly come one after another: the last street of the cell is most often this one.
            let streets = self.cells.entry(cell).or_default();
            if streets.last() != Some(&id) && !streets.contains(&id) {
                streets.push(id);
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
        Geocoder::search(self, query, limit)
    }

    /// Records the date of a source's data (`YYYY-MM-DD`), written into the index file (spec § 7.2).
    pub fn set_date(&mut self, source: &str, date: &str) {
        self.meta.dates.insert(source.to_owned(), date.to_owned());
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
    fn find(&self, query: &Query, options: &Options) -> Vec<Hit> {
        find(self, query, options)
    }

    fn reverse(&self, lat: f64, lon: f64, options: &Reverse) -> Vec<Hit> {
        crate::reverse::reverse(self, lat, lon, options)
    }

    fn nearby(&self, lat: f64, lon: f64, options: &Nearby) -> Vec<Hit> {
        crate::reverse::nearby(self, lat, lon, options)
    }

    fn names(&self) -> usize {
        self.names.len()
    }

    fn size(&self) -> (usize, usize) {
        Index::size(self)
    }

    fn meta(&self) -> Meta {
        self.meta.clone()
    }

    fn coverage(&self) -> Coverage {
        coverage(self)
    }
}

impl Store for Index {
    fn names_in_cell(&self, cell: u64) -> Vec<usize> {
        self.name_cells.get(&cell).into_iter().flatten().map(|id| *id as usize).collect()
    }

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
            area: &street.area,
            houses: street.houses.iter().map(|(n, h)| (n.clone(), h.clone())).collect(),
        }
    }

    fn street_head(&self, id: usize) -> StreetView<'_> {
        let street = &self.streets[id];
        StreetView {
            name: &street.name,
            place: &street.place,
            district: &street.district,
            area: &street.area,
            houses: Vec::new(),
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

    fn street_count(&self) -> usize {
        self.streets.len()
    }

    fn streets_with_prefix(&self, prefix: &str, keys: usize) -> Vec<usize> {
        with_prefix(&self.by_key, prefix, keys).into_iter().flatten().copied().collect()
    }

    fn places_with_prefix(&self, prefix: &str, keys: usize) -> Vec<usize> {
        let found = with_prefix(&self.by_place, prefix, PREFIX_SCAN);
        biggest(found, keys, |ids| ids.first().map_or(0, |id| self.place_size(*id)))
            .into_iter()
            .flatten()
            .copied()
            .collect()
    }

    fn streets_by_postcode_prefix(&self, prefix: &str) -> Option<Vec<usize>> {
        let found: Vec<usize> =
            with_prefix(&self.by_postcode, prefix, usize::MAX).into_iter().flatten().copied().collect();
        (!found.is_empty()).then_some(found)
    }

    fn streets_in_cell(&self, cell: u64) -> Vec<usize> {
        self.cells.get(&cell).cloned().unwrap_or_default()
    }

    fn name_count(&self) -> usize {
        self.names.len()
    }

    fn named(&self, id: usize) -> NamedView<'_> {
        let named = &self.names[id];
        let at = &self.localities[named.locality as usize];
        NamedView {
            name: &named.name,
            category: &self.categories[named.category as usize],
            street: &named.street,
            housenumber: &named.housenumber,
            postcode: &self.tables.postcodes[named.postcode as usize],
            place: &at.place,
            place_key: &at.place_key,
            short_key: &at.short_key,
            district: &at.district,
            district_key: &at.district_key,
            area: &at.area,
            lon: named.lon,
            lat: named.lat,
            sources: named.sources,
            place_size: self.place_sizes.get(&format!("{}\u{1f}{}", at.place_key, at.area)).copied().unwrap_or(0),
        }
    }

    fn names_by_key(&self, key: &str) -> Vec<usize> {
        self.by_name.get(key).cloned().unwrap_or_default()
    }

    fn names_within(&self, wanted: &str, max: usize) -> Vec<(usize, usize)> {
        let mut found = Vec::new();
        for (k, ids) in &self.by_name {
            if let Some(d) = distance(wanted, k, max) {
                found.extend(ids.iter().map(|id| (*id, d)));
            }
        }
        found
    }

    fn names_with_prefix(&self, prefix: &str, keys: usize) -> Vec<usize> {
        with_prefix(&self.by_name, prefix, keys).into_iter().flatten().copied().collect()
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

/// The streets a place or district name found: all of them, sorted and once; the typing errors of the closest names;
/// and, sorted, those reached only by completing an unfinished name.
#[derive(Debug, Default)]
struct PlaceMatch {
    ids: Vec<usize>,
    errors: usize,
    completed: Vec<usize>,
}

impl PlaceMatch {
    fn completed(&self, id: usize) -> bool {
        self.completed.binary_search(&id).is_ok()
    }
}

/// The streets of a place or district – exact key, else within the typing tolerance. An unfinished name (search as
/// you type) also finds the places it is the start of, from the first `complete` such keys: "Düssel" is a village and
/// the start of Düsseldorf; those are marked as completed, so that the whole name ranks first (spec § 5.4). A name
/// within the typing tolerance of an unfinished word ranks with the completions too: the word may go on – "Mün" is
/// one letter from "Auen" and the start of München.
fn place(store: &impl Store, wanted: &str, complete: Option<usize>) -> Option<PlaceMatch> {
    let found = match store.streets_by_place(wanted) {
        Some(ids) => Some((ids, 0)),
        None => store.places_within(wanted, tolerance(wanted)),
    };
    let mut completed = match complete.filter(|_| wanted.chars().count() >= COMPLETE_MIN) {
        Some(keys) => store.places_with_prefix(wanted, keys),
        None => Vec::new(),
    };
    let (mut ids, errors) = match found {
        Some(found) => found,
        None if completed.is_empty() => return None,
        None => (Vec::new(), 1),
    };
    if complete.is_some() && errors > 0 {
        completed.append(&mut ids);
    }
    ids.sort_unstable();
    ids.dedup();
    completed.sort_unstable();
    completed.dedup();
    completed.retain(|id| ids.binary_search(id).is_err());
    ids.extend(&completed);
    ids.sort_unstable();
    Some(PlaceMatch { ids, errors, completed })
}

/// How long an unfinished word must be, in characters of its key, to be completed (spec § 5.5).
pub(crate) const COMPLETE_MIN: usize = 3;
/// How many place keys an unfinished place completes to at most: after a street, which narrows them down ("Ber"
/// reaches Berlin), and alone, where each is an answer.
const COMPLETE_PLACES: usize = 200;
const COMPLETE_PLACE_ANSWERS: usize = 20;
/// How many street keys an unfinished street completes to at most.
pub(crate) const COMPLETE_KEYS: usize = 50;
/// How many streets one unfinished street name answers with at most – "Haupts" is thousands of Hauptstraßen.
const COMPLETE_STREETS: usize = 1000;

/// What may be unfinished in a query typed so far (spec § 5.5).
#[derive(Debug, Default)]
struct Unfinished {
    /// The last word, as typed, if it may be the start of a street or place name.
    word: Option<String>,
    /// The start of a postcode: digits typed last, after a house number.
    postcode: Option<String>,
}

/// What is unfinished in a query, and the query without an unfinished postcode. A space does not end a name – "Auf
/// der " goes on as "Auf der Altenburg" –; a comma does.
fn unfinished(query: &str) -> (Unfinished, String) {
    let mut none = Unfinished::default();
    if query.trim_end().ends_with(',') {
        return (none, query.to_owned());
    }
    let spaced = query.ends_with(char::is_whitespace);
    let words: Vec<&str> = query.split(|c: char| c.is_whitespace() || c == ',').filter(|w| !w.is_empty()).collect();
    let Some((last, before)) = words.split_last() else { return (none, query.to_owned()) };
    let digits = last.bytes().all(|b| b.is_ascii_digit());
    let after_number = before.iter().any(|w| w.starts_with(|c: char| c.is_ascii_digit()));
    if digits && !spaced && (1..5).contains(&last.len()) && after_number {
        none.postcode = Some((*last).to_owned());
        let at = query.rfind(last).unwrap_or(query.len());
        return (none, query[..at].to_owned());
    }
    if !last.starts_with(|c: char| c.is_ascii_digit()) {
        none.word = Some((*last).to_owned());
    }
    (none, query.to_owned())
}

/// The best results for a query, the best first.
pub(crate) fn find(store: &impl Store, query: &Query, options: &Options) -> Vec<Hit> {
    let mut hits = match query {
        Query::Text(text) => search(store, text, options.complete),
        Query::Structured(fields) => structured(store, fields),
    };
    if let Some(bbox) = options.bbox {
        hits.retain(|hit| bbox.contains(hit.lat, hit.lon));
    }
    rank(&mut hits, options.focus);
    hits.truncate(options.limit);
    hits
}

/// An address in fields: one reading, each field what it says.
fn structured(store: &impl Store, fields: &Structured) -> Vec<Hit> {
    let numbers = match fields.housenumber.trim() {
        "" => None,
        text => match HouseNumbers::parse(text) {
            Some(numbers) => Some(numbers),
            None => return Vec::new(),
        },
    };
    let postcode = Some(fields.postcode.trim()).filter(|p| !p.is_empty()).map(str::to_owned);
    if fields.street.trim().is_empty() {
        if numbers.is_some() {
            return Vec::new();
        }
        let text = format!("{} {}", postcode.unwrap_or_default(), fields.place.trim());
        return places(store, text.trim(), false);
    }
    let reading = Reading {
        street: fields.street.trim().to_owned(),
        numbers,
        postcode,
        place: fields.place.trim().to_owned(),
        natural: true,
    };
    let mut hits = resolve(store, &reading, &Unfinished::default());
    prefer_big_places(hits.iter_mut().map(|(hit, _)| hit));
    hits.into_iter().map(|(hit, _)| hit).collect()
}

/// How many times bigger a place one typing error away must be for a smaller one to count the error twice.
const BIGGER_PLACE: usize = 10;
/// What a typing error in the place costs a street or named place (spec § 5.4).
const PLACE_ERROR: f64 = 0.05;

/// A place typed with an error is more likely the big place than a village one letter away: among the answers whose
/// place was typed with errors (in any reading of the query), those in a place a tenth the size of the biggest one at the same
/// distance count the error twice (G-1) – "Kassl Rathaus" is the town hall of Kassel, not "Rathaus Kastl". A place
/// alone ranks by size anyway (`rank`); this keeps a named place's prominence or its name standing beside a smaller
/// place's from outweighing that.
fn prefer_big_places<'a>(hits: impl Iterator<Item = &'a mut Hit>) {
    let mut hits: Vec<&mut Hit> = hits.filter(|hit| hit.matched.place_typed > 0).collect();
    let mut biggest: HashMap<usize, usize> = HashMap::new();
    for hit in &hits {
        let size = biggest.entry(hit.matched.place_typed).or_default();
        *size = (*size).max(hit.place_size);
    }
    for hit in &mut hits {
        if hit.place_size.saturating_mul(BIGGER_PLACE) < biggest[&hit.matched.place_typed] {
            hit.score = ((hit.score - PLACE_ERROR) * 100.0_f64).round().max(0.0) / 100.0;
        }
    }
}

/// Forward geocoding of free text: every answer, unranked.
fn search(store: &impl Store, query: &str, complete: bool) -> Vec<Hit> {
    let query: String = query.chars().take(QUERY_MAX).collect();
    let (unfinished, query) = if complete { unfinished(&query) } else { (Unfinished::default(), query) };
    let mut hits: Vec<(Hit, usize)> = Vec::new();
    let mut named: Vec<(Hit, usize)> = Vec::new();
    for (n, reading) in readings(&query).iter().enumerate() {
        // The natural readings come first. Where one of them found the house without a typing error, the others –
        // splits not at a comma or the house number – cannot do better; each costs its own walks for typing errors
        // (a long query had ten readings and took 160 ms).
        if !reading.natural
            && hits.iter().any(|(h, _)| {
                matches!(h.quality, Quality::Exact | Quality::Block)
                    && h.matched.street_errors == 0
                    && h.matched.place_errors == 0
            })
        {
            break;
        }
        for (mut hit, street) in resolve(store, reading, &unfinished) {
            hit.matched.reading = n;
            // One result per street and answer: the best reading wins.
            match hits.iter_mut().find(|(h, s)| *s == street && h.housenumbers == hit.housenumbers) {
                Some((best, _)) if best.score >= hit.score => {}
                Some(best) => *best = (hit, street),
                None => hits.push((hit, street)),
            }
        }
        for (mut hit, id) in crate::names::find(store, reading, unfinished.word.as_deref()) {
            hit.matched.reading = n;
            // One result per named place: the best reading wins.
            match named.iter_mut().find(|(_, i)| *i == id) {
                Some((best, _)) if best.score >= hit.score => {}
                Some(best) => *best = (hit, id),
                None => named.push((hit, id)),
            }
        }
    }
    // Among equally good answers, the bigger place first: without a place, the Bismarckstraße of a city before that
    // of a village (spec § 5.4). Namesakes within one place stay in label order – how many houses a street has says
    // nothing about which one is meant; OPEN: an importance, e.g. from the road class.
    let mut hits: Vec<Hit> = hits.into_iter().chain(named).map(|(hit, _)| hit).collect();
    prefer_big_places(hits.iter_mut());
    if unfinished.postcode.is_none() {
        let places = places(store, &query, unfinished.word.is_some());
        prefer_towns(&mut hits, &places);
        hits.extend(places);
    }
    hits
}

/// From how many addresses on a place typed with an error comes before little-known names holding the word typed.
const TOWN: usize = 10_000;
/// How prominent a named place is that keeps its rank all the same (spec § 5.6).
const KNOWN: u8 = 50;
/// A word in more names than this is a word people use – "Türen", "Kerzen", "Karen" –, not a town typed with an error.
const RARE: usize = 5;

/// A word that is one typing error from a town is more likely the town than a word in the name of something few look
/// for: "Rostok" is Rostock, not the "Rostok-Denkmal" in Wilthen. What is called exactly that, streets typed exactly
/// and prominent named places keep their rank.
fn prefer_towns(hits: &mut [Hit], places: &[Hit]) {
    let towns = places.iter().filter(|p| p.matched.place_errors > 0 && !p.matched.completed && p.place_size >= TOWN);
    let Some(best) = towns.map(|p| p.score).max_by(f64::total_cmp) else { return };
    if hits.iter().filter(|h| h.matched.part).count() > RARE {
        return;
    }
    for hit in hits.iter_mut().filter(|h| h.matched.part && h.prominence < KNOWN) {
        hit.score = hit.score.min(((best - 0.01) * 100.0).round() / 100.0);
    }
}

/// Where the street and place answers stand: one step, ordered by score among each other – "Potsdam" is the city
/// before a street of that name in a village, "Falkensee" the town before a "Harkensee" one typing error away.
/// Named places stand there too: "Fernsehturm Stuttgart" is the tower, before a street of that name.
fn step(quality: Quality) -> Quality {
    if matches!(quality, Quality::Place | Quality::Name) { Quality::Street } else { quality }
}

/// The best first: by quality, a whole name before a completed one, score, the more prominent named place, then – with
/// a focus – the closer, then the bigger place (spec § 5.4, § 5.6).
pub(crate) fn rank(hits: &mut [Hit], focus: Option<(f64, f64)>) {
    let near = |hit: &Hit| focus.map_or(0.0, |point| metres((hit.lat, hit.lon), point));
    hits.sort_by(|a, b| {
        step(a.quality)
            .cmp(&step(b.quality))
            .then(a.matched.completed.cmp(&b.matched.completed))
            .then(b.score.total_cmp(&a.score))
            .then(b.prominence.cmp(&a.prominence))
            .then(near(a).total_cmp(&near(b)))
            .then(b.place_size.cmp(&a.place_size))
            .then(a.label.cmp(&b.label))
    });
}

fn resolve(store: &impl Store, reading: &Reading, unfinished: &Unfinished) -> Vec<(Hit, usize)> {
    let street_key = key(&reading.street);
    if street_key.is_empty() {
        return Vec::new();
    }
    // Only the natural readings are completed: each other split of an unfinished word would ask for more places.
    let last = unfinished.word.as_deref().filter(|_| reading.natural);
    let street_unfinished = last.is_some_and(|w| reading.street.ends_with(w));
    let place_unfinished = last.is_some_and(|w| reading.place.ends_with(w));
    // Narrow down by place and postcode; a place or postcode that does not exist rules the reading out.
    let mut among: Option<Vec<usize>> = None;
    let mut place_errors = 0;
    let mut place_completed = PlaceMatch::default();
    if !reading.place.is_empty() {
        let complete = place_unfinished.then_some(COMPLETE_PLACES);
        let Some(found) = place(store, &key(&reading.place), complete) else { return Vec::new() };
        among = Some(found.ids.clone());
        place_errors = found.errors;
        place_completed = found;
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
    if let Some(prefix) = &unfinished.postcode {
        if !store.has_postcodes() {
            return Vec::new();
        }
        let Some(mut ids) = store.streets_by_postcode_prefix(prefix) else { return Vec::new() };
        ids.sort_unstable();
        ids.dedup();
        among = Some(match among {
            Some(a) => a.into_iter().filter(|id| ids.binary_search(id).is_ok()).collect(),
            None => ids,
        });
    }
    // Typing errors in an unfinished word rank with the completions: the word may go on.
    let found = streets(store, &street_key, among.as_deref());
    let mut found: Vec<(usize, usize, bool)> =
        found.into_iter().map(|(id, errors)| (id, errors, street_unfinished && errors > 0)).collect();
    if street_unfinished && street_key.chars().count() >= COMPLETE_MIN {
        // The streets the typed start completes to, as one typing error: an exact name stays first.
        let completed: Vec<usize> = match among.as_deref() {
            Some(ids) => ids.iter().copied().filter(|id| store.street_name(*id).1.starts_with(&street_key)).collect(),
            None => store.streets_with_prefix(&street_key, COMPLETE_KEYS),
        };
        for id in completed.into_iter().take(COMPLETE_STREETS) {
            if !found.iter().any(|(f, _, _)| *f == id) {
                found.push((id, 1, true));
            }
        }
    }
    // Former names (spec § 5.3): a street known by a name it no longer has, answered with today's.
    let former =
        if reading.natural && !street_unfinished { former(store, &street_key, among.as_deref()) } else { vec![] };
    let mut out = Vec::new();
    for (id, errors, completed, former) in found
        .into_iter()
        .map(|(id, e, c)| (id, e, c, None))
        .chain(former.into_iter().map(|(id, name)| (id, 0, false, Some(name))))
    {
        if former.is_some() && out.iter().any(|(_, street)| *street == id) {
            continue;
        }
        let mut hit = answer(&store.street(id), reading.numbers.as_ref(), store);
        hit.place_size = store.place_size(id);
        hit.matched.place_errors = place_errors;
        hit.matched.place_typed = place_errors;
        hit.matched.street_errors = errors;
        hit.matched.completed = completed || place_completed.completed(id);
        let base = match hit.quality {
            Quality::Exact => 1.0,
            Quality::Block => 0.98,
            Quality::PartialBlock => 0.9,
            Quality::Interpolated => 0.8,
            Quality::Street if reading.numbers.is_none() => 0.75,
            _ => 0.6,
        };
        let natural = if reading.natural { 0.0 } else { 0.05 };
        let errors = (errors + place_errors) as f64 * 0.05;
        let by_former = if former.is_some() { FORMER_NAME_COST } else { 0.0 };
        hit.score = ((base - natural - errors - by_former) * 100.0_f64).round().max(0.0) / 100.0;
        hit.former_name = former;
        out.push((hit, id));
    }
    out
}

/// What finding a street by a former name costs: as much as a typing error – today's name of a street comes first.
const FORMER_NAME_COST: f64 = 0.05;
/// How far today's street may lie from where its former name was recorded, in metres: a former name of one street of
/// a place, not of a namesake street in a neighbouring town.
const FORMER_NEAR: f64 = 5_000.0;
/// How many named places of a key are looked at for former names at most.
const FORMER_CANDIDATES: usize = 2_000;

/// The streets a former name names today (spec § 5.3), among `among` where the query narrows down by place or
/// postcode: the named places of category [`crate::names::FORMER_NAME`] whose whole name is the key typed, each
/// leading to the streets of its today's name in the same municipality and near it. With the former name as written.
fn former(store: &impl Store, wanted: &str, among: Option<&[usize]>) -> Vec<(usize, String)> {
    let mut out: Vec<(usize, String)> = Vec::new();
    for id in store.names_by_key(wanted).into_iter().take(FORMER_CANDIDATES) {
        let named = store.named(id);
        if crate::names::split_category(named.category).0 != crate::names::FORMER_NAME
            || key(named.name) != wanted
            || named.street.is_empty()
        {
            continue;
        }
        let point = (named.lat, named.lon);
        for street in store.streets_by_key(&key(named.street)) {
            if among.is_some_and(|ids| ids.binary_search(&street).is_err()) || out.iter().any(|(s, _)| *s == street) {
                continue;
            }
            // The municipality first, without the houses: "Bahnhofstraße" is the former name of 135 streets, whose
            // names of today thousands of streets elsewhere bear.
            if !same_area(store.street_head(street).area, named.area) {
                continue;
            }
            let (lon, lat) = store.street(street).centre();
            if metres((lat, lon), point) > FORMER_NEAR {
                continue;
            }
            out.push((street, named.name.to_owned()));
        }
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
    /// The municipality keys of its addresses, the unknown (empty) left out, each with its place's size: one key is
    /// the place's; of several, the one with the most addresses gives the state (F-2).
    areas: Vec<(String, usize)>,
    size: usize,
    lon: f64,
    lat: f64,
    n: usize,
    bits: u32,
    /// Reached by completing an unfinished name.
    completed: bool,
    /// Typing errors in the name that found it.
    errors: usize,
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
        for (area, size) in other.areas {
            match self.areas.iter_mut().find(|(a, _)| *a == area) {
                Some((_, sum)) => *sum += size,
                None => self.areas.push((area, size)),
            }
        }
    }

    /// The municipality key the addresses share, where they name only one; empty otherwise.
    fn area(&self) -> &str {
        match self.areas.as_slice() {
            [(one, _)] => one,
            _ => "",
        }
    }

    /// The key that gives the place's state and country: the one with the most addresses – Kassel's own, not that of
    /// a neighbouring municipality whose addresses OpenStreetMap gives the postal place Kassel; Berlin's, not one in
    /// Brandenburg. Empty where no address has a key.
    fn main_area(&self) -> &str {
        self.areas.iter().max_by_key(|(_, size)| *size).map_or("", |(area, _)| area)
    }
}

/// The reading index of place answers in [`Matched`]: apart from every reading of a street.
pub(crate) const PLACE_READING: usize = usize::MAX;

/// What a typing error costs a place answer: one error (0.74) stays below a street typed exactly (0.75) – "Harkensee"
/// is the street, not Falkensee – and above everything else typed with one error: a named place (at most 0.73), a
/// street (0.70) (spec § 5.4; 0.15 before 0.2.4, which put every named place with an error before the place, G-10).
pub(crate) const PLACE_TYPO: f64 = 0.11;

/// At most this many streets of a place give its centre and sources – enough for a mean, quick for Berlin.
const PLACE_SAMPLE: usize = 1000;

/// A query that is only a place or district (and perhaps a postcode): the places it names, each at the mean of its
/// addresses. An exact name scores above a street without a house number (0.75), one typing error below it; a place
/// found by its own name (0.85) before one found by a district of that name (0.84), and both before a place reached by
/// completing an unfinished name (spec § 5.4): "Hamm" is the city of Hamm, then Hamme, a district of Bochum.
fn places(store: &impl Store, query: &str, unfinished: bool) -> Vec<Hit> {
    let mut words: Vec<&str> = query.split(|c: char| c.is_whitespace() || c == ',').filter(|w| !w.is_empty()).collect();
    let postcode =
        words.iter().position(|w| w.len() == 5 && w.bytes().all(|b| b.is_ascii_digit())).map(|at| words.remove(at));
    let text = words.join(" ");
    let wanted = key(&text);
    if wanted.is_empty() || text.chars().any(|c| c.is_ascii_digit()) {
        return Vec::new();
    }
    let complete = unfinished.then_some(COMPLETE_PLACE_ANSWERS);
    let Some(found) = place(store, &wanted, complete) else { return Vec::new() };
    let mut ids = found.ids.clone();
    if let Some(postcode) = postcode.filter(|_| store.has_postcodes()) {
        let Some(mut within) = store.streets_by_postcode(postcode) else { return Vec::new() };
        within.sort_unstable();
        ids.retain(|id| within.binary_search(id).is_ok());
    }
    // Streets of one municipality: grouped by its key, and by the place's size where the key is unknown.
    // (place, district, place size, municipality key, completed, typing errors) → streets. The district is named where
    // the query named it rather than the place.
    type Group = (String, String, usize, String, bool, usize);
    let mut groups: Vec<(Group, Vec<usize>)> = Vec::new();
    for id in ids {
        let street = store.street_head(id);
        let completed = found.completed(id);
        // Its names: the place, the place's first part, the district. Found by their start, else by typing errors.
        let short = short_place(street.place).map(key).unwrap_or_default();
        let names = [key(street.place), short, key(street.district)];
        let starts = completed && names.iter().any(|k| !k.is_empty() && k.starts_with(&wanted));
        let errors = if starts { 0 } else { found.errors };
        let names_it = |k: &String| {
            !k.is_empty() && if starts { k.starts_with(&wanted) } else { distance(&wanted, k, errors).is_some() }
        };
        let by_district = !names_it(&names[0]) && !names_it(&names[1]) && names_it(&names[2]);
        let district = if by_district { street.district.to_owned() } else { String::new() };
        let group =
            (street.place.to_owned(), district, store.place_size(id), street.area.to_owned(), completed, errors);
        match groups.iter_mut().find(|(g, _)| *g == group) {
            Some((_, members)) => members.push(id),
            None => groups.push((group, vec![id])),
        }
    }
    // Each group's addresses (a sample of its streets): sums of coordinates, count, sources.
    let mut found: Vec<PlaceSum> = groups
        .into_iter()
        .map(|((place, district, size, area, completed, errors), members)| {
            let every = members.len().div_ceil(PLACE_SAMPLE).max(1);
            let areas = if area.is_empty() { Vec::new() } else { vec![(area, size)] };
            let mut sum = PlaceSum { place, district, size, areas, completed, errors, ..PlaceSum::default() };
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
                if a.place == b.place
                    && a.district == b.district
                    && (a.completed, a.errors) == (b.completed, b.errors)
                    && a.metres(b) <= SAME_PLACE
                {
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
        .map(|sum| {
            let (area, main) = (sum.area().to_owned(), sum.main_area().to_owned());
            let PlaceSum { place, district, size, lon, lat, n, bits, completed, errors, .. } = sum;
            let n = n.max(1) as f64;
            let sources = store.sources(bits);
            let base = if district.is_empty() { 0.85 } else { 0.84 };
            let mut hit = Hit {
                label: if district.is_empty() { place.clone() } else { format!("{district}, {place}") },
                street: String::new(),
                housenumbers: Vec::new(),
                missing: Vec::new(),
                range: None,
                postcode: None,
                district: (!district.is_empty()).then_some(district),
                place,
                lat: lat / n,
                lon: lon / n,
                quality: Quality::Place,
                score: ((base - errors as f64 * PLACE_TYPO) * 100.0_f64).round().max(0.0) / 100.0,
                attribution: crate::attribution::attributions(&sources),
                sources,
                municipality_key: None,
                state: None,
                country: None,
                name: None,
                category: None,
                distance: None,
                former_name: None,
                place_size: size,
                prominence: 0,
                matched: Matched {
                    reading: PLACE_READING,
                    place_errors: errors,
                    street_errors: 0,
                    completed,
                    place_typed: errors,
                    part: false,
                },
                ..Hit::default()
            };
            hit.locate(&area);
            hit.state = region::state(&main).map(str::to_owned);
            hit.country = region::country(&main).map(str::to_owned);
            hit
        })
        .collect()
}

/// The answer a street gives to the house numbers asked for.
pub(crate) fn answer(street: &StreetView, numbers: Option<&HouseNumbers>, store: &impl Store) -> Hit {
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
        range: None,
        postcode: None,
        place: street.place.to_owned(),
        district: (!street.district.is_empty()).then(|| street.district.to_owned()),
        lat: 0.0,
        lon: 0.0,
        quality: Quality::Street,
        score: 0.0,
        sources: Vec::new(),
        attribution: Vec::new(),
        municipality_key: None,
        state: None,
        country: None,
        name: None,
        category: None,
        distance: None,
        former_name: None,
        place_size: 0,
        prominence: 0,
        matched: Matched::default(),
        ..Hit::default()
    };
    hit.locate(street.area);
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
    if let Some(HouseNumbers::Block(from, to)) = numbers {
        let step = if from.number != to.number && from.number % 2 == to.number % 2 { 2 } else { 1 };
        hit.range = Some(HouseRange { from: from.to_string(), to: to.to_string(), step });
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
pub(crate) mod tests;
