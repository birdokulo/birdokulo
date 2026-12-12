// SPDX-License-Identifier: AGPL-3.0-or-later
//! The workspace of birdokulo: every command and query. The terminal interface, the API and the command line work
//! through it only – never with the store or the domain on their own.

use std::{
    io::Write,
    path::{Path, PathBuf},
};

use birdokulo_core::{Index, index::QUERY_MAX};
use birdokulo_store::{Data, Loaded, StoreError};

pub use birdokulo_core::{
    Bbox, Coverage, Hit, HouseRange, Meta, Options, Quality, Query, Reverse, StateCoverage, Structured,
    reverse::RADIUS_MAX,
};
pub use birdokulo_store::File;

/// The most results one search gives.
pub const LIMIT_MAX: usize = 50;
/// How far a reverse search looks unless told otherwise, in metres.
pub const RADIUS_DEFAULT: f64 = 1000.0;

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
    /// A structured search without street or place.
    #[error("a structured search needs a street or a place")]
    NoFields,
    /// A postcode that is not five digits.
    #[error("the postcode must be five digits")]
    Postcode,
    /// A point outside latitude -90 to 90, longitude -180 to 180.
    #[error("the point must have a latitude from -90 to 90 and a longitude from -180 to 180")]
    Point,
    /// A box that is not west ≤ east and south ≤ north within the world.
    #[error("the box must be west,south,east,north with west ≤ east and south ≤ north, in degrees")]
    Bbox,
    /// A radius outside 1 to [`RADIUS_MAX`] metres.
    #[error("the radius must be between 1 and {RADIUS_MAX} metres")]
    Radius,
    /// A source's date that is not `source=YYYY-MM-DD`.
    #[error("a date must be given as source=YYYY-MM-DD: {0}")]
    Date(String),
}

/// What a workspace serves (spec § 6, `/api/v1/data`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataInfo {
    /// The version of birdokulo.
    pub version: &'static str,
    /// The files loaded.
    pub files: Vec<File>,
    /// Streets and addresses in all; an address in two files counts twice.
    pub size: (usize, usize),
    /// Named places in all (spec § 5.6).
    pub names: usize,
    /// The date of each source's data, as the index files say; a source without a date was not given one.
    pub dates: std::collections::BTreeMap<String, String>,
}

/// What [`build`] wrote, per source file.
#[derive(Debug, Default, Clone)]
pub struct Built {
    /// Each source file with the addresses read, skipped, and the named places read.
    pub files: Vec<(PathBuf, usize, usize, usize)>,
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
        built.files.push((path.clone(), counts.read, counts.skipped, 0));
    }
    for path in osm {
        let counts = birdokulo_sources::osm::read(path, &mut write).map_err(|e| fail(path, &e))?;
        built.files.push((path.clone(), counts.read, counts.skipped, counts.named));
    }
    drop(write);
    result.and_then(|()| writer.flush()).map_err(|e| fail(out, &e))?;
    Ok(built)
}

/// Reads `source=YYYY-MM-DD`.
pub fn date(text: &str) -> Result<(String, String), AppError> {
    let wrong = || AppError::Date(text.to_owned());
    let (source, date) = text.split_once('=').ok_or_else(wrong)?;
    let digits = |part: &str, n: usize| part.len() == n && part.bytes().all(|b| b.is_ascii_digit());
    let parts: Vec<&str> = date.split('-').collect();
    let valid = matches!(parts[..], [y, m, d] if digits(y, 4) && digits(m, 2) && digits(d, 2))
        && (1..=12).contains(&parts[1].parse::<u8>().unwrap_or(0))
        && (1..=31).contains(&parts[2].parse::<u8>().unwrap_or(0));
    if source.is_empty() || !source.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()) || !valid {
        return Err(wrong());
    }
    Ok((source.to_owned(), date.to_owned()))
}

/// Writes an index file (spec § 7.2) from files in the intermediate format, with the date of each source's data as
/// given (`source=YYYY-MM-DD`): streets, addresses, bytes, and what was skipped.
pub fn index(
    paths: &[impl AsRef<Path>],
    out: &Path,
    dates: &[String],
) -> Result<(usize, usize, u64, Loaded), AppError> {
    let dates = dates.iter().map(|d| date(d)).collect::<Result<Vec<_>, _>>()?;
    let (mut index, loaded) = birdokulo_store::read(paths)?;
    for (source, date) in dates {
        index.set_date(&source, &date);
    }
    let bytes = birdokulo_store::write(&index, out)?;
    let (streets, addresses) = index.size();
    Ok((streets, addresses, bytes, loaded))
}

/// One workspace: the index and what can be done with it.
pub struct Workspace {
    index: Data,
    loaded: Loaded,
    /// Read once, when first asked: it reads every address.
    coverage: std::sync::OnceLock<Coverage>,
}

impl std::fmt::Debug for Workspace {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Workspace").field("size", &self.index.size()).field("loaded", &self.loaded).finish()
    }
}

impl Default for Workspace {
    fn default() -> Self {
        Workspace { index: Box::new(Index::new()), loaded: Loaded::default(), coverage: std::sync::OnceLock::new() }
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
        Ok(Workspace { index, loaded, coverage: std::sync::OnceLock::new() })
    }

    /// Streets, addresses, and the addresses skipped while loading.
    pub fn size(&self) -> (usize, usize, usize) {
        let (streets, addresses) = self.index.size();
        (streets, addresses, self.loaded.skipped)
    }

    /// Forward geocoding of free text (spec § 5).
    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<Hit>, AppError> {
        self.find(Query::Text(query), Options::limit(limit))
    }

    /// Forward geocoding of free text or fields, with the options of spec § 6 – each checked first.
    pub fn find(&self, query: Query, options: Options) -> Result<Vec<Hit>, AppError> {
        let long = |text: &str| text.chars().count() > QUERY_MAX;
        match query {
            Query::Text(text) if text.trim().is_empty() => return Err(AppError::EmptyQuery),
            Query::Text(text) if long(text) => return Err(AppError::LongQuery),
            Query::Structured(f) if f.street.trim().is_empty() && f.place.trim().is_empty() => {
                return Err(AppError::NoFields);
            }
            Query::Structured(f) if [&f.street, &f.housenumber, &f.postcode, &f.place].iter().any(|t| long(t)) => {
                return Err(AppError::LongQuery);
            }
            Query::Structured(f) => {
                let postcode = f.postcode.trim();
                if !postcode.is_empty() && !(postcode.len() == 5 && postcode.bytes().all(|b| b.is_ascii_digit())) {
                    return Err(AppError::Postcode);
                }
            }
            Query::Text(_) => {}
        }
        if !(1..=LIMIT_MAX).contains(&options.limit) {
            return Err(AppError::Limit);
        }
        if let Some((lat, lon)) = options.focus
            && !((-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon))
        {
            return Err(AppError::Point);
        }
        if let Some(b) = options.bbox {
            let inside = (-180.0..=180.0).contains(&b.west)
                && (-180.0..=180.0).contains(&b.east)
                && (-90.0..=90.0).contains(&b.south)
                && (-90.0..=90.0).contains(&b.north);
            if !inside || b.west > b.east || b.south > b.north {
                return Err(AppError::Bbox);
            }
        }
        Ok(self.index.find(&query, &options))
    }

    /// Reverse geocoding (spec § 5.7): the addresses nearest to a point, the nearest first, at most `radius` metres
    /// away (default [`RADIUS_DEFAULT`]).
    pub fn reverse(&self, lat: f64, lon: f64, limit: usize, radius: Option<f64>) -> Result<Vec<Hit>, AppError> {
        if !((-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon)) {
            return Err(AppError::Point);
        }
        if !(1..=LIMIT_MAX).contains(&limit) {
            return Err(AppError::Limit);
        }
        let radius = radius.unwrap_or(RADIUS_DEFAULT);
        if !(1.0..=RADIUS_MAX).contains(&radius) {
            return Err(AppError::Radius);
        }
        Ok(self.index.reverse(lat, lon, &Reverse { limit, radius }))
    }

    /// What is served: the version, the files, the dates of the sources' data (spec § 6).
    pub fn data(&self) -> DataInfo {
        DataInfo {
            version: env!("CARGO_PKG_VERSION"),
            files: self.loaded.files.clone(),
            size: self.index.size(),
            names: self.index.names(),
            dates: self.index.meta().dates,
        }
    }

    /// How many addresses there are per state and source. The first call reads every address (for Germany about a
    /// second); later calls answer at once.
    pub fn coverage(&self) -> &Coverage {
        self.coverage.get_or_init(|| self.index.coverage())
    }
}

/// Reads a box given as `west,south,east,north`.
pub fn bbox(text: &str) -> Result<Bbox, AppError> {
    let numbers: Vec<f64> =
        text.split(',').map(|n| n.trim().parse::<f64>()).collect::<Result<_, _>>().map_err(|_| AppError::Bbox)?;
    match numbers[..] {
        [west, south, east, north] if numbers.iter().all(|n| n.is_finite()) => Ok(Bbox { west, south, east, north }),
        _ => Err(AppError::Bbox),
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
        let fields = |postcode: &str| Structured {
            street: "Musterstraße".into(),
            postcode: postcode.into(),
            ..Structured::default()
        };
        assert!(matches!(
            workspace.find(Query::Structured(&Structured::default()), Options::limit(5)),
            Err(AppError::NoFields)
        ));
        assert!(matches!(
            workspace.find(Query::Structured(&fields("1234")), Options::limit(5)),
            Err(AppError::Postcode)
        ));
        assert!(!workspace.find(Query::Structured(&fields("12346")), Options::limit(5)).unwrap().is_empty());
        let far = Options { focus: Some((91.0, 0.0)), ..Options::limit(5) };
        assert!(matches!(workspace.find(Query::Text("x"), far), Err(AppError::Point)));
        let turned = Options { bbox: Some(bbox("14,52,13,53").unwrap()), ..Options::limit(5) };
        assert!(matches!(workspace.find(Query::Text("x"), turned), Err(AppError::Bbox)));
        assert!(matches!(bbox("1,2,3"), Err(AppError::Bbox)));
        assert!(matches!(bbox("1,2,3,nan"), Err(AppError::Bbox)));
        let near = workspace.reverse(52.1001, 13.1001, 3, None).unwrap();
        assert_eq!((near.len(), near[0].street.as_str(), near[0].distance), (3, "Bismarckstraße", Some(0.0)));
        assert!(matches!(workspace.reverse(91.0, 0.0, 3, None), Err(AppError::Point)));
        assert!(matches!(workspace.reverse(52.0, 13.0, 0, None), Err(AppError::Limit)));
        assert!(matches!(workspace.reverse(52.0, 13.0, 3, Some(0.5)), Err(AppError::Radius)));
        assert!(matches!(workspace.reverse(52.0, 13.0, 3, Some(20_000.0)), Err(AppError::Radius)));
    }

    #[test]
    fn dates_and_what_is_served() {
        assert_eq!(date("be=2026-11-30").unwrap(), ("be".to_owned(), "2026-11-30".to_owned()));
        for wrong in ["be", "be=2026-13-01", "=2026-11-30", "Be=2026-11-30", "be=26-11-30"] {
            assert!(matches!(date(wrong), Err(AppError::Date(_))), "{wrong}");
        }
        let fixture = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/musterstadt.csv");
        let out = std::env::temp_dir().join(format!("birdokulo-service-test-{}.birdokulo", std::process::id()));
        index(&[fixture], &out, &["osm=2026-12-01".to_owned()]).unwrap();
        let workspace = Workspace::load(&[out.as_path(), Path::new(fixture)]).unwrap();
        let data = workspace.data();
        assert_eq!(data.dates.get("osm").map(String::as_str), Some("2026-12-01"));
        assert_eq!(data.files.len(), 2);
        assert_eq!((data.files[0].layout, data.files[1].layout), (Some(3), None));
        assert!(!data.files[0].name.contains('/'), "the name only");
        let coverage = workspace.coverage();
        assert_eq!(coverage.states.iter().map(|s| s.addresses).sum::<usize>(), data.size.1);
        let _ = std::fs::remove_file(&out);
    }
}
