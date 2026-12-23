// SPDX-License-Identifier: AGPL-3.0-or-later
//! The workspace of birdokulo: every command and query. The terminal interface, the API and the command line work
//! through it only – never with the store or the domain on their own.

use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock, RwLock},
};

use birdokulo_core::{Geo, Index, Layers, geo::AreaKind, index::QUERY_MAX, normalize::key};
use birdokulo_store::{Data, Loaded, StoreError};

mod asked;
mod locate;
mod objects;

pub use asked::coordinate;
pub use locate::{Areas, LocateOptions, Located, Protected, ROAD_RADIUS};
pub use objects::OWN;

pub use birdokulo_core::geo::{Road, Size as GeoSize};
pub use birdokulo_core::{
    Bbox, Coverage, Hit, HouseRange, Meta, Nearby, Options, Quality, Query, Reverse, StateCoverage, Structured,
    reverse::RADIUS_MAX,
};
pub use birdokulo_sources::geo::Counts as GeoCounts;
pub use birdokulo_store::{File, Memory};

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
    /// An operator's own objects that cannot be read.
    #[error("{0}")]
    Objects(String),
    /// A part of a point's answer that does not exist.
    #[error("include takes areas, address, road and objects, separated by commas")]
    Include,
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
    /// The geo file (spec § 5.8): its name, the date of its data where it says one, and what it holds.
    pub geo: Option<(String, Option<String>, GeoSize)>,
    /// The operator's own objects: each file's name and how many it has (spec § 7.5).
    pub objects: Vec<(String, usize)>,
}

/// What [`build`] wrote, per source file.
#[derive(Debug, Default, Clone)]
pub struct Built {
    /// Each source file with the addresses read, skipped, and the named places read.
    pub files: Vec<(PathBuf, usize, usize, usize)>,
}

/// Writes the intermediate format (spec § 7.2) from official house coordinates and OpenStreetMap extracts. Official
/// files are told apart by their ending: `.shp`/`.dbf` (Bremen), `.gml` (Hamburg), else HK-DE text. Beside it,
/// [`meta_path`]: the program, the options (file names only) and what each source file gave.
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
    let files: Vec<_> = built
        .files
        .iter()
        .map(|(path, read, skipped, named)| {
            serde_json::json!({"file": file_name(path), "read": read, "skipped": skipped, "named": named})
        })
        .collect();
    let names = |paths: &[PathBuf]| paths.iter().map(|p| file_name(p)).collect::<Vec<_>>();
    write_meta(
        out,
        serde_json::json!({
            "format": "birdokulo-build-meta",
            "generator": generator(),
            "built": now(),
            "file": file_name(out),
            "args": {"command": "build", "hk": names(hk), "osm": names(osm)},
            "files": files,
        }),
    )?;
    Ok(built)
}

/// Where a build step writes what it did beside its output: `<out>.meta.json` (`bb-be.birdokulo.meta.json`).
pub fn meta_path(out: &Path) -> PathBuf {
    let mut name = out.as_os_str().to_owned();
    name.push(".meta.json");
    PathBuf::from(name)
}

/// The program, as the metadata beside an output names it.
fn generator() -> serde_json::Value {
    serde_json::json!({"name": "birdokulo", "version": env!("CARGO_PKG_VERSION")})
}

/// A path's last component, without the directories above it: metadata names no local paths.
fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned())
}

/// Now as `YYYY-MM-DDThh:mm:ssZ` (days to a civil date: Howard Hinnant's `civil_from_days`).
fn now() -> String {
    let seconds = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    let (days, secs) = (seconds.div_euclid(86_400), seconds.rem_euclid(86_400));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z", secs / 3600, secs / 60 % 60, secs % 60)
}

/// Writes `meta` to [`meta_path`]`(out)`, pretty-printed.
fn write_meta(out: &Path, meta: serde_json::Value) -> Result<(), AppError> {
    let path = meta_path(out);
    let text = serde_json::to_string_pretty(&meta).map_err(|e| AppError::Build(e.to_string()))? + "\n";
    std::fs::write(&path, text).map_err(|e| AppError::Build(format!("{}: {e}", path.display())))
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
/// given (`source=YYYY-MM-DD`): streets, addresses, bytes, and what was skipped. Beside it, [`meta_path`]: the
/// program, the options, the dates, and the metadata [`build`] wrote beside each input.
pub fn index(
    paths: &[impl AsRef<Path>],
    out: &Path,
    dates: &[String],
) -> Result<(usize, usize, u64, Loaded), AppError> {
    let dates = dates.iter().map(|d| date(d)).collect::<Result<Vec<_>, _>>()?;
    let dates_given: Vec<String> = dates.iter().map(|(s, d)| format!("{s}={d}")).collect();
    let (mut index, loaded) = birdokulo_store::read(paths)?;
    for (source, date) in dates {
        index.set_date(&source, &date);
    }
    let bytes = birdokulo_store::write(&index, out)?;
    let (streets, addresses) = index.size();
    // Beside the index (0.3.1): the program, its options and what each input's own metadata says – the index file's
    // layout is unchanged.
    let inputs: Vec<_> = paths
        .iter()
        .map(|p| {
            std::fs::read_to_string(meta_path(p.as_ref()))
                .ok()
                .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
                .unwrap_or_else(|| serde_json::json!({"file": file_name(p.as_ref())}))
        })
        .collect();
    write_meta(
        out,
        serde_json::json!({
            "format": "birdokulo-index-meta",
            "generator": generator(),
            "built": now(),
            "file": file_name(out),
            "layout": birdokulo_core::frozen::LAYOUT,
            "bytes": bytes,
            "streets": streets,
            "addresses": addresses,
            "skipped": loaded.skipped,
            "dates": birdokulo_core::Geocoder::meta(&index).dates,
            "args": {
                "command": "index",
                "data": paths.iter().map(|p| file_name(p.as_ref())).collect::<Vec<_>>(),
                "date": dates_given,
            },
            "inputs": inputs,
        }),
    )?;
    Ok((streets, addresses, bytes, loaded))
}

/// Writes a geo file (spec § 7.4) from OpenStreetMap extracts, with the outlines of buildings where asked for and the
/// date of the data (`YYYY-MM-DD`) where given. Returns what it holds, its bytes, and what each extract gave.
pub fn geo(
    osm: &[PathBuf],
    out: &Path,
    buildings: bool,
    data_date: Option<&str>,
) -> Result<(GeoSize, u64, Vec<GeoCounts>), AppError> {
    let mut builder = birdokulo_core::geo::Builder::new();
    if let Some(text) = data_date {
        builder.note("date", &date(&format!("osm={text}"))?.1);
    }
    builder.note("source", "osm");
    let mut counts = Vec::new();
    for path in osm {
        let found = birdokulo_sources::geo::read(path, buildings, &mut builder)
            .map_err(|e| AppError::Build(format!("{}: {e}", path.display())))?;
        counts.push(found);
    }
    let size = builder.size();
    let bytes = birdokulo_store::write_geo(builder, out)?;
    write_meta(
        out,
        serde_json::json!({
            "format": "birdokulo-geo-meta",
            "generator": generator(),
            "built": now(),
            "file": file_name(out),
            "layout": birdokulo_core::geo::LAYOUT,
            "bytes": bytes,
            "date": data_date,
            "areas": size.areas,
            "args": {
                "command": "geo",
                "osm": osm.iter().map(|p| file_name(p)).collect::<Vec<_>>(),
                "buildings": buildings,
            },
        }),
    )?;
    Ok((size, bytes, counts))
}

/// The files a workspace serves.
#[derive(Debug, Clone, Default)]
pub struct Files {
    /// Index files and files in the intermediate format (spec § 7.2).
    pub data: Vec<PathBuf>,
    /// The geo file (spec § 7.4), if there is one.
    pub geo: Option<PathBuf>,
    /// The operator's own objects, as GeoJSON (spec § 7.5).
    pub objects: Vec<PathBuf>,
}

/// The data a workspace serves: what one load gave.
struct Current {
    index: Data,
    geo: Option<Geo>,
    geo_name: String,
    objects: objects::Objects,
    loaded: Loaded,
    /// Read once, when first asked: it reads every address.
    coverage: OnceLock<Coverage>,
}

impl Current {
    fn load(files: &Files, memory: Memory) -> Result<Self, AppError> {
        let (mut index, loaded) = birdokulo_store::load_with(&files.data, memory)?;
        let geo = files.geo.as_deref().map(birdokulo_store::open_geo).transpose()?;
        let mut objects = objects::Objects::read(&files.objects, geo.as_ref())?;
        if let Some(own) = objects.index.take() {
            index = Box::new(Layers::new(vec![index, Box::new(own)]));
        }
        let geo_name = files.geo.as_deref().map(file_name).unwrap_or_default();
        Ok(Current { index, geo, geo_name, objects, loaded, coverage: OnceLock::new() })
    }

    fn info(&self) -> DataInfo {
        DataInfo {
            version: env!("CARGO_PKG_VERSION"),
            files: self.loaded.files.clone(),
            size: self.index.size(),
            names: self.index.names(),
            dates: self.index.meta().dates,
            geo: self.geo.as_ref().map(|g| (self.geo_name.clone(), g.meta().get("date").cloned(), g.size())),
            objects: self.objects.files.clone(),
        }
    }

    /// Completes answers: from the geo file the county and – for a house or a named place without one – the postcode of
    /// the area it lies in, marked as such; for an operator's own object its properties.
    fn complete(&self, hits: &mut [Hit]) {
        for hit in hits {
            if hit.sources.iter().any(|s| s == OWN)
                && let Some(name) = &hit.name
            {
                let (y, x) = objects::at(hit.lat, hit.lon);
                if let Some((properties, attribution)) = self.objects.by_place.get(&(y, x, name.clone())) {
                    hit.properties = Some(properties.clone());
                    hit.attribution.extend(attribution.clone());
                }
            }
            let Some(geo) = self.geo.as_ref().filter(|_| hit.county.is_none()) else { continue };
            let areas = Areas::at(geo, hit.lat, hit.lon);
            // The county of the municipality named, not of the coordinate: a place's middle may lie outside it.
            if let Some(county) = hit.municipality_key.as_deref().and_then(|k| geo.county(k)) {
                hit.county = Some(county.name.clone());
                hit.county_key = Some(county.key[..5].to_owned());
            }
            areas.fill(hit);
            let house = matches!(
                hit.quality,
                Quality::Exact | Quality::Block | Quality::PartialBlock | Quality::Interpolated | Quality::Name
            );
            if let (true, None, Some(postcode)) = (house, &hit.postcode, &areas.postcode) {
                if let Some(head) = hit.label.strip_suffix(&format!(", {}", hit.place)) {
                    hit.label = format!("{head}, {postcode} {}", hit.place);
                }
                hit.postcode = Some(postcode.clone());
                hit.postcode_from_area = true;
            }
            if hit.county.is_some() || hit.postcode_from_area {
                name_osm(&mut hit.attribution);
            }
        }
    }

    /// An answer at a point that is no address: its label, and what the geo file says of where it lies.
    fn at_point(&self, lat: f64, lon: f64, quality: Quality, label: &str) -> Hit {
        let areas = self.geo.as_ref().map(|g| Areas::at(g, lat, lon)).unwrap_or_default();
        let place = areas.label();
        let label = [label, &place].iter().filter(|p| !p.is_empty()).copied().collect::<Vec<_>>().join(", ");
        let mut hit = Hit::default();
        (hit.label, hit.lat, hit.lon, hit.quality, hit.score) = (label, lat, lon, quality, 1.0);
        hit.postcode = areas.postcode.clone();
        hit.place = areas.municipality.clone().unwrap_or_default();
        hit.district = areas.district.clone();
        areas.fill(&mut hit);
        if !areas.is_empty() {
            hit.sources.push("osm".to_owned());
            name_osm(&mut hit.attribution);
        }
        hit
    }

    /// What a query names that is no address or place of the index (spec § 5.9): a crossing, or an area.
    fn beside(&self, text: &str, options: &Options, regular: &[Hit]) -> Vec<Hit> {
        let Some(geo) = &self.geo else { return Vec::new() };
        let mut found = Vec::new();
        if let Some((a, b, place)) = asked::crossing(text) {
            for crossing in geo.crossings(&a, &b) {
                let (lat, lon) = crossing.at;
                let label = format!("{} / {}", crossing.names.0, crossing.names.1);
                let mut hit = self.at_point(lat, lon, Quality::Crossing, &label);
                if in_place(&hit, &place) {
                    (hit.name, hit.score) = (Some(label), 0.95);
                    found.push(hit);
                }
            }
            if let Some(focus) = options.focus {
                let far = |h: &Hit| (h.lat - focus.0).powi(2) + (h.lon - focus.1).powi(2) * 0.4;
                found.sort_by(|a, b| far(a).total_cmp(&far(b)));
            }
        }
        let best = regular.first().map_or(0.0, |h| h.score);
        let wanted = key(text);
        let place = regular.iter().any(|h| {
            h.quality == Quality::Place
                // Found by its name or its short name: "Langenfeld" is Langenfeld (Rhld.).
                && (h.score >= 0.84 || key(&h.place) == wanted || h.district.as_deref().is_some_and(|d| key(d) == wanted))
        });
        for (area, errors, whole) in geo.areas_named(text, options.complete, best < 0.7) {
            let city = (area.kind == AreaKind::County && area.key.len() == 8)
                || (area.kind == AreaKind::State && ["DE-BE", "DE-HH"].contains(&area.key.as_str()));
            let of_index = city || matches!(area.kind, AreaKind::Municipality | AreaKind::District);
            // Places are the index's own answers; from here only those it has no address of.
            if of_index && (place || !whole || errors > 0) {
                continue;
            }
            // A small nature reserve or a locality's boundary is often called like a street – "Kirchplatz" –: after it.
            let small = area.kind == AreaKind::Protected && area.size < 10.0;
            let score = match (whole, errors) {
                (_, 0) if small || area.kind == AreaKind::District => 0.74,
                (_, 0) if of_index => 0.8,
                // "Kassel" is the city, then the county around it.
                (true, 0) if !place => 0.9,
                // After the place of that name.
                (_, 0) => 0.835,
                (true, n) => 0.85 - 0.11 * n as f64,
                (false, _) => 0.7,
            };
            let (lat, lon) = area.centre();
            let b = area.bbox();
            let mut hit = self.at_point(lat, lon, Quality::Area, "");
            // Its label names it first, then what it lies in.
            let around = match area.kind {
                AreaKind::Postcode => [Some(&hit.place).filter(|p| !p.is_empty()).cloned(), None],
                AreaKind::Country => [None, None],
                AreaKind::Municipality | AreaKind::District => [hit.county.clone(), None],
                _ => [hit.state.as_deref().and_then(state_name).map(str::to_owned), None],
            };
            let join = if area.kind == AreaKind::Postcode { " " } else { ", " };
            hit.label =
                around.into_iter().flatten().filter(|p| *p != area.name).fold(area.name.clone(), |l, p| l + join + &p);
            if area.kind != AreaKind::Postcode {
                hit.postcode = None;
            }
            // Something larger than a municipality or across several lies in none.
            if !matches!(area.kind, AreaKind::Municipality | AreaKind::District | AreaKind::Postcode) && !city {
                (hit.place, hit.district, hit.municipality_key) = (String::new(), None, None);
                if area.kind != AreaKind::County {
                    (hit.county, hit.county_key) = (None, None);
                }
            }
            if area.kind != AreaKind::District {
                hit.district = None;
            }
            hit.name = Some(area.name.clone());
            hit.category = Some(format!("area={}", area.kind.name()));
            hit.bbox = Some([b.west, b.south, b.east, b.north]);
            hit.score = score;
            found.push(hit);
        }
        if let Some(b) = options.bbox {
            found.retain(|h| b.contains(h.lat, h.lon));
        }
        found
    }
}

/// One workspace: the index and what can be done with it. Its data can be loaded again while it serves
/// ([`Workspace::reload`]): every query works on the data it started with.
pub struct Workspace {
    current: RwLock<Arc<Current>>,
    /// The files it was loaded from, to load again.
    files: Files,
    /// How its index files are held.
    memory: Memory,
    /// One reload at a time.
    reloading: Mutex<()>,
}

impl std::fmt::Debug for Workspace {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let current = self.current();
        f.debug_struct("Workspace").field("size", &current.index.size()).field("loaded", &current.loaded).finish()
    }
}

impl Default for Workspace {
    fn default() -> Self {
        let current = Current {
            index: Box::new(Index::new()),
            geo: None,
            geo_name: String::new(),
            objects: objects::Objects::default(),
            loaded: Loaded::default(),
            coverage: OnceLock::new(),
        };
        let current = RwLock::new(Arc::new(current));
        Workspace { current, files: Files::default(), memory: Memory::default(), reloading: Mutex::new(()) }
    }
}

impl Workspace {
    /// A workspace without data: every search is empty.
    pub fn new() -> Self {
        Self::default()
    }

    /// A workspace with the addresses of these files: index files and files in the intermediate format (spec § 7.2);
    /// index files held as [`Memory::Disk`].
    pub fn load(paths: &[impl AsRef<Path>]) -> Result<Self, AppError> {
        Self::load_with(paths, Memory::default())
    }

    /// A workspace as [`Workspace::load`] makes one, its index files held as told – also when they are loaded again.
    pub fn load_with(paths: &[impl AsRef<Path>], memory: Memory) -> Result<Self, AppError> {
        let data = paths.iter().map(|p| p.as_ref().to_owned()).collect();
        Self::load_files(Files { data, ..Files::default() }, memory)
    }

    /// A workspace with all its files: addresses, a geo file, the operator's own objects.
    pub fn load_files(files: Files, memory: Memory) -> Result<Self, AppError> {
        let current = Current::load(&files, memory)?;
        Ok(Workspace { current: RwLock::new(Arc::new(current)), files, memory, reloading: Mutex::new(()) })
    }

    /// The data now served; a query holds it until it is done, even if a reload swaps it meanwhile.
    fn current(&self) -> Arc<Current> {
        // A thread that panicked while holding the lock left it whole: the swap is one assignment.
        self.current.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Loads the same files again – new data under the same names – while the old data serves, then swaps them at
    /// once (docs/operation.md, "Changing the data"). Memory holds both while the new is read – with
    /// [`Memory::Disk`] only what each keeps of its file, without the houses. If loading fails, the old data stays and
    /// the error says why. Returns what is served now.
    pub fn reload(&self) -> Result<DataInfo, AppError> {
        let _one = self.reloading.lock().unwrap_or_else(|e| e.into_inner());
        let new = Arc::new(Current::load(&self.files, self.memory)?);
        let old = std::mem::replace(&mut *self.current.write().unwrap_or_else(|e| e.into_inner()), new);
        // The old data goes when the last query that started on it is done.
        drop(old);
        Ok(self.data())
    }

    /// Streets, addresses, and the addresses skipped while loading.
    pub fn size(&self) -> (usize, usize, usize) {
        let current = self.current();
        let (streets, addresses) = current.index.size();
        (streets, addresses, current.loaded.skipped)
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
        let current = self.current();
        let Query::Text(text) = query else {
            let mut hits = current.index.find(&query, &options);
            current.complete(&mut hits);
            return Ok(hits);
        };
        // A coordinate or a kilometre is that and nothing else (spec § 5.9).
        if let Some((lat, lon)) = asked::coordinate(text) {
            let mut hits = vec![current.at_point(lat, lon, Quality::Point, &format!("{lat:.6}, {lon:.6}"))];
            hits[0].distance = Some(0.0);
            hits.extend(current.index.reverse(lat, lon, &Reverse { limit: options.limit, radius: RADIUS_DEFAULT }));
            hits.retain(|h| options.bbox.is_none_or(|b| b.contains(h.lat, h.lon)));
            hits.truncate(options.limit);
            current.complete(&mut hits);
            return Ok(hits);
        }
        if let Some((geo, (road, km))) = current.geo.as_ref().zip(asked::kilometre(text)) {
            let mut hits: Vec<Hit> = geo
                .kilometre(&road, km)
                .into_iter()
                .map(|k| {
                    let label = format!("{}, km {}", k.number, k.kilometre);
                    let mut hit = current.at_point(k.at.0, k.at.1, Quality::Kilometre, &label);
                    (hit.street, hit.name) = (k.number, Some(label));
                    if !k.exact {
                        hit.sources.insert(0, "interpolated".to_owned());
                        hit.score = 0.9;
                    }
                    hit
                })
                .collect();
            hits.retain(|h| options.bbox.is_none_or(|b| b.contains(h.lat, h.lon)));
            hits.truncate(options.limit);
            // None there is an answer too: the count of the A 7 jumps from 367 to 524. A search for the words would
            // find a street and a house number that only look alike.
            return Ok(hits);
        }
        let mut hits = current.index.find(&query, &options);
        let beside = current.beside(text, &options, &hits);
        if !beside.is_empty() {
            // Before an answer of the index of the same score; the index's own keep their order.
            hits.splice(0..0, beside);
            hits.sort_by(|a, b| b.score.total_cmp(&a.score));
            hits.truncate(options.limit);
        }
        current.complete(&mut hits);
        Ok(hits)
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
        let current = self.current();
        let mut hits = current.index.reverse(lat, lon, &Reverse { limit, radius });
        current.complete(&mut hits);
        // No address near: what the point lies in, rather than nothing (spec § 5.8).
        if hits.is_empty() && current.geo.is_some() {
            let mut hit = current.at_point(lat, lon, Quality::Area, "");
            if !hit.label.is_empty() {
                hit.distance = Some(0.0);
                hits.push(hit);
            }
        }
        Ok(hits)
    }

    /// What lies at and around a point (spec § 5.8): the areas it lies in, the nearest address, street and named
    /// places.
    pub fn locate(&self, lat: f64, lon: f64, options: &LocateOptions) -> Result<Located, AppError> {
        if !((-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon)) {
            return Err(AppError::Point);
        }
        if options.objects > LIMIT_MAX {
            return Err(AppError::Limit);
        }
        if !(1.0..=RADIUS_MAX).contains(&options.radius) {
            return Err(AppError::Radius);
        }
        let current = self.current();
        let geo = current.geo.as_ref();
        let areas = geo.map(|g| Areas::at(g, lat, lon));
        let outline = geo.filter(|_| options.address).and_then(|g| g.building(lat, lon));
        let in_building = geo.filter(|g| options.address && g.size().buildings).map(|_| outline.is_some());
        let mut address = None;
        let mut address_of_building = false;
        if options.address {
            // The building's own address, where the point lies in one: the nearest may be the neighbour's.
            if let Some(outline) = &outline {
                let radius = outline.reach(lat, lon).clamp(5.0, RADIUS_MAX);
                let near = current.index.reverse(lat, lon, &Reverse { limit: LIMIT_MAX, radius });
                address = near.into_iter().find(|h| outline.holds(h.lat, h.lon));
                address_of_building = address.is_some();
            }
            address = address.or_else(|| {
                current.index.reverse(lat, lon, &Reverse { limit: 1, radius: RADIUS_MAX }).into_iter().next()
            });
        }
        let mut objects = Vec::new();
        if options.objects > 0 {
            let nearby =
                Nearby { limit: options.objects, radius: options.radius, categories: options.categories.clone() };
            objects = current.index.nearby(lat, lon, &nearby);
        }
        current.complete(address.as_mut_slice());
        current.complete(&mut objects);
        let road = geo.filter(|_| options.road).and_then(|g| g.road(lat, lon, ROAD_RADIUS, None));
        let mut attribution = Vec::new();
        if road.is_some() || in_building == Some(true) || areas.as_ref().is_some_and(|a| !a.is_empty()) {
            name_osm(&mut attribution);
        }
        for text in address.iter().chain(&objects).flat_map(|h| &h.attribution) {
            if !attribution.contains(text) {
                attribution.push(text.clone());
            }
        }
        Ok(Located {
            lat,
            lon,
            label: areas.as_ref().map(Areas::label).unwrap_or_default(),
            areas: areas.filter(|_| options.areas),
            in_building,
            address,
            address_of_building,
            road,
            objects,
            attribution,
        })
    }

    /// What is served: the version, the files, the dates of the sources' data (spec § 6).
    pub fn data(&self) -> DataInfo {
        let current = self.current();
        current.info()
    }

    /// What is served and what it covers, from the same data even while a reload swaps it.
    pub fn data_and_coverage(&self) -> (DataInfo, Coverage) {
        let current = self.current();
        let info = current.info();
        (info, current.coverage.get_or_init(|| current.index.coverage()).clone())
    }

    /// How many addresses there are per state and source. The first call after a load reads every address (for
    /// Germany about a second); later calls answer at once.
    pub fn coverage(&self) -> Coverage {
        let current = self.current();
        current.coverage.get_or_init(|| current.index.coverage()).clone()
    }
}

/// The German names of the states, by their ISO 3166-2 code.
pub const STATES: [(&str, &str); 16] = [
    ("DE-BB", "Brandenburg"),
    ("DE-BE", "Berlin"),
    ("DE-BW", "Baden-Württemberg"),
    ("DE-BY", "Bayern"),
    ("DE-HB", "Bremen"),
    ("DE-HE", "Hessen"),
    ("DE-HH", "Hamburg"),
    ("DE-MV", "Mecklenburg-Vorpommern"),
    ("DE-NI", "Niedersachsen"),
    ("DE-NW", "Nordrhein-Westfalen"),
    ("DE-RP", "Rheinland-Pfalz"),
    ("DE-SH", "Schleswig-Holstein"),
    ("DE-SL", "Saarland"),
    ("DE-SN", "Sachsen"),
    ("DE-ST", "Sachsen-Anhalt"),
    ("DE-TH", "Thüringen"),
];

/// The German name of a state, by its ISO 3166-2 code.
pub fn state_name(code: &str) -> Option<&'static str> {
    STATES.iter().find(|(c, _)| *c == code).map(|(_, n)| *n)
}

/// Names OpenStreetMap among the attributions, once: the geo file is made from it.
fn name_osm(attribution: &mut Vec<String>) {
    if let Some(osm) = birdokulo_core::attribution::attribution("osm")
        && !attribution.iter().any(|a| a == osm)
    {
        attribution.push(osm.to_owned());
    }
}

/// Whether an answer lies in the place named: its municipality, district, county, state or postcode. Nothing named:
/// anywhere.
fn in_place(hit: &Hit, place: &str) -> bool {
    let wanted = key(place);
    if wanted.is_empty() {
        return true;
    }
    let names = [Some(&hit.place), hit.district.as_ref(), hit.county.as_ref(), hit.postcode.as_ref()];
    let state = hit.state.as_deref().and_then(state_name).map(key);
    let short = |k: &str| k == wanted || k.starts_with(&wanted) || wanted.ends_with(k);
    names.into_iter().flatten().map(|n| key(n)).chain(state).filter(|k| !k.is_empty()).any(|k| short(&k))
}

/// Does something for each of many items, on several threads, and gives the results in their order – for a batch
/// (spec § 6).
pub fn each<T: Sync, R: Send>(items: &[T], threads: usize, work: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let mut done: Vec<(usize, R)> = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..threads.clamp(1, items.len().max(1)))
            .map(|_| {
                scope.spawn(|| {
                    let mut mine = Vec::new();
                    loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(item) = items.get(i) else { break mine };
                        mine.push((i, work(item)));
                    }
                })
            })
            .collect();
        // A panic in one item's work goes on in the caller, as it would without threads.
        threads.into_iter().flat_map(|t| t.join().unwrap_or_else(|e| std::panic::resume_unwind(e))).collect()
    });
    done.sort_unstable_by_key(|(i, _)| *i);
    done.into_iter().map(|(_, r)| r).collect()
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

    const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures");

    /// Musterstadt's surroundings: what tests/fixtures/musterstadt.birdogeo holds.
    fn musterland() -> birdokulo_core::geo::Builder {
        use birdokulo_core::geo::{Builder, NewArea, fixed};
        let mut b = Builder::new();
        b.note("date", "2026-12-01");
        b.note("source", "osm");
        let mut area = |kind, level, name: &str, key: &str, [s, w, n, e]: [f64; 4]| {
            let ring = [(s, w), (s, e), (n, e), (n, w), (s, w)].map(|(lat, lon)| fixed(lat, lon));
            let rings = vec![vec![(b.edge(&ring), false)]];
            assert!(b.area(NewArea { kind, level, name: name.into(), key: key.into(), rings }));
        };
        area(AreaKind::Country, 2, "Deutschland", "DE", [51.0, 12.0, 54.0, 15.0]);
        area(AreaKind::State, 4, "Brandenburg", "DE-BB", [51.5, 12.5, 53.0, 14.5]);
        area(AreaKind::County, 6, "Landkreis Musterland", "12099", [51.8, 12.8, 52.7, 13.8]);
        area(AreaKind::Municipality, 8, "Musterstadt", "12099001", [52.0, 13.0, 52.4, 13.4]);
        area(AreaKind::District, 10, "Nord", "", [52.05, 13.05, 52.2, 13.2]);
        area(AreaKind::Postcode, 0, "12345", "", [52.0, 13.0, 52.2, 13.4]);
        area(AreaKind::Postcode, 0, "12346", "", [52.2, 13.0, 52.6, 13.4]);
        area(AreaKind::NationalPark, 0, "Nationalpark Musterwald", "Nationalpark", [52.45, 13.1, 52.55, 13.3]);
        let (a9, bismarck, neben) = (b.name("A 9"), b.name("Bismarckstraße"), b.name("Nebenweg"));
        b.road(None, Some(a9), 0, vec![fixed(52.0, 13.38), fixed(52.09, 13.38)]);
        b.road(Some(bismarck), None, 11, vec![fixed(52.1, 13.1), fixed(52.1, 13.11)]);
        b.road(Some(neben), None, 11, vec![fixed(52.09, 13.105), fixed(52.11, 13.105)]);
        b.crossing(bismarck, neben, fixed(52.1, 13.105));
        for km in 0..10 {
            b.marker(a9, 100.0 + km as f32, fixed(52.0 + f64::from(km) / 111.195, 13.38));
        }
        // The house of Bismarckstraße 1, long to the north.
        let house = [(52.1, 13.10005), (52.1, 13.10015), (52.1009, 13.10015), (52.1009, 13.10005), (52.1, 13.10005)];
        b.building(&house.map(|(lat, lon)| fixed(lat, lon)));
        b
    }

    fn with_geo(objects: Vec<PathBuf>) -> Workspace {
        let dir = Path::new(FIXTURES);
        let files =
            Files { data: vec![dir.join("musterstadt.csv")], geo: Some(dir.join("musterstadt.birdogeo")), objects };
        Workspace::load_files(files, Memory::Disk).unwrap()
    }

    /// The fixture is what the code writes – and the layout of the geo file is a promise (docs/stability.md): a change
    /// of its bytes needs a new layout number. `BIRDOKULO_WRITE_FIXTURES=1` writes it anew.
    #[test]
    fn the_geo_file_keeps_its_layout() {
        let path = Path::new(FIXTURES).join("musterstadt.birdogeo");
        let mut bytes = Vec::new();
        musterland().write(&mut bytes).unwrap();
        if std::env::var_os("BIRDOKULO_WRITE_FIXTURES").is_some() {
            std::fs::write(&path, &bytes).unwrap();
        }
        assert!(std::fs::read(&path).unwrap() == bytes, "the bytes of {} changed", file_name(&path));
    }

    #[test]
    fn every_point_has_its_areas() {
        let w = with_geo(Vec::new());
        // In the national park: no address, no municipality.
        let l = w.locate(52.5, 13.2, &LocateOptions::default()).unwrap();
        let areas = l.areas.unwrap();
        assert_eq!(l.label, "12346, Landkreis Musterland, Brandenburg");
        assert_eq!((areas.municipality, areas.county_key.as_deref()), (None, Some("12099")));
        assert_eq!((areas.state.as_deref(), areas.country.as_deref()), (Some("DE-BB"), Some("DE")));
        assert_eq!(
            (areas.protected[0].name.as_str(), areas.protected[0].kind),
            ("Nationalpark Musterwald", "national_park")
        );
        assert_eq!((l.in_building, l.address_of_building), (Some(false), false));
        assert!(l.attribution.iter().any(|a| a.contains("OpenStreetMap")));
        // Reverse geocoding says the same rather than nothing.
        let hits = w.reverse(52.5, 13.2, 5, Some(100.0)).unwrap();
        assert_eq!((hits.len(), hits[0].quality, hits[0].distance), (1, Quality::Area, Some(0.0)));
        assert_eq!((hits[0].postcode.as_deref(), hits[0].place.as_str()), (Some("12346"), ""));
        // Outside of everything: no areas, and no answer made up.
        let far = w.locate(48.0, 8.0, &LocateOptions::default()).unwrap();
        assert!(far.areas.unwrap().is_empty() && far.address.is_none() && far.label.is_empty());
        assert!(w.reverse(48.0, 8.0, 5, None).unwrap().is_empty());
        // The quick question.
        let quick = w.locate(52.1, 13.1, &LocateOptions::areas_only()).unwrap();
        assert_eq!(quick.label, "12345 Musterstadt, Landkreis Musterland, Brandenburg");
        assert_eq!((quick.address, quick.road, quick.in_building), (None, None, None));
        assert!(matches!(LocateOptions::include("areas,all"), Err(AppError::Include)));
        // Without a geo file: addresses as before, and areas none rather than empty.
        let bare = Workspace::load(&[Path::new(FIXTURES).join("musterstadt.csv")]).unwrap();
        let l = bare.locate(52.1, 13.1, &LocateOptions::default()).unwrap();
        assert!(l.areas.is_none() && l.in_building.is_none() && l.address.is_some());
        assert!(bare.reverse(52.5, 13.2, 5, Some(100.0)).unwrap().is_empty());
    }

    #[test]
    fn a_point_in_a_building_gets_its_address() {
        let w = with_geo(Vec::new());
        // Its far end: number 1 is 87 m away, but the point is in its house.
        let l = w.locate(52.10088, 13.1001, &LocateOptions::default()).unwrap();
        assert_eq!((l.in_building, l.address_of_building), (Some(true), true));
        let address = l.address.unwrap();
        assert_eq!(address.label, "Bismarckstraße 1, 12345 Musterstadt");
        assert_eq!((address.county.as_deref(), address.postcode_from_area), (Some("Landkreis Musterland"), false));
        assert_eq!(l.road.unwrap().name, "Bismarckstraße");
        let out = w.locate(52.1012, 13.1001, &LocateOptions::default()).unwrap();
        assert_eq!((out.in_building, out.address_of_building), (Some(false), false));
        assert!(out.address.is_some(), "the nearest all the same");
    }

    #[test]
    fn queries_beside_addresses() {
        let w = with_geo(Vec::new());
        let first = |q: &str| w.search(q, 5).unwrap().into_iter().next().unwrap_or_else(|| panic!("{q}"));
        let hit = first("52.1001, 13.1001");
        assert_eq!((hit.quality, hit.lat, hit.lon), (Quality::Point, 52.1001, 13.1001));
        assert!(hit.label.ends_with("12345 Musterstadt, Landkreis Musterland, Brandenburg"), "{}", hit.label);
        assert_eq!(w.search("52.1001, 13.1001", 5).unwrap()[1].label, "Bismarckstraße 1, 12345 Musterstadt");
        let hit = first("A9 km 104,5");
        assert_eq!((hit.quality, hit.sources[0].as_str()), (Quality::Kilometre, "interpolated"));
        assert_eq!(hit.county.as_deref(), Some("Landkreis Musterland"));
        assert_eq!(first("BAB 9 km 104").sources, ["osm"]);
        assert!(w.search("A9 km 700", 5).unwrap().is_empty(), "no such kilometre: nothing rather than an address");
        let hit = first("Nebenweg / Bismarckstr., Musterstadt");
        assert_eq!((hit.quality, hit.lon), (Quality::Crossing, 13.105));
        assert!(
            w.search("Nebenweg / Bismarckstraße, Berlin", 5).unwrap().iter().all(|h| h.quality != Quality::Crossing)
        );
        for (q, label, category) in [
            ("12346", "12346 Musterstadt", "area=postcode"),
            ("Landkreis Musterland", "Landkreis Musterland, Brandenburg", "area=county"),
            ("Musterland", "Landkreis Musterland, Brandenburg", "area=county"),
            ("Nationalpark Musterwald", "Nationalpark Musterwald, Brandenburg", "area=national_park"),
            ("Brandenburg", "Brandenburg", "area=state"),
        ] {
            let hit = first(q);
            assert_eq!(
                (hit.quality, hit.label.as_str(), hit.category.as_deref()),
                (Quality::Area, label, Some(category))
            );
            assert!(hit.bbox.is_some_and(|b| b[0] < hit.lon && hit.lon < b[2]), "{q}");
        }
        // A place of the index stays the first answer to its name.
        assert_eq!(first("Musterstadt").quality, Quality::Place);
    }

    #[test]
    fn objects_of_the_operators_own() {
        let dir = std::env::temp_dir().join(format!("birdokulo-own-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("schaechte.geojson");
        std::fs::write(
            &path,
            r#"{"type": "FeatureCollection", "attribution": "Netz GmbH", "features": [
                {"type": "Feature", "geometry": {"type": "Point", "coordinates": [13.2, 52.5]},
                 "properties": {"ref": "S-4711", "category": "manhole", "fibres": 144}},
                {"type": "Feature", "id": 7, "geometry": {"type": "Polygon",
                 "coordinates": [[[13.1, 52.1], [13.12, 52.1], [13.12, 52.12], [13.1, 52.12], [13.1, 52.1]]]},
                 "properties": {"name": "Werk Nord", "place": "Musterstadt"}}]}"#,
        )
        .unwrap();
        let w = with_geo(vec![path.clone()]);
        let hit = w.search("S-4711", 5).unwrap().remove(0);
        assert_eq!((hit.sources[0].as_str(), hit.category.as_deref()), (OWN, Some("manhole")));
        assert!(hit.properties.unwrap().contains("144"));
        assert_eq!(hit.attribution[0], "Netz GmbH");
        let options = LocateOptions { categories: vec!["object".into()], radius: 5000.0, ..LocateOptions::default() };
        let l = w.locate(52.11, 13.11, &options).unwrap();
        assert_eq!((l.objects.len(), l.objects[0].name.as_deref()), (1, Some("Werk Nord")));
        assert_eq!(l.objects[0].distance, Some(0.0), "an area's object lies at its middle");
        assert_eq!(w.data().objects, [("schaechte.geojson".to_owned(), 2)]);
        std::fs::write(&path, r#"{"type": "FeatureCollection", "features": [{"properties": {}}]}"#).unwrap();
        assert!(w.reload().is_err(), "a broken file leaves the old data");
        assert_eq!(w.search("S-4711", 5).unwrap().len(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn build_and_index_write_their_metadata() {
        let dir = std::env::temp_dir().join(format!("birdokulo-meta-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let csv = dir.join("musterstadt.csv");
        std::fs::copy(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/musterstadt.csv"), &csv).unwrap();
        std::fs::write(
            meta_path(&csv),
            r#"{"format": "birdokulo-build-meta", "args": {"command": "build", "osm": ["x.osm.pbf"]}}"#,
        )
        .unwrap();
        let out = dir.join("m.birdokulo");
        index(&[&csv], &out, &["osm=2026-12-01".to_owned()]).unwrap();
        let meta: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join("m.birdokulo.meta.json")).unwrap()).unwrap();
        assert_eq!(meta["generator"]["name"], "birdokulo");
        assert_eq!(meta["generator"]["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(meta["layout"], birdokulo_core::frozen::LAYOUT);
        assert_eq!(meta["args"]["data"][0], "musterstadt.csv");
        assert_eq!(meta["args"]["date"][0], "osm=2026-12-01");
        assert_eq!(meta["dates"]["osm"], "2026-12-01");
        assert_eq!(meta["inputs"][0]["args"]["osm"][0], "x.osm.pbf");
        assert!(meta["built"].as_str().is_some_and(|b| b.len() == 20 && b.ends_with('Z')));
        assert!(!meta.to_string().contains(dir.to_str().unwrap()));
        std::fs::remove_dir_all(&dir).unwrap();
    }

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
    fn data_is_loaded_again_while_it_serves() {
        let fixture = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/musterstadt.csv");
        let dir = std::env::temp_dir().join(format!("birdokulo-reload-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let served = dir.join("served.birdokulo");
        index(&[fixture], &served, &["osm=2026-12-01".to_owned()]).unwrap();
        let workspace = Workspace::load(&[&served]).unwrap();
        let before = workspace.data();
        assert_eq!(before.dates["osm"], "2026-12-01");
        // A query that started before the swap keeps its data.
        let held = workspace.current();
        // New data under the same name: one address fewer, another date.
        let fewer = dir.join("fewer.csv");
        let text = std::fs::read_to_string(fixture).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        std::fs::write(&fewer, lines[..lines.len() - 1].join("\n") + "\n").unwrap();
        index(&[&fewer], &dir.join("new.birdokulo"), &["osm=2026-12-02".to_owned()]).unwrap();
        std::fs::rename(dir.join("new.birdokulo"), &served).unwrap();
        let after = workspace.reload().unwrap();
        assert_eq!(after.dates["osm"], "2026-12-02");
        assert_eq!(after.size.1 + 1, before.size.1);
        assert_eq!(workspace.data(), after, "what is served now");
        assert_eq!(workspace.coverage().states.iter().map(|s| s.addresses).sum::<usize>(), after.size.1);
        assert_eq!(held.index.size(), before.size, "the old data until the query is done");
        drop(held);
        // A file that cannot be read keeps the old data, and says why.
        std::fs::write(&served, b"BIRDO\0\0\x03 broken").unwrap();
        assert!(matches!(workspace.reload(), Err(AppError::Store(_))));
        assert_eq!(workspace.data(), after);
        assert!(!workspace.search("Musterstraße 7-9", 5).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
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
