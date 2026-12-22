// SPDX-License-Identifier: AGPL-3.0-or-later
//! Where the data of birdokulo comes from (spec § 7.2): index files built ahead, read in place – one for all sources or
//! one per source, searched as layers – and files in the intermediate format, read together into one more layer in
//! memory. Only `birdokulo-service` uses it.
//!
//! An index file is held in one of two ways ([`Memory`]): by default all of it but its houses is read into memory and
//! a street's houses are read from the file when a search needs them – positional reads (`pread` on Unix), which the
//! operating system's page cache serves, shared and evictable; or the file is read into memory whole. No memory map:
//! the workspace forbids `unsafe`, which one needs.

use std::{
    io::{BufRead, Read},
    path::{Path, PathBuf},
};

use birdokulo_core::{
    Frozen, FrozenError, Geo, GeoError, Geocoder, Index, Layer, Layers,
    frozen::{LAYOUT, ReadAt, is_magic},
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
    /// A geo file that is damaged or of another version.
    #[error("{0}: {1}")]
    Geo(PathBuf, GeoError),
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

/// How an index file is held (docs/operation.md, "Memory").
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Memory {
    /// All but the houses in memory; a street's houses read from the file when needed. The file stays open, so it
    /// must be replaced by renaming a new one over it, never changed in place.
    #[default]
    Disk,
    /// The whole file in memory, read once; the file is closed after.
    Full,
}

/// An open index file, read at positions: `pread` on Unix, `ReadFile` with an offset on Windows – safe, and callable
/// from several threads at once.
#[cfg(any(unix, windows))]
#[derive(Debug)]
struct OpenFile(std::fs::File);

#[cfg(any(unix, windows))]
impl ReadAt for OpenFile {
    #[cfg(unix)]
    fn read_exact_at(&self, out: &mut [u8], at: u64) -> std::io::Result<()> {
        std::os::unix::fs::FileExt::read_exact_at(&self.0, out, at)
    }

    #[cfg(windows)]
    fn read_exact_at(&self, mut out: &mut [u8], mut at: u64) -> std::io::Result<()> {
        // `seek_read` may read less than asked; it moves the cursor, which nothing else here uses.
        while !out.is_empty() {
            match std::os::windows::fs::FileExt::seek_read(&self.0, out, at) {
                Ok(0) => return Err(std::io::ErrorKind::UnexpectedEof.into()),
                Ok(n) => {
                    out = &mut std::mem::take(&mut out)[n..];
                    at += n as u64;
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }
}

/// Opens an index file as told.
fn open(path: &Path, memory: Memory) -> Result<Layer, StoreError> {
    let io = |e| StoreError::Io(path.to_owned(), e);
    let index = |e| StoreError::Index(path.to_owned(), e);
    match memory {
        #[cfg(any(unix, windows))]
        Memory::Disk => {
            let file = std::fs::File::open(path).map_err(io)?;
            let len = file.metadata().map_err(io)?.len();
            Ok(Box::new(Frozen::on_disk(Box::new(OpenFile(file)), len).map_err(index)?))
        }
        _ => Ok(Box::new(Frozen::open(std::fs::read(path).map_err(io)?).map_err(index)?)),
    }
}

/// Opens a geo file (spec § 7.4): areas in memory, streets and buildings read from the file when needed – like an index
/// file, it must be replaced by renaming a new one over it.
pub fn open_geo(path: &Path) -> Result<Geo, StoreError> {
    let io = |e| StoreError::Io(path.to_owned(), e);
    #[cfg(any(unix, windows))]
    let (file, len) = {
        let file = std::fs::File::open(path).map_err(io)?;
        let len = file.metadata().map_err(io)?.len();
        (Box::new(OpenFile(file)), len)
    };
    #[cfg(not(any(unix, windows)))]
    let (file, len) = {
        let bytes = std::fs::read(path).map_err(io)?;
        let len = bytes.len() as u64;
        (Box::new(bytes), len)
    };
    Geo::open(file, len).map_err(|e| StoreError::Geo(path.to_owned(), e))
}

/// Writes a geo file, beside the target and then renamed; returns its bytes.
pub fn write_geo(builder: birdokulo_core::geo::Builder, path: &Path) -> Result<u64, StoreError> {
    renamed(path, |file| builder.write(file))
}

/// Reads files in the intermediate format into an index; official sources and OpenStreetMap may come in any order.
pub fn read(paths: &[impl AsRef<Path>]) -> Result<(Index, Loaded), StoreError> {
    let mut index = Index::new();
    let mut loaded = Loaded::default();
    // Official data first, then OpenStreetMap, whatever the order of the files and of the lines in them: an
    // OpenStreetMap address joins the official street it matches, not the other way round (spec § 7.2) – read the
    // other way, an official address whose district OpenStreetMap lacks made a second street.
    for osm in [false, true] {
        for path in paths {
            let path = path.as_ref();
            // Line by line: a file of all Germany is 2 GB, its records in memory several times that.
            let io = |e| StoreError::Io(path.to_owned(), e);
            let format = |e| StoreError::Format(path.to_owned(), e);
            let mut lines = std::io::BufReader::new(std::fs::File::open(path).map_err(io)?).lines();
            intermediate::header(&lines.next().transpose().map_err(io)?.unwrap_or_default()).map_err(format)?;
            for (at, line) in lines.enumerate() {
                let line = line.map_err(io)?;
                // The source is the first field, never quoted (it holds no comma or quote).
                if line.starts_with("osm,") != osm {
                    continue;
                }
                let Some(record) = intermediate::record(at + 2, &line).map_err(format)? else { continue };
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
    }
    Ok((index, loaded))
}

/// Loads the data: index files, each a layer, and files in the intermediate format, together one more layer. Index files
/// are held as [`Memory::Disk`].
pub fn load(paths: &[impl AsRef<Path>]) -> Result<(Data, Loaded), StoreError> {
    load_with(paths, Memory::default())
}

/// Loads the data as [`load`] does, the index files held as told.
pub fn load_with(paths: &[impl AsRef<Path>], memory: Memory) -> Result<(Data, Loaded), StoreError> {
    let mut layers: Vec<Layer> = Vec::new();
    let mut loaded = Loaded::default();
    let mut texts = Vec::new();
    for path in paths {
        let path = path.as_ref();
        if is_index(path)? {
            let frozen = open(path, memory)?;
            loaded.records += frozen.size().1;
            let names = frozen.names();
            loaded.files.push(File { name: name(path), layout: Some(LAYOUT), size: frozen.size(), names });
            layers.push(frozen);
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
    renamed(path, |file| index.write_to(file))
}

fn renamed(
    path: &Path,
    write: impl FnOnce(&mut std::io::BufWriter<std::fs::File>) -> std::io::Result<u64>,
) -> Result<u64, StoreError> {
    let part = path.with_extension("part");
    let io = |e| StoreError::Io(part.clone(), e);
    let mut file = std::io::BufWriter::new(std::fs::File::create(&part).map_err(io)?);
    let bytes = write(&mut file).map_err(io)?;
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

    /// OpenStreetMap without the official district, before or after the official file, or in the same file first:
    /// one street, one house, both sources, the official coordinate.
    #[test]
    fn the_order_of_the_files_does_not_matter() {
        const HEADER: &str = "source,street,housenumber,postcode,place,district,area,lon,lat\n";
        const OSM: &str = "osm,Römerberg,23,60311,Frankfurt am Main,,,8.6816243,50.1105754\n";
        const OFFICIAL: &str = "he,Römerberg,23,,Frankfurt am Main,Frankfurt Bezirk 1,06412000,8.6818637,50.1106797\n";
        let dir = std::env::temp_dir().join(format!("birdokulo-store-order-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = |name: &str, lines: &[&str]| {
            let path = dir.join(name);
            std::fs::write(&path, format!("{HEADER}{}", lines.concat())).unwrap();
            path
        };
        let (osm, official, mixed) =
            (file("osm.csv", &[OSM]), file("he.csv", &[OFFICIAL]), file("mixed.csv", &[OSM, OFFICIAL]));
        for paths in [vec![&official, &osm], vec![&osm, &official], vec![&mixed]] {
            let (index, loaded) = read(&paths).unwrap();
            assert_eq!((index.size(), loaded.records), ((1, 1), 2), "{paths:?}");
            let hit = &index.search("Römerberg 23 Frankfurt am Main", 5)[0];
            assert_eq!(
                (hit.sources.clone(), hit.lat, hit.postcode.as_deref()),
                (vec!["he".to_owned(), "osm".to_owned()], 50.1106797, Some("60311")),
                "{paths:?}"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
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

    #[test]
    fn on_disk_and_in_memory_answer_alike() {
        let (index, _) = read(&[FIXTURE]).unwrap();
        let path = std::env::temp_dir().join(format!("birdokulo-store-memory-{}.birdokulo", std::process::id()));
        write(&index, &path).unwrap();
        let (disk, disk_loaded) = load_with(&[&path], Memory::Disk).unwrap();
        let (full, full_loaded) = load_with(&[&path], Memory::Full).unwrap();
        assert_eq!(disk_loaded, full_loaded);
        assert_eq!((disk.size(), disk.meta(), disk.coverage()), (full.size(), full.meta(), full.coverage()));
        let options = birdokulo_core::Options { complete: true, ..birdokulo_core::Options::limit(10) };
        for query in ["Musterstraße 7-9", "Musterstr 3 Musterstadt", "Bismarkstrasse 1", "Seegef", "12345"] {
            let query = birdokulo_core::Query::Text(query);
            let hits = disk.find(&query, &options);
            assert_eq!(hits, full.find(&query, &options));
            assert_eq!(hits, index.find(&query, &options));
        }
        let reverse = birdokulo_core::Reverse { limit: 5, radius: 5000.0 };
        assert_eq!(disk.reverse(52.52, 13.4, &reverse), full.reverse(52.52, 13.4, &reverse));
        let _ = std::fs::remove_file(&path);
    }

    /// A new index file renamed over one held open, as docs/operation.md says to change the data: the open one keeps
    /// answering with the old data whole, and loading the path again gives the new – on Unix and on Windows (run there
    /// by CI, job `windows`), where the file is opened so that it may be renamed over and `std::fs::rename` falls back to
    /// POSIX semantics when the target is open.
    #[test]
    fn a_new_file_is_renamed_over_an_open_one() {
        let (old, _) = read(&[FIXTURE]).unwrap();
        let dir = std::env::temp_dir().join(format!("birdokulo-store-rename-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("data.birdokulo");
        write(&old, &path).unwrap();
        let (disk, _) = load_with(&[&path], Memory::Disk).unwrap();
        let before = disk.search("Musterstraße 7-9", 5);
        assert!(!before.is_empty());
        // The new data: one more address, in a street of its own.
        let mut new = old;
        let record = birdokulo_core::Record {
            source: "osm".into(),
            street: "Neubaugasse".into(),
            housenumber: "1".into(),
            place: "Musterstadt".into(),
            lon: 13.1,
            lat: 52.1,
            ..birdokulo_core::Record::default()
        };
        assert!(new.add(&record));
        let part = dir.join("data.birdokulo.new");
        write(&new, &part).unwrap();
        std::fs::rename(&part, &path).expect("renamed over the file held open");
        // The open file still answers with the old data, houses read from it included.
        assert_eq!(disk.search("Musterstraße 7-9", 5), before);
        assert!(disk.search("Neubaugasse 1, Musterstadt", 5).iter().all(|h| h.street != "Neubaugasse"));
        // Loaded again – what a reload does –, the new.
        let (reloaded, _) = load_with(&[&path], Memory::Disk).unwrap();
        assert_eq!(reloaded.search("Neubaugasse 1, Musterstadt", 5)[0].street, "Neubaugasse");
        let again = reloaded.search("Musterstraße 7-9", 5);
        assert_eq!((again[0].label.as_str(), again[0].lat), (before[0].label.as_str(), before[0].lat));
        drop((disk, reloaded));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
