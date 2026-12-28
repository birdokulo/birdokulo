// SPDX-License-Identifier: AGPL-3.0-or-later
//! `birdokulo-map-prep`: turns an OpenStreetMap extract into tiles of the birdokulo map engine, and serves them.

mod buildings;
mod geom;
mod labels;
mod lod2;
mod osm;
mod overlay;
mod pack;
#[cfg(feature = "raster")]
mod raster;
mod roofs;
mod sea;
mod serve;
mod terrain;
mod tiles;
mod water;
mod zip;

use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::path::PathBuf;
use std::str::FromStr;
use std::time::Instant;

use birdokulo_map_format::{
    OPENSTREETMAP, OSM_WATER_POLYGONS, SOURCE_INFO, SOURCE_LOD2_BY, SOURCE_TERRAIN, Source, VERSION, world_to_lon_lat,
};
use kernoid_runtime::cli::{Stop, Why};
use kernoid_runtime::error::{Context, Error, Result};
use kernoid_runtime::{bail, commands};
use rayon::prelude::*;

/// The licences of what others made and is in the program (`scripts/licenses.py`).
#[cfg(not(feature = "raster"))]
const LICENSES: &str = include_str!("../licenses.txt");
#[cfg(feature = "raster")]
const LICENSES: &str = include_str!("../licenses-raster.txt");

/// The store of points while a build runs, in its output directory ([`geom::PointStore`]).
const POINTS_FILE: &str = "points.tmp";

commands! {
    /// Prepares and serves tiles for the birdokulo map engine
    struct Cli {
        #[arg(command)]
        command: Command,
    }
}

commands! {
    enum Command {
        /// Reads an .osm.pbf file and writes tiles (`<out>/<z>/<x>/<y>.bmt`) and `<out>/meta.json`.
        Build {
            /// The OpenStreetMap extract.
            #[arg(long)]
            input: PathBuf,
            /// The directory to write; it must be empty or not exist, or hold an earlier build (`meta.json`).
            #[arg(long)]
            out: PathBuf,
            /// The highest zoom level with its own tiles; the client draws higher levels from these.
            #[arg(long, default = "14")]
            max_zoom: u8,
            /// Adds 3D buildings (OpenStreetMap outlines and parts, extruded) to the tiles of the highest zoom level.
            #[arg(long)]
            buildings: bool,
            /// Only the buildings inside this box (`west,south,east,north` in degrees; repeatable; implies
            /// `--buildings`).
            #[arg(long = "buildings-bbox")]
            buildings_bbox: Vec<Bbox>,
            /// Strips of longitude the buildings are read in: more strips, less memory, one more pass over the nodes
            /// and ways each.
            #[arg(long, default = "8")]
            building_bands: usize,
            /// LoD2 models of a state: `<state>=<path>` (`by`, `nw` …; a CityGML 1.0 file or a directory searched for
            /// `.gml` and `.xml` files, unpacked); they replace the OpenStreetMap buildings they cover (repeatable).
            #[arg(long = "lod2")]
            lod2: Vec<Lod2>,
            /// The same as `--lod2 by=<path>`.
            #[arg(long = "lod2-by")]
            lod2_by: Vec<PathBuf>,
            /// An elevation model (GeoTIFF in ETRS89 / UTM, such as the BKG DGM200): every tile gets a terrain grid,
            /// fills and lines are cut along it, buildings stand on it.
            #[arg(long)]
            terrain: Option<PathBuf>,
            /// The language of the labels (an OSM language code such as `de` or `en`): `name:<lang>` where a feature
            /// has it, else `name`. Without it, `name` (the local name).
            #[arg(long)]
            lang: Option<String>,
            /// Leaves out the sea as an area (assembled from the coastline; without it only the coastline is drawn).
            #[arg(long)]
            no_sea: bool,
            /// Draws the sea even when the ends where the extract cuts the coast do not pair up along its box (a
            /// country's extract cut along its polygon, as Geofabrik's are): the sea is then a guess and mostly wrong.
            /// Without it such a sea is left out, with a warning.
            #[arg(long)]
            sea_guess: bool,
            /// The sea from ready-made water polygons instead of the extract's coastline: the directory
            /// `water-polygons-split-4326.zip` from osmdata.openstreetmap.de unpacks into (or its `water_polygons.shp`),
            /// clipped to the extract's box. A country's extract cut along its border works then (the coastline alone
            /// does not close).
            #[arg(long)]
            water: Option<PathBuf>,
            /// Adds power lines (`power=line` from z12, `power=minor_line` z14) and pipelines (`man_made=pipeline`,
            /// z13) as line classes of their own. Tiles with them need an engine of 0.2.1 or later.
            #[arg(long)]
            utilities: bool,
            /// Another extract drawn around the main one at low zoom levels only (repeatable): land and sea, water,
            /// forest, major roads, railways, borders, cities, towns and villages – what the main extract has (by OSM
            /// id) left out.
            #[arg(long)]
            context: Vec<PathBuf>,
            /// The highest zoom level with features from `--context` extracts.
            #[arg(long, default = "10")]
            context_max_zoom: u8,
            /// A GeoJSON file (WGS 84) drawn as lines of a class of its own at high zoom levels: `<file>:<class>`
            /// with class `parcel` or `overlay` (also `power_line`, `power_minor_line`, `pipeline`); polygons as
            /// their outlines (repeatable). Tiles with them need an engine of 0.2.1 or later.
            #[arg(long)]
            overlay: Vec<Overlay>,
            /// Builds the 3D add-on of a base map (0.2.2) instead of a tile set of its own: only the terrain grids
            /// (`--terrain`, every tile in the base's bounds) and the buildings (`--buildings`, `--lod2`) standing on
            /// them, no roads, areas or labels. The engine lays it over the base (`Map::add_addon`): its terrain
            /// replaces the base's flat ground, its buildings replace the base's in every tile it has. The value is the
            /// base's `meta.json` (or its directory), for bounds, zoom levels and the data date; build both from the
            /// same extract.
            #[arg(long)]
            addon_of: Option<PathBuf>,
            /// Strips of columns each zoom level is built in, one after the other (at most one a column): more strips,
            /// less memory (the pieces of one strip at a time), a little more time.
            #[arg(long, default = "8")]
            strips: u32,
        },
        /// Reads an elevation model (GeoTIFF in ETRS89 / UTM, such as the BKG DGM200) and prints its height at points.
        TerrainCheck {
            #[arg(long)]
            terrain: PathBuf,
            /// `lon,lat` (repeatable).
            #[arg(long = "at")]
            at: Vec<String>,
        },
        /// Reads LoD2 models (`--lod2 <state>=<path>`) and reports how many buildings each file holds, without building
        /// tiles.
        Lod2Check {
            #[arg(long = "lod2", required)]
            lod2: Vec<Lod2>,
        },
        /// Packs a tile directory into one archive file (`.bmap`: directories, `meta.json`, tiles; identical tiles
        /// once), for range requests from a static host.
        Pack {
            #[arg(long)]
            dir: PathBuf,
            #[arg(long)]
            out: PathBuf,
        },
        /// Serves tile directories or archives over HTTP (CORS open for any origin): `/meta.json`, `/z/x/y.bmt`,
        /// and for an archive the file itself as `/archive.bmap` (with range requests); every set also under
        /// `/v<format>/…`. An archive replaced on disk (renamed over) is opened again.
        Serve {
            /// A tile directory: `<path>` or `v<format>=<path>` (repeatable, one per format).
            #[arg(long)]
            dir: Vec<Set>,
            /// An archive: `<path>` or `v<format>=<path>` (repeatable, one per format). The paths without a version
            /// serve the set given without one, else the one of the highest format.
            #[arg(long)]
            archive: Vec<Set>,
            #[arg(long, default = "18098")]
            port: u16,
            /// Address to listen on.
            #[arg(long, default = "127.0.0.1")]
            host: String,
            /// `Cache-Control: max-age` of tiles and raster images, in seconds (`meta.json` and the archive are
            /// revalidated every time).
            #[arg(long, default = "3600")]
            max_age: u32,
            #[arg(flatten)]
            raster: RasterArgs,
        },
        /// Prints the licences of what others made and is in the program.
        Licenses,
    }
}

#[cfg(feature = "raster")]
commands! {
    /// Raster images drawn on the server.
    struct RasterArgs {
        /// Also draws raster images on the server with the engine (needs a GPU, or a software adapter such as
        /// lavapipe): `/raster/{z}/{x}/{y}.png` (256 px, `@2x`), `/raster/512/{z}/{x}/{y}.png`, and
        /// `/static?lon=&lat=&zoom=&w=&h=&ratio=&theme=`.
        #[arg(long)]
        raster: bool,
        /// A theme of one's own for raster images (a style JSON as for the engine's `add_style`): `<file.json>`,
        /// served as `theme=<its id>`, or `<name>=<file.json>`, served as `theme=<name>` (repeatable; `extends` may
        /// name a built-in theme or a style given before). Checked at start; read once – restart to change one.
        #[arg(long = "style", requires = "raster")]
        styles: Vec<Style>,
        /// Megabytes of raster images kept in memory.
        #[arg(long, default = "256")]
        raster_cache_mb: usize,
        /// Draws raster images on wgpu's fallback (software) adapter even where a GPU is there.
        #[arg(long)]
        raster_software: bool,
    }
}

#[cfg(not(feature = "raster"))]
commands! {
    /// Built without raster images.
    struct RasterArgs {}
}

/// What an option's value is read into, by the function given.
macro_rules! value {
    ($(#[$about:meta])* $name:ident($value:ty) = $read:path) => {
        $(#[$about])*
        struct $name($value);

        impl FromStr for $name {
            type Err = String;

            fn from_str(text: &str) -> Result<Self, String> {
                $read(text).map($name)
            }
        }

        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.fmt(f)
            }
        }
    };
}

value!(
    /// West, south, east, north in degrees.
    Bbox([f64; 4]) = parse_bbox
);
value!(
    /// A state and where its models are.
    Lod2((u32, PathBuf)) = parse_lod2
);
value!(
    /// A GeoJSON file and the class of its lines.
    Overlay((PathBuf, u8)) = overlay::parse_arg
);
value!(
    /// Tiles, of a format if it is said.
    Set((Option<u16>, PathBuf)) = serve::parse_set
);
#[cfg(feature = "raster")]
value!(
    /// A style, under a name of its own if it has one.
    Style((Option<String>, PathBuf)) = raster::parse_style
);

fn read(arguments: impl IntoIterator<Item = OsString>) -> Result<Cli, Stop> {
    let (name, version) = ("birdokulo-map-prep", env!("CARGO_PKG_VERSION"));
    let cli: Cli = kernoid_runtime::cli::read(name, version, arguments, |name| std::env::var_os(name))?;
    if let Command::Serve { dir, archive, .. } = &cli.command
        && dir.is_empty()
        && archive.is_empty()
    {
        let text = format!(
            "error: tiles are required: '--dir <DIR>' or '--archive <ARCHIVE>'\n\nFor more information, try '{name} serve --help'.\n"
        );
        return Err(Stop { why: Why::Wrong, text, code: 2 });
    }
    Ok(cli)
}

fn main() -> Result<()> {
    let cli = read(std::env::args_os().skip(1)).unwrap_or_else(|stop| {
        stop.print();
        std::process::exit(stop.code.into())
    });
    match cli.command {
        Command::Build {
            input,
            out,
            max_zoom,
            buildings,
            buildings_bbox,
            building_bands,
            lod2,
            lod2_by,
            terrain,
            lang,
            no_sea,
            sea_guess,
            water,
            utilities,
            context,
            context_max_zoom,
            overlay,
            addon_of,
            strips,
        } => {
            if let Some(lang) = &lang {
                labels::set_language(lang).map_err(Error::msg)?;
            }
            let buildings_bbox: Vec<[f64; 4]> = buildings_bbox.into_iter().map(|b| b.0).collect();
            let overlay: Vec<(PathBuf, u8)> = overlay.into_iter().map(|o| o.0).collect();
            let mut lod2: Vec<(u32, PathBuf)> = lod2.into_iter().map(|l| l.0).collect();
            let buildings = (buildings || !buildings_bbox.is_empty()).then_some((buildings_bbox, building_bands));
            lod2.extend(lod2_by.into_iter().map(|p| (SOURCE_LOD2_BY, p)));
            let args = BuildArgs {
                input: &input,
                max_zoom,
                buildings: buildings.as_ref(),
                lod2: &lod2,
                terrain: terrain.as_deref(),
                lang: lang.as_deref(),
                sea: !no_sea,
                sea_guess,
                water: water.as_deref(),
                utilities,
                context: &context,
                context_max_zoom,
                overlay: &overlay,
                addon_of: addon_of.as_deref(),
                strips,
            }
            .to_json();
            let layers = Layers {
                sea: !no_sea,
                sea_guess,
                water,
                utilities,
                context,
                context_max_zoom,
                overlay,
                addon_of,
                strips,
            };
            build(input, out, max_zoom, buildings, &lod2, terrain.as_deref(), lang.as_deref(), &layers, &args)
        }
        Command::TerrainCheck { terrain, at } => {
            let t = Instant::now();
            let model = terrain::Terrain::read(&terrain)?;
            eprintln!("read {} in {:.1?}", terrain.display(), t.elapsed());
            for p in at {
                let (lon, lat) = p.split_once(',').context("lon,lat")?;
                let (lon, lat): (f64, f64) = (lon.trim().parse()?, lat.trim().parse()?);
                println!("{lon},{lat}: {:?}", model.at(lon, lat));
            }
            Ok(())
        }
        Command::Lod2Check { lod2 } => {
            let t = Instant::now();
            let mut total = 0;
            for Lod2((source, path)) in &lod2 {
                total += lod2::read_all(path, *source)?.len();
            }
            eprintln!("{total} LoD2 buildings in {:.1?}", t.elapsed());
            Ok(())
        }
        Command::Pack { dir, out } => pack::run(&dir, &out),
        Command::Licenses => {
            kernoid_runtime::cli::print_text(LICENSES);
            Ok(())
        }
        Command::Serve {
            dir,
            archive,
            port,
            host,
            max_age,
            #[cfg_attr(not(feature = "raster"), allow(unused_variables))]
            raster,
        } => {
            let sets = dir.into_iter().chain(archive).map(|set| set.0).collect();
            #[allow(unused_mut)]
            let mut server = serve::Server::new(sets, max_age)?;
            #[cfg(feature = "raster")]
            if raster.raster {
                // The styles first: a wrong one stops the server before it looks for an adapter.
                let styles: Vec<_> = raster.styles.into_iter().map(|style| style.0).collect();
                let themes = raster::Themes::load(&styles)?;
                let cache = raster.raster_cache_mb << 20;
                server.raster = Some(raster::Raster::start(cache, raster.raster_software, themes)?);
            }
            serve::run(server, &host, port)
        }
    }
}

/// A source as a JSON object: `{"id", "licence", "url", "text"}` (the texts are this crate's own: no escaping
/// beyond quotes and backslashes needed).
fn source_json(s: &Source) -> String {
    let q = |v: &str| v.replace('\\', "\\\\").replace('"', "\\\"");
    format!(
        "{{\"id\": \"{}\", \"licence\": \"{}\", \"url\": \"{}\", \"text\": \"{}\"}}",
        q(s.id),
        q(s.licence),
        q(s.url),
        q(s.text)
    )
}

/// The effective options of a build, for `meta.json`'s `"args"`: what was given and the defaults that applied,
/// paths as their last component only (no local directories), so that a tile set says how it was built and the
/// same command can be run again elsewhere.
struct BuildArgs<'a> {
    input: &'a std::path::Path,
    max_zoom: u8,
    buildings: Option<&'a (Vec<[f64; 4]>, usize)>,
    lod2: &'a [(u32, PathBuf)],
    terrain: Option<&'a std::path::Path>,
    lang: Option<&'a str>,
    sea: bool,
    sea_guess: bool,
    water: Option<&'a std::path::Path>,
    utilities: bool,
    context: &'a [PathBuf],
    context_max_zoom: u8,
    overlay: &'a [(PathBuf, u8)],
    addon_of: Option<&'a std::path::Path>,
    strips: u32,
}

impl BuildArgs<'_> {
    fn to_json(&self) -> serde_json::Value {
        use serde_json::json;
        let lod2: Vec<_> = self
            .lod2
            .iter()
            .map(|(bit, path)| {
                let state = SOURCE_INFO.iter().find(|s| s.bit == *bit).map_or("", |s| s.id.trim_start_matches("lod2-"));
                json!({"state": state, "path": file_name(path)})
            })
            .collect();
        let overlay: Vec<_> = self
            .overlay
            .iter()
            .map(|(path, class)| {
                let class = birdokulo_map_format::ADDED_LINE_CLASSES.iter().find(|c| c.0 == *class).map_or("", |c| c.1);
                json!({"path": file_name(path), "class": class})
            })
            .collect();
        json!({
            "input": file_name(self.input),
            "max_zoom": self.max_zoom,
            "buildings": self.buildings.is_some(),
            "buildings_bbox": self.buildings.map_or(&[][..], |(boxes, _)| boxes.as_slice()),
            "building_bands": self.buildings.map(|(_, bands)| *bands),
            "lod2": lod2,
            "terrain": self.terrain.map(file_name),
            "lang": self.lang,
            "sea": self.sea,
            "sea_guess": self.sea_guess,
            "water": self.water.map(file_name),
            "utilities": self.utilities,
            "context": self.context.iter().map(|p| file_name(p)).collect::<Vec<_>>(),
            "context_max_zoom": self.context_max_zoom,
            "overlay": overlay,
            "addon_of": self.addon_of.map(file_name),
            "strips": self.strips,
        })
    }
}

/// A path's last component – a base's `meta.json` as its directory's name – without the directories above it.
fn file_name(path: &std::path::Path) -> String {
    let name = |p: &std::path::Path| p.file_name().map(|n| n.to_string_lossy().into_owned());
    match name(path) {
        Some(n) if n == "meta.json" => path.parent().and_then(name).unwrap_or(n),
        Some(n) => n,
        None => path.to_string_lossy().into_owned(),
    }
}

fn parse_bbox(s: &str) -> Result<[f64; 4], String> {
    let v: Vec<f64> =
        s.split(',').map(|t| t.trim().parse::<f64>().map_err(|e| e.to_string())).collect::<Result<_, _>>()?;
    match v[..] {
        [w, s, e, n] if w < e && s < n && (-180.0..=180.0).contains(&w) && (-90.0..=90.0).contains(&s) => {
            Ok([w, s, e, n])
        }
        _ => Err("expected west,south,east,north in degrees".into()),
    }
}

fn parse_lod2(s: &str) -> Result<(u32, PathBuf), String> {
    let (state, path) = s.split_once('=').ok_or("expected <state>=<path>, e.g. by=lod2/by/files")?;
    let bit = birdokulo_map_format::lod2_source(state).ok_or_else(|| format!("unknown state {state}"))?;
    Ok((bit, PathBuf::from(path)))
}

/// Layers beyond the OSM extract itself: the sea, utilities, context extracts, overlays.
#[derive(Debug)]
struct Layers {
    sea: bool,
    sea_guess: bool,
    water: Option<PathBuf>,
    utilities: bool,
    context: Vec<PathBuf>,
    context_max_zoom: u8,
    overlay: Vec<(PathBuf, u8)>,
    /// The base's `meta.json` when building a 3D add-on.
    addon_of: Option<PathBuf>,
    /// Strips of columns of each level (`--strips`).
    strips: u32,
}

/// What a 3D add-on takes from its base's `meta.json`.
struct Base {
    bounds: [f64; 4],
    max_zoom: u8,
    data_date: Option<String>,
}

fn read_base(path: &std::path::Path) -> Result<Base> {
    let path = if path.is_dir() { path.join("meta.json") } else { path.to_path_buf() };
    let text = fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
    let meta: serde_json::Value = serde_json::from_str(&text).with_context(|| format!("{}", path.display()))?;
    if meta.get("layer").and_then(|l| l.as_str()) == Some("3d") {
        bail!("{} is a 3D add-on itself, not a base", path.display());
    }
    let bounds: Vec<f64> = meta
        .get("bounds")
        .and_then(|b| b.as_array())
        .map(|b| b.iter().filter_map(|v| v.as_f64()).collect())
        .unwrap_or_default();
    let [w, s, e, n] = bounds[..] else { bail!("{}: no bounds", path.display()) };
    let max_zoom = meta.get("maxzoom").and_then(|z| z.as_u64()).filter(|z| *z <= 16).context("no maxzoom")? as u8;
    let data_date = meta.get("data_date").and_then(|d| d.as_str()).map(str::to_owned);
    Ok(Base { bounds: [w, s, e, n], max_zoom, data_date })
}

#[allow(clippy::too_many_arguments)]
fn build(
    input: PathBuf,
    out: PathBuf,
    max_zoom: u8,
    buildings: Option<(Vec<[f64; 4]>, usize)>,
    lod2: &[(u32, PathBuf)],
    terrain: Option<&std::path::Path>,
    lang: Option<&str>,
    layers: &Layers,
    args: &serde_json::Value,
) -> Result<()> {
    if max_zoom > 16 {
        bail!("--max-zoom above 16 is not supported");
    }
    if layers.context_max_zoom > max_zoom {
        bail!("--context-max-zoom above --max-zoom");
    }
    let base = layers.addon_of.as_deref().map(read_base).transpose()?;
    if let Some(base) = &base {
        if base.max_zoom != max_zoom {
            bail!("the base's maxzoom is {}, this build's {max_zoom} (--max-zoom)", base.max_zoom);
        }
        if terrain.is_none() && buildings.is_none() {
            bail!("a 3D add-on needs --terrain or --buildings");
        }
        if !layers.overlay.is_empty() || !layers.context.is_empty() || layers.water.is_some() || layers.utilities {
            bail!("--overlay, --context, --water and --utilities belong to the base, not to a 3D add-on");
        }
    }
    // Read the overlays first: a broken file fails here, not after the main stage (their points in memory until the
    // store of points is opened).
    let overlay_points = geom::PointStore::memory();
    let mut overlay_lines = Vec::new();
    for (path, class) in &layers.overlay {
        let t = Instant::now();
        let lines =
            overlay::read(path, *class, &overlay_points).with_context(|| format!("overlay {}", path.display()))?;
        eprintln!("overlay {}: {} lines in {:.1?}", path.display(), lines.len(), t.elapsed());
        overlay_lines.extend(lines);
    }
    let water = match &layers.water {
        Some(path) if layers.sea => Some(water::find(path)?),
        Some(_) => bail!("--water and --no-sea exclude each other"),
        None => None,
    };
    if buildings.is_none() && !lod2.is_empty() {
        bail!("--lod2 needs --buildings (or --buildings-bbox)");
    }
    if out.exists() {
        // The store of points of a build that did not finish.
        if out.join(POINTS_FILE).exists() {
            fs::remove_file(out.join(POINTS_FILE))?;
        }
        let earlier = out.join("meta.json").exists();
        let empty = fs::read_dir(&out)?.next().is_none();
        if !earlier && !empty {
            bail!("{} is neither empty nor an earlier build", out.display());
        }
        if earlier {
            // An earlier build of this tool: replace it.
            for entry in fs::read_dir(&out)? {
                let path = entry?.path();
                if path.is_dir() && path.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.parse::<u8>().is_ok()) {
                    fs::remove_dir_all(&path)?;
                }
            }
            fs::remove_file(out.join("meta.json"))?;
        }
    }
    fs::create_dir_all(&out)?;
    let store = geom::PointStore::file(&out.join(POINTS_FILE))
        .with_context(|| format!("creating {}", out.join(POINTS_FILE).display()))?;
    let started = Instant::now();
    // The LoD2 documents first: a broken one fails here, not after the main stage.
    let t_index = Instant::now();
    let mut units = Vec::new();
    for (source, path) in lod2 {
        let found = lod2::index(path, *source)?;
        eprintln!("{}: {} LoD2 documents", path.display(), found.len());
        units.extend(found);
    }
    if !lod2.is_empty() {
        eprintln!("LoD2 index: {} documents in {:.1?}", units.len(), t_index.elapsed());
    }
    let data_date = osm::data_date(&input).with_context(|| format!("reading {}", input.display()))?;
    if let Some(base) = &base
        && base.data_date != data_date
    {
        eprintln!(
            "warning: the extract's date ({}) is not the base's ({}): build base and add-on from the same extract, or \
             buildings may be missing or doubled where they meet",
            data_date.as_deref().unwrap_or("none"),
            base.data_date.as_deref().unwrap_or("none")
        );
    }
    let options = osm::Options { utilities: layers.utilities, keep_ids: !layers.context.is_empty(), context: None };
    // A 3D add-on reads no roads, areas or labels: the buildings stage reads the extract on its own.
    let mut data = if base.is_some() {
        osm::Data::default()
    } else {
        osm::read(&input, &options, &store).with_context(|| format!("reading {}", input.display()))?
    };
    if let Some(ids) = data.ids.take() {
        for path in &layers.context {
            let t = Instant::now();
            let options = osm::Options { context: Some((layers.context_max_zoom, &ids)), ..osm::Options::default() };
            let mut more = osm::read(path, &options, &store).with_context(|| format!("reading {}", path.display()))?;
            eprintln!(
                "context {}: {} lines, {} areas, {} places in {:.1?}",
                path.display(),
                more.lines.len(),
                more.areas.len(),
                more.places.len(),
                t.elapsed()
            );
            data.lines.append(&mut more.lines);
            data.areas.append(&mut more.areas);
            data.places.append(&mut more.places);
            data.coast.append(&mut more.coast);
        }
    }
    for mut line in overlay_lines {
        line.points = store.put_packed(&overlay_points.packed(&line.points)?)?;
        data.lines.push(line);
    }
    drop(overlay_points);
    if base.is_none() {
        let points = |p: &geom::Points| p.len();
        let lines: usize = data.lines.iter().map(|l| points(&l.points)).sum();
        let areas: usize = data.areas.iter().flat_map(|a| &a.rings).map(points).sum();
        let labels: usize = data.labels.lines.iter().map(|l| points(&l.points)).sum();
        let rings: usize = data.areas.iter().map(|a| a.rings.len()).sum();
        eprintln!(
            "in memory: {} lines with {} points, {} areas with {} points, {} labels along {} points, {} house numbers \
             (about {:.0} MB; the points {:.0} MB in {POINTS_FILE})",
            data.lines.len(),
            lines,
            data.areas.len(),
            areas,
            data.labels.lines.len(),
            labels,
            data.labels.numbers.len(),
            (data.lines.len() * size_of::<osm::LineFeature>()
                + data.areas.len() * size_of::<osm::AreaFeature>()
                + rings * size_of::<geom::Points>()
                + data.labels.lines.len() * size_of::<labels::LineLabel>()
                + data.labels.numbers.len() * size_of::<labels::HouseNumber>()) as f64
                / 1e6,
            store.len() as f64 / 1e6
        );
    }
    let terrain = match terrain {
        Some(path) => {
            let t = Instant::now();
            let model = terrain::Terrain::read(path)?;
            eprintln!("terrain: read {} in {:.1?}", path.display(), t.elapsed());
            Some(model)
        }
        None => None,
    };
    // The sources as data (docs/map.md, "Attribution"): OpenStreetMap, then what else went in.
    let used = SOURCE_INFO
        .iter()
        .filter(|s| lod2.iter().any(|(b, _)| *b == s.bit) || (s.bit == SOURCE_TERRAIN && terrain.is_some()));
    let water_source = water.as_ref().map(|_| &OSM_WATER_POLYGONS);
    let sources: Vec<String> =
        std::iter::once(&OPENSTREETMAP).chain(water_source).chain(used).map(source_json).collect();
    let sources = sources.join(",\n    ");
    let data_date = data_date.map_or("null".to_owned(), |d| format!("\"{d}\""));
    let lang = lang.map_or("null".to_owned(), |l| format!("\"{l}\""));
    let read_seconds = started.elapsed().as_secs_f64();

    // Bounds from all line points (good enough for the client's initial view; country borders alone cover only
    // part of an extract of a state).
    let (mut x0, mut y0, mut x1, mut y1) = data
        .lines
        .par_iter()
        .map(|l| -> std::io::Result<[f64; 4]> {
            Ok(store.unpack(&l.points)?.iter().fold([1.0, 1.0, 0.0, 0.0], |[x0, y0, x1, y1], p| {
                [x0.min(p[0]), y0.min(p[1]), x1.max(p[0]), y1.max(p[1])]
            }))
        })
        .try_reduce(
            || [1.0, 1.0, 0.0, 0.0],
            |a, b| Ok([a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]),
        )
        .map(|[x0, y0, x1, y1]| (x0, y0, x1, y1))?;
    if let Some(Base { bounds: [w, s, e, n], .. }) = &base {
        (x0, y0) = birdokulo_map_format::lon_lat_to_world(*w, *n);
        (x1, y1) = birdokulo_map_format::lon_lat_to_world(*e, *s);
    }
    let (west, north) = world_to_lon_lat(x0, y0);
    let (east, south) = world_to_lon_lat(x1, y1);

    // The sea from water polygons, clipped to the bounds (docs/map.md, "Sea").
    if let Some(shp) = &water {
        let t = Instant::now();
        data.coast.clear();
        let (polygons, stats) = water::read(shp, geom::Rect { x0, y0, x1, y1 })?;
        eprintln!(
            "sea: {} water polygons ({} points) from {} of {} records of {} in {:.1?}",
            stats.polygons,
            stats.points,
            stats.inside,
            stats.records,
            shp.display(),
            t.elapsed()
        );
        for rings in polygons {
            let rings = rings.iter().map(|r| store.put(r)).collect::<std::io::Result<_>>()?;
            data.areas.push(osm::AreaFeature {
                min_zoom: 0,
                keep_small: true,
                ..osm::AreaFeature::new(birdokulo_map_format::Class::Water, rings)
            });
        }
    }
    // The sea, from the coastlines of all extracts (each way once), inside the bounds.
    if layers.sea && water.is_none() && !data.coast.is_empty() {
        let t = Instant::now();
        let mut coast = std::mem::take(&mut data.coast);
        coast.sort_by_key(|(id, _)| *id);
        coast.dedup_by_key(|(id, _)| *id);
        let ways = coast.len();
        let (rings, chains) = sea::join_directed(coast.into_iter().map(|(_, p)| p).collect());
        // Where the extract cuts the coast: the open ends, for checking (a few dozen in a country's extract).
        for c in chains.iter().take(64) {
            let (a, b) = (world_to_lon_lat(c[0][0], c[0][1]), world_to_lon_lat(c[c.len() - 1][0], c[c.len() - 1][1]));
            eprintln!("  coast cut: {:.4},{:.4} → {:.4},{:.4} ({} points)", a.0, a.1, b.0, b.1, c.len());
        }
        let mut stats = sea::Stats { ways, ..sea::Stats::default() };
        let polygons = sea::assemble(rings, chains, geom::Rect { x0, y0, x1, y1 }, &mut stats);
        eprintln!(
            "sea: {} coastline ways, {} islands, {} enclosed waters, {} open chains ({} gaps bridged; ends not \
             alternating along the box: {}; cut inside the box: {}), {} islands outside any sea, {} polygons in {:.1?}",
            stats.ways,
            stats.islands,
            stats.enclosed_water,
            stats.open_chains,
            stats.gaps_bridged,
            stats.inconsistent,
            stats.inner_cuts,
            stats.holes_outside,
            stats.polygons,
            t.elapsed()
        );
        let polygons = if stats.sound() || layers.sea_guess {
            polygons
        } else {
            eprintln!(
                "warning: the sea is left out: the ends where the extract cuts the coast (above) do not pair up along \
                 its box, so where the sea lies beyond them is not known. Give water polygons with --water, cut the extract \
                 along a box (osmium extract -b), add the neighbouring extracts with --context, or draw a guess with \
                 --sea-guess."
            );
            Vec::new()
        };
        for rings in polygons {
            let rings = rings.iter().map(|r| store.put(r)).collect::<std::io::Result<_>>()?;
            data.areas.push(osm::AreaFeature {
                min_zoom: 0,
                ..osm::AreaFeature::new(birdokulo_map_format::Class::Water, rings)
            });
        }
    }

    let mut zooms = Vec::new();
    for z in 0..=max_zoom {
        let bounds = geom::Rect { x0, y0, x1, y1 };
        // Every level in as many strips (as it has columns): the levels below the highest simplify less than they
        // shrink, so halving the strips level by level made z11 and z12 the peak of the whole build.
        let strips = layers.strips.max(1);
        let stats = tiles::build_zoom(&data, &store, z, max_zoom, &out, terrain.as_ref(), bounds, strips)?;
        eprintln!(
            "z{:>2}: {:>7} tiles, {:>9.1} MB in {:>6.1} s",
            z,
            stats.tiles,
            stats.bytes as f64 / 1e6,
            stats.seconds
        );
        zooms.push(stats);
    }
    drop(data);
    drop(store);

    // Buildings, with the memory of the other layers given back.
    let mut building_stats = buildings::Stats::default();
    if let Some((boxes, bands)) = buildings {
        let t = Instant::now();
        building_stats = buildings::build(&input, &out, max_zoom, &boxes, bands, &units)?;
        let s = &building_stats;
        eprintln!(
            "buildings: {} from ways, {} from multipolygons ({} relations), {} parts, {} outlines covered by parts, \
             {} shaped, {} past their strip, {} LoD2 replacing {} OSM ({} left out for OSM parts), {} drawn, {} over budget, {} incomplete; \
             {} tiles ({} new), +{:.1} MB in {:.1?}",
            s.ways,
            s.from_relations,
            s.relations,
            s.parts,
            s.covered_outlines,
            s.shaped,
            s.recovered,
            s.lod2,
            s.replaced_by_lod2,
            s.lod2_yielded,
            s.drawn,
            s.over_budget,
            s.incomplete,
            s.tiles,
            s.new_tiles,
            s.bytes_added as f64 / 1e6,
            t.elapsed()
        );
        if let Some(z) = zooms.iter_mut().find(|z| z.z == max_zoom) {
            z.tiles += s.new_tiles;
            z.bytes = (z.bytes as i64 + s.bytes_added) as u64;
        }
    }
    let building_count = building_stats.drawn;
    let total_tiles: usize = zooms.iter().map(|z| z.tiles).sum();
    let total_bytes: u64 = zooms.iter().map(|z| z.bytes).sum();
    let seconds = started.elapsed().as_secs_f64();
    let per_zoom: Vec<String> = zooms
        .iter()
        .map(|z| {
            format!("{{\"z\": {}, \"tiles\": {}, \"bytes\": {}, \"seconds\": {:.1}}}", z.z, z.tiles, z.bytes, z.seconds)
        })
        .collect();
    // Which part of a split map this is (0.2.2): `base` (2D, no terrain, no LoD2), `3d` (an add-on), or `full`.
    let layer = if base.is_some() {
        "3d"
    } else if terrain.is_none() && lod2.is_empty() {
        "base"
    } else {
        "full"
    };
    let name = input.file_name().and_then(|n| n.to_str()).unwrap_or("input").replace(['"', '\\'], "");
    // The program and its effective options (0.3.1): how this set was built, machine-readable. They come after the
    // top-level "version" (the tile format), which `pack` and `serve` find as the first "version" in the text.
    let generator = format!("{{\"name\": \"birdokulo-map-prep\", \"version\": \"{}\"}}", env!("CARGO_PKG_VERSION"));
    let built = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or("null".to_owned(), |d| format!("\"{}\"", osm::iso_date(d.as_secs() as i64)));
    let args = serde_json::to_string(args)?;
    let meta = format!(
        "{{\n  \"format\": \"birdokulo-map-tiles\",\n  \"version\": {VERSION},\n  \"tiles\": \"{{z}}/{{x}}/{{y}}.bmt\",\n  \
         \"layer\": \"{layer}\",\n  \"generator\": {generator},\n  \"built\": {built},\n  \"args\": {args},\n  \"minzoom\": 0,\n  \"maxzoom\": {max_zoom},\n  \"bounds\": [{west:.5}, {south:.5}, {east:.5}, {north:.5}],\n  \
         \"attribution\": \"© OpenStreetMap contributors, ODbL 1.0\",\n  \"source\": \"{name}\",\n  \
         \"data_date\": {data_date},\n  \"lang\": {lang},\n  \"buildings\": {building_count},\n  \"sources\": [\n    {sources}\n  ],\n  \"tile_count\": {total_tiles},\n  \"bytes\": {total_bytes},\n  \"read_seconds\": {read_seconds:.1},\n  \
         \"total_seconds\": {seconds:.1},\n  \"zooms\": [\n    {}\n  ]\n}}\n",
        per_zoom.join(",\n    ")
    );
    fs::write(out.join("meta.json"), meta)?;
    eprintln!(
        "done: {total_tiles} tiles, {:.1} MB, reading {read_seconds:.0} s, total {seconds:.0} s",
        total_bytes as f64 / 1e6
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every command, option and default is there and read as it was written down; the cases are what
    /// birdokulo-map-prep 0.4.1, built with clap, read – the options of `raster` were not yet held together.
    #[test]
    fn reads_its_arguments() {
        #[cfg(feature = "raster")]
        let (outline, cases) = (include_str!("testdata/outline-raster.txt"), include_str!("testdata/cases-raster.txt"));
        #[cfg(not(feature = "raster"))]
        let (outline, cases) = (include_str!("testdata/outline.txt"), include_str!("testdata/cases.txt"));
        let outline = kernoid_runtime::cli::differences::<Cli>("birdokulo-map-prep", outline, "");
        assert!(outline.is_empty(), "{}", outline.join("\n"));
        for line in cases.lines().filter(|line| !line.starts_with('#')) {
            let (arguments, expected) = line.split_once('\t').unwrap();
            let read = match read(arguments.split(' ').filter(|a| !a.is_empty()).map(OsString::from)) {
                Ok(cli) => format!("{cli:?}"),
                Err(stop) => format!("exit {}", stop.code),
            };
            assert_eq!(read, expected, "{line}");
        }
    }

    #[test]
    fn it_brings_the_licences_of_what_is_in_it() {
        let has = |name: &str| LICENSES.lines().any(|line| line == name);
        assert!(has("Rust's standard library") && has("rayon"));
        assert_eq!((has("wgpu"), has("Noto Sans")), (cfg!(feature = "raster"), cfg!(feature = "raster")));
    }

    #[test]
    fn build_args_carry_no_directories() {
        let lod2 = vec![(birdokulo_map_format::lod2_source("be").unwrap(), PathBuf::from("/data/lod2/be"))];
        let buildings = (vec![[13.3, 52.48, 13.45, 52.55]], 16);
        let context = vec![PathBuf::from("../osm/poland-band.osm.pbf")];
        let args = BuildArgs {
            input: std::path::Path::new("/srv/osm/germany-latest.osm.pbf"),
            max_zoom: 14,
            buildings: Some(&buildings),
            lod2: &lod2,
            terrain: Some(std::path::Path::new("dem/dgm200/dgm200_utm32s.tif")),
            lang: Some("de"),
            sea: true,
            sea_guess: false,
            water: Some(std::path::Path::new("/data/water/water-polygons-split-4326/")),
            utilities: false,
            context: &context,
            context_max_zoom: 10,
            overlay: &[],
            addon_of: Some(std::path::Path::new("/tiles/de-base/meta.json")),
            strips: 8,
        }
        .to_json();
        let text = args.to_string();
        assert!(!text.contains('/'), "{text}");
        assert_eq!(args["input"], "germany-latest.osm.pbf");
        assert_eq!(args["lod2"][0]["state"], "be");
        assert_eq!(args["lod2"][0]["path"], "be");
        assert_eq!(args["water"], "water-polygons-split-4326");
        assert_eq!(args["addon_of"], "de-base");
        assert_eq!(args["building_bands"], 16);
        assert_eq!(args["lang"], "de");
        assert_eq!(args["context"][0], "poland-band.osm.pbf");
    }
}
