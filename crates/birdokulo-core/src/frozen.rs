// SPDX-License-Identifier: AGPL-3.0-or-later
//! The index file (spec § 7.2): an [`Index`] written once and read in place – no parsing, no building when a server
//! starts. Keys are in finite-state transducers (`fst`), everything else in fixed-size records; all numbers little
//! endian. [`Frozen`] reads any bytes – a file read into memory, or a memory map – and checks all of them once when
//! it opens them, so that a search never reads outside them.
//!
//! Layout 2: the magic `BIRDO` 0 0 2, then a header of [`FIELDS`] u64 (offsets and counts of the sections), then the
//! sections: strings (UTF-8, referenced as offset and length), streets ([`STREET`] bytes each), houses ([`HOUSE`]
//! bytes each, per street in house-number order), lists of street ids (u32), the three key maps (street, place and
//! postcode key → a list, as start << 32 | length), the postcodes and the sources (string references), and what the
//! file says about its data (UTF-8 lines `date<TAB>source<TAB>YYYY-MM-DD`).
//!
//! Layout 1 (magic `BIRDO` 0 0 1, or `FALGIS` 0 1 from before the rename) is still read: its streets have no
//! municipality key and it has no dates (spec § 7.2: the current layout and the one before it are read).

use std::collections::{BTreeMap, HashMap};

use fst::{IntoStreamer, Map, MapBuilder, Streamer, automaton::Levenshtein};

use crate::{
    housenumber::HouseNumber,
    index::{
        Coverage, Geocoder, Hit, House, Index, Meta, Options, Query, Store, StreetView, closest, find, source_names,
    },
    normalize::distance,
};

/// The first bytes of an index file; the last one is the version of the layout.
pub const MAGIC: &[u8; 8] = b"BIRDO\x00\x00\x02";
/// Layout 1, still read (spec § 7.2).
pub const MAGIC_1: &[u8; 8] = b"BIRDO\x00\x00\x01";
/// Layout 1, written before the project was renamed from falgis (2026-12-12). Read, never written.
pub const OLD_MAGIC: &[u8; 8] = b"FALGIS\x00\x01";

/// The layout of an index file from its first bytes: 2, 1, or none.
fn layout(head: &[u8]) -> Option<u8> {
    let head = head.get(..MAGIC.len())?;
    if head == MAGIC {
        Some(2)
    } else if head == MAGIC_1 || head == OLD_MAGIC {
        Some(1)
    } else {
        None
    }
}

/// Whether bytes start like an index file of a layout this version reads.
pub fn is_magic(head: &[u8]) -> bool {
    layout(head).is_some()
}
/// Header fields of layout 2; layout 1 has the first [`FIELDS_1`].
const FIELDS: usize = 21;
const FIELDS_1: usize = 19;
/// A street: name, key, place, district, municipality key (each offset and length), first house, house count,
/// addresses in the place. Layout 1 has no municipality key.
const STREET: usize = 5 * 8 + 3 * 4;
const STREET_1: usize = 4 * 8 + 3 * 4;
/// A house: number, suffix (offset and length), postcode, longitude, latitude, sources, official.
const HOUSE: usize = 4 + 8 + 4 + 8 + 8 + 4 + 4;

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

/// Why bytes are not an index file of this version.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum FrozenError {
    /// Not an index file, or one of a layout this version does not read.
    #[error("not a birdokulo index file of layout 1 or 2 – the layouts this version reads")]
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
fn key_map(map: &HashMap<String, Vec<usize>>, lists: &mut Vec<u32>) -> Vec<u8> {
    let sorted: BTreeMap<&String, &Vec<usize>> = map.iter().collect();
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
    let sections: [(usize, &[u8], usize); 10] = [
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

/// An index file, read in place.
pub struct Frozen<B> {
    data: B,
    header: [u64; FIELDS],
    /// The layout: 1 or 2.
    layout: u8,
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
        let layout = layout(bytes).ok_or(FrozenError::Magic)?;
        let fields = if layout == 1 { FIELDS_1 } else { FIELDS };
        if bytes.len() < MAGIC.len() + fields * 8 {
            return Err(FrozenError::Magic);
        }
        let mut header = [0u64; FIELDS];
        for (i, field) in header.iter_mut().take(fields).enumerate() {
            *field = u64::from_le_bytes(self::bytes(bytes, MAGIC.len() + i * 8));
        }
        if layout == 1 {
            // No dates: an empty section at the end of the header.
            header[META] = (MAGIC.len() + fields * 8) as u64;
        }
        let frozen = Frozen { data, header, layout };
        frozen.check()?;
        Ok(frozen)
    }

    /// The bytes of one street record.
    fn street_size(&self) -> usize {
        if self.layout == 1 { STREET_1 } else { STREET }
    }

    /// The number of string references at the start of a street record; the three u32 follow them.
    fn street_texts(&self) -> usize {
        if self.layout == 1 { 4 } else { 5 }
    }

    fn check(&self) -> Result<(), FrozenError> {
        let data = self.data.as_ref();
        let h = &self.header;
        let header = (MAGIC.len() + if self.layout == 1 { FIELDS_1 } else { FIELDS } * 8) as u64;
        let span = |field: usize, size: usize| -> Result<(), FrozenError> {
            let end = h[field].checked_add(h[field + 1].checked_mul(size as u64).ok_or(FrozenError::Damaged("size"))?);
            match end {
                Some(end) if h[field] >= header && end <= data.len() as u64 => Ok(()),
                _ => Err(FrozenError::Damaged("a section lies outside the file")),
            }
        };
        span(STRINGS, 1)?;
        span(STREETS, self.street_size())?;
        span(HOUSES, HOUSE)?;
        span(LISTS, 4)?;
        for map in [KEYS, PLACES, POSTCODES_MAP] {
            span(map, 1)?;
        }
        span(POSTCODES, 8)?;
        span(SOURCES, 8)?;
        span(META, 1)?;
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
        let texts = self.street_texts();
        for i in 0..streets {
            let at = h[STREETS] as usize + i * self.street_size();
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
        for table in [POSTCODES, SOURCES] {
            for i in 0..h[table + 1] as usize {
                text(h[table] as usize + i * 8)?;
            }
        }
        let lists = h[LISTS + 1];
        for i in 0..lists as usize {
            if u32_at(data, h[LISTS] as usize + i * 4) as usize >= streets {
                return Err(FrozenError::Damaged("a list"));
            }
        }
        for map in [KEYS, PLACES, POSTCODES_MAP] {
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
            STREETS => self.street_size(),
            HOUSES => HOUSE,
            LISTS => 4,
            POSTCODES | SOURCES => 8,
            _ => 1,
        };
        &self.data.as_ref()[at..at + count * size]
    }

    fn map(&self, field: usize) -> Map<&[u8]> {
        // Checked when the file was opened.
        Map::new(self.section(field)).expect("a checked key map")
    }

    fn list(&self, value: u64) -> Vec<usize> {
        let lists = self.section(LISTS);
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
        self.header[STREETS] as usize + id * self.street_size()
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

    /// The layout of the file: 1 or 2.
    pub fn layout(&self) -> u8 {
        self.layout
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
        let numbers = at + self.street_texts() * 8;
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
        let area = if self.layout == 1 { "" } else { self.text(at + 32) };
        StreetView { name: self.text(at), place: self.text(at + 16), district: self.text(at + 24), area, houses }
    }

    fn place_size(&self, id: usize) -> usize {
        u32_at(self.data.as_ref(), self.street_at(id) + self.street_texts() * 8 + 8) as usize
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
        self.with_prefix(PLACES, prefix, keys).into_iter().flat_map(|v| self.list(v)).collect()
    }

    fn streets_by_postcode_prefix(&self, prefix: &str) -> Option<Vec<usize>> {
        let found: Vec<usize> =
            self.with_prefix(POSTCODES_MAP, prefix, usize::MAX).into_iter().flat_map(|v| self.list(v)).collect();
        (!found.is_empty()).then_some(found)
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

    /// Layout 1, as 0.1 wrote it: the header without the dates, streets without the municipality key.
    fn layout_1(index: &Index, magic: &[u8; 8]) -> Vec<u8> {
        let two = index.to_bytes();
        let frozen = Frozen::open(&two[..]).unwrap();
        let h = frozen.header;
        let shift = (FIELDS - FIELDS_1) * 8;
        let streets = h[STREETS + 1] as usize;
        let mut out = magic.to_vec();
        let mut header = h;
        for field in [STRINGS, STREETS, HOUSES, LISTS, KEYS, PLACES, POSTCODES_MAP, POSTCODES, SOURCES] {
            header[field] -= shift as u64;
            if field > STREETS {
                header[field] -= (streets * (STREET - STREET_1)) as u64;
            }
        }
        out.extend(header[..FIELDS_1].iter().flat_map(|v| v.to_le_bytes()));
        out.extend_from_slice(frozen.section(STRINGS));
        for chunk in frozen.section(STREETS).chunks(STREET) {
            out.extend_from_slice(&chunk[..32]);
            out.extend_from_slice(&chunk[40..]);
        }
        for field in [HOUSES, LISTS, KEYS, PLACES, POSTCODES_MAP, POSTCODES, SOURCES] {
            out.extend_from_slice(frozen.section(field));
        }
        out
    }

    #[test]
    fn layout_1_still_opens() {
        let mut index = index();
        index.add(&crate::Record {
            source: "be".into(),
            street: "Amtsweg".into(),
            housenumber: "1".into(),
            postcode: String::new(),
            place: "Musterstadt".into(),
            district: String::new(),
            area: "11000000".into(),
            lon: 13.2,
            lat: 52.2,
        });
        index.set_date("be", "2026-12-01");
        let two = Frozen::open(index.to_bytes()).unwrap();
        assert_eq!(two.layout(), 2);
        assert_eq!(two.meta().dates.get("be").map(String::as_str), Some("2026-12-01"));
        assert_eq!(two.search("Amtsweg 1", 1)[0].state.as_deref(), Some("DE-BE"));
        for magic in [MAGIC_1, OLD_MAGIC] {
            let one = Frozen::open(layout_1(&index, magic)).unwrap();
            assert_eq!(one.layout(), 1);
            assert_eq!(one.meta(), Meta::default(), "no dates in layout 1");
            let hit = &one.search("Amtsweg 1", 1)[0];
            assert_eq!((hit.municipality_key.as_deref(), hit.lon), (None, 13.2), "no key in layout 1");
            for query in ["Musterstraße 7-9 Musterstadt", "Bismarkstrasse 1 Musterstadt", "Musterstadt"] {
                let strip = |mut hits: Vec<Hit>| {
                    hits.iter_mut().for_each(|h| h.locate(""));
                    hits
                };
                assert_eq!(strip(one.search(query, 5)), strip(two.search(query, 5)), "{query}");
            }
        }
    }
}
