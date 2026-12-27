// SPDX-License-Identifier: AGPL-3.0-or-later
//! OpenStreetMap extracts as `.osm.pbf` (<https://wiki.openstreetmap.org/wiki/PBF_Format>), over the wire format of
//! `kernoid-codec`. A file is a row of blobs, each compressed on its own, so that threads can decode them side by
//! side; a blob is the header or a block of nodes, ways or relations.
//!
//! A block is checked when it is decoded and read in place after that: ids, references and tags are taken from its
//! bytes when they are asked for. What the data is for needs neither versions, times nor users, so they are passed over.

use std::fs::File;
use std::io::{self, BufReader, Read};
use std::path::Path;

use kernoid_codec::protobuf::{Field, Invalid, Reader, Writer, read_varint, unzigzag};
use rayon::prelude::*;

/// The largest header of a blob, and the largest blob uncompressed, as the format limits them.
const MAX_HEADER: u32 = 64 << 10;
const MAX_BLOB: usize = 32 << 20;

/// Why an extract could not be read.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error("not an .osm.pbf file, or a damaged one: {0}")]
    Encoding(#[from] Invalid),
    #[error("not an .osm.pbf file, or a damaged one: {0}")]
    Format(&'static str),
}

/// Some bytes of a block: from, to.
type Span = (u32, u32);

fn cut(bytes: &[u8], span: Span) -> &[u8] {
    &bytes[span.0 as usize..span.1 as usize]
}

/// Where `part` lies in `whole`, which it was cut from.
fn span(whole: &[u8], part: &[u8]) -> Span {
    let from = part.as_ptr().addr() - whole.as_ptr().addr();
    (from as u32, (from + part.len()) as u32)
}

fn bytes(field: Field<'_>) -> Result<&[u8], Error> {
    match field {
        Field::Len(bytes) => Ok(bytes),
        _ => Err(Error::Format("a field of another type")),
    }
}

fn number(field: Field<'_>) -> Result<u64, Error> {
    match field {
        Field::Varint(value) => Ok(value),
        _ => Err(Error::Format("a field of another type")),
    }
}

/// The values of a repeated field, checked: packed into one, as the format has them and every program writes them.
/// Otherwise the block has to be [`repacked`].
fn packed(block: &[u8], field: Field<'_>, to: &mut Span) -> Result<(), Error> {
    if to.0 != to.1 || matches!(field, Field::Varint(_)) {
        return Err(Error::Format(IN_PARTS));
    }
    let part = bytes(field)?;
    check(part)?;
    *to = span(block, part);
    Ok(())
}

const IN_PARTS: &str = "a list in several parts";

/// Whether a list is whole numbers.
fn check(list: &[u8]) -> Result<(), Error> {
    let mut length = 0;
    for byte in list {
        length = if *byte < 0x80 { 0 } else { length + 1 };
        if length == 10 {
            return Err(Error::Format("a number beyond 64 bits"));
        }
    }
    if length > 0 {
        return Err(Error::Format("a list that breaks off"));
    }
    Ok(())
}

fn copy(number: u32, field: Field<'_>, to: &mut Writer) {
    match field {
        Field::Varint(value) => to.uint(number, value),
        Field::Len(value) => to.bytes(number, value),
        Field::Fixed64(value) => to.fixed64(number, value),
        Field::Fixed32(value) => to.fixed32(number, value),
    }
}

/// A block with every list packed into one field. Protocol Buffers lets a list come in several parts too, or number by
/// number, and readers have to take it; no known program writes extracts like that, so only such a block pays for it.
#[cold]
fn repacked(block: &[u8]) -> Result<Vec<u8>, Error> {
    let mut to = Writer::new();
    for field in Reader::new(block) {
        let (number, group) = field?;
        if number != 2 {
            copy(number, group, &mut to);
            continue;
        }
        let mut elements = Writer::new();
        for element in Reader::new(bytes(group)?) {
            let element = element?;
            let numbers: &[u32] = match element.0 {
                1 => &[2, 3],
                2 => &[1, 8, 9, 10],
                3 => &[2, 3, 8],
                4 => &[2, 3, 8, 9, 10],
                _ => continue,
            };
            let mut lists = vec![Vec::new(); numbers.len()];
            let mut message = Writer::new();
            for field in Reader::new(bytes(element.1)?) {
                let (number, field) = field?;
                let Some(list) = numbers.iter().position(|n| *n == number) else {
                    copy(number, field, &mut message);
                    continue;
                };
                if let Field::Varint(value) = field {
                    let mut number = Writer::new();
                    number.varint(value);
                    lists[list].extend_from_slice(number.as_bytes());
                } else {
                    let part = bytes(field)?;
                    check(part)?;
                    lists[list].extend_from_slice(part);
                }
            }
            for (number, list) in numbers.iter().zip(&lists) {
                message.bytes(*number, list);
            }
            elements.bytes(element.0, message.as_bytes());
        }
        to.bytes(2, elements.as_bytes());
    }
    Ok(to.into_bytes())
}

/// The numbers of a list [`packed`] has checked.
#[derive(Debug, Clone)]
struct Numbers<'a>(&'a [u8]);

impl Iterator for Numbers<'_> {
    type Item = u64;

    #[inline]
    fn next(&mut self) -> Option<u64> {
        // Most take one byte.
        match self.0 {
            [first, rest @ ..] if *first < 0x80 => {
                self.0 = rest;
                Some(u64::from(*first))
            }
            [] => None,
            _ => read_varint(&mut self.0).ok(),
        }
    }
}

/// Numbers written as the difference to the one before.
#[derive(Debug, Clone)]
struct Deltas<'a> {
    numbers: Numbers<'a>,
    last: i64,
}

impl<'a> Deltas<'a> {
    fn new(list: &'a [u8]) -> Self {
        Deltas { numbers: Numbers(list), last: 0 }
    }
}

impl Iterator for Deltas<'_> {
    type Item = i64;

    #[inline]
    fn next(&mut self) -> Option<i64> {
        self.last = self.last.wrapping_add(unzigzag(self.numbers.next()?));
        Some(self.last)
    }
}

/// The blobs of a file, in its order. After an error there are no more.
#[derive(Debug)]
pub struct Blobs<R> {
    input: R,
    failed: bool,
}

impl Blobs<BufReader<File>> {
    pub fn open(path: &Path) -> io::Result<Self> {
        Ok(Blobs::new(BufReader::with_capacity(1 << 20, File::open(path)?)))
    }
}

impl<R: Read> Blobs<R> {
    pub fn new(input: R) -> Self {
        Blobs { input, failed: false }
    }

    fn take(&mut self, length: usize) -> Result<Vec<u8>, Error> {
        let mut out = Vec::with_capacity(length);
        self.input.by_ref().take(length as u64).read_to_end(&mut out)?;
        if out.len() < length { Err(Error::Format("it ends in the middle of a blob")) } else { Ok(out) }
    }

    fn read(&mut self) -> Result<Option<Blob>, Error> {
        let mut length = Vec::with_capacity(4);
        self.input.by_ref().take(4).read_to_end(&mut length)?;
        let length = match length[..] {
            [] => return Ok(None),
            [a, b, c, d] => u32::from_be_bytes([a, b, c, d]),
            _ => return Err(Error::Format("it ends in the middle of a blob")),
        };
        if length >= MAX_HEADER {
            return Err(Error::Format("the header of a blob is too large"));
        }
        let header = self.take(length as usize)?;
        let (mut kind, mut size) = (Kind::Other, None);
        for field in Reader::new(&header) {
            match field? {
                (1, field) => {
                    kind = match bytes(field)? {
                        b"OSMHeader" => Kind::Header,
                        b"OSMData" => Kind::Data,
                        _ => Kind::Other,
                    }
                }
                (3, field) => size = usize::try_from(number(field)?).ok(),
                _ => {}
            }
        }
        // Compressed, a blob may be a little larger than what is in it.
        let size = size.filter(|size| *size <= MAX_BLOB + MAX_BLOB / 64);
        let data = self.take(size.ok_or(Error::Format("a blob without a size, or too large"))?)?;
        Ok(Some(Blob { kind, data }))
    }
}

impl<R: Read> Iterator for Blobs<R> {
    type Item = Result<Blob, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.failed {
            return None;
        }
        let blob = self.read();
        self.failed = blob.is_err();
        blob.transpose()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Header,
    Data,
    /// A kind the format may add; readers pass over it.
    Other,
}

/// A part of the file, still compressed.
#[derive(Debug)]
pub struct Blob {
    kind: Kind,
    data: Vec<u8>,
}

/// What a blob holds.
#[derive(Debug)]
pub enum Decoded {
    Header(Header),
    Data(Block),
    Other,
}

impl Blob {
    pub fn decode(&self) -> Result<Decoded, Error> {
        Ok(match self.kind {
            Kind::Header => Decoded::Header(Header::read(&self.unpack()?)?),
            Kind::Data => Decoded::Data(Block::read(self.unpack()?)?),
            Kind::Other => Decoded::Other,
        })
    }

    fn unpack(&self) -> Result<Vec<u8>, Error> {
        let mut size = None;
        let (mut raw, mut zlib) = (None, None);
        for field in Reader::new(&self.data) {
            match field? {
                (1, field) => raw = Some(bytes(field)?),
                (2, field) => size = usize::try_from(number(field)?).ok(),
                (3, field) => zlib = Some(bytes(field)?),
                _ => {}
            }
        }
        match (raw, zlib) {
            (Some(raw), _) if raw.len() < MAX_BLOB => Ok(raw.to_vec()),
            (None, Some(zlib)) => {
                let damaged = Error::Format("a blob that does not unpack");
                let Some(size) = size.filter(|size| *size < MAX_BLOB) else {
                    return miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(zlib, MAX_BLOB)
                        .map_err(|_| damaged);
                };
                let mut out = vec![0; size];
                let parts = std::iter::once(zlib);
                match miniz_oxide::inflate::decompress_slice_iter_to_slice(&mut out, parts, true, false) {
                    Ok(written) if written == size => Ok(out),
                    _ => Err(damaged),
                }
            }
            (Some(_), _) => Err(Error::Format("a blob that is too large")),
            (None, None) => Err(Error::Format("a blob compressed with something other than zlib")),
        }
    }
}

/// The header of a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header {
    /// When the data was taken, in seconds since 1970 (`osmosis_replication_timestamp`), if it says so.
    pub replication_timestamp: Option<i64>,
}

impl Header {
    fn read(data: &[u8]) -> Result<Self, Error> {
        let mut header = Header { replication_timestamp: None };
        for field in Reader::new(data) {
            if let (32, field) = field? {
                header.replication_timestamp = Some(number(field)? as i64);
            }
        }
        Ok(header)
    }
}

/// Nodes, ways and relations that share a table of strings.
#[derive(Debug)]
pub struct Block {
    data: Vec<u8>,
    /// The strings one after the other, and where each lies; none where one is not UTF-8.
    text: String,
    strings: Vec<Option<Span>>,
    items: Vec<Item>,
    granularity: i64,
    lat_offset: i64,
    lon_offset: i64,
}

/// Where the parts of an element lie in the block.
#[derive(Debug)]
enum Item {
    Dense { ids: Span, lats: Span, lons: Span, tags: Span },
    Node { id: i64, lat: i64, lon: i64, keys: Span, values: Span },
    Way { id: i64, keys: Span, values: Span, refs: Span },
    Relation { id: i64, keys: Span, values: Span, roles: Span, ids: Span, kinds: Span },
}

impl Block {
    fn read(data: Vec<u8>) -> Result<Self, Error> {
        match Self::parts(&data) {
            Err(Error::Format(IN_PARTS)) => {
                let data = repacked(&data)?;
                let block = Self::parts(&data)?;
                Ok(Block { data, ..block })
            }
            block => Ok(Block { data, ..block? }),
        }
    }

    /// Everything but the data, which it points into.
    fn parts(data: &[u8]) -> Result<Self, Error> {
        let (mut text, mut strings, mut items) = (String::new(), Vec::new(), Vec::new());
        let (mut granularity, mut lat_offset, mut lon_offset) = (100, 0, 0);
        for field in Reader::new(data) {
            match field? {
                (1, table) => {
                    let table = bytes(table)?;
                    text.reserve(table.len());
                    for string in Reader::new(table) {
                        if let (1, string) = string? {
                            strings.push(std::str::from_utf8(bytes(string)?).ok().map(|string| {
                                let from = text.len() as u32;
                                text.push_str(string);
                                (from, text.len() as u32)
                            }));
                        }
                    }
                }
                (2, group) => {
                    for element in Reader::new(bytes(group)?) {
                        let (kind, element) = element?;
                        items.push(match kind {
                            1 => Item::node(data, bytes(element)?)?,
                            2 => Item::dense(data, bytes(element)?)?,
                            3 => Item::way(data, bytes(element)?)?,
                            4 => Item::relation(data, bytes(element)?)?,
                            _ => continue,
                        });
                    }
                }
                (17, value) => granularity = i64::from(number(value)? as i32),
                (19, value) => lat_offset = number(value)? as i64,
                (20, value) => lon_offset = number(value)? as i64,
                _ => {}
            }
        }
        Ok(Block { text, strings, items, granularity, lat_offset, lon_offset, data: Vec::new() })
    }

    /// Everything in the block, in the order of the file.
    pub fn elements(&self) -> impl Iterator<Item = Element<'_>> {
        self.items.iter().flat_map(|item| {
            let (dense, one) = match item {
                Item::Dense { ids, lats, lons, tags } => {
                    let list = |span: &Span| Deltas::new(cut(&self.data, *span));
                    let tags = Numbers(cut(&self.data, *tags));
                    (Some(Dense { block: self, ids: list(ids), lats: list(lats), lons: list(lons), tags }), None)
                }
                Item::Node { id, lat, lon, keys, values } => {
                    let tags = self.tags(*keys, *values);
                    (None, Some(Element::Node(self.node(*id, *lat, *lon, tags))))
                }
                Item::Way { id, keys, values, refs } => {
                    let way = Way { id: *id, tags: self.tags(*keys, *values), refs: cut(&self.data, *refs) };
                    (None, Some(Element::Way(way)))
                }
                Item::Relation { id, keys, values, roles, ids, kinds } => {
                    let list = |span: &Span| cut(&self.data, *span);
                    let tags = self.tags(*keys, *values);
                    let (roles, ids, kinds) = (list(roles), list(ids), list(kinds));
                    (None, Some(Element::Relation(Relation { id: *id, tags, block: self, roles, ids, kinds })))
                }
            };
            dense.into_iter().flatten().chain(one)
        })
    }

    fn string(&self, index: u64) -> Option<&str> {
        let (from, to) = (*self.strings.get(usize::try_from(index).ok()?)?)?;
        Some(&self.text[from as usize..to as usize])
    }

    fn tags(&self, keys: Span, values: Span) -> Tags<'_> {
        let list = |span| Numbers(cut(&self.data, span));
        Tags { block: self, keys: list(keys), values: Some(list(values)) }
    }

    fn node<'a>(&self, id: i64, lat: i64, lon: i64, tags: Tags<'a>) -> Node<'a> {
        let nano = |offset: i64, value: i64| offset.wrapping_add(self.granularity.wrapping_mul(value));
        Node { id, nano_lat: nano(self.lat_offset, lat), nano_lon: nano(self.lon_offset, lon), tags }
    }
}

const EMPTY: Span = (0, 0);
const NO_ID: Error = Error::Format("an element without an id");

impl Item {
    fn node(block: &[u8], message: &[u8]) -> Result<Self, Error> {
        let (mut id, mut lat, mut lon) = (None, 0, 0);
        let (mut keys, mut values) = (EMPTY, EMPTY);
        for field in Reader::new(message) {
            match field? {
                (1, field) => id = Some(unzigzag(number(field)?)),
                (2, field) => packed(block, field, &mut keys)?,
                (3, field) => packed(block, field, &mut values)?,
                (8, field) => lat = unzigzag(number(field)?),
                (9, field) => lon = unzigzag(number(field)?),
                _ => {}
            }
        }
        Ok(Item::Node { id: id.ok_or(NO_ID)?, lat, lon, keys, values })
    }

    fn dense(block: &[u8], message: &[u8]) -> Result<Self, Error> {
        let (mut ids, mut lats, mut lons, mut tags) = (EMPTY, EMPTY, EMPTY, EMPTY);
        for field in Reader::new(message) {
            match field? {
                (1, field) => packed(block, field, &mut ids)?,
                (8, field) => packed(block, field, &mut lats)?,
                (9, field) => packed(block, field, &mut lons)?,
                (10, field) => packed(block, field, &mut tags)?,
                _ => {}
            }
        }
        Ok(Item::Dense { ids, lats, lons, tags })
    }

    fn way(block: &[u8], message: &[u8]) -> Result<Self, Error> {
        let mut id = None;
        let (mut keys, mut values, mut refs) = (EMPTY, EMPTY, EMPTY);
        for field in Reader::new(message) {
            match field? {
                (1, field) => id = Some(number(field)? as i64),
                (2, field) => packed(block, field, &mut keys)?,
                (3, field) => packed(block, field, &mut values)?,
                (8, field) => packed(block, field, &mut refs)?,
                _ => {}
            }
        }
        Ok(Item::Way { id: id.ok_or(NO_ID)?, keys, values, refs })
    }

    fn relation(block: &[u8], message: &[u8]) -> Result<Self, Error> {
        let mut id = None;
        let (mut keys, mut values, mut roles, mut ids, mut kinds) = (EMPTY, EMPTY, EMPTY, EMPTY, EMPTY);
        for field in Reader::new(message) {
            match field? {
                (1, field) => id = Some(number(field)? as i64),
                (2, field) => packed(block, field, &mut keys)?,
                (3, field) => packed(block, field, &mut values)?,
                (8, field) => packed(block, field, &mut roles)?,
                (9, field) => packed(block, field, &mut ids)?,
                (10, field) => packed(block, field, &mut kinds)?,
                _ => {}
            }
        }
        Ok(Item::Relation { id: id.ok_or(NO_ID)?, keys, values, roles, ids, kinds })
    }
}

/// An object of OpenStreetMap.
#[derive(Debug, Clone)]
pub enum Element<'a> {
    Node(Node<'a>),
    Way(Way<'a>),
    Relation(Relation<'a>),
}

/// The nodes of a list written column by column.
struct Dense<'a> {
    block: &'a Block,
    ids: Deltas<'a>,
    lats: Deltas<'a>,
    lons: Deltas<'a>,
    /// Key, value, key, value … 0 for each node in turn; nothing at all if none has a tag.
    tags: Numbers<'a>,
}

impl<'a> Iterator for Dense<'a> {
    type Item = Element<'a>;

    #[inline]
    fn next(&mut self) -> Option<Element<'a>> {
        let (id, lat, lon) = (self.ids.next()?, self.lats.next()?, self.lons.next()?);
        let start = self.tags.0;
        let mut length = 0;
        while self.tags.next().is_some_and(|key| key != 0) && self.tags.next().is_some() {
            length = start.len() - self.tags.0.len();
        }
        let tags = Tags { block: self.block, keys: Numbers(&start[..length]), values: None };
        Some(Element::Node(self.block.node(id, lat, lon, tags)))
    }
}

/// The tags of an element: key, value. They end at one that is not in the block's table or not UTF-8.
#[derive(Debug, Clone)]
pub struct Tags<'a> {
    block: &'a Block,
    keys: Numbers<'a>,
    /// None: they alternate with the keys.
    values: Option<Numbers<'a>>,
}

impl<'a> Iterator for Tags<'a> {
    type Item = (&'a str, &'a str);

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        let key = self.keys.next()?;
        let value = self.values.as_mut().unwrap_or(&mut self.keys).next()?;
        Some((self.block.string(key)?, self.block.string(value)?))
    }
}

#[derive(Debug, Clone)]
pub struct Node<'a> {
    id: i64,
    /// In units of 1e-9 degrees.
    nano_lat: i64,
    nano_lon: i64,
    tags: Tags<'a>,
}

impl<'a> Node<'a> {
    pub fn id(&self) -> i64 {
        self.id
    }

    /// In degrees, WGS 84.
    pub fn lat(&self) -> f64 {
        1e-9 * self.nano_lat as f64
    }

    /// In degrees, WGS 84.
    pub fn lon(&self) -> f64 {
        1e-9 * self.nano_lon as f64
    }

    /// Latitude and longitude in units of 1e-7 degrees, as OpenStreetMap stores them.
    pub fn fixed(&self) -> (i32, i32) {
        ((self.nano_lat / 100) as i32, (self.nano_lon / 100) as i32)
    }

    pub fn tags(&self) -> Tags<'a> {
        self.tags.clone()
    }
}

#[derive(Debug, Clone)]
pub struct Way<'a> {
    id: i64,
    tags: Tags<'a>,
    refs: &'a [u8],
}

impl<'a> Way<'a> {
    pub fn id(&self) -> i64 {
        self.id
    }

    pub fn tags(&self) -> Tags<'a> {
        self.tags.clone()
    }

    /// The ids of its nodes, in order.
    pub fn refs(&self) -> impl Iterator<Item = i64> + use<'a> {
        Deltas::new(self.refs)
    }
}

#[derive(Debug, Clone)]
pub struct Relation<'a> {
    id: i64,
    tags: Tags<'a>,
    block: &'a Block,
    roles: &'a [u8],
    ids: &'a [u8],
    kinds: &'a [u8],
}

/// What a member of a relation is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemberKind {
    Node,
    Way,
    Relation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Member<'a> {
    pub kind: MemberKind,
    pub id: i64,
    /// Empty if it has none.
    pub role: &'a str,
}

impl<'a> Relation<'a> {
    pub fn id(&self) -> i64 {
        self.id
    }

    pub fn tags(&self) -> Tags<'a> {
        self.tags.clone()
    }

    pub fn members(&self) -> impl Iterator<Item = Member<'a>> + use<'a> {
        let block = self.block;
        Numbers(self.roles).zip(Deltas::new(self.ids)).zip(Numbers(self.kinds)).map(move |((role, id), kind)| {
            let kind = match kind {
                1 => MemberKind::Way,
                2 => MemberKind::Relation,
                _ => MemberKind::Node,
            };
            Member { kind, id, role: block.string(role).unwrap_or("") }
        })
    }
}

/// Calls `f` with every element of a file, in its order.
pub fn for_each(path: &Path, mut f: impl FnMut(Element<'_>)) -> Result<(), Error> {
    for blob in Blobs::open(path)? {
        if let Decoded::Data(block) = blob?.decode()? {
            block.elements().for_each(&mut f);
        }
    }
    Ok(())
}

/// What `map` makes of every element of a file, put together by `reduce` – on all threads and in any order.
pub fn map_reduce<T: Send>(
    path: &Path,
    map: impl Fn(Element<'_>) -> T + Sync + Send,
    identity: impl Fn() -> T + Sync + Send,
    reduce: impl Fn(T, T) -> T + Sync + Send,
) -> Result<T, Error> {
    Blobs::open(path)?
        .par_bridge()
        .map(|blob| match blob?.decode()? {
            Decoded::Data(block) => Ok(block.elements().map(&map).fold(identity(), &reduce)),
            _ => Ok(identity()),
        })
        .try_reduce(&identity, |a, b| Ok(reduce(a, b)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(numbers: &[u64]) -> Vec<u8> {
        let mut out = Writer::new();
        numbers.iter().for_each(|n| out.varint(*n));
        out.into_bytes()
    }

    fn deltas(numbers: &[i64]) -> Vec<u8> {
        let mut last = 0;
        list(
            &numbers
                .iter()
                .map(|n| kernoid_codec::protobuf::zigzag(n - std::mem::replace(&mut last, *n)))
                .collect::<Vec<_>>(),
        )
    }

    /// A blob as it stands in a file.
    fn blob(kind: &str, content: &[u8], zlib: bool) -> Vec<u8> {
        let mut blob = Writer::new();
        if zlib {
            blob.uint(2, content.len() as u64);
            blob.bytes(3, &miniz_oxide::deflate::compress_to_vec_zlib(content, 6));
        } else {
            blob.bytes(1, content);
        }
        framed(kind, blob.as_bytes())
    }

    fn framed(kind: &str, blob: &[u8]) -> Vec<u8> {
        let mut header = Writer::new();
        header.string(1, kind);
        header.uint(3, blob.len() as u64);
        [&(header.as_bytes().len() as u32).to_be_bytes(), header.as_bytes(), blob].concat()
    }

    const STRINGS: [&[u8]; 7] = [b"", b"name", "Straße".as_bytes(), b"highway", b"outer", b"\xff", b"residential"];

    /// A block with one group.
    fn block(group: impl FnOnce(&mut Writer)) -> Writer {
        let mut block = Writer::new();
        block.message(1, |table| STRINGS.iter().for_each(|s| table.bytes(1, s)));
        block.message(2, group);
        block
    }

    fn header() -> Vec<u8> {
        let mut header = Writer::new();
        header.string(4, "OsmSchema-V0.6");
        header.uint(32, 1_700_000_000);
        header.into_bytes()
    }

    fn decode(file: &[u8]) -> Result<Vec<Decoded>, Error> {
        Blobs::new(file).map(|blob| blob?.decode()).collect()
    }

    fn data(content: &[u8]) -> Result<Block, Error> {
        match decode(&blob("OSMData", content, true))?.pop() {
            Some(Decoded::Data(block)) => Ok(block),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn reads_the_header_and_passes_over_other_kinds() {
        let file =
            [blob("OSMHeader", &header(), true), blob("OSMOther", b"\xff", false), blob("OSMHeader", b"", false)];
        let read = decode(&file.concat()).unwrap();
        assert!(matches!(&read[0], Decoded::Header(h) if h.replication_timestamp == Some(1_700_000_000)));
        assert!(matches!(&read[1], Decoded::Other));
        assert!(matches!(&read[2], Decoded::Header(h) if h.replication_timestamp.is_none()));
        assert!(decode(b"").unwrap().is_empty());
    }

    #[test]
    fn reads_dense_nodes_and_their_tags() {
        let mut content = block(|group| {
            group.message(2, |dense| {
                dense.bytes(1, &deltas(&[10, 12, 11, i64::MAX]));
                dense.bytes(8, &deltas(&[521_000_000, 521_000_001, -5, 0]));
                dense.bytes(9, &deltas(&[131_000_000, -131_000_000, 7, 0]));
                // Two tags, none, one that is not UTF-8 after one that is, none written.
                dense.bytes(10, &list(&[1, 2, 3, 6, 0, 0, 1, 2, 1, 5, 0]));
            });
        });
        content.int(17, 100);
        content.int(19, -200);
        content.int(20, 100);
        let block = data(content.as_bytes()).unwrap();
        let nodes: Vec<Node> =
            block.elements().map(|e| if let Element::Node(n) = e { n } else { panic!("{e:?}") }).collect();
        assert_eq!(nodes.iter().map(Node::id).collect::<Vec<_>>(), [10, 12, 11, i64::MAX]);
        assert_eq!(nodes[0].fixed(), (520_999_998, 131_000_001));
        assert_eq!(nodes[2].fixed(), (-7, 8));
        assert!((nodes[0].lat() - 52.099_999_8).abs() < 1e-12 && (nodes[1].lon() + 13.099_999_9).abs() < 1e-12);
        let tags = |n: usize| nodes[n].tags().collect::<Vec<_>>();
        assert_eq!(tags(0), [("name", "Straße"), ("highway", "residential")]);
        assert_eq!(tags(1), []);
        assert_eq!(tags(2), [("name", "Straße")]);
        assert_eq!(tags(3), []);
    }

    #[test]
    fn reads_nodes_ways_and_relations() {
        let content = block(|group| {
            group.message(1, |node| {
                node.sint(1, -3);
                node.bytes(2, &list(&[1]));
                node.bytes(3, &list(&[2]));
                node.sint(8, 521_000_000);
                node.sint(9, -1);
            });
            group.message(3, |way| {
                way.int(1, 7);
                way.bytes(2, &list(&[3, 1]));
                way.bytes(3, &list(&[6, 99]));
                way.message(4, |info| info.int(1, 5));
                way.bytes(8, &deltas(&[300, 299, 9_000_000_000, 300]));
            });
            group.message(4, |relation| {
                relation.int(1, 8);
                relation.bytes(8, &list(&[4, 0, 99]));
                relation.bytes(9, &deltas(&[7, -3, 8]));
                relation.bytes(10, &list(&[1, 0, 2]));
            });
        });
        let block = data(content.as_bytes()).unwrap();
        let elements: Vec<Element> = block.elements().collect();
        let [Element::Node(node), Element::Way(way), Element::Relation(relation)] = &elements[..] else {
            panic!("{elements:?}")
        };
        assert_eq!((node.id(), node.fixed()), (-3, (521_000_000, -1)));
        assert_eq!(node.tags().collect::<Vec<_>>(), [("name", "Straße")]);
        // A value the table does not have ends the tags.
        assert_eq!((way.id(), way.tags().collect::<Vec<_>>()), (7, vec![("highway", "residential")]));
        assert_eq!(way.refs().collect::<Vec<_>>(), [300, 299, 9_000_000_000, 300]);
        assert_eq!((relation.id(), relation.tags().count()), (8, 0));
        assert_eq!(
            relation.members().collect::<Vec<_>>(),
            [
                Member { kind: MemberKind::Way, id: 7, role: "outer" },
                Member { kind: MemberKind::Node, id: -3, role: "" },
                Member { kind: MemberKind::Relation, id: 8, role: "" },
            ]
        );
    }

    /// Lists in parts and number by number, which readers of Protocol Buffers have to take: the same elements.
    #[test]
    fn reads_lists_however_they_are_packed() {
        let ways = |write: &dyn Fn(&mut Writer, u32, &[u64])| {
            let content = block(|group| {
                for id in [7, 8] {
                    group.message(3, |way| {
                        way.int(1, id);
                        write(way, 2, &[1, 3]);
                        write(way, 3, &[2, 6]);
                        write(way, 8, &[600, 1, 18_000_000_000, 3]);
                    });
                }
                group.message(4, |relation| {
                    relation.int(1, 9);
                    write(relation, 8, &[4, 0]);
                    write(relation, 9, &[14, 1]);
                    write(relation, 10, &[1, 2]);
                });
                group.message(2, |dense| {
                    write(dense, 1, &[20, 2]);
                    write(dense, 8, &[1_042_000_000, 2]);
                    write(dense, 9, &[262_000_000, 1]);
                    write(dense, 10, &[1, 2, 0, 0]);
                });
                group.message(1, |node| {
                    node.sint(1, 12);
                    write(node, 2, &[1, 3]);
                    write(node, 3, &[2, 6]);
                    node.sint(8, 521_000_000);
                    node.sint(9, 131_000_000);
                });
            });
            let block = data(content.as_bytes()).unwrap();
            let mut found = Vec::new();
            for element in block.elements() {
                found.push(match element {
                    Element::Node(n) => format!("{} {:?} {:?}", n.id(), n.fixed(), n.tags().collect::<Vec<_>>()),
                    Element::Way(w) => {
                        format!("{} {:?} {:?}", w.id(), w.refs().collect::<Vec<_>>(), w.tags().collect::<Vec<_>>())
                    }
                    Element::Relation(r) => format!("{} {:?}", r.id(), r.members().collect::<Vec<_>>()),
                });
            }
            found
        };
        let whole = ways(&|to, field, numbers| to.bytes(field, &list(numbers)));
        assert_eq!(whole.len(), 6);
        assert_eq!(
            whole[0],
            r#"7 [300, 299, 9000000299, 9000000297] [("name", "Straße"), ("highway", "residential")]"#
        );
        assert_eq!(whole[4], "11 (521000001, 130999999) []");
        assert_eq!(whole[5], r#"12 (521000000, 131000000) [("name", "Straße"), ("highway", "residential")]"#);
        let single = ways(&|to, field, numbers| numbers.iter().for_each(|n| to.uint(field, *n)));
        assert_eq!(single, whole);
        let parts = ways(&|to, field, numbers| {
            to.bytes(field, &list(&numbers[..1]));
            to.bytes(field, &[]);
            to.bytes(field, &list(&numbers[1..]));
        });
        assert_eq!(parts, whole);
        let mixed = ways(&|to, field, numbers| {
            to.uint(field, numbers[0]);
            to.bytes(field, &list(&numbers[1..]));
        });
        assert_eq!(mixed, whole);

        // Each part has to be whole: two broken ones do not make a good one.
        let broken = block(|group| {
            group.message(3, |way| {
                way.int(1, 7);
                way.bytes(8, &[2, 0x80]);
                way.bytes(8, &[1]);
            });
        });
        assert!(data(broken.as_bytes()).is_err());
    }

    #[test]
    fn refuses_what_is_damaged() {
        let whole = [blob("OSMHeader", &header(), true), blob("OSMData", block(|_| {}).as_bytes(), true)].concat();
        assert_eq!(decode(&whole).unwrap().len(), 2);
        let first = blob("OSMHeader", &header(), true).len();
        for end in 1..whole.len() {
            assert_eq!(decode(&whole[..end]).is_err(), end != first, "cut at {end}");
        }
        let mut damaged = whole.clone();
        *damaged.last_mut().unwrap() ^= 1; // the checksum
        assert!(decode(&damaged).is_err());

        assert!(decode(&[0, 1, 0, 0]).is_err(), "a header of 64 KiB");
        assert!(decode(b"PK\x03\x04 a ZIP file").is_err());
        assert!(decode(&framed("OSMData", &list(&[(6 << 3) | 2, 0]))).is_err(), "lz4");
        assert!(decode(&[&[0, 0, 0, 2][..], &list(&[3 << 3, 1 << 40])].concat()).is_err(), "no such length");
        // A blob that unpacks to something other than it says.
        let mut lies = Writer::new();
        lies.uint(2, 3);
        lies.bytes(3, &miniz_oxide::deflate::compress_to_vec_zlib(b"four", 6));
        assert!(decode(&framed("OSMData", lies.as_bytes())).is_err());

        let way = |refs: &[u8], twice: bool| {
            data(
                block(|group| {
                    group.message(3, |way| {
                        way.int(1, 1);
                        way.bytes(8, refs);
                        if twice {
                            way.bytes(8, refs);
                        }
                    });
                })
                .as_bytes(),
            )
        };
        assert!(way(&[2, 2], false).is_ok());
        assert!(way(&[2, 0x82], false).is_err(), "a number that breaks off");
        assert!(way(&[0xff; 11], false).is_err(), "a number beyond 64 bits");
        let twice = way(&[2, 2], true).unwrap();
        let Some(Element::Way(twice)) = twice.elements().next() else { panic!() };
        assert_eq!(twice.refs().collect::<Vec<_>>(), [1, 2, 3, 4]);
        assert!(data(block(|group| group.message(3, |_| {})).as_bytes()).is_err(), "a way without an id");
        assert!(data(block(|group| group.uint(3, 1)).as_bytes()).is_err());
    }
}
