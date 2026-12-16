// SPDX-License-Identifier: MIT
//! Host layers on real tiles, with synthetic data, into a PNG – and how long loading and drawing take:
//! `cargo run --release -p birdokulo-map --example layers -- <tiles> <lon> <lat> <zoom> <width> <height> <ratio> <out.png>`
//! (environment: `BIRDOKULO_PITCH`, `BIRDOKULO_BEARING`, `BIRDOKULO_POLYGONS` (25000), `BIRDOKULO_POINTS` (50000),
//! `BIRDOKULO_CLUSTER` (1: cluster the points), `BIRDOKULO_RASTER` (1: a raster layer of synthetic tiles),
//! `BIRDOKULO_ADDON=<dir>` (a 3D add-on with terrain and buildings, as in the snapshot example), `BIRDOKULO_DEPTH`
//! (0: the layers' `depth_test` off), `BIRDOKULO_FRAMES` (30: frames measured), `BIRDOKULO_LONG` (1: also long
//! straight lines and a large ring across the view, to see them draped on the terrain in 3D)).
//! The data is random around the centre: polygons (every fifth with a hole), lines, points with tokens and labels.

use std::fs;
use std::path::PathBuf;
use std::time::Instant;

use birdokulo_map::offscreen::{FORMAT, Offscreen, device};
use birdokulo_map::{LayerKind, Map, Shape};

/// A small deterministic random generator (xorshift).
struct Random(u64);

impl Random {
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 8 {
        return Err("usage: layers <tiles> <lon> <lat> <zoom> <width> <height> <ratio> <out.png>".into());
    }
    let dir = PathBuf::from(&args[0]);
    let num = |i: usize| args[i].parse::<f64>().map_err(|e| format!("{}: {e}", args[i]));
    let (lon, lat, zoom, width, height, ratio) = (num(1)?, num(2)?, num(3)?, num(4)? as u32, num(5)? as u32, num(6)?);
    let env = |k: &str, d: f64| std::env::var(k).ok().and_then(|v| v.parse::<f64>().ok()).unwrap_or(d);
    let (device, queue, adapter) = device().map_err(|e| e.to_string())?;
    eprintln!("adapter: {adapter}");
    let mut map = Map::new(device, queue, FORMAT, width, height, ratio, 14);
    map.set_view(lon, lat, zoom);
    map.set_orientation(env("BIRDOKULO_PITCH", 0.0), env("BIRDOKULO_BEARING", 0.0));

    // Synthetic data within ±0.15° / ±0.09° of the centre.
    let mut rnd = Random(0x9e37_79b9_7f4a_7c15);
    let polygons = env("BIRDOKULO_POLYGONS", 25_000.0) as usize;
    let points = env("BIRDOKULO_POINTS", 50_000.0) as usize;
    let started = Instant::now();
    let (mut ids, mut poly_offsets, mut ring_offsets, mut coords, mut tokens) =
        (Vec::new(), vec![0u32], vec![0u32], Vec::new(), Vec::new());
    for i in 0..polygons {
        let (cx, cy) = (lon + (rnd.next() - 0.5) * 0.3, lat + (rnd.next() - 0.5) * 0.18);
        let r = 0.0004 + rnd.next() * 0.0008;
        let sides = 5 + (i % 4);
        let mut ring = |r: f64, coords: &mut Vec<f64>| {
            for k in 0..sides {
                let a = std::f64::consts::TAU * k as f64 / sides as f64;
                coords.extend_from_slice(&[cx + r * a.cos() * 1.6, cy + r * a.sin()]);
            }
            ring_offsets.push((coords.len() / 2) as u32);
        };
        ring(r, &mut coords);
        if i % 5 == 0 {
            ring(r * 0.45, &mut coords);
        }
        poly_offsets.push((ring_offsets.len() - 1) as u32);
        ids.push(i as u64);
        tokens.push((i % 4) as u32);
    }
    let long = env("BIRDOKULO_LONG", 0.0) > 0.0;
    if long {
        // A hexagon of 0.04° around the centre with a hole of half its size.
        for r in [0.04, 0.02] {
            for k in 0..6 {
                let a = std::f64::consts::TAU * k as f64 / 6.0;
                coords.extend_from_slice(&[lon + r * a.cos() * 1.6, lat + r * a.sin()]);
            }
            ring_offsets.push((coords.len() / 2) as u32);
        }
        poly_offsets.push((ring_offsets.len() - 1) as u32);
        ids.push(polygons as u64);
        tokens.push(1);
    }
    let fills = map.layer_add(LayerKind::Polygons);
    map.layer_set_polygons(fills, &ids, &poly_offsets, &ring_offsets, &coords, &tokens).map_err(|e| e.to_string())?;
    map.layer_set_style(
        fills,
        r##"{"colors": ["#2563eb", "#16a34a", "#d97706", "#9333ea"], "opacity": 0.45,
        "stroke": "#1e293b", "stroke_width": 1}"##,
    )
    .map_err(|e| e.to_string())?;
    map.layer_select(fills, &[0, 1, 2]).map_err(|e| e.to_string())?;
    let (mut line_ids, mut offsets, mut line_coords) = (Vec::new(), vec![0u32], Vec::new());
    for i in 0..200 {
        let (mut x, mut y) = (lon + (rnd.next() - 0.5) * 0.3, lat + (rnd.next() - 0.5) * 0.18);
        for _ in 0..20 {
            line_coords.extend_from_slice(&[x, y]);
            x += (rnd.next() - 0.5) * 0.004;
            y += (rnd.next() - 0.5) * 0.003;
        }
        offsets.push((line_coords.len() / 2) as u32);
        line_ids.push(i);
    }
    if long {
        // Three straight lines across the view (two points each).
        for k in 0..3 {
            let dy = (k as f64 - 1.0) * 0.01;
            line_coords.extend_from_slice(&[lon - 0.08, lat + dy - 0.02, lon + 0.08, lat + dy + 0.02]);
            offsets.push((line_coords.len() / 2) as u32);
            line_ids.push(1000 + k);
        }
    }
    let lines = map.layer_add(LayerKind::Lines);
    map.layer_set_lines(lines, &line_ids, &offsets, &line_coords, &[]).map_err(|e| e.to_string())?;
    map.layer_set_style(lines, r##"{"color": "#dc2626", "width": [[10, 1.5], [16, 4]]}"##)
        .map_err(|e| e.to_string())?;
    let (mut point_ids, mut point_coords, mut point_tokens) = (Vec::new(), Vec::new(), Vec::new());
    for i in 0..points {
        point_coords.extend_from_slice(&[lon + (rnd.next() - 0.5) * 0.3, lat + (rnd.next() - 0.5) * 0.18]);
        point_ids.push(1_000_000 + i as u64);
        point_tokens.push((i % 3) as u32);
    }
    map.symbol_add_shape(1, Shape::Pin, 22.0, 0, 0xffffffff, 1.5).map_err(|e| e.to_string())?;
    map.symbol_add_shape(2, Shape::Square, 12.0, 0x0f766eff, 0xffffffff, 1.5).map_err(|e| e.to_string())?;
    let pins = map.layer_add(LayerKind::Points);
    map.layer_set_points(pins, &point_ids, &point_coords, &point_tokens).map_err(|e| e.to_string())?;
    let cluster = if env("BIRDOKULO_CLUSTER", 1.0) > 0.0 { r#"{"radius": 50, "max_zoom": 15}"# } else { "false" };
    map.layer_set_style(
        pins,
        &format!(
            r##"{{"colors": ["#e11d48", "#0891b2", "#65a30d"], "symbols": [1, null, 2], "anchor": "bottom",
                "radius": 5, "cluster": {cluster}, "label": {{"priority": "under"}}}}"##
        ),
    )
    .map_err(|e| e.to_string())?;
    let names: Vec<String> = (0..points.min(2000)).map(|i| format!("P{i}")).collect();
    let texts: Vec<&str> = names.iter().map(String::as_str).collect();
    map.layer_set_labels(pins, &point_ids[..texts.len()], &texts).map_err(|e| e.to_string())?;
    let loaded_ms = started.elapsed().as_secs_f64() * 1000.0;
    eprintln!("{polygons} polygons, 200 lines, {points} points handed over in {loaded_ms:.1} ms");

    if env("BIRDOKULO_DEPTH", 1.0) <= 0.0 {
        for layer in [fills, lines, pins] {
            map.layer_set_style(layer, r#"{"depth_test": false}"#).map_err(|e| e.to_string())?;
        }
    }
    let addon = match std::env::var("BIRDOKULO_ADDON") {
        Ok(path) => {
            let path = PathBuf::from(path);
            let meta = fs::read_to_string(path.join("meta.json")).map_err(|e| format!("{}: {e}", path.display()))?;
            Some((map.add_addon(&meta)?, path))
        }
        Err(_) => None,
    };
    let raster = (env("BIRDOKULO_RASTER", 0.0) > 0.0).then(|| map.raster_add(0, 18));
    if let Some(r) = raster {
        map.layer_set_style(r, r#"{"opacity": 0.35}"#).map_err(|e| e.to_string())?;
        map.layer_set_order(r, 0);
    }
    let mut loaded = 0;
    loop {
        let wanted = map.requests();
        let rasters = map.raster_requests();
        let extra = map.addon_requests();
        if wanted.is_empty() && rasters.is_empty() && extra.is_empty() {
            break;
        }
        for (a, id) in extra {
            match addon.as_ref().filter(|(x, _)| *x == a).and_then(|(_, dir)| fs::read(dir.join(id.path())).ok()) {
                Some(bytes) => map.addon_loaded(a, id, &bytes).map_err(|e| format!("add-on {id}: {e}"))?,
                None => map.addon_missing(a, id),
            }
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
        for (layer, id) in rasters {
            // A checkerboard of 256² pixels, its colour by the tile's position.
            let mut rgba = vec![0u8; 256 * 256 * 4];
            for (k, p) in rgba.chunks_mut(4).enumerate() {
                let (x, y) = (k % 256, k / 256);
                let on = ((x / 32) + (y / 32)) % 2 == 0;
                p.copy_from_slice(&[(id.x % 7 * 36) as u8, 80, (id.y % 7 * 36) as u8, if on { 255 } else { 0 }]);
            }
            map.raster_loaded(layer, id, &rgba, 256, 256).map_err(|e| e.to_string())?;
        }
    }
    let mut target = Offscreen::new(map.device(), width, height);
    let first = Instant::now();
    target.render(&mut map).map_err(|e| e.to_string())?;
    eprintln!(
        "{loaded} tiles; first frame (buckets, triangulation, clusters, upload, draw, read back) {:.1} ms",
        first.elapsed().as_secs_f64() * 1000.0
    );
    let mut times = Vec::new();
    for i in 0..env("BIRDOKULO_FRAMES", 30.0).max(1.0) as usize {
        // Pan a little each frame, so that points are projected and uploaded again as while dragging.
        map.pan(if i % 2 == 0 { 1.0 } else { -1.0 }, 0.0);
        target.render(&mut map).map_err(|e| e.to_string())?;
        times.push((target.frame_ms, map.stats().cpu_ms, map.stats().gpu_ms.unwrap_or(f64::NAN)));
    }
    let mut cpu: Vec<f64> = times.iter().map(|t| t.1).collect();
    cpu.sort_by(f64::total_cmp);
    times.sort_by(|a, b| a.0.total_cmp(&b.0));
    let m = times[times.len() / 2];
    let s = map.stats();
    eprintln!(
        "frame (draw + read back) median {:.2} ms, CPU part {:.2} ms, GPU {:.2} ms; {} draw calls, {} labels",
        m.0, m.1, m.2, s.draw_calls, s.labels
    );
    // The CPU part alone, over all frames (less disturbed by other load than a frame's time).
    eprintln!("CPU part per frame: median {:.2} ms, best {:.2} ms", cpu[cpu.len() / 2], cpu[0]);
    let mut hits = Vec::new();
    for _ in 0..3 {
        let pick = Instant::now();
        hits = map.pick(width as f64 / ratio / 2.0, height as f64 / ratio / 2.0, 8.0, 5);
        eprintln!("pick at the centre: {:.2} ms, {} hits", pick.elapsed().as_secs_f64() * 1000.0, hits.len());
    }
    for h in hits.iter().take(5) {
        eprintln!(
            "  layer {} {:?} id {} count {} expansion {:?} leaves {:?}",
            h.layer, h.kind, h.id, h.count, h.expansion_zoom, h.leaves
        );
    }
    eprintln!("metres per pixel at the centre: {:.3}", map.metres_per_pixel());
    let file = fs::File::create(&args[7]).map_err(|e| e.to_string())?;
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
    writer.write_image_data(&target.pixels).map_err(|e| e.to_string())?;
    Ok(())
}
