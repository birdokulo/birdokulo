// SPDX-License-Identifier: AGPL-3.0-or-later
//! The command line of birdokulo – `birdokulo` and its alias `birdo` run it: search, reverse geocoding, the terminal
//! interface, the API with the web app, and the API's description.

use std::path::PathBuf;

use clap::{Args, Parser, Subcommand};

use birdokulo_service::Workspace;

/// Free, self-hosted geocoding – official address data and OpenStreetMap, in Rust.
#[derive(Debug, Parser)]
#[command(name = "birdokulo", version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

/// Where the addresses come from.
#[derive(Debug, Args)]
struct Data {
    /// Index files – one for all sources or one per source – and files in the intermediate format (docs/spec.md
    /// § 7.2), once per file; they are searched together.
    #[arg(long = "data", required = true)]
    files: Vec<PathBuf>,
    /// How index files are held: `disk` keeps all but the houses in memory and reads those from the file when a
    /// search needs them (the operating system caches them); `full` reads each file into memory whole
    /// (docs/operation.md, "Memory").
    #[arg(long, value_enum, default_value_t = MemoryArg::Disk)]
    memory: MemoryArg,
}

/// [`birdokulo_service::Memory`] on the command line.
#[derive(Debug, Clone, Copy, clap::ValueEnum)]
enum MemoryArg {
    Disk,
    Full,
}

impl Data {
    fn load(&self) -> anyhow::Result<Workspace> {
        let started = std::time::Instant::now();
        let memory = match self.memory {
            MemoryArg::Disk => birdokulo_service::Memory::Disk,
            MemoryArg::Full => birdokulo_service::Memory::Full,
        };
        let workspace = Workspace::load_with(&self.files, memory)?;
        let (streets, addresses, skipped) = workspace.size();
        eprintln!(
            "birdokulo: {addresses} addresses in {streets} streets ({skipped} skipped) in {:.1?}",
            started.elapsed()
        );
        Ok(workspace)
    }
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Writes an index file from files in the intermediate format (docs/spec.md § 7.2); serve it with --data.
    Index {
        /// A file in the intermediate format; once per file.
        #[arg(long, required = true)]
        data: Vec<PathBuf>,
        /// Where to write the index file.
        #[arg(long)]
        out: PathBuf,
        /// The date of a source's data, written into the index file and shown at /api/v1/data: `source=YYYY-MM-DD`
        /// (e.g. `osm=2026-12-01`); once per source.
        #[arg(long = "date")]
        dates: Vec<String>,
    },
    /// Writes the intermediate format from the sources (docs/spec.md § 7.2).
    Build {
        /// Official house coordinates: HK-DE text (e.g. Berlin's adressen-be.txt), a Shapefile (.shp, Bremen) or GML
        /// (.gml, Hamburg); once per file.
        #[arg(long)]
        hk: Vec<PathBuf>,
        /// An OpenStreetMap extract (.osm.pbf); once per file.
        #[arg(long)]
        osm: Vec<PathBuf>,
        /// Where to write the intermediate format.
        #[arg(long)]
        out: PathBuf,
    },
    /// Searches an address and prints the results as JSON.
    Search {
        /// The address as typed, e.g. "Musterstraße 7-9 Berlin".
        query: String,
        /// How many results at most.
        #[arg(long, default_value_t = 5)]
        limit: usize,
        /// The last word may be unfinished, as in a search box (docs/spec.md § 5.5).
        #[arg(long)]
        complete: bool,
        #[command(flatten)]
        data: Data,
    },
    /// Reverse geocoding: the addresses nearest to a point, as JSON, each with its distance in metres.
    Reverse {
        /// Latitude, WGS 84.
        #[arg(allow_negative_numbers = true)]
        lat: f64,
        /// Longitude, WGS 84.
        #[arg(allow_negative_numbers = true)]
        lon: f64,
        /// How many addresses at most.
        #[arg(long, default_value_t = 5)]
        limit: usize,
        /// Only addresses at most this many metres away (default 1000, at most 10000).
        #[arg(long)]
        radius: Option<f64>,
        #[command(flatten)]
        data: Data,
    },
    /// The terminal interface; with `--map`, a map beside the results (docs/tui.md).
    Tui {
        #[command(flatten)]
        data: Data,
        /// Tiles for a map beside the results: an archive (.bmap) or a tile directory (z/x/y.bmt, meta.json).
        #[arg(long)]
        map: Option<PathBuf>,
        /// The map's theme: cigno, korvo or amtlich (t switches).
        #[arg(long, default_value = "cigno")]
        theme: String,
        /// Colours: true, 256, 16 or none (default: guessed from NO_COLOR, COLORTERM and TERM).
        #[arg(long)]
        color: Option<String>,
        /// Block characters for the map: auto (the finest the terminal draws itself, found at start), quadrants
        /// (every font), sextants (Unicode 13) or octants (Unicode 16; the finest). g switches.
        #[arg(long, default_value = "auto")]
        glyphs: String,
        /// How the map is drawn: blocks (colour fields), text (patterns and box-drawing lines) or pixels (an image, where
        /// the terminal shows images). v switches.
        #[arg(long, default_value = "blocks")]
        look: String,
        /// How images reach the terminal for --look pixels: auto (asked at start), kitty, iterm2 or sixel. In tmux
        /// kitty goes through tmux by Unicode placeholders, and sixel through tmux where tmux does not draw it itself
        /// (both need allow-passthrough on).
        #[arg(long, default_value = "auto")]
        pixels: String,
        /// How much higher a terminal cell is than wide (default: from the terminal's cell size, else 2).
        #[arg(long)]
        cell_aspect: Option<f64>,
    },
    /// The API and the web app. It listens on this device only unless told otherwise; to serve others, put a
    /// reverse proxy with TLS in front (docs/operation.md).
    Serve {
        /// The port on 127.0.0.1.
        #[arg(long, default_value_t = 18095, conflicts_with = "listen")]
        port: u16,
        /// Address and port to listen on instead, e.g. 127.0.0.1:8080 or [::1]:8080; 0.0.0.0:8080 listens on every
        /// network – only inside a container or behind a firewall, with a reverse proxy in front.
        #[arg(long)]
        listen: Option<std::net::SocketAddr>,
        /// Serve the API alone, without the web app.
        #[arg(long)]
        no_web: bool,
        /// Threads that answer queries (docs/operation.md). Default: the processors, at most 4.
        #[arg(long, value_parser = clap::value_parser!(u16).range(1..=256))]
        threads: Option<u16>,
        #[command(flatten)]
        data: Data,
    },
    /// Prints the API's description in OpenAPI – what api/openapi.json holds.
    Openapi,
}

/// The threads that answer queries by default: the processors, at most [`THREADS`] – more answer no faster at the
/// minimum size (2 vCPU), and each holds what its query needs at the moment (docs/spec.md § 9).
fn default_threads() -> usize {
    std::thread::available_parallelism().map_or(2, usize::from).min(THREADS)
}

/// The most threads by default.
const THREADS: usize = 4;

pub fn main() -> anyhow::Result<()> {
    match Cli::parse().command {
        Command::Index { data, out, dates } => {
            let started = std::time::Instant::now();
            let (streets, addresses, bytes, loaded) = birdokulo_service::index(&data, &out, &dates)?;
            eprintln!(
                "birdokulo: wrote {} – {addresses} addresses in {streets} streets ({} skipped), {:.1} MB, in {:.1?}",
                out.display(),
                loaded.skipped,
                bytes as f64 / 1e6,
                started.elapsed()
            );
            for (source, (count, examples)) in &loaded.skipped_by_source {
                eprintln!("birdokulo:   {source}: {count} skipped, e.g. {}", examples.join(", "));
            }
        }
        Command::Build { hk, osm, out } => {
            let started = std::time::Instant::now();
            let built = birdokulo_service::build(&hk, &osm, &out)?;
            for (path, read, skipped, named) in built.files {
                eprintln!("birdokulo: {} – {read} addresses, {named} named places, {skipped} skipped", path.display());
            }
            eprintln!("birdokulo: wrote {} in {:.1?}", out.display(), started.elapsed());
        }
        Command::Search { query, limit, complete, data } => {
            let workspace = data.load()?;
            let started = std::time::Instant::now();
            let options = birdokulo_service::Options { complete, ..birdokulo_service::Options::limit(limit) };
            let hits = workspace.find(birdokulo_service::Query::Text(&query), options)?;
            eprintln!("birdokulo: {} results in {:.1?}", hits.len(), started.elapsed());
            println!("{}", serde_json::to_string_pretty(&hits)?);
        }
        Command::Reverse { lat, lon, limit, radius, data } => {
            let workspace = data.load()?;
            let started = std::time::Instant::now();
            let hits = workspace.reverse(lat, lon, limit, radius)?;
            eprintln!("birdokulo: {} results in {:.1?}", hits.len(), started.elapsed());
            println!("{}", serde_json::to_string_pretty(&hits)?);
        }
        Command::Tui { data, map, theme, color, glyphs, look, pixels, cell_aspect } => {
            use birdokulo_tui::map::{ColourMode, Glyphs, Look, MapView, TileSource};
            let look = Look::parse(&look).ok_or_else(|| anyhow::anyhow!("--look {look}: blocks, text or pixels"))?;
            let protocol = match pixels.as_str() {
                "auto" => None,
                p => Some(
                    birdokulo_tui::map::image::Protocol::parse(p)
                        .ok_or_else(|| anyhow::anyhow!("--pixels {p}: auto, kitty, iterm2 or sixel"))?,
                ),
            };
            let glyphs_auto = glyphs == "auto";
            let glyphs = if glyphs_auto {
                Glyphs::Quadrants
            } else {
                Glyphs::parse(&glyphs)
                    .ok_or_else(|| anyhow::anyhow!("--glyphs {glyphs}: one of auto, quadrants, sextants, octants"))?
            };
            let map = match map {
                Some(path) => {
                    let colour = match color.as_deref() {
                        Some(c) => ColourMode::parse(c)
                            .ok_or_else(|| anyhow::anyhow!("--color {c}: one of true, 256, 16, none"))?,
                        None => ColourMode::guess(|name| std::env::var(name).ok()),
                    };
                    let mut view = MapView::new(TileSource::open(&path)?, &theme, colour, cell_aspect.unwrap_or(2.0));
                    view.aspect_auto = cell_aspect.is_none();
                    view.glyphs = glyphs;
                    view.glyphs_auto = glyphs_auto;
                    view.look = look;
                    view.protocol = protocol;
                    Some(view)
                }
                None => None,
            };
            birdokulo_tui::run(&data.load()?, map)?;
        }
        Command::Serve { port, listen, no_web, threads, data } => {
            let workspace = data.load()?;
            let address = listen.unwrap_or_else(|| std::net::SocketAddr::from(([127, 0, 0, 1], port)));
            let threads = threads.map_or_else(default_threads, usize::from);
            let ready = |address: std::net::SocketAddr| println!("birdokulo at http://{address} – Ctrl-C ends");
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(threads)
                .enable_all()
                .build()?
                .block_on(birdokulo_http::serve(workspace, address, !no_web, ready))?;
        }
        Command::Openapi => println!("{}", birdokulo_http::openapi()),
    }
    Ok(())
}
