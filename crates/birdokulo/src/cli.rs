// SPDX-License-Identifier: AGPL-3.0-or-later
//! The command line of birdokulo – `birdokulo` and its alias `birdo` run it: search, the terminal interface, the API with the web app, and the API's description.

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
}

impl Data {
    fn load(&self) -> anyhow::Result<Workspace> {
        let started = std::time::Instant::now();
        let workspace = Workspace::load(&self.files)?;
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
        #[command(flatten)]
        data: Data,
    },
    /// The terminal interface.
    Tui {
        #[command(flatten)]
        data: Data,
    },
    /// The API and the web app on this device.
    Serve {
        /// The port on 127.0.0.1.
        #[arg(long, default_value_t = 18095)]
        port: u16,
        #[command(flatten)]
        data: Data,
    },
    /// Prints the API's description in OpenAPI – what api/openapi.json holds.
    Openapi,
}

pub fn main() -> anyhow::Result<()> {
    match Cli::parse().command {
        Command::Index { data, out } => {
            let started = std::time::Instant::now();
            let (streets, addresses, bytes, loaded) = birdokulo_service::index(&data, &out)?;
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
            for (path, read, skipped) in built.files {
                eprintln!("birdokulo: {} – {read} addresses, {skipped} skipped", path.display());
            }
            eprintln!("birdokulo: wrote {} in {:.1?}", out.display(), started.elapsed());
        }
        Command::Search { query, limit, data } => {
            let workspace = data.load()?;
            let started = std::time::Instant::now();
            let hits = workspace.search(&query, limit)?;
            eprintln!("birdokulo: {} results in {:.1?}", hits.len(), started.elapsed());
            println!("{}", serde_json::to_string_pretty(&hits)?);
        }
        Command::Tui { data } => birdokulo_tui::run(&data.load()?)?,
        Command::Serve { port, data } => {
            let workspace = data.load()?;
            let ready = |address: std::net::SocketAddr| println!("birdokulo at http://{address} – Ctrl-C ends");
            tokio::runtime::Runtime::new()?.block_on(birdokulo_http::serve(workspace, port, ready))?;
        }
        Command::Openapi => println!("{}", birdokulo_http::openapi()),
    }
    Ok(())
}
