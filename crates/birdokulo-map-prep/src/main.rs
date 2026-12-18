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

use std::fs;
use std::path::PathBuf;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use birdokulo_map_format::{
    OPENSTREETMAP, OSM_WATER_POLYGONS, SOURCE_INFO, SOURCE_LOD2_BY, SOURCE_TERRAIN, Source, VERSION, world_to_lon_lat,
};
use clap::{Parser, Subcommand};
use rayon::prelude::*;

/// The store of points while a build runs, in its output directory ([`geom::PointStore`]).
const POINTS_FILE: &str = "points.tmp";

#[derive(Debug, Parser)]
#[command(version, about = "Prepares and serves tiles for the birdokulo map engine")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

// Parsed once from the command line: the size of the largest variant does not matter.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Subcommand)]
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
        #[arg(long, default_value_t = 14)]
        max_zoom: u8,
        /// Adds 3D buildings (OpenStreetMap outlines and parts, extruded) to the tiles of the highest zoom level.
        #[arg(long)]
        buildings: bool,
        /// Only the buildings inside this box (`west,south,east,north` in degrees; repeatable; implies
        /// `--buildings`).
        #[arg(long = "buildings-bbox", value_parser = parse_bbox)]
        buildings_bbox: Vec<[f64; 4]>,
        /// Strips of longitude the buildings are read in: more strips, less memory, one more pass over the nodes
        /// and ways each.
        #[arg(long, default_value_t = 8)]
        building_bands: usize,
        /// LoD2 models of a state: `<state>=<path>` (`by`, `nw` …; a CityGML 1.0 file or a directory searched for
        /// `.gml` and `.xml` files, unpacked); they replace the OpenStreetMap buildings they cover (repeatable).
        #[arg(long = "lod2", value_parser = parse_lod2)]
        lod2: Vec<(u32, PathBuf)>,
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
        #[arg(long, default_value_t = 10)]
        context_max_zoom: u8,
        /// A GeoJSON file (WGS 84) drawn as lines of a class of its own at high zoom levels: `<file>:<class>`
        /// with class `parcel` or `overlay` (also `power_line`, `power_minor_line`, `pipeline`); polygons as
        /// their outlines (repeatable). Tiles with them need an engine of 0.2.1 or later.
        #[arg(long, value_parser = overlay::parse_arg)]
        overlay: Vec<(PathBuf, u8)>,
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
        #[arg(long, default_value_t = 8)]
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
        #[arg(long = "lod2", value_parser = parse_lod2, required = true)]
        lod2: Vec<(u32, PathBuf)>,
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
        #[arg(long, value_parser = serve::parse_set, required_unless_present = "archive")]
        dir: Vec<(Option<u16>, PathBuf)>,
        /// An archive: `<path>` or `v<format>=<path>` (repeatable, one per format). The paths without a version
        /// serve the set given without one, else the one of the highest format.
        #[arg(long, value_parser = serve::parse_set)]
        archive: Vec<(Option<u16>, PathBuf)>,
        #[arg(long, default_value_t = 18098)]
        port: u16,
        /// Address to listen on.
        #[arg(long, default_value = "127.0.0.1")]
        host: String,
        /// `Cache-Control: max-age` of tiles and raster images, in seconds (`meta.json` and the archive are
        /// revalidated every time).
        #[arg(long, default_value_t = 3600)]
        max_age: u32,
        /// Also draws raster images on the server with the engine (needs a GPU, or a software adapter such as
        /// lavapipe): `/raster/{z}/{x}/{y}.png` (256 px, `@2x`), `/raster/512/{z}/{x}/{y}.png`, and
        /// `/static?lon=&lat=&zoom=&w=&h=&ratio=&theme=`.
        #[cfg(feature = "raster")]
        #[arg(long)]
        raster: bool,
        /// A theme of one's own for raster images (a style JSON as for the engine's `add_style`): `<file.json>`,
        /// served as `theme=<its id>`, or `<name>=<file.json>`, served as `theme=<name>` (repeatable; `extends` may
        /// name a built-in theme or a style given before). Checked at start; read once – restart to change one.
        #[cfg(feature = "raster")]
        #[arg(long = "style", value_name = "[NAME=]FILE", value_parser = raster::parse_style, requires = "raster")]
        styles: Vec<(Option<String>, PathBuf)>,
        /// Megabytes of raster images kept in memory.
        #[cfg(feature = "raster")]
        #[arg(long, default_value_t = 256)]
        raster_cache_mb: usize,
        /// Draws raster images on wgpu's fallback (software) adapter even where a GPU is there.
        #[cfg(feature = "raster")]
        #[arg(long)]
        raster_software: bool,
    },
}

fn main() -> Result<()> {
    match Cli::parse().command {
        Command::Build {
            input,
            out,
            max_zoom,
            buildings,
            buildings_bbox,
            building_bands,
            mut lod2,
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
                labels::set_language(lang).map_err(anyhow::Error::msg)?;
            }
            let buildings = (buildings || !buildings_bbox.is_empty()).then_some((buildings_bbox, building_bands));
            lod2.extend(lod2_by.into_iter().map(|p| (SOURCE_LOD2_BY, p)));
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
            build(input, out, max_zoom, buildings, &lod2, terrain.as_deref(), lang.as_deref(), &layers)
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
            for (source, path) in &lod2 {
                total += lod2::read_all(path, *source)?.len();
            }
            eprintln!("{total} LoD2 buildings in {:.1?}", t.elapsed());
            Ok(())
        }
        Command::Pack { dir, out } => pack::run(&dir, &out),
        Command::Serve {
            dir,
            archive,
            port,
            host,
            max_age,
            #[cfg(feature = "raster")]
            raster,
            #[cfg(feature = "raster")]
            raster_cache_mb,
            #[cfg(feature = "raster")]
            raster_software,
            #[cfg(feature = "raster")]
            styles,
        } => {
            #[allow(unused_mut)]
            let mut server = serve::Server::new(dir.into_iter().chain(archive).collect(), max_age)?;
            #[cfg(feature = "raster")]
            if raster {
                // The styles first: a wrong one stops the server before it looks for an adapter.
                let themes = raster::Themes::load(&styles)?;
                server.raster = Some(raster::Raster::start(raster_cache_mb << 20, raster_software, themes)?);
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
    let meta = format!(
        "{{\n  \"format\": \"birdokulo-map-tiles\",\n  \"version\": {VERSION},\n  \"tiles\": \"{{z}}/{{x}}/{{y}}.bmt\",\n  \
         \"layer\": \"{layer}\",\n  \"minzoom\": 0,\n  \"maxzoom\": {max_zoom},\n  \"bounds\": [{west:.5}, {south:.5}, {east:.5}, {north:.5}],\n  \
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
