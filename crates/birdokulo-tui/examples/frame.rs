// SPDX-License-Identifier: AGPL-3.0-or-later
//! One frame of the terminal map written to standard output with true-colour escape codes, and how long it took
//! (standard error) – to look at the map without the interface and to measure it (`docs/tui.md`).
//!
//!   cargo run --release -p birdokulo-tui --example frame -- <tiles> <lat> <lon> <zoom> [cols rows [theme [glyphs|text|pixels|sixel]]]

use std::io::Write;

use birdokulo_map::Theme;
use birdokulo_map_format::lon_lat_to_world;
use birdokulo_tui::map::TileSource;
use birdokulo_tui::map::cells::{self, Glyphs, Look, Options, View};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [path, lat, lon, zoom, rest @ ..] = &args[..] else {
        return Err("usage: frame <tiles> <lat> <lon> <zoom> [cols rows [theme [glyphs|text|pixels|sixel]]]".into());
    };
    let (lat, lon, zoom): (f64, f64, f64) = (lat.parse()?, lon.parse()?, zoom.parse()?);
    let cols: u16 = rest.first().map_or(Ok(120), |s| s.parse())?;
    let rows: u16 = rest.get(1).map_or(Ok(40), |s| s.parse())?;
    let theme = Theme::builtin(rest.get(2).map_or("cigno", String::as_str)).ok_or("unknown theme")?;
    // The fourth: quadrants, sextants, octants, text (the text look), pixels (a PNG with cells of 10 × 20 pixels
    // instead of escape codes; names left out) or sixel (the same as a Sixel image, for a terminal that shows them).
    let style = rest.get(3).map_or("quadrants", String::as_str);
    let sixel = style == "sixel";
    let look = if sixel { Look::Pixels } else { Look::parse(style).unwrap_or(Look::Blocks) };
    let glyphs = if look == Look::Blocks { Glyphs::parse(style).ok_or("unknown glyphs")? } else { Glyphs::Quadrants };
    let source = TileSource::open(std::path::Path::new(path))?;
    let mut cache = birdokulo_map::TileCache::default();
    let (x, y) = lon_lat_to_world(lon, lat);
    let view = View { x, y, zoom, cols, rows, aspect: 2.0 };
    let z = (zoom.floor() as u8).min(source.max_zoom());
    for (clock, pass) in [(1, "cold"), (2, "warm")] {
        let started = std::time::Instant::now();
        let tiles: Vec<_> =
            view.tiles(z).into_iter().filter_map(|id| source.tile(&mut cache, clock, id).map(|t| (id, t))).collect();
        let read = started.elapsed();
        let refs: Vec<_> = tiles.iter().map(|(id, t)| (*id, t.as_ref())).collect();
        if look == Look::Pixels {
            let (w, h, rgb) = cells::pixels(&refs, &theme, &view, (10, 20));
            let drawn = started.elapsed();
            let bytes = if sixel {
                birdokulo_tui::map::image::sixel(w as usize, h as usize, &rgb)
            } else {
                let rgba: Vec<u8> = rgb.iter().flat_map(|p| [p[0], p[1], p[2], 255]).collect();
                birdokulo_map::png::encode(w, h, &rgba)
            };
            let total = started.elapsed();
            eprintln!(
                "{pass}: {} tiles of z{z}, {w} × {h} pixels drawn in {:.1} ms, {} kB {}, {:.1} ms in all",
                tiles.len(),
                drawn.as_secs_f64() * 1e3,
                bytes.len() / 1000,
                if sixel { "Sixel" } else { "PNG" },
                total.as_secs_f64() * 1e3
            );
            if pass == "warm" {
                std::io::stdout().lock().write_all(&bytes)?;
            }
            continue;
        }
        let grid = cells::draw(
            &refs,
            &theme,
            &view,
            Options { names: true, glyphs, braille: false, look, few_colours: false, wide_ambiguous: false },
            &[],
        );
        let total = started.elapsed();
        eprintln!(
            "{pass}: {} tiles of z{z}, read and decoded {:.1} ms, frame {:.1} ms in all",
            tiles.len(),
            read.as_secs_f64() * 1e3,
            total.as_secs_f64() * 1e3
        );
        if pass == "warm" {
            let mut out = std::io::stdout().lock();
            for row in grid.chunks(usize::from(cols)) {
                for c in row {
                    write!(
                        out,
                        "\x1b[38;2;{};{};{}m\x1b[48;2;{};{};{}m{}",
                        c.fg[0], c.fg[1], c.fg[2], c.bg[0], c.bg[1], c.bg[2], c.ch
                    )?;
                }
                writeln!(out, "\x1b[0m")?;
            }
            writeln!(out, "{}", source.attribution())?;
        }
    }
    Ok(())
}
