// SPDX-License-Identifier: MIT
//! Draws one view of a tile directory into a PNG, without a window:
//! `cargo run --release --example snapshot -- <tiles> <lon> <lat> <zoom> <width> <height> <ratio> <out.png> [marker]`
//! (environment: `BIRDOKULO_PITCH`, `BIRDOKULO_BEARING`, `BIRDOKULO_THEME`, `BIRDOKULO_TERRAIN` exaggeration)
//! (tiles read from disk here; the apps fetch them over HTTP). Prints frame times. `BIRDOKULO_PITCH` and
//! `BIRDOKULO_BEARING` (degrees) tilt and turn the view; `BIRDOKULO_THEME` picks a built-in theme (`cigno`,
//! `korvo`, `amtlich`) or names a style file (`*.json`). `BIRDOKULO_OCCLUSION=0` draws labels hidden behind
//! buildings and hills too. `BIRDOKULO_ADDON=<dir>` lays a 3D add-on (a tile directory whose `meta.json` says
//! `"layer": "3d"`) over the tiles (0.2.2).

use std::fs;
use std::path::PathBuf;

use birdokulo_map::offscreen::{FORMAT, Offscreen, device};
use birdokulo_map::{Map, Theme};

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 8 {
        return Err("usage: snapshot <tiles> <lon> <lat> <zoom> <width> <height> <ratio> <out.png> [marker]".into());
    }
    let dir = PathBuf::from(&args[0]);
    let num = |i: usize| args[i].parse::<f64>().map_err(|e| format!("{}: {e}", args[i]));
    let (lon, lat, zoom, width, height, ratio) = (num(1)?, num(2)?, num(3)?, num(4)? as u32, num(5)? as u32, num(6)?);
    let (device, queue, adapter) = device().map_err(|e| e.to_string())?;
    eprintln!("adapter: {adapter}");
    let mut map = Map::new(device, queue, FORMAT, width, height, ratio, 14);
    map.set_view(lon, lat, zoom);
    let env = |k: &str| std::env::var(k).ok().and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
    map.set_orientation(env("BIRDOKULO_PITCH"), env("BIRDOKULO_BEARING"));
    if let Some(e) = std::env::var("BIRDOKULO_TERRAIN").ok().and_then(|v| v.parse::<f64>().ok()) {
        map.set_terrain(e);
    }
    if let Ok(name) = std::env::var("BIRDOKULO_THEME") {
        let theme = if name.ends_with(".json") {
            let text = fs::read_to_string(&name).map_err(|e| format!("{name}: {e}"))?;
            Theme::from_json(&text).map_err(|e| format!("{name}: {e}"))?
        } else {
            Theme::builtin(&name).ok_or_else(|| format!("no built-in theme {name:?}"))?
        };
        eprintln!("theme: {}", theme.name());
        map.set_theme(theme);
    }
    if std::env::var("BIRDOKULO_OCCLUSION").as_deref() == Ok("0") {
        map.set_label_occlusion(false);
    }
    if args.get(8).is_some() {
        map.set_marker(Some((lon, lat)));
    }
    let addon = match std::env::var("BIRDOKULO_ADDON") {
        Ok(path) => {
            let path = PathBuf::from(path);
            let meta = fs::read_to_string(path.join("meta.json")).map_err(|e| format!("{}: {e}", path.display()))?;
            let id = map.add_addon(&meta)?;
            Some((id, path))
        }
        Err(_) => None,
    };
    let mut loaded = 0;
    let started = std::time::Instant::now();
    loop {
        let wanted = map.requests();
        let extra = map.addon_requests();
        if wanted.is_empty() && extra.is_empty() {
            break;
        }
        for id in wanted {
            match fs::read(dir.join(id.path())) {
                Ok(bytes) => {
                    map.tile_loaded(id, &bytes).map_err(|e| format!("{id}: {e}"))?;
                    loaded += 1;
                }
                Err(_) => map.tile_missing(id),
            }
        }
        for (a, id) in extra {
            match addon.as_ref().filter(|(x, _)| *x == a).and_then(|(_, dir)| fs::read(dir.join(id.path())).ok()) {
                Some(bytes) => map.addon_loaded(a, id, &bytes).map_err(|e| format!("add-on {id}: {e}"))?,
                None => map.addon_missing(a, id),
            }
        }
    }
    eprintln!("tiles read and uploaded in {:.0?}", started.elapsed());
    let mut target = Offscreen::new(map.device(), width, height);
    let mut times = Vec::new();
    for _ in 0..30 {
        target.render(&mut map).map_err(|e| e.to_string())?;
        times.push((target.frame_ms, map.stats().cpu_ms));
    }
    times.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (hidden, label_ms) = map.occlusion_stats();
    eprintln!("labels hidden by buildings or hills: {hidden}; label placement {label_ms:.2} ms");
    let stats = map.stats();
    eprintln!(
        "{loaded} tiles loaded; frame (draw + read back) median {:.2} ms, CPU part {:.2} ms, GPU {}; {} tiles, \
         {} draw calls, {} triangles, {} labels",
        times[times.len() / 2].0,
        times[times.len() / 2].1,
        stats.gpu_ms.map_or("n/a".to_string(), |g| format!("{g:.2} ms")),
        stats.tiles,
        stats.draw_calls,
        stats.triangles,
        stats.labels
    );
    let file = fs::File::create(&args[7]).map_err(|e| e.to_string())?;
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
    writer.write_image_data(&target.pixels).map_err(|e| e.to_string())?;
    eprintln!("attribution: {}", map.attribution());
    Ok(())
}
