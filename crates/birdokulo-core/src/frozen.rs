// SPDX-License-Identifier: AGPL-3.0-or-later
//! The index file (spec § 7.2): an [`Index`] written once and read in place – no parsing, no building when a server
//! starts. Keys are in finite-state transducers (`fst`), everything else in fixed-size records; all numbers little
//! endian. [`Frozen`] reads the file read into memory whole, or ([`Frozen::on_disk`]) all of it but the houses, which
//! it reads from the file when a street's are needed – positional reads, no memory map, no `unsafe`. It checks what
//! it holds once when it opens the file, and a house when it reads it, so that a search never reads outside them.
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

use fst::{IntoStreamer, Map, MapBuilder, Streamer};

use crate::{
    housenumber::HouseNumber,
    index::{
        Coverage, Geocoder, Hit, House, Index, Meta, Nearby, Options, PREFIX_SCAN, Query, Reverse, Store, StreetView,
        biggest, closest, find, source_names,
    },
    names::NamedView,
    normalize::distance,
    typos::Typos,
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
    /// The file could not be read ([`Frozen::on_disk`]).
    #[error("the index file could not be read: {0}")]
    Read(String),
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

/// The size of a section's items in bytes: records, string references, list entries; 1 for bytes.
fn item_size(field: usize) -> usize {
    match field {
        STREETS => STREET,
        HOUSES => HOUSE,
        LISTS | NAME_LISTS => 4,
        POSTCODES | SOURCES | CATEGORIES => 8,
        NAMES => NAME,
        LOCALITIES => LOCALITY,
        _ => 1,
    }
}

/// Checks a key map: every key's list lies within the `lists` entries. Walking all of it also shows that a search
/// through it never leaves its bytes.
fn check_map(bytes: &[u8], lists: u64) -> Result<(), FrozenError> {
    let map = Map::new(bytes).map_err(|_| FrozenError::Damaged("a key map"))?;
    let mut stream = map.stream();
    while let Some((_, value)) = stream.next() {
        if (value >> 32) + (value & 0xffff_ffff) > lists {
            return Err(FrozenError::Damaged("a key's list"));
        }
    }
    Ok(())
}

/// Reads an index file at a position, without a cursor: how a [`Frozen`] opened with [`Frozen::on_disk`] reads the
/// sections it leaves in the file. The store implements it with positional reads, which are safe to call from several
/// threads at once – no memory map, no `unsafe` (spec § 7.2).
pub trait ReadAt: Send + Sync {
    /// Fills `out` with the bytes from `at` on; an error if the file has fewer.
    fn read_exact_at(&self, out: &mut [u8], at: u64) -> std::io::Result<()>;
}

impl ReadAt for Vec<u8> {
    fn read_exact_at(&self, out: &mut [u8], at: u64) -> std::io::Result<()> {
        let from = usize::try_from(at).ok().and_then(|at| self.get(at..at.checked_add(out.len())?));
        out.copy_from_slice(from.ok_or(std::io::ErrorKind::UnexpectedEof)?);
        Ok(())
    }
}

/// The sections [`Frozen::on_disk`] leaves in the file and reads when they are needed: the houses, 892 of the 1,174 MB
/// of Germany (layout 3) – a search reads the houses of a few streets, each in one read. Everything else – strings,
/// streets, key maps and lists, named places – stays in memory: the key maps are walked for typing errors, the named
/// places looked at by the thousand in one query (spec § 9, 2026-12-13).
const ON_DISK: [usize; 1] = [HOUSES];

/// An index file, read in place: whole in memory ([`Frozen::open`]), or all but its houses, which are read from the
/// file when a street's are needed ([`Frozen::on_disk`]).
pub struct Frozen<B> {
    /// The bytes in memory: the whole file, or the file without the sections in `gaps`.
    data: B,
    header: [u64; FIELDS],
    /// The length of the file.
    len: u64,
    /// Where the sections not in `data` are read from; none when the file is in memory whole.
    file: Option<Box<dyn ReadAt>>,
    /// The sections left in the file, as offset and length in it, in file order.
    gaps: Vec<(u64, u64)>,
    /// The named places by cell of the grid, sorted: made when first asked.
    name_cells: std::sync::OnceLock<Vec<(u64, u32)>>,
}

impl<B> std::fmt::Debug for Frozen<B> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Frozen")
            .field("streets", &self.header[STREETS + 1])
            .field("on_disk", &self.gaps)
            .finish_non_exhaustive()
    }
}

/// The header fields of an index file's first bytes.
fn header(head: &[u8]) -> Result<[u64; FIELDS], FrozenError> {
    if !is_magic(head) || head.len() < MAGIC.len() + FIELDS * 8 {
        return Err(FrozenError::Magic);
    }
    let mut header = [0u64; FIELDS];
    for (i, field) in header.iter_mut().enumerate() {
        *field = u64::from_le_bytes(bytes(head, MAGIC.len() + i * 8));
    }
    Ok(header)
}

/// Where a section lies in the file: offset and length in bytes, if it lies after the header and within `len`.
fn span(header: &[u64; FIELDS], field: usize, len: u64) -> Result<(u64, u64), FrozenError> {
    let size = header[field + 1].checked_mul(item_size(field) as u64).ok_or(FrozenError::Damaged("size"))?;
    match header[field].checked_add(size) {
        Some(end) if header[field] >= (MAGIC.len() + FIELDS * 8) as u64 && end <= len => Ok((header[field], size)),
        _ => Err(FrozenError::Damaged("a section lies outside the file")),
    }
}

impl<B: AsRef<[u8]>> Frozen<B> {
    /// Opens an index file in memory and checks every section, reference and list in it.
    pub fn open(data: B) -> Result<Self, FrozenError> {
        let header = header(data.as_ref())?;
        let len = data.as_ref().len() as u64;
        let frozen = Frozen { data, header, len, file: None, gaps: Vec::new(), name_cells: std::sync::OnceLock::new() };
        frozen.check()?;
        Ok(frozen)
    }
}

impl Frozen<Vec<u8>> {
    /// Opens an index file of `len` bytes on disk: reads all of it into memory but the houses ([`ON_DISK`]), which are
    /// read from `file` when a street's are needed. It checks what it reads as [`Frozen::open`] does; a house is
    /// checked when it is read, and one that is damaged – or a file that changed under it – reads as no house or an
    /// empty text, never outside the file. So the file must not be changed in place while it is open: a new one is
    /// renamed over it (docs/operation.md).
    pub fn on_disk(file: Box<dyn ReadAt>, len: u64) -> Result<Self, FrozenError> {
        let read = |e: std::io::Error| FrozenError::Read(e.to_string());
        let mut head = vec![0u8; MAGIC.len() + FIELDS * 8];
        if len < head.len() as u64 {
            return Err(FrozenError::Magic);
        }
        file.read_exact_at(&mut head, 0).map_err(read)?;
        let header = header(&head)?;
        let mut gaps = ON_DISK.iter().map(|&field| span(&header, field, len)).collect::<Result<Vec<_>, _>>()?;
        gaps.sort_unstable();
        if gaps.windows(2).any(|w| w[0].0 + w[0].1 > w[1].0) {
            return Err(FrozenError::Damaged("sections overlap"));
        }
        let kept = len - gaps.iter().map(|(_, n)| n).sum::<u64>();
        let mut data = vec![0u8; usize::try_from(kept).map_err(|_| FrozenError::Damaged("size"))?];
        let (mut from, mut to) = (0u64, 0usize);
        for (at, n) in gaps.iter().copied().chain([(len, 0)]) {
            let part = (at - from) as usize;
            file.read_exact_at(&mut data[to..to + part], from).map_err(read)?;
            to += part;
            from = at + n;
        }
        let frozen = Frozen { data, header, len, file: Some(file), gaps, name_cells: std::sync::OnceLock::new() };
        frozen.check()?;
        Ok(frozen)
    }
}

impl<B: AsRef<[u8]>> Frozen<B> {
    fn check(&self) -> Result<(), FrozenError> {
        let h = &self.header;
        for field in [
            STRINGS,
            STREETS,
            HOUSES,
            LISTS,
            KEYS,
            PLACES,
            POSTCODES_MAP,
            POSTCODES,
            SOURCES,
            META,
            NAMES,
            NAME_LISTS,
            CATEGORIES,
            LOCALITIES,
            CELLS,
            NAME_KEYS,
        ] {
            let (at, n) = span(h, field, self.len)?;
            // A section in memory must not reach into one left in the file.
            if !self.left_in_file(field) && self.gaps.iter().any(|&(g, m)| at < g + m && at + n > g) {
                return Err(FrozenError::Damaged("sections overlap"));
            }
        }
        if std::str::from_utf8(self.section(META)).is_err() {
            return Err(FrozenError::Damaged("what the file says about its data"));
        }
        if h[SOURCES + 1] > 32 {
            return Err(FrozenError::Damaged("more than 32 sources"));
        }
        // The key maps are walked key by key, each on a thread of its own beside the records: for Germany the names'
        // map alone takes 0.6 s, all of it one after another 1 s (2026-12-13).
        let (lists, name_lists) = (h[LISTS + 1], h[NAME_LISTS + 1]);
        let maps = [(KEYS, lists), (PLACES, lists), (POSTCODES_MAP, lists), (CELLS, lists), (NAME_KEYS, name_lists)]
            .map(|(map, lists)| (self.section(map), lists));
        std::thread::scope(|scope| {
            let maps = maps.map(|(bytes, lists)| scope.spawn(move || check_map(bytes, lists)));
            let records = self.check_records();
            for map in maps {
                map.join().unwrap_or(Err(FrozenError::Damaged("a key map")))?;
            }
            records
        })
    }

    /// Checks the records, string references and lists, all but the houses left in the file.
    fn check_records(&self) -> Result<(), FrozenError> {
        let h = &self.header;
        let strings = self.section(STRINGS);
        let text = |record: &[u8], at: usize| -> Result<(), FrozenError> {
            let (start, len) = (u32_at(record, at) as usize, u32_at(record, at + 4) as usize);
            match strings.get(start..start + len).map(std::str::from_utf8) {
                Some(Ok(_)) => Ok(()),
                _ => Err(FrozenError::Damaged("a string")),
            }
        };
        let (streets, houses) = (h[STREETS + 1] as usize, h[HOUSES + 1] as usize);
        for street in self.section(STREETS).as_chunks::<STREET>().0.iter() {
            for field in 0..STREET_TEXTS {
                text(street, field * 8)?;
            }
            let numbers = STREET_TEXTS * 8;
            let (first, count) = (u32_at(street, numbers) as usize, u32_at(street, numbers + 4) as usize);
            if first + count > houses {
                return Err(FrozenError::Damaged("a street's houses"));
            }
        }
        // Houses left in the file are checked when they are read.
        if !self.left_in_file(HOUSES) {
            for house in self.section(HOUSES).as_chunks::<HOUSE>().0.iter() {
                text(house, 4)?;
                if u64::from(u32_at(house, 12)) >= h[POSTCODES + 1] {
                    return Err(FrozenError::Damaged("a house's postcode"));
                }
            }
        }
        for table in [POSTCODES, SOURCES, CATEGORIES] {
            for reference in self.section(table).as_chunks::<8>().0.iter() {
                text(reference, 0)?;
            }
        }
        let localities = h[LOCALITIES + 1] as usize;
        for locality in self.section(LOCALITIES).as_chunks::<LOCALITY>().0.iter() {
            for field in 0..6 {
                text(locality, field * 8)?;
            }
        }
        let names = h[NAMES + 1] as usize;
        for named in self.section(NAMES).as_chunks::<NAME>().0.iter() {
            for field in 0..3 {
                text(named, field * 8)?;
            }
            let (category, postcode, locality) = (u32_at(named, 24), u32_at(named, 28), u32_at(named, 32));
            if u64::from(category) >= h[CATEGORIES + 1]
                || u64::from(postcode) >= h[POSTCODES + 1]
                || locality as usize >= localities
            {
                return Err(FrozenError::Damaged("a named place"));
            }
        }
        if self.section(NAME_LISTS).as_chunks::<4>().0.iter().any(|id| u32_at(id, 0) as usize >= names) {
            return Err(FrozenError::Damaged("a list of named places"));
        }
        if self.section(LISTS).as_chunks::<4>().0.iter().any(|id| u32_at(id, 0) as usize >= streets) {
            return Err(FrozenError::Damaged("a list"));
        }
        Ok(())
    }

    /// Whether a section is left in the file, read when needed.
    fn left_in_file(&self, field: usize) -> bool {
        self.file.is_some() && ON_DISK.contains(&field)
    }

    /// A section in memory; checked when the file was opened.
    fn section(&self, field: usize) -> &[u8] {
        debug_assert!(!self.left_in_file(field), "a section left in the file");
        let at = self.header[field];
        // Its place in memory: its offset in the file less the sections before it that are left in the file.
        let start = (at - self.gaps.iter().filter(|(g, n)| g + n <= at).map(|(_, n)| n).sum::<u64>()) as usize;
        &self.data.as_ref()[start..start + self.header[field + 1] as usize * item_size(field)]
    }

    /// Item `i` of a section in memory.
    fn item(&self, field: usize, i: usize) -> &[u8] {
        let size = item_size(field);
        &self.section(field)[i * size..(i + 1) * size]
    }

    /// Items `first..first + count` of a section, from memory or read from the file; none if that read fails.
    fn items(&self, field: usize, first: usize, count: usize) -> std::borrow::Cow<'_, [u8]> {
        let size = item_size(field);
        match &self.file {
            Some(file) if self.left_in_file(field) => {
                let mut out = vec![0u8; count * size];
                if file.read_exact_at(&mut out, self.header[field] + (first * size) as u64).is_err() {
                    out.clear();
                }
                std::borrow::Cow::Owned(out)
            }
            _ => std::borrow::Cow::Borrowed(&self.section(field)[first * size..(first + count) * size]),
        }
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

    /// The string a record references at `at`; empty if the reference is wrong, which only a record read from the
    /// file after it was opened can be.
    fn text(&self, record: &[u8], at: usize) -> &str {
        let (start, len) = (u32_at(record, at) as usize, u32_at(record, at + 4) as usize);
        let strings = self.section(STRINGS);
        strings.get(start..start + len).and_then(|b| std::str::from_utf8(b).ok()).unwrap_or_default()
    }

    /// The string of entry `i` of a table of string references; empty if there is none.
    fn table(&self, field: usize, i: usize) -> &str {
        if i as u64 >= self.header[field + 1] {
            return "";
        }
        self.text(self.item(field, i), 0)
    }

    /// The keys of a map within `max` typing errors of `wanted`, with their values and errors: the walk of
    /// [`Typos`] visits only the keys that can match; for a word too long for it, the keys with the same beginning.
    fn within(&self, field: usize, wanted: &str, max: usize) -> Vec<(u64, usize)> {
        let map = self.map(field);
        let mut found = Vec::new();
        let mut take = |key: &[u8], value: u64| {
            if let Some(d) = std::str::from_utf8(key).ok().and_then(|k| distance(wanted, k, max)) {
                found.push((value, d));
            }
        };
        match Typos::new(wanted, max) {
            Some(typos) => {
                let mut stream = map.search(&typos).into_stream();
                while let Some((key, value)) = stream.next() {
                    take(key, value);
                }
            }
            // Too long (over 63 characters): only the keys that begin like it – a scan of all keys took 100 ms.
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

    /// Whether its houses are read from the file when needed ([`Frozen::on_disk`]) rather than held in memory.
    pub fn reads_on_demand(&self) -> bool {
        self.file.is_some()
    }
}

impl<B: AsRef<[u8]>> Store for Frozen<B> {
    fn names_in_cell(&self, cell: u64) -> Vec<usize> {
        // The index file has no grid of named places (layout 3 stays as it is): made once, when first asked – for
        // Germany some 15 MB.
        let cells = self.name_cells.get_or_init(|| {
            let mut cells: Vec<(u64, u32)> = (0..self.name_count())
                .map(|id| {
                    let named = self.named(id);
                    (crate::reverse::cell(named.lat, named.lon), id as u32)
                })
                .collect();
            cells.sort_unstable();
            cells
        });
        let from = cells.partition_point(|c| c.0 < cell);
        cells[from..].iter().take_while(|c| c.0 == cell).map(|c| c.1 as usize).collect()
    }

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
        let street = self.item(STREETS, id);
        (self.text(street, 0), self.text(street, 8))
    }

    fn street(&self, id: usize) -> StreetView<'_> {
        let street = self.item(STREETS, id);
        let numbers = STREET_TEXTS * 8;
        let (first, count) = (u32_at(street, numbers) as usize, u32_at(street, numbers + 4) as usize);
        let houses = self
            .items(HOUSES, first, count)
            .as_chunks::<HOUSE>()
            .0
            .iter()
            .map(|h| {
                let number = HouseNumber { number: u32_at(h, 0), suffix: self.text(h, 4).to_owned() };
                // A postcode outside the table – only from a file changed after it was opened – is none.
                let postcode = Some(u32_at(h, 12)).filter(|&p| u64::from(p) < self.header[POSTCODES + 1]);
                let house = House {
                    postcode: postcode.unwrap_or(0),
                    lon: f64_at(h, 16),
                    lat: f64_at(h, 24),
                    sources: u32_at(h, 32),
                    official: u32_at(h, 36) != 0,
                };
                (number, house)
            })
            .collect();
        StreetView { houses, ..self.street_head(id) }
    }

    fn street_head(&self, id: usize) -> StreetView<'_> {
        let street = self.item(STREETS, id);
        StreetView {
            name: self.text(street, 0),
            place: self.text(street, 16),
            district: self.text(street, 24),
            area: self.text(street, 32),
            houses: Vec::new(),
        }
    }

    fn place_size(&self, id: usize) -> usize {
        u32_at(self.item(STREETS, id), STREET_TEXTS * 8 + 8) as usize
    }

    fn postcode(&self, id: u32) -> &str {
        self.table(POSTCODES, id as usize)
    }

    fn has_postcodes(&self) -> bool {
        self.header[POSTCODES + 1] > 1
    }

    fn sources(&self, bits: u32) -> Vec<String> {
        source_names((0..self.header[SOURCES + 1] as usize).map(|i| self.table(SOURCES, i)), bits)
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
        let at = self.item(NAMES, id);
        let (category, postcode, locality) = (u32_at(at, 24), u32_at(at, 28), u32_at(at, 32));
        let place = self.item(LOCALITIES, locality as usize);
        NamedView {
            name: self.text(at, 0),
            street: self.text(at, 8),
            housenumber: self.text(at, 16),
            category: self.table(CATEGORIES, category as usize),
            postcode: self.postcode(postcode),
            place: self.text(place, 0),
            place_key: self.text(place, 8),
            short_key: self.text(place, 16),
            district: self.text(place, 24),
            district_key: self.text(place, 32),
            area: self.text(place, 40),
            place_size: u32_at(place, 48) as usize,
            lon: from_e7(at, 36),
            lat: from_e7(at, 40),
            sources: u32_at(at, 44),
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

/// For keys too long for [`Typos`]: how many first characters must match.
const PREFIX: usize = 4;

impl<B: AsRef<[u8]>> Geocoder for Frozen<B> {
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
            // The named places nearest to a point: the grid made on demand finds what the index in memory does.
            let all = Nearby { limit: 5, radius: 5000.0, categories: Vec::new() };
            assert_eq!(frozen.nearby(lat, lon, &all), index.nearby(lat, lon, &all));
        }
        let near = |radius, category: &str| {
            let categories = if category.is_empty() { Vec::new() } else { vec![category.to_owned()] };
            frozen.nearby(52.5208, 13.4095, &Nearby { limit: 5, radius, categories })
        };
        let found = near(1000.0, "");
        assert!(found[0].name.is_some() && found[0].distance.is_some_and(|d| d < 1000.0), "{found:?}");
        let (key, value) = found[0].category.as_deref().unwrap().split_once('=').unwrap();
        assert_eq!(near(1000.0, key)[0], found[0], "by key");
        assert_eq!(near(1000.0, &format!("{key}={value}"))[0], found[0], "by key and value");
        assert!(near(1000.0, "natural=peak").is_empty() && near(1000.0, &key[..2]).is_empty());
    }

    fn on_disk(bytes: &[u8]) -> Result<Frozen<Vec<u8>>, FrozenError> {
        Frozen::on_disk(Box::new(bytes.to_vec()), bytes.len() as u64)
    }

    #[test]
    fn on_disk_answers_as_in_memory() {
        for index in [index(), crate::index::tests::with_names()] {
            let bytes = index.to_bytes();
            let (memory, disk) = (Frozen::open(&bytes[..]).unwrap(), on_disk(&bytes).unwrap());
            assert!(disk.reads_on_demand() && !memory.reads_on_demand());
            assert_eq!(disk.data.len(), bytes.len() - disk.header[HOUSES + 1] as usize * HOUSE, "the houses stay out");
            assert_eq!(
                (Geocoder::size(&disk), disk.names(), disk.meta()),
                (memory.size(), memory.names(), memory.meta())
            );
            assert_eq!(disk.coverage(), memory.coverage());
            for id in 0..memory.street_count() {
                assert_eq!(format!("{:?}", disk.street(id)), format!("{:?}", memory.street(id)));
            }
            let options = Options { complete: true, ..Options::limit(10) };
            for query in [
                "Musterstraße 7-9 Musterstadt",
                "Bismarkstrasse 1 Musterstadt",
                "Seegefelder Weg 11 Seefeld",
                "Musterstrasse Musterstadt",
                "12345 Musterstadt Musterstraße 3",
                "Karl Marx Allee 14",
                "Fernsehturm Stuttgart",
                "Apotheke Musterstadt",
                "Fernsehtrum",
                "Must",
                "Musterstraße 1, Muster",
            ] {
                assert_eq!(disk.search(query, 10), memory.search(query, 10), "{query}");
                let query = Query::Text(query);
                assert_eq!(disk.find(&query, &options), memory.find(&query, &options));
            }
            let options = Reverse { limit: 5, radius: 5000.0 };
            for (lat, lon) in [(52.5208, 13.4095), (48.77, 9.185), (52.1, 13.1), (52.5, 13.3)] {
                assert_eq!(disk.reverse(lat, lon, &options), memory.reverse(lat, lon, &options));
            }
        }
    }

    #[test]
    fn on_disk_refuses_damage_and_survives_a_changed_file() {
        let bytes = index().to_bytes();
        assert_eq!(on_disk(&bytes[..10]).err(), Some(FrozenError::Magic));
        assert!(matches!(on_disk(&bytes[..bytes.len() - 1]), Err(FrozenError::Damaged(_))));
        let mut wrong = bytes.clone();
        wrong[7] = 2;
        assert_eq!(on_disk(&wrong).err(), Some(FrozenError::Magic));
        // A file shorter than its header says, read through a reader that has the bytes: refused while reading.
        let short = Frozen::on_disk(Box::new(bytes[..bytes.len() / 2].to_vec()), bytes.len() as u64);
        assert!(matches!(short, Err(FrozenError::Read(_))));
        // The houses damaged after the file was opened: no panic, no wrong text – a house without suffix or postcode.
        let houses = u64::from_le_bytes(self::bytes(&bytes, MAGIC.len() + HOUSES * 8)) as usize;
        let count = u64::from_le_bytes(self::bytes(&bytes, MAGIC.len() + (HOUSES + 1) * 8)) as usize;
        let mut wrong = bytes.clone();
        for house in wrong[houses..houses + count * HOUSE].as_chunks_mut::<HOUSE>().0 {
            house[4..12].copy_from_slice(&[0xff; 8]);
            house[12..16].copy_from_slice(&u32::MAX.to_le_bytes());
        }
        let disk = Frozen::on_disk(Box::new(wrong), bytes.len() as u64).unwrap();
        let street = disk.street(0);
        assert!(!street.houses.is_empty() && street.houses.iter().all(|(n, h)| n.suffix.is_empty() && h.postcode == 0));
        // Gone after it was opened: no houses, and no panic.
        let gone = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let disk = Frozen::on_disk(Box::new(Vanishing(bytes.clone(), gone.clone())), bytes.len() as u64).unwrap();
        assert!(!disk.street(0).houses.is_empty());
        gone.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(disk.street(0).houses.is_empty());
        assert!(disk.search("Musterstraße 7-9 Musterstadt", 5).iter().all(|hit| hit.housenumbers.is_empty()));
    }

    /// A file that is there until it is gone.
    struct Vanishing(Vec<u8>, std::sync::Arc<std::sync::atomic::AtomicBool>);

    impl ReadAt for Vanishing {
        fn read_exact_at(&self, out: &mut [u8], at: u64) -> std::io::Result<()> {
            if self.1.load(std::sync::atomic::Ordering::Relaxed) {
                return Err(std::io::ErrorKind::NotFound.into());
            }
            self.0.read_exact_at(out, at)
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
