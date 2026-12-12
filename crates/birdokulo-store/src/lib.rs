// SPDX-License-Identifier: AGPL-3.0-or-later
//! Where the data of birdokulo comes from (spec § 7.2): index files built ahead, read in place – one for all sources or
//! one per source, searched as layers – and files in the intermediate format, read together into one more layer in
//! memory. Only `birdokulo-service` uses it.
//!
//! The index file is read into memory whole – the workspace forbids `unsafe`, which a memory map needs. A map would
//! keep only the pages searched in memory; [`Frozen`] takes either (OPEN: allowing `unsafe` here for that).

use std::{
    io::{BufRead, Read},
    path::{Path, PathBuf},
};

use birdokulo_core::{
    Frozen, FrozenError, Geocoder, Index, Layer, Layers,
    frozen::is_magic,
    intermediate::{self, FormatError},
};

/// An index, whichever form it has.
pub type Data = Box<dyn Geocoder + Send + Sync>;

/// Why the data could not be read or written.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// A file could not be read or written.
    #[error("{0}: {1}")]
    Io(PathBuf, std::io::Error),
    /// A file is not in the intermediate format.
    #[error("{0}: {1}")]
    Format(PathBuf, FormatError),
    /// An index file that is damaged or of another version.
    #[error("{0}: {1}")]
    Index(PathBuf, FrozenError),
}

/// What loading found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Loaded {
    /// Addresses read.
    pub records: usize,
    /// Addresses skipped: no valid house number or no street.
    pub skipped: usize,
    /// Per source: how many were skipped, and the first few house numbers and streets, to see why.
    pub skipped_by_source: std::collections::BTreeMap<String, (usize, Vec<String>)>,
    /// The files loaded: index files in the order given, then the files in the intermediate format.
    pub files: Vec<File>,
}

/// A file loaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct File {
    /// Its name, without the directories.
    pub name: String,
    /// The layout of an index file; none for the intermediate format.
    pub layout: Option<u8>,
    /// Its streets and addresses; for the intermediate format, those of all such files together.
    pub size: (usize, usize),
    /// Its named places (spec § 5.6); for the intermediate format, those of all such files together.
    pub names: usize,
}

fn name(path: &Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned())
}

fn is_index(path: &Path) -> Result<bool, StoreError> {
    let mut head = [0u8; 8];
    let mut file = std::fs::File::open(path).map_err(|e| StoreError::Io(path.to_owned(), e))?;
    let n = file.read(&mut head).map_err(|e| StoreError::Io(path.to_owned(), e))?;
    Ok(n == head.len() && is_magic(&head))
}

/// Reads files in the intermediate format into an index; official sources and OpenStreetMap may come in any order.
pub fn read(paths: &[impl AsRef<Path>]) -> Result<(Index, Loaded), StoreError> {
    let mut index = Index::new();
    let mut loaded = Loaded::default();
    for path in paths {
        let path = path.as_ref();
        // Line by line: a file of all Germany is 2 GB, its records in memory several times that.
        let io = |e| StoreError::Io(path.to_owned(), e);
        let format = |e| StoreError::Format(path.to_owned(), e);
        let mut lines = std::io::BufReader::new(std::fs::File::open(path).map_err(io)?).lines();
        intermediate::header(&lines.next().transpose().map_err(io)?.unwrap_or_default()).map_err(format)?;
        for (at, line) in lines.enumerate() {
            let Some(record) = intermediate::record(at + 2, &line.map_err(io)?).map_err(format)? else { continue };
            let record = &record;
            loaded.records += 1;
            if !index.add(record) {
                loaded.skipped += 1;
                let (count, examples) = loaded.skipped_by_source.entry(record.source.clone()).or_default();
                *count += 1;
                if examples.len() < 5 {
                    examples.push(format!("{:?} {:?}", record.housenumber, record.street));
                }
            }
        }
    }
    Ok((index, loaded))
}

/// Loads the data: index files, each a layer, and files in the intermediate format, together one more layer.
pub fn load(paths: &[impl AsRef<Path>]) -> Result<(Data, Loaded), StoreError> {
    let mut layers: Vec<Layer> = Vec::new();
    let mut loaded = Loaded::default();
    let mut texts = Vec::new();
    for path in paths {
        let path = path.as_ref();
        if is_index(path)? {
            let bytes = std::fs::read(path).map_err(|e| StoreError::Io(path.to_owned(), e))?;
            let frozen = Frozen::open(bytes).map_err(|e| StoreError::Index(path.to_owned(), e))?;
            loaded.records += frozen.size().1;
            let names = frozen.names();
            loaded.files.push(File { name: name(path), layout: Some(frozen.layout()), size: frozen.size(), names });
            layers.push(Box::new(frozen));
        } else {
            texts.push(path);
        }
    }
    if !texts.is_empty() {
        let (index, read) = read(&texts)?;
        loaded.records += read.records;
        loaded.skipped += read.skipped;
        loaded.skipped_by_source = read.skipped_by_source;
        for path in &texts {
            loaded.files.push(File { name: name(path), layout: None, size: index.size(), names: index.names() });
        }
        layers.push(Box::new(index));
    }
    Ok((Box::new(Layers::new(layers)), loaded))
}

/// Writes an index file; it is written beside the target and then renamed, so a reader never sees half a file.
pub fn write(index: &Index, path: &Path) -> Result<u64, StoreError> {
    let part = path.with_extension("part");
    let io = |e| StoreError::Io(part.clone(), e);
    let mut file = std::io::BufWriter::new(std::fs::File::create(&part).map_err(io)?);
    let bytes = index.write_to(&mut file).map_err(io)?;
    file.into_inner().map_err(|e| io(e.into_error()))?.sync_all().map_err(io)?;
    std::fs::rename(&part, path).map_err(|e| StoreError::Io(path.to_owned(), e))?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/musterstadt.csv");

    #[test]
    fn the_test_data_loads() {
        let (index, loaded) = load(&[FIXTURE]).unwrap();
        assert_eq!((loaded.records, loaded.skipped), (67, 0));
        assert!(index.size().0 > 0);
        assert!(matches!(load(&["/nonexistent.csv"]), Err(StoreError::Io(..))));
    }

    #[test]
    fn an_index_file_loads_on_its_own() {
        let (index, _) = read(&[FIXTURE]).unwrap();
        let path = std::env::temp_dir().join(format!("birdokulo-store-test-{}.birdokulo", std::process::id()));
        write(&index, &path).unwrap();
        let (frozen, _) = load(&[&path]).unwrap();
        assert_eq!(frozen.size(), index.size());
        assert_eq!(frozen.search("Musterstraße 7-9", 5), index.search("Musterstraße 7-9", 5));
        // With the same data once more as text: two layers, the same answers.
        let both = [path.clone(), PathBuf::from(FIXTURE)];
        let (layers, loaded) = load(&both).unwrap();
        assert_eq!(loaded.records, frozen.size().1 + 67, "addresses in the file, records read from the text");
        assert_eq!(layers.search("Musterstraße 7-9", 5), index.search("Musterstraße 7-9", 5));
        let _ = std::fs::remove_file(&path);
    }
}
