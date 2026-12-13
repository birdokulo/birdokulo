// SPDX-License-Identifier: AGPL-3.0-or-later
//! The index file (spec § 7.2): an [`Index`] written once and read in place – no parsing, no building when a server
//! starts. Keys are in finite-state transducers (`fst`), everything else in fixed-size records; all numbers little
//! endian. [`Frozen`] reads any bytes – a file read into memory, or a memory map – and checks all of them once when
//! it opens them, so that a search never reads outside them.
//!
//! Layout 3: the magic `BIRDO` 0 0 3, then a header of [`FIELDS`] u64 (offsets and counts of the sections), then the
//! sections: strings (UTF-8, referenced as offset and length), streets ([`STREET`] bytes each), houses ([`HOUSE`]
//! bytes each, per street in house-number order), lists of street ids (u32), the three key maps (street, place and
//! postcode key → a list, as start << 32 | length), the postcodes and the sources (string references), what the
//! file says about its data (UTF-8 lines `date<TAB>source<TAB>YYYY-MM-DD`), and – new in layout 3 – the grid for
//! reverse geocoding (a map from a cell, eight bytes big endian, to a list of street ids; spec § 5.7) and the named
//! places (spec § 5.6): their records ([`NAME`] bytes each), a key map to lists of their ids (u32), the categories
//! (string references) and the localities they lie in ([`LOCALITY`] bytes each). Since 0.2.2 – the layout unchanged –
//! the named places are written the most prominent first, and a category may end in U+001F and the importance of the
//! named places that share it (spec § 5.6).
//!
//! Only this layout is read: an index file of another one is refused, and built again (spec § 7.2).

use std::collections::{BTreeMap, HashMap};

use fst::{IntoStreamer, Map, MapBuilder, Streamer, automaton::Levenshtein};

use crate::{
    housenumber::HouseNumber,
    index::{
        Coverage, Geocoder, Hit, House, Index, Meta, Options, PREFIX_SCAN, Query, Reverse, Store, StreetView, biggest,
        closest, find, source_names,
    },
    names::NamedView,
    normalize::distance,
};

/// The first bytes of an index file; the last one is the version of the layout.
pub const MAGIC: &[u8; 8] = b"BIRDO\x00\x00\x03";
/// The layout this version writes and reads: the last byte of [`MAGIC`].
pub const LAYOUT: u8 = 3;

/// Whether bytes start like an index file of the layout this version reads.
pub fn is_magic(head: &[u8]) -> bool {
    head.get(..MAGIC.len()) == Some(&MAGIC[..])
}
/// Header fields.
const FIELDS: usize = 33;
/// A street: name, key, place, district, municipality key (each offset and length), first house, house count,
/// addresses in the place.
const STREET: usize = 5 * 8 + 3 * 4;
/// The string references at the start of a street record; the three u32 follow them.
const STREET_TEXTS: usize = 5;
/// A house: number, suffix (offset and length), postcode, longitude, latitude, sources, official.
const HOUSE: usize = 4 + 8 + 4 + 8 + 8 + 4 + 4;
/// A named place: name, street, house number (each offset and length), category, postcode, locality, longitude and
/// latitude (in units of 1e-7 degrees, as OpenStreetMap keeps them), sources.
const NAME: usize = 3 * 8 + 6 * 4;
/// A locality: place, place key, short place key, district, district key, municipality key (each offset and length),
/// addresses in the place, and four bytes unused.
const LOCALITY: usize = 6 * 8 + 2 * 4;

// Header fields.
const STRINGS: usize = 0;
const STREETS: usize = 2;
const HOUSES: usize = 4;
const LISTS: usize = 6;
const KEYS: usize = 8;
const PLACES: usize = 10;
const POSTCODES_MAP: usize = 12;
const POSTCODES: usize = 14;
const SOURCES: usize = 16;
const ADDRESSES: usize = 18;
/// What the file says about its data: offset and length in bytes.
const META: usize = 19;
/// The grid: cell → streets.
const CELLS: usize = 21;
const NAMES: usize = 23;
/// Name keys → lists in [`NAME_LISTS`].
const NAME_KEYS: usize = 25;
const NAME_LISTS: usize = 27;
const CATEGORIES: usize = 29;
const LOCALITIES: usize = 31;

/// Why bytes are not an index file of this version.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum FrozenError {
    /// Not an index file, or one of a layout this version does not read.
    #[error("not a birdokulo index file of layout 3 – the only one this version reads; build it again")]
    Magic,
    /// A section or reference lies outside the file, or is not what it should be.
    #[error("the index file is damaged: {0}")]
    Damaged(&'static str),
}

struct Writer {
    strings: Vec<u8>,
    seen: HashMap<String, (u32, u32)>,
}

impl Writer {
    fn text(&mut self, text: &str) -> (u32, u32) {
        if let Some(at) = self.seen.get(text) {
            return *at;
        }
        let at = (self.strings.len() as u32, text.len() as u32);
        self.strings.extend_from_slice(text.as_bytes());
        self.seen.insert(text.to_owned(), at);
        at
    }
}

fn reference(out: &mut Vec<u8>, (at, len): (u32, u32)) {
    out.extend_from_slice(&at.to_le_bytes());
    out.extend_from_slice(&len.to_le_bytes());
}

/// Writes a key map and its lists: each key's ids, sorted and once.
fn key_map<'a, K: AsRef<[u8]> + Ord + 'a>(
    map: impl IntoIterator<Item = (K, &'a Vec<usize>)>,
    lists: &mut Vec<u32>,
) -> Vec<u8> {
    let sorted: BTreeMap<K, &Vec<usize>> = map.into_iter().collect();
    let mut builder = MapBuilder::memory();
    for (key, ids) in sorted {
        let mut ids: Vec<u32> = ids.iter().map(|id| *id as u32).collect();
        ids.sort_unstable();
        ids.dedup();
        let value = ((lists.len() as u64) << 32) | ids.len() as u64;
        lists.extend(ids);
        // Keys come sorted and once, so inserting cannot fail.
        builder.insert(key, value).expect("keys in order");
    }
    builder.into_inner().expect("a map in memory")
}

/// The index file of an index.
/// Writes the index file to `out`, section by section: the sections are not copied into one buffer first, which for all
/// of Germany needed twice the file's size on top. Returns the bytes written.
pub(crate) fn write(index: &Index, out: &mut impl std::io::Write) -> std::io::Result<u64> {
    let mut w = Writer { strings: Vec::new(), seen: HashMap::new() };
    let mut streets = Vec::with_capacity(index.streets.len() * STREET);
    let mut houses = Vec::with_capacity(index.addresses * HOUSE);
    let mut first = 0u32;
    for street in &index.streets {
        for text in [&street.name, &street.key, &street.place, &street.district, &street.area] {
            reference(&mut streets, w.text(text));
        }
        let size = index.place_sizes.get(&street.place_id()).copied().unwrap_or(0) as u32;
        for value in [first, street.houses.len() as u32, size] {
            streets.extend_from_slice(&value.to_le_bytes());
        }
        first += street.houses.len() as u32;
        for (number, house) in &street.houses {
            houses.extend_from_slice(&number.number.to_le_bytes());
            reference(&mut houses, w.text(&number.suffix));
            houses.extend_from_slice(&house.postcode.to_le_bytes());
            houses.extend_from_slice(&house.lon.to_le_bytes());
            houses.extend_from_slice(&house.lat.to_le_bytes());
            houses.extend_from_slice(&house.sources.to_le_bytes());
            houses.extend_from_slice(&u32::from(house.official).to_le_bytes());
        }
    }
    let mut lists = Vec::new();
    let keys = key_map(&index.by_key, &mut lists);
    let places = key_map(&index.by_place, &mut lists);
    let postcodes_map = key_map(&index.by_postcode, &mut lists);
    let cells = key_map(index.cells.iter().map(|(cell, ids)| (cell.to_be_bytes(), ids)), &mut lists);
    // Named places are written the most prominent first (0.2.2, spec § 5.6): a list of a key is sorted by id, so a
    // reading that looks at the first of a common name ("Hauptbahnhof" without a place) looks at the prominent ones.
    let mut order: Vec<usize> = (0..index.names.len()).collect();
    order.sort_by_key(|id| {
        std::cmp::Reverse(crate::names::prominence(&index.categories[index.names[*id].category as usize]))
    });
    let mut new_id = vec![0usize; order.len()];
    for (new, old) in order.iter().enumerate() {
        new_id[*old] = new;
    }
    let by_name: HashMap<&String, Vec<usize>> =
        index.by_name.iter().map(|(k, ids)| (k, ids.iter().map(|id| new_id[*id]).collect())).collect();
    let mut name_lists = Vec::new();
    let name_keys = key_map(by_name.iter().map(|(k, ids)| (*k, ids)), &mut name_lists);
    drop(by_name);
    let name_lists: Vec<u8> = name_lists.iter().flat_map(|id| id.to_le_bytes()).collect();
    let mut names = Vec::with_capacity(index.names.len() * NAME);
    for named in order.iter().map(|id| &index.names[*id]) {
        for text in [&named.name, &named.street, &named.housenumber] {
            reference(&mut names, w.text(text));
        }
        for value in [named.category, named.postcode, named.locality] {
            names.extend_from_slice(&value.to_le_bytes());
        }
        names.extend_from_slice(&e7(named.lon).to_le_bytes());
        names.extend_from_slice(&e7(named.lat).to_le_bytes());
        names.extend_from_slice(&named.sources.to_le_bytes());
    }
    let mut categories = Vec::new();
    for text in &index.categories {
        reference(&mut categories, w.text(text));
    }
    let mut localities = Vec::new();
    for at in &index.localities {
        for text in [&at.place, &at.place_key, &at.short_key, &at.district, &at.district_key, &at.area] {
            reference(&mut localities, w.text(text));
        }
        let size = index.place_sizes.get(&format!("{}\u{1f}{}", at.place_key, at.area)).copied().unwrap_or(0) as u32;
        localities.extend_from_slice(&size.to_le_bytes());
        localities.extend_from_slice(&0u32.to_le_bytes());
    }
    let mut postcodes = Vec::new();
    for text in &index.tables.postcodes {
        reference(&mut postcodes, w.text(text));
    }
    let mut sources = Vec::new();
    for text in &index.tables.sources {
        reference(&mut sources, w.text(text));
    }
    let lists: Vec<u8> = lists.iter().flat_map(|id| id.to_le_bytes()).collect();
    let meta: String = index.meta.dates.iter().map(|(source, date)| format!("date\t{source}\t{date}\n")).collect();
    let sections: [(usize, &[u8], usize); 16] = [
        (STRINGS, &w.strings, w.strings.len()),
        (STREETS, &streets, index.streets.len()),
        (HOUSES, &houses, houses.len() / HOUSE),
        (LISTS, &lists, lists.len() / 4),
        (KEYS, &keys, keys.len()),
        (PLACES, &places, places.len()),
        (POSTCODES_MAP, &postcodes_map, postcodes_map.len()),
        (POSTCODES, &postcodes, index.tables.postcodes.len()),
        (SOURCES, &sources, index.tables.sources.len()),
        (META, meta.as_bytes(), meta.len()),
        (CELLS, &cells, cells.len()),
        (NAMES, &names, index.names.len()),
        (NAME_KEYS, &name_keys, name_keys.len()),
        (NAME_LISTS, &name_lists, name_lists.len() / 4),
        (CATEGORIES, &categories, index.categories.len()),
        (LOCALITIES, &localities, index.localities.len()),
    ];
    let mut header = [0u64; FIELDS];
    let mut at = MAGIC.len() + FIELDS * 8;
    for (field, bytes, count) in sections {
        header[field] = at as u64;
        header[field + 1] = count as u64;
        at += bytes.len();
    }
    header[ADDRESSES] = index.addresses as u64;
    out.write_all(MAGIC)?;
    out.write_all(&header.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>())?;
    for (_, bytes, _) in sections {
        out.write_all(bytes)?;
    }
    Ok(at as u64)
}

fn bytes<const N: usize>(data: &[u8], at: usize) -> [u8; N] {
    let mut out = [0; N];
    out.copy_from_slice(&data[at..at + N]);
    out
}

fn u32_at(data: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes(data, at))
}

fn f64_at(data: &[u8], at: usize) -> f64 {
    f64::from_le_bytes(bytes(data, at))
}

/// Degrees in units of 1e-7.
fn e7(degrees: f64) -> i32 {
    (degrees * 1e7).round() as i32
}

fn from_e7(data: &[u8], at: usize) -> f64 {
    f64::from(i32::from_le_bytes(bytes(data, at))) / 1e7
}

/// An index file, read in place.
pub struct Frozen<B> {
    data: B,
    header: [u64; FIELDS],
}

impl<B> std::fmt::Debug for Frozen<B> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Frozen").field("streets", &self.header[STREETS + 1]).finish_non_exhaustive()
    }
}

impl<B: AsRef<[u8]>> Frozen<B> {
    /// Opens an index file and checks every section, reference and list in it.
    pub fn open(data: B) -> Result<Self, FrozenError> {
        let bytes = data.as_ref();
        if !is_magic(bytes) || bytes.len() < MAGIC.len() + FIELDS * 8 {
            return Err(FrozenError::Magic);
        }
        let mut header = [0u64; FIELDS];
        for (i, field) in header.iter_mut().enumerate() {
            *field = u64::from_le_bytes(self::bytes(bytes, MAGIC.len() + i * 8));
        }
        let frozen = Frozen { data, header };
        frozen.check()?;
        Ok(frozen)
    }

    fn check(&self) -> Result<(), FrozenError> {
        let data = self.data.as_ref();
        let h = &self.header;
        let header = (MAGIC.len() + FIELDS * 8) as u64;
        let span = |field: usize, size: usize| -> Result<(), FrozenError> {
            let end = h[field].checked_add(h[field + 1].checked_mul(size as u64).ok_or(FrozenError::Damaged("size"))?);
            match end {
                Some(end) if h[field] >= header && end <= data.len() as u64 => Ok(()),
                _ => Err(FrozenError::Damaged("a section lies outside the file")),
            }
        };
        span(STRINGS, 1)?;
        span(STREETS, STREET)?;
        span(HOUSES, HOUSE)?;
        span(LISTS, 4)?;
        for map in [KEYS, PLACES, POSTCODES_MAP] {
            span(map, 1)?;
        }
        span(POSTCODES, 8)?;
        span(SOURCES, 8)?;
        span(META, 1)?;
        span(NAMES, NAME)?;
        span(NAME_LISTS, 4)?;
        span(CATEGORIES, 8)?;
        span(LOCALITIES, LOCALITY)?;
        for map in [CELLS, NAME_KEYS] {
            span(map, 1)?;
        }
        if std::str::from_utf8(self.section(META)).is_err() {
            return Err(FrozenError::Damaged("what the file says about its data"));
        }
        if h[SOURCES + 1] > 32 {
            return Err(FrozenError::Damaged("more than 32 sources"));
        }
        let text = |at: usize| -> Result<(), FrozenError> {
            let (start, len) = (u32_at(data, at) as u64, u32_at(data, at + 4) as u64);
            let strings = self.section(STRINGS);
            let slice = strings.get(start as usize..(start + len) as usize);
            match slice.map(std::str::from_utf8) {
                Some(Ok(_)) => Ok(()),
                _ => Err(FrozenError::Damaged("a string")),
            }
        };
        let (streets, houses) = (h[STREETS + 1] as usize, h[HOUSES + 1] as usize);
        let texts = STREET_TEXTS;
        for i in 0..streets {
            let at = h[STREETS] as usize + i * STREET;
            for field in 0..texts {
                text(at + field * 8)?;
            }
            let (first, count) = (u32_at(data, at + texts * 8) as usize, u32_at(data, at + texts * 8 + 4) as usize);
            if first + count > houses {
                return Err(FrozenError::Damaged("a street's houses"));
            }
        }
        for i in 0..houses {
            let at = h[HOUSES] as usize + i * HOUSE;
            text(at + 4)?;
            if u64::from(u32_at(data, at + 12)) >= h[POSTCODES + 1] {
                return Err(FrozenError::Damaged("a house's postcode"));
            }
        }
        for table in [POSTCODES, SOURCES, CATEGORIES] {
            for i in 0..h[table + 1] as usize {
                text(h[table] as usize + i * 8)?;
            }
        }
        let localities = h[LOCALITIES + 1] as usize;
        for i in 0..localities {
            for field in 0..6 {
                text(h[LOCALITIES] as usize + i * LOCALITY + field * 8)?;
            }
        }
        let names = h[NAMES + 1] as usize;
        for i in 0..names {
            let at = h[NAMES] as usize + i * NAME;
            for field in 0..3 {
                text(at + field * 8)?;
            }
            let (category, postcode, locality) = (u32_at(data, at + 24), u32_at(data, at + 28), u32_at(data, at + 32));
            if u64::from(category) >= h[CATEGORIES + 1]
                || u64::from(postcode) >= h[POSTCODES + 1]
                || locality as usize >= localities
            {
                return Err(FrozenError::Damaged("a named place"));
            }
        }
        let name_lists = h[NAME_LISTS + 1];
        for i in 0..name_lists as usize {
            if u32_at(data, h[NAME_LISTS] as usize + i * 4) as usize >= names {
                return Err(FrozenError::Damaged("a list of named places"));
            }
        }
        let lists = h[LISTS + 1];
        for i in 0..lists as usize {
            if u32_at(data, h[LISTS] as usize + i * 4) as usize >= streets {
                return Err(FrozenError::Damaged("a list"));
            }
        }
        for (map, lists) in
            [(KEYS, lists), (PLACES, lists), (POSTCODES_MAP, lists), (CELLS, lists), (NAME_KEYS, name_lists)]
        {
            let map = Map::new(self.section(map)).map_err(|_| FrozenError::Damaged("a key map"))?;
            let mut stream = map.stream();
            while let Some((_, value)) = stream.next() {
                if (value >> 32) + (value & 0xffff_ffff) > lists {
                    return Err(FrozenError::Damaged("a key's list"));
                }
            }
        }
        Ok(())
    }

    fn section(&self, field: usize) -> &[u8] {
        let (at, count) = (self.header[field] as usize, self.header[field + 1] as usize);
        let size = match field {
            STREETS => STREET,
            HOUSES => HOUSE,
            LISTS | NAME_LISTS => 4,
            POSTCODES | SOURCES | CATEGORIES => 8,
            NAMES => NAME,
            LOCALITIES => LOCALITY,
            _ => 1,
        };
        &self.data.as_ref()[at..at + count * size]
    }

    fn map(&self, field: usize) -> Map<&[u8]> {
        // Checked when the file was opened.
        Map::new(self.section(field)).expect("a checked key map")
    }

    fn list(&self, value: u64) -> Vec<usize> {
        self.list_in(LISTS, value)
    }

    fn list_in(&self, field: usize, value: u64) -> Vec<usize> {
        let lists = self.section(field);
        let (start, len) = ((value >> 32) as usize, (value & 0xffff_ffff) as usize);
        (start..start + len).map(|i| u32_at(lists, i * 4) as usize).collect()
    }

    fn text(&self, at: usize) -> &str {
        let data = self.data.as_ref();
        let (start, len) = (u32_at(data, at) as usize, u32_at(data, at + 4) as usize);
        std::str::from_utf8(&self.section(STRINGS)[start..start + len]).unwrap_or_default()
    }

    /// The keys of a map within `max` typing errors of `wanted`, with their values and errors: a Levenshtein
    /// automaton visits only the keys that can match; where it would grow too big, the keys with the same beginning.
    fn within(&self, field: usize, wanted: &str, max: usize) -> Vec<(u64, usize)> {
        let map = self.map(field);
        let mut found = Vec::new();
        let mut take = |key: &[u8], value: u64| {
            if let Some(d) = std::str::from_utf8(key).ok().and_then(|k| distance(wanted, k, max)) {
                found.push((value, d));
            }
        };
        match automaton(wanted, max) {
            Some(automaton) => {
                let mut stream = map.search(&*automaton).into_stream();
                while let Some((key, value)) = stream.next() {
                    take(key, value);
                }
            }
            // Too long for an automaton (about 50 characters at two errors): only the keys that begin like it – a
            // scan of all keys took 100 ms.
            None => {
                let prefix: String = wanted.chars().take(PREFIX).collect();
                let mut stream = map.range().ge(&prefix).into_stream();
                while let Some((key, value)) = stream.next() {
                    if !key.starts_with(prefix.as_bytes()) {
                        break;
                    }
                    take(key, value);
                }
            }
        }
        found
    }

    fn street_at(&self, id: usize) -> usize {
        self.header[STREETS] as usize + id * STREET
    }

    /// The values of the first `keys` keys of a map that start with `prefix`, in key order.
    fn with_prefix(&self, field: usize, prefix: &str, keys: usize) -> Vec<u64> {
        let map = self.map(field);
        let mut stream = map.range().ge(prefix).into_stream();
        let mut found = Vec::new();
        while let Some((key, value)) = stream.next() {
            if !key.starts_with(prefix.as_bytes()) || found.len() == keys {
                break;
            }
            found.push(value);
        }
        found
    }

    /// The layout of the file: [`LAYOUT`], the only one opened.
    pub fn layout(&self) -> u8 {
        LAYOUT
    }
}

impl<B: AsRef<[u8]>> Store for Frozen<B> {
    fn streets_by_key(&self, key: &str) -> Vec<usize> {
        self.map(KEYS).get(key).map(|v| self.list(v)).unwrap_or_default()
    }

    fn streets_within(&self, wanted: &str, max: usize) -> Vec<(usize, usize)> {
        self.within(KEYS, wanted, max)
            .into_iter()
            .flat_map(|(v, d)| self.list(v).into_iter().map(move |id| (id, d)))
            .collect()
    }

    fn streets_by_place(&self, key: &str) -> Option<Vec<usize>> {
        self.map(PLACES).get(key).map(|v| self.list(v))
    }

    fn places_within(&self, wanted: &str, max: usize) -> Option<(Vec<usize>, usize)> {
        let mut best = None;
        for (value, d) in self.within(PLACES, wanted, max) {
            closest(&mut best, self.list(value), d);
        }
        best
    }

    fn streets_by_postcode(&self, postcode: &str) -> Option<Vec<usize>> {
        self.map(POSTCODES_MAP).get(postcode).map(|v| self.list(v))
    }

    fn street_name(&self, id: usize) -> (&str, &str) {
        let at = self.street_at(id);
        (self.text(at), self.text(at + 8))
    }

    fn street(&self, id: usize) -> StreetView<'_> {
        let at = self.street_at(id);
        let data = self.data.as_ref();
        let numbers = at + STREET_TEXTS * 8;
        let (first, count) = (u32_at(data, numbers) as usize, u32_at(data, numbers + 4) as usize);
        let houses = (first..first + count)
            .map(|i| {
                let h = self.header[HOUSES] as usize + i * HOUSE;
                let number = HouseNumber { number: u32_at(data, h), suffix: self.text(h + 4).to_owned() };
                let house = House {
                    postcode: u32_at(data, h + 12),
                    lon: f64_at(data, h + 16),
                    lat: f64_at(data, h + 24),
                    sources: u32_at(data, h + 32),
                    official: u32_at(data, h + 36) != 0,
                };
                (number, house)
            })
            .collect();
        let area = self.text(at + 32);
        StreetView { name: self.text(at), place: self.text(at + 16), district: self.text(at + 24), area, houses }
    }

    fn place_size(&self, id: usize) -> usize {
        u32_at(self.data.as_ref(), self.street_at(id) + STREET_TEXTS * 8 + 8) as usize
    }

    fn postcode(&self, id: u32) -> &str {
        self.text(self.header[POSTCODES] as usize + id as usize * 8)
    }

    fn has_postcodes(&self) -> bool {
        self.header[POSTCODES + 1] > 1
    }

    fn sources(&self, bits: u32) -> Vec<String> {
        let at = self.header[SOURCES] as usize;
        source_names((0..self.header[SOURCES + 1] as usize).map(|i| self.text(at + i * 8)), bits)
    }

    fn street_count(&self) -> usize {
        self.header[STREETS + 1] as usize
    }

    fn streets_with_prefix(&self, prefix: &str, keys: usize) -> Vec<usize> {
        self.with_prefix(KEYS, prefix, keys).into_iter().flat_map(|v| self.list(v)).collect()
    }

    fn places_with_prefix(&self, prefix: &str, keys: usize) -> Vec<usize> {
        let found = self.with_prefix(PLACES, prefix, PREFIX_SCAN);
        let lists = self.section(LISTS);
        // A key's first street tells its place's size.
        let size = |value: &u64| match value & 0xffff_ffff {
            0 => 0,
            _ => self.place_size(u32_at(lists, (value >> 32) as usize * 4) as usize),
        };
        biggest(found, keys, size).into_iter().flat_map(|v| self.list(v)).collect()
    }

    fn streets_by_postcode_prefix(&self, prefix: &str) -> Option<Vec<usize>> {
        let found: Vec<usize> =
            self.with_prefix(POSTCODES_MAP, prefix, usize::MAX).into_iter().flat_map(|v| self.list(v)).collect();
        (!found.is_empty()).then_some(found)
    }

    fn streets_in_cell(&self, cell: u64) -> Vec<usize> {
        self.map(CELLS).get(cell.to_be_bytes()).map(|v| self.list(v)).unwrap_or_default()
    }

    fn name_count(&self) -> usize {
        self.header[NAMES + 1] as usize
    }

    fn named(&self, id: usize) -> NamedView<'_> {
        let data = self.data.as_ref();
        let at = self.header[NAMES] as usize + id * NAME;
        let (category, postcode, locality) = (u32_at(data, at + 24), u32_at(data, at + 28), u32_at(data, at + 32));
        let place = self.header[LOCALITIES] as usize + locality as usize * LOCALITY;
        NamedView {
            name: self.text(at),
            street: self.text(at + 8),
            housenumber: self.text(at + 16),
            category: self.text(self.header[CATEGORIES] as usize + category as usize * 8),
            postcode: self.postcode(postcode),
            place: self.text(place),
            place_key: self.text(place + 8),
            short_key: self.text(place + 16),
            district: self.text(place + 24),
            district_key: self.text(place + 32),
            area: self.text(place + 40),
            place_size: u32_at(data, place + 48) as usize,
            lon: from_e7(data, at + 36),
            lat: from_e7(data, at + 40),
            sources: u32_at(data, at + 44),
        }
    }

    fn names_by_key(&self, key: &str) -> Vec<usize> {
        self.map(NAME_KEYS).get(key).map(|v| self.list_in(NAME_LISTS, v)).unwrap_or_default()
    }

    fn names_within(&self, wanted: &str, max: usize) -> Vec<(usize, usize)> {
        self.within(NAME_KEYS, wanted, max)
            .into_iter()
            .flat_map(|(v, d)| self.list_in(NAME_LISTS, v).into_iter().map(move |id| (id, d)))
            .collect()
    }

    fn names_with_prefix(&self, prefix: &str, keys: usize) -> Vec<usize> {
        self.with_prefix(NAME_KEYS, prefix, keys).into_iter().flat_map(|v| self.list_in(NAME_LISTS, v)).collect()
    }
}

/// How many automata a thread keeps: the readings of one query, in every key map and layer. One for two typing errors
/// takes megabytes; with 32 a server for Germany grew by 1.1 GB within 600 queries, with 8 by 0.6 GB at the same
/// answer times (2026-12-12, four threads; spec § 9).
const AUTOMATA: usize = 8;

/// Automata by the text and the errors they allow; none where one would grow too big.
type Automata = Vec<((String, usize), Option<std::rc::Rc<Levenshtein>>)>;

/// For keys too long for an automaton: how many first characters must match.
const PREFIX: usize = 4;

thread_local! {
    static AUTOMATA_MADE: std::cell::RefCell<Automata> = const { std::cell::RefCell::new(Vec::new()) };
}

/// A Levenshtein automaton for `wanted`, or none where it would grow too big. Building one takes milliseconds –
/// longer than searching with it – so the last few are kept: one query asks for the same in several maps and layers.
fn automaton(wanted: &str, max: usize) -> Option<std::rc::Rc<Levenshtein>> {
    AUTOMATA_MADE.with(|made| {
        let mut made = made.borrow_mut();
        let id = (wanted.to_owned(), max);
        if let Some((_, automaton)) = made.iter().find(|(k, _)| *k == id) {
            return automaton.clone();
        }
        let automaton = Levenshtein::new(wanted, max as u32).ok().map(std::rc::Rc::new);
        if made.len() == AUTOMATA {
            made.remove(0);
        }
        made.push((id, automaton.clone()));
        automaton
    })
}

impl<B: AsRef<[u8]>> Geocoder for Frozen<B> {
    fn find(&self, query: &Query, options: &Options) -> Vec<Hit> {
        find(self, query, options)
    }

    fn reverse(&self, lat: f64, lon: f64, options: &Reverse) -> Vec<Hit> {
        crate::reverse::reverse(self, lat, lon, options)
    }

    fn names(&self) -> usize {
        self.header[NAMES + 1] as usize
    }

    fn size(&self) -> (usize, usize) {
        (self.header[STREETS + 1] as usize, self.header[ADDRESSES] as usize)
    }

    fn meta(&self) -> Meta {
        // Checked as UTF-8 when the file was opened; lines of another kind are for later versions.
        let text = std::str::from_utf8(self.section(META)).unwrap_or_default();
        let mut meta = Meta::default();
        for line in text.lines() {
            if let ["date", source, date] = line.split('\t').collect::<Vec<_>>()[..] {
                meta.dates.insert(source.to_owned(), date.to_owned());
            }
        }
        meta
    }

    fn coverage(&self) -> Coverage {
        crate::index::coverage(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn index() -> Index {
        let text = include_str!("../../../tests/fixtures/musterstadt.csv");
        let mut index = Index::new();
        for record in crate::intermediate::parse(text).unwrap() {
            index.add(&record);
        }
        index
    }

    #[test]
    fn the_file_answers_as_the_index_does() {
        let index = index();
        let frozen = Frozen::open(index.to_bytes()).unwrap();
        assert_eq!(Geocoder::size(&frozen), index.size());
        for query in [
            "Musterstraße 7-9 Musterstadt",
            "Bismarkstrasse 1 Musterstadt",
            "Seegefelder Weg 11 Seefeld",
            "Musterstrasse Musterstadt",
            "12345 Musterstadt Musterstraße 3",
            "Karl Marx Allee 14",
        ] {
            assert_eq!(frozen.search(query, 5), index.search(query, 5), "{query}");
        }
        // Named places and reverse geocoding (layout 3).
        let index = crate::index::tests::with_names();
        let frozen = Frozen::open(index.to_bytes()).unwrap();
        assert_eq!(Geocoder::names(&frozen), 3);
        for query in ["Fernsehturm Stuttgart", "Fernsehturm Berlin", "Apotheke Musterstadt", "Fernsehtrum Stuttgart"] {
            assert_eq!(frozen.search(query, 5), index.search(query, 5), "{query}");
        }
        let options = Reverse { limit: 5, radius: 5000.0 };
        for (lat, lon) in [(52.5208, 13.4095), (48.77, 9.185), (52.1, 13.1)] {
            assert_eq!(frozen.reverse(lat, lon, &options), index.reverse(lat, lon, &options));
        }
    }

    #[test]
    fn damage_is_found() {
        let bytes = index().to_bytes();
        assert_eq!(Frozen::open(&bytes[..10]).err(), Some(FrozenError::Magic));
        let mut wrong = bytes.clone();
        wrong[7] = 9;
        assert_eq!(Frozen::open(&wrong[..]).err(), Some(FrozenError::Magic));
        assert!(matches!(Frozen::open(&bytes[..bytes.len() - 1]), Err(FrozenError::Damaged(_))));
        // A street's first house far beyond the houses.
        let mut wrong = bytes.clone();
        let at = u64::from_le_bytes(self::bytes(&bytes, MAGIC.len() + STREETS * 8)) as usize + 40;
        wrong[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(matches!(Frozen::open(&wrong[..]), Err(FrozenError::Damaged(_))));
    }

    #[test]
    fn other_magic_is_refused() {
        let mut bytes = Vec::new();
        write(&index(), &mut bytes).unwrap();
        assert!(Frozen::open(&bytes[..]).is_ok());
        bytes[..5].copy_from_slice(b"OTHER");
        assert!(matches!(Frozen::open(&bytes[..]), Err(FrozenError::Magic)));
    }

    #[test]
    fn layout_1_is_refused() {
        let mut bytes = index().to_bytes();
        for older in [1, 2] {
            bytes[7] = older;
            assert!(matches!(Frozen::open(&bytes[..]), Err(FrozenError::Magic)));
        }
    }
}
