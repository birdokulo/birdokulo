// SPDX-License-Identifier: AGPL-3.0-or-later
//! The command line of birdokulo – `birdokulo` and its alias `birdo` run it: search, reverse geocoding, the terminal
//! interface, the API with the web app, and the API's description.

use std::{ffi::OsString, fmt, io::Write, path::PathBuf, str::FromStr};

use kernoid_runtime::cli::Stop;
use kernoid_runtime::error::Result;
use kernoid_runtime::{commands, format_err};

use birdokulo_api::{BatchAsked, BatchItem, HitView, LocatedView};
use birdokulo_service::{Files, LocateOptions, Workspace};

commands! {
    /// Free, self-hosted geocoding – official address data and OpenStreetMap, in Rust.
    struct Cli {
        #[arg(command)]
        command: Command,
    }
}

commands! {
    /// Where the addresses come from.
    struct Data {
        /// Index files – one for all sources or one per source – and files in the intermediate format (docs/spec.md
        /// § 7.2), once per file; they are searched together.
        #[arg(long = "data", required)]
        files: Vec<PathBuf>,
        /// A geo file (`birdokulo geo`, docs/spec.md § 7.4): what any point lies in – postcode, municipality, county, state,
        /// protected areas –, streets, crossings and motorway kilometres.
        #[arg(long)]
        geo: Option<PathBuf>,
        /// Objects of your own as GeoJSON – manholes, cabinets, sites –, found by name and near a point beside the others
        /// (docs/spec.md § 7.5); once per file.
        #[arg(long)]
        objects: Vec<PathBuf>,
        /// How index files are held: `disk` keeps all but the houses in memory and reads those from the file when a
        /// search needs them (the operating system caches them); `full` reads each file into memory whole
        /// (docs/operation.md, "Memory").
        #[arg(long, default = "disk", values = &["disk", "full"])]
        memory: MemoryArg,
    }
}

/// [`birdokulo_service::Memory`] on the command line.
#[derive(Debug, Clone, Copy)]
enum MemoryArg {
    Disk,
    Full,
}

impl FromStr for MemoryArg {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        match text {
            "disk" => Ok(MemoryArg::Disk),
            "full" => Ok(MemoryArg::Full),
            _ => Err("disk or full".to_owned()),
        }
    }
}

/// A coordinate in degrees. It may come with a space in front ([`marked`]).
struct Degrees(f64);

impl FromStr for Degrees {
    type Err = std::num::ParseFloatError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        text.strip_prefix(' ').unwrap_or(text).parse().map(Degrees)
    }
}

impl fmt::Debug for Degrees {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// A number of threads, 1 to 256.
struct Threads(u16);

impl FromStr for Threads {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        match text.parse() {
            Ok(threads @ 1..=256) => Ok(Threads(threads)),
            _ => Err("a number from 1 to 256".to_owned()),
        }
    }
}

impl fmt::Debug for Threads {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl Data {
    fn load(&self) -> Result<Workspace> {
        let started = std::time::Instant::now();
        let memory = match self.memory {
            MemoryArg::Disk => birdokulo_service::Memory::Disk,
            MemoryArg::Full => birdokulo_service::Memory::Full,
        };
        let workspace = Workspace::load_files(
            Files { data: self.files.clone(), geo: self.geo.clone(), objects: self.objects.clone() },
            memory,
        )?;
        let (streets, addresses, skipped) = workspace.size();
        eprintln!(
            "birdokulo: {addresses} addresses in {streets} streets ({skipped} skipped) in {:.1?}",
            started.elapsed()
        );
        let info = workspace.data();
        if let Some((name, _, size)) = info.geo {
            eprintln!(
                "birdokulo: {name} – {} areas, {} crossings, {} kilometre markers{}",
                size.areas,
                size.crossings,
                size.markers,
                if size.buildings { ", with buildings" } else { "" }
            );
        }
        for (name, objects) in info.objects {
            eprintln!("birdokulo: {name} – {objects} objects of your own");
        }
        Ok(workspace)
    }
}

commands! {
    enum Command {
        /// Writes an index file from files in the intermediate format (docs/spec.md § 7.2); serve it with --data.
        Index {
            /// A file in the intermediate format; once per file.
            #[arg(long, required)]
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
        /// Writes a geo file from OpenStreetMap (docs/spec.md § 7.4): boundaries, postcode areas, protected areas, streets;
        /// serve it with --geo beside the index.
        Geo {
            /// An OpenStreetMap extract (.osm.pbf); once per file.
            #[arg(long, required)]
            osm: Vec<PathBuf>,
            /// Where to write the geo file.
            #[arg(long)]
            out: PathBuf,
            /// The outlines of buildings too, so that a point in a building gets that building's address – for Germany a
            /// much larger file and more memory while building (docs/build-data.md).
            #[arg(long)]
            buildings: bool,
            /// The date of the data, `YYYY-MM-DD`, shown at /api/v1/data.
            #[arg(long)]
            date: Option<String>,
        },
        /// Searches an address and prints the results as JSON.
        Search {
            /// The address as typed, e.g. "Musterstraße 7-9 Berlin".
            query: String,
            /// How many results at most.
            #[arg(long, default = "5")]
            limit: usize,
            /// The last word may be unfinished, as in a search box (docs/spec.md § 5.5).
            #[arg(long)]
            complete: bool,
            #[arg(flatten)]
            data: Data,
        },
        /// Reverse geocoding: the addresses nearest to a point, as JSON, each with its distance in metres.
        Reverse {
            /// Latitude, WGS 84.
            lat: Degrees,
            /// Longitude, WGS 84.
            lon: Degrees,
            /// How many addresses at most.
            #[arg(long, default = "5")]
            limit: usize,
            /// Only addresses at most this many metres away (default 1000, at most 10000).
            #[arg(long)]
            radius: Option<f64>,
            #[arg(flatten)]
            data: Data,
        },
        /// What lies at and around a point, as JSON: postcode, municipality, county, state, the nearest address, street and
        /// objects (docs/spec.md § 5.8).
        Locate {
            /// Latitude, WGS 84.
            lat: Degrees,
            /// Longitude, WGS 84.
            lon: Degrees,
            /// What to answer, separated by commas: areas, address, road, objects (default: all).
            #[arg(long, default = "")]
            include: String,
            /// How many objects at most.
            #[arg(long)]
            limit: Option<usize>,
            /// Only objects at most this many metres away (default 1000, at most 10000).
            #[arg(long)]
            radius: Option<f64>,
            /// Only objects of this category: a key (tourism) or key and value (natural=peak); once per category.
            #[arg(long)]
            category: Vec<String>,
            #[arg(flatten)]
            data: Data,
        },
        /// Answers many questions: reads them from standard input, one per line – an address, or a coordinate as `lat, lon` –
        /// and prints one JSON object per line, in the same order.
        Batch {
            /// Results per address.
            #[arg(long, default = "1")]
            limit: usize,
            /// What to say of a point, as for locate.
            #[arg(long, default = "areas,address")]
            include: String,
            #[arg(flatten)]
            data: Data,
        },
        /// The terminal interface; with `--map`, a map beside the results (docs/tui.md).
        Tui {
            #[arg(flatten)]
            data: Data,
            /// Tiles for a map beside the results: an archive (.bmap) or a tile directory (z/x/y.bmt, meta.json).
            #[arg(long)]
            map: Option<PathBuf>,
            /// The map's theme: cigno, korvo or amtlich (t switches).
            #[arg(long, default = "cigno")]
            theme: String,
            /// Colours: true, 256, 16 or none (default: guessed from NO_COLOR, COLORTERM and TERM).
            #[arg(long)]
            color: Option<String>,
            /// Block characters for the map: auto (the finest the terminal draws itself, found at start), quadrants
            /// (every font), sextants (Unicode 13) or octants (Unicode 16; the finest). g switches.
            #[arg(long, default = "auto")]
            glyphs: String,
            /// How the map is drawn: blocks (colour fields), text (patterns and box-drawing lines) or pixels (an image, where
            /// the terminal shows images). v switches.
            #[arg(long, default = "blocks")]
            look: String,
            /// How images reach the terminal for --look pixels: auto (asked at start), kitty, iterm2 or sixel. In tmux
            /// kitty goes through tmux by Unicode placeholders, and sixel through tmux where tmux does not draw it itself
            /// (both need allow-passthrough on).
            #[arg(long, default = "auto")]
            pixels: String,
            /// How much higher a terminal cell is than wide (default: from the terminal's cell size, else 2).
            #[arg(long)]
            cell_aspect: Option<f64>,
        },
        /// The API and the web app. It listens on this device only unless told otherwise; to serve others, put a
        /// reverse proxy with TLS in front (docs/operation.md).
        Serve {
            /// The port on 127.0.0.1.
            #[arg(long, default = "18095", conflicts = "listen")]
            port: u16,
            /// Address and port to listen on instead, e.g. 127.0.0.1:8080 or [::1]:8080; 0.0.0.0:8080 listens on every
            /// network – only inside a container or behind a firewall, with a reverse proxy in front.
            #[arg(long)]
            listen: Option<std::net::SocketAddr>,
            /// Serve the API alone, without the web app.
            #[arg(long)]
            no_web: bool,
            /// Threads that answer queries (docs/operation.md). Default: the processors, at most 4.
            #[arg(long)]
            threads: Option<Threads>,
            #[arg(flatten)]
            data: Data,
        },
        /// Prints the API's description in OpenAPI – what api/openapi.json holds.
        Openapi,
        /// Prints the licences of what others made and is in the program.
        Licenses,
    }
}

/// The arguments with a space before each coordinate that begins with a minus: `reverse -33.9 151.2` means a place in the
/// southern hemisphere, not an option.
fn marked(arguments: impl IntoIterator<Item = OsString>) -> Vec<OsString> {
    let mut arguments: Vec<OsString> = arguments.into_iter().collect();
    if !arguments.first().is_some_and(|command| command == "reverse" || command == "locate") {
        return arguments;
    }
    let mut value = false; // of the option before
    for argument in arguments.iter_mut().skip(1) {
        let text = argument.to_string_lossy();
        if text == "--" {
            break;
        }
        let number = text.strip_prefix('-').is_some_and(|n| n.starts_with(|c: char| c.is_ascii_digit()))
            && text.parse::<f64>().is_ok();
        let marked = (number && !value).then(|| format!(" {text}").into());
        value = text.starts_with("--") && !text.contains('=');
        if let Some(marked) = marked {
            *argument = marked;
        }
    }
    arguments
}

fn read(arguments: impl IntoIterator<Item = OsString>) -> Result<Cli, Stop> {
    kernoid_runtime::cli::read("birdokulo", env!("CARGO_PKG_VERSION"), marked(arguments), |name| std::env::var_os(name))
}

/// The threads that answer queries by default: the processors, at most [`THREADS`] – more answer no faster at the
/// minimum size (2 vCPU), and each holds what its query needs at the moment (docs/spec.md § 9).
fn default_threads() -> usize {
    std::thread::available_parallelism().map_or(2, usize::from).min(THREADS)
}

/// The most threads by default.
const THREADS: usize = 4;

pub fn main() -> Result<()> {
    let cli = read(std::env::args_os().skip(1)).unwrap_or_else(|stop| {
        stop.print();
        std::process::exit(stop.code.into())
    });
    match cli.command {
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
        Command::Geo { osm, out, buildings, date } => {
            let started = std::time::Instant::now();
            let (size, bytes, counts) = birdokulo_service::geo(&osm, &out, buildings, date.as_deref())?;
            for (path, c) in osm.iter().zip(counts) {
                eprintln!(
                    "birdokulo: {} – {} areas ({} not closed in the extract, left out), {} roads, {} kilometre markers \
                     ({} kilometres estimated between and beyond them), {} buildings",
                    path.display(),
                    c.areas,
                    c.open,
                    c.roads,
                    c.markers,
                    c.estimated,
                    c.buildings
                );
            }
            eprintln!(
                "birdokulo: wrote {} – {} areas, {} street names, {:.1} MB, in {:.1?}",
                out.display(),
                size.areas,
                size.streets,
                bytes as f64 / 1e6,
                started.elapsed()
            );
        }
        Command::Search { query, limit, complete, data } => {
            let workspace = data.load()?;
            let started = std::time::Instant::now();
            let options = birdokulo_service::Options { complete, ..birdokulo_service::Options::limit(limit) };
            let hits = workspace.find(birdokulo_service::Query::Text(&query), options)?;
            eprintln!("birdokulo: {} results in {:.1?}", hits.len(), started.elapsed());
            println!("{}", serde_json::to_string_pretty(&hits.into_iter().map(HitView::from).collect::<Vec<_>>())?);
        }
        Command::Reverse { lat, lon, limit, radius, data } => {
            let workspace = data.load()?;
            let started = std::time::Instant::now();
            let hits = workspace.reverse(lat.0, lon.0, limit, radius)?;
            eprintln!("birdokulo: {} results in {:.1?}", hits.len(), started.elapsed());
            println!("{}", serde_json::to_string_pretty(&hits.into_iter().map(HitView::from).collect::<Vec<_>>())?);
        }
        Command::Locate { lat, lon, include, limit, radius, category, data } => {
            let mut options = LocateOptions::include(&include)?;
            if options.objects > 0 {
                options.objects = limit.unwrap_or(options.objects);
            }
            options.radius = radius.unwrap_or(options.radius);
            options.categories = category;
            let workspace = data.load()?;
            let started = std::time::Instant::now();
            let located = workspace.locate(lat.0, lon.0, &options)?;
            eprintln!("birdokulo: located in {:.1?}", started.elapsed());
            println!("{}", serde_json::to_string_pretty(&LocatedView::from(located))?);
        }
        Command::Batch { limit, include, data } => {
            let workspace = data.load()?;
            let started = std::time::Instant::now();
            let mut lines = std::io::stdin().lines();
            let mut out = std::io::BufWriter::new(std::io::stdout().lock());
            let mut count = 0;
            loop {
                let items = lines
                    .by_ref()
                    .take(1000)
                    .map(|line| {
                        line.map(|line| match birdokulo_service::coordinate(&line) {
                            Some((lat, lon)) => BatchItem { q: None, lat: Some(lat), lon: Some(lon) },
                            None => BatchItem { q: Some(line), ..BatchItem::default() },
                        })
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                if items.is_empty() {
                    break;
                }
                count += items.len();
                let asked = BatchAsked { items, limit: Some(limit), include: Some(include.clone()) };
                for answer in birdokulo_api::answer_batch(&workspace, &asked)?.results {
                    writeln!(out, "{}", serde_json::to_string(&answer)?)?;
                }
            }
            out.flush()?;
            eprintln!("birdokulo: {count} answered in {:.1?}", started.elapsed());
        }
        Command::Tui { data, map, theme, color, glyphs, look, pixels, cell_aspect } => {
            use birdokulo_tui::map::{ColourMode, Glyphs, Look, MapView, TileSource};
            let look = Look::parse(&look).ok_or_else(|| format_err!("--look {look}: blocks, text or pixels"))?;
            let protocol = match pixels.as_str() {
                "auto" => None,
                p => Some(
                    birdokulo_tui::map::image::Protocol::parse(p)
                        .ok_or_else(|| format_err!("--pixels {p}: auto, kitty, iterm2 or sixel"))?,
                ),
            };
            let glyphs_auto = glyphs == "auto";
            let glyphs = if glyphs_auto {
                Glyphs::Quadrants
            } else {
                Glyphs::parse(&glyphs)
                    .ok_or_else(|| format_err!("--glyphs {glyphs}: one of auto, quadrants, sextants, octants"))?
            };
            let map = match map {
                Some(path) => {
                    let colour = match color.as_deref() {
                        Some(c) => ColourMode::parse(c)
                            .ok_or_else(|| format_err!("--color {c}: one of true, 256, 16, none"))?,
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
            let threads = threads.map_or_else(default_threads, |threads| threads.0.into());
            let ready = |address: std::net::SocketAddr| println!("birdokulo at http://{address} – Ctrl-C ends");
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(threads)
                .enable_all()
                .build()?
                .block_on(birdokulo_api::serve(workspace, address, !no_web, ready))?;
        }
        Command::Openapi => println!("{}", birdokulo_api::openapi()),
        Command::Licenses => kernoid_runtime::cli::print_text(&licenses()),
    }
    Ok(())
}

/// The licences of what others made and is in the program (`scripts/licenses.py`); the web app brings its own.
const LICENSES: &str = include_str!("../licenses.txt");

fn licenses() -> String {
    // Without a build of web/ there is nothing of it in the program either.
    let web = birdokulo_api::WEB_APP.get("licenses.txt").and_then(|file| std::str::from_utf8(file.data()).ok());
    web.map_or(LICENSES.to_owned(), |web| format!("{LICENSES}{}\n{web}", "-".repeat(80)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_brings_the_licences_of_what_is_in_it() {
        let all = licenses();
        let has = |name: &str| all.lines().any(|line| line == name);
        assert!(has("Rust's standard library") && has("musl") && has("tokio") && has("Noto Sans"));
        assert_eq!(has("svelte"), birdokulo_api::WEB_APP.get("index.html").is_some());
    }

    /// Every command, option and default is there and read as it was written down; the cases are what birdokulo 0.4.1,
    /// built with clap, read.
    #[test]
    fn reads_its_arguments() {
        let outline = kernoid_runtime::cli::differences::<Cli>("birdokulo", include_str!("testdata/outline.txt"), "");
        assert!(outline.is_empty(), "{}", outline.join("\n"));
        for line in include_str!("testdata/cases.txt").lines().filter(|line| !line.starts_with('#')) {
            let (arguments, expected) = line.split_once('\t').unwrap();
            let arguments = arguments.split(' ').filter(|a| !a.is_empty()).map(|a| if a == "''" { "" } else { a });
            let read = match read(arguments.map(OsString::from)) {
                Ok(cli) => format!("{cli:?}"),
                Err(stop) => format!("exit {}", stop.code),
            };
            assert_eq!(read, expected, "{line}");
        }
    }
}
