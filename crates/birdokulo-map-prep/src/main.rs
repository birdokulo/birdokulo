// SPDX-License-Identifier: AGPL-3.0-or-later
//! `birdokulo-map-prep`: turns an OpenStreetMap extract into tiles of the birdokulo map engine, and serves them.

mod buildings;
mod geom;
mod labels;
mod lod2;
mod osm;
mod pack;
mod roofs;
mod serve;
mod terrain;
mod tiles;
mod zip;

use std::fs;
use std::path::PathBuf;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use birdokulo_map_format::{
    OPENSTREETMAP, SOURCE_INFO, SOURCE_LOD2_BY, SOURCE_TERRAIN, Source, VERSION, world_to_lon_lat,
};
use clap::{Parser, Subcommand};

#[derive(Debug, Parser)]
#[command(version, about = "Prepares and serves tiles for the birdokulo map engine")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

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
    /// Serves a tile directory or an archive over HTTP (CORS open for any origin): `/meta.json`, `/z/x/y.bmt`,
    /// and with `--archive` the file itself as `/archive.bmap` (with range requests).
    Serve {
        #[arg(long, required_unless_present = "archive", conflicts_with = "archive")]
        dir: Option<PathBuf>,
        #[arg(long)]
        archive: Option<PathBuf>,
        #[arg(long, default_value_t = 18098)]
        port: u16,
        /// Address to listen on.
        #[arg(long, default_value = "127.0.0.1")]
        host: String,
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
        } => {
            if let Some(lang) = &lang {
                labels::set_language(lang).map_err(anyhow::Error::msg)?;
            }
            let buildings = (buildings || !buildings_bbox.is_empty()).then_some((buildings_bbox, building_bands));
            lod2.extend(lod2_by.into_iter().map(|p| (SOURCE_LOD2_BY, p)));
            build(input, out, max_zoom, buildings, &lod2, terrain.as_deref(), lang.as_deref())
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
        Command::Serve { dir, archive, port, host } => {
            let source = match (dir, archive) {
                (_, Some(a)) => serve::Source::archive(&a)?,
                (Some(d), None) => serve::Source::dir(&d)?,
                (None, None) => anyhow::bail!("--dir or --archive"),
            };
            serve::run(source, &host, port)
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

fn build(
    input: PathBuf,
    out: PathBuf,
    max_zoom: u8,
    buildings: Option<(Vec<[f64; 4]>, usize)>,
    lod2: &[(u32, PathBuf)],
    terrain: Option<&std::path::Path>,
    lang: Option<&str>,
) -> Result<()> {
    if max_zoom > 16 {
        bail!("--max-zoom above 16 is not supported");
    }
    if buildings.is_none() && !lod2.is_empty() {
        bail!("--lod2 needs --buildings (or --buildings-bbox)");
    }
    if out.exists() {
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
    let data = osm::read(&input).with_context(|| format!("reading {}", input.display()))?;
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
    let sources: Vec<String> = std::iter::once(&OPENSTREETMAP).chain(used).map(source_json).collect();
    let sources = sources.join(",\n    ");
    let data_date = data_date.map_or("null".to_owned(), |d| format!("\"{d}\""));
    let lang = lang.map_or("null".to_owned(), |l| format!("\"{l}\""));
    let read_seconds = started.elapsed().as_secs_f64();

    // Bounds from all line points (good enough for the client's initial view; country borders alone cover only
    // part of an extract of a state).
    let (mut x0, mut y0, mut x1, mut y1) = (1.0f64, 1.0f64, 0.0f64, 0.0f64);
    for p in data.lines.iter().flat_map(|l| &l.points) {
        x0 = x0.min(p[0]);
        y0 = y0.min(p[1]);
        x1 = x1.max(p[0]);
        y1 = y1.max(p[1]);
    }
    let (west, north) = world_to_lon_lat(x0, y0);
    let (east, south) = world_to_lon_lat(x1, y1);

    let mut zooms = Vec::new();
    for z in 0..=max_zoom {
        let bounds = geom::Rect { x0, y0, x1, y1 };
        let stats = tiles::build_zoom(&data, z, max_zoom, &out, terrain.as_ref(), bounds)?;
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
    let name = input.file_name().and_then(|n| n.to_str()).unwrap_or("input").replace(['"', '\\'], "");
    let meta = format!(
        "{{\n  \"format\": \"birdokulo-map-tiles\",\n  \"version\": {VERSION},\n  \"tiles\": \"{{z}}/{{x}}/{{y}}.bmt\",\n  \
         \"minzoom\": 0,\n  \"maxzoom\": {max_zoom},\n  \"bounds\": [{west:.5}, {south:.5}, {east:.5}, {north:.5}],\n  \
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
