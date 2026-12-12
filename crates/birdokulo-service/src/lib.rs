// SPDX-License-Identifier: AGPL-3.0-or-later
//! The workspace of birdokulo: every command and query. The terminal interface, the API and the command line work
//! through it only – never with the store or the domain on their own.

use std::{
    io::Write,
    path::{Path, PathBuf},
};

use birdokulo_core::{Hit, Index, index::QUERY_MAX};
use birdokulo_store::{Data, Loaded, StoreError};

pub use birdokulo_core::Quality;

/// The most results one search gives.
pub const LIMIT_MAX: usize = 50;

/// Why a command did not happen.
#[derive(Debug, thiserror::Error)]
pub enum AppError {
    /// A query with nothing in it.
    #[error("the query is empty")]
    EmptyQuery,
    /// A query longer than the index reads.
    #[error("the query is longer than {QUERY_MAX} characters")]
    LongQuery,
    /// A limit outside 1 to [`LIMIT_MAX`].
    #[error("the limit must be between 1 and {LIMIT_MAX}")]
    Limit,
    /// The data.
    #[error(transparent)]
    Store(#[from] StoreError),
    /// Building the intermediate format from the sources.
    #[error("{0}")]
    Build(String),
}

/// What [`build`] wrote, per source file.
#[derive(Debug, Default, Clone)]
pub struct Built {
    /// Each source file with the addresses read and skipped.
    pub files: Vec<(PathBuf, usize, usize)>,
}

/// Writes the intermediate format (spec § 7.2) from official house coordinates and OpenStreetMap extracts. Official
/// files are told apart by their ending: `.shp`/`.dbf` (Bremen), `.gml` (Hamburg), else HK-DE text.
pub fn build(hk: &[PathBuf], osm: &[PathBuf], out: &Path) -> Result<Built, AppError> {
    let fail = |what: &Path, e: &dyn std::fmt::Display| AppError::Build(format!("{}: {e}", what.display()));
    let file = std::fs::File::create(out).map_err(|e| fail(out, &e))?;
    let mut writer = std::io::BufWriter::new(file);
    writeln!(writer, "{}", birdokulo_core::intermediate::HEADER).map_err(|e| fail(out, &e))?;
    let mut result = Ok(());
    let mut write = |record: birdokulo_core::Record| {
        if result.is_ok() {
            result = writeln!(writer, "{}", birdokulo_core::intermediate::line(&record));
        }
    };
    let mut built = Built::default();
    for path in hk {
        let kind = path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).unwrap_or_default();
        let counts = match kind.as_str() {
            "shp" | "dbf" | "shx" => birdokulo_sources::shape::read(path, &mut write).map_err(|e| fail(path, &e))?,
            "gml" | "xml" => birdokulo_sources::gml::read(path, &mut write).map_err(|e| fail(path, &e))?,
            _ => {
                let text = std::fs::read_to_string(path).map_err(|e| fail(path, &e))?;
                birdokulo_sources::hk::read(&text, &mut write)
            }
        };
        built.files.push((path.clone(), counts.read, counts.skipped));
    }
    for path in osm {
        let counts = birdokulo_sources::osm::read(path, &mut write).map_err(|e| fail(path, &e))?;
        built.files.push((path.clone(), counts.read, counts.skipped));
    }
    drop(write);
    result.and_then(|()| writer.flush()).map_err(|e| fail(out, &e))?;
    Ok(built)
}

/// Writes an index file (spec § 7.2) from files in the intermediate format: streets, addresses, bytes, and what was
/// skipped.
pub fn index(paths: &[impl AsRef<Path>], out: &Path) -> Result<(usize, usize, u64, Loaded), AppError> {
    let (index, loaded) = birdokulo_store::read(paths)?;
    let bytes = birdokulo_store::write(&index, out)?;
    let (streets, addresses) = index.size();
    Ok((streets, addresses, bytes, loaded))
}

/// One workspace: the index and what can be done with it.
pub struct Workspace {
    index: Data,
    loaded: Loaded,
}

impl std::fmt::Debug for Workspace {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Workspace").field("size", &self.index.size()).field("loaded", &self.loaded).finish()
    }
}

impl Default for Workspace {
    fn default() -> Self {
        Workspace { index: Box::new(Index::new()), loaded: Loaded::default() }
    }
}

impl Workspace {
    /// A workspace without data: every search is empty.
    pub fn new() -> Self {
        Self::default()
    }

    /// A workspace with the addresses of these files: index files and files in the intermediate format (spec § 7.2).
    pub fn load(paths: &[impl AsRef<Path>]) -> Result<Self, AppError> {
        let (index, loaded) = birdokulo_store::load(paths)?;
        Ok(Workspace { index, loaded })
    }

    /// Streets, addresses, and the addresses skipped while loading.
    pub fn size(&self) -> (usize, usize, usize) {
        let (streets, addresses) = self.index.size();
        (streets, addresses, self.loaded.skipped)
    }

    /// Forward geocoding of free text (spec § 5).
    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<Hit>, AppError> {
        if query.trim().is_empty() {
            return Err(AppError::EmptyQuery);
        }
        if query.chars().count() > QUERY_MAX {
            return Err(AppError::LongQuery);
        }
        if !(1..=LIMIT_MAX).contains(&limit) {
            return Err(AppError::Limit);
        }
        Ok(self.index.search(query, limit))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn searches_are_checked() {
        let workspace =
            Workspace::load(&[concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/musterstadt.csv")]).unwrap();
        assert_eq!(workspace.search("Musterstraße 7-9", 5).unwrap()[0].quality, Quality::Block);
        assert!(matches!(workspace.search(" ", 5), Err(AppError::EmptyQuery)));
        assert!(matches!(workspace.search("x", 0), Err(AppError::Limit)));
        assert!(matches!(workspace.search(&"x".repeat(QUERY_MAX + 1), 5), Err(AppError::LongQuery)));
        assert!(Workspace::new().search("Musterstraße 7", 5).unwrap().is_empty());
    }
}
