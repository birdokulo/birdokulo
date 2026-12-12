// SPDX-License-Identifier: AGPL-3.0-or-later
//! Raster images drawn on the server by the map engine, for clients that cannot draw the map themselves (no WebGL 2
//! or WebGPU, a permanent `MapError`): `serve --raster` (feature `raster`, `docs/map.md`, "Raster images").
//!
//! - `/raster/{z}/{x}/{y}.png` – a 256-pixel XYZ tile; `@2x` doubles the pixels; `/raster/512/…` a 512-pixel tile
//!   (the area of the 256-pixel tile at the same z, one level more detail).
//! - `/static?lon=&lat=&zoom=&w=&h=&ratio=&theme=` – one image of a view (logical pixels, at most 2048 × 2048
//!   physical, ratio 1–4).
//!
//! Both take `theme=` (a built-in theme; default the engine's). One thread draws, offscreen as
//! `examples/snapshot.rs` does, on the GPU's adapter or – where there is none – on wgpu's fallback adapter (a
//! software rasteriser such as lavapipe or llvmpipe on Linux, WARP on Windows). A tile is drawn with a margin of
//! 64 pixels on each side and cut out, so that labels near its edge are placed as with its neighbours (mostly: each
//! tile places its labels on its own). Images are kept in memory up to a budget, keyed by the set's tag.

use std::collections::HashMap;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Instant;

use anyhow::{Context, Result};
use birdokulo_map::format::{TileId, world_to_lon_lat};
use birdokulo_map::offscreen::{FORMAT, Offscreen};
use birdokulo_map::{Map, Theme, wgpu};

use crate::serve::{Loaded, Request, Response, Server};

/// Logical pixels drawn around a tile and cut away.
const MARGIN: u32 = 64;
/// The largest image side in physical pixels.
const MAX_SIDE: u32 = 2048;

/// A view to draw: centre, zoom, size in logical pixels, pixel ratio, theme, and the part to keep (physical pixels:
/// left, top, width, height).
#[derive(Debug, Clone)]
struct View {
    lon: f64,
    lat: f64,
    zoom: f64,
    width: u32,
    height: u32,
    ratio: u32,
    theme: Option<String>,
    crop: Option<(u32, u32, u32, u32)>,
}

struct Job {
    loaded: Arc<Loaded>,
    view: View,
    reply: Sender<Result<(Vec<u8>, f64), String>>,
}

/// Images kept, by key, with the order of use; dropped oldest first beyond the budget.
#[derive(Debug, Default)]
struct Cache {
    images: HashMap<String, (Arc<Vec<u8>>, u64)>,
    bytes: usize,
    clock: u64,
}

impl Cache {
    fn get(&mut self, key: &str) -> Option<Arc<Vec<u8>>> {
        self.clock += 1;
        let clock = self.clock;
        self.images.get_mut(key).map(|e| {
            e.1 = clock;
            e.0.clone()
        })
    }

    fn put(&mut self, key: String, image: Arc<Vec<u8>>, budget: usize) {
        self.clock += 1;
        self.bytes += image.len();
        if let Some(old) = self.images.insert(key, (image, self.clock)) {
            self.bytes -= old.0.len();
        }
        while self.bytes > budget {
            let Some(oldest) = self.images.iter().min_by_key(|e| e.1.1).map(|e| e.0.clone()) else { break };
            if let Some(e) = self.images.remove(&oldest) {
                self.bytes -= e.0.len();
            }
        }
    }
}

/// The drawing thread and the cache.
#[derive(Debug)]
pub struct Raster {
    jobs: Mutex<Sender<Job>>,
    cache: Mutex<Cache>,
    budget: usize,
}

/// A device on the GPU's adapter, else (or with `software`) on wgpu's fallback adapter.
fn device(software: bool) -> Result<(wgpu::Device, wgpu::Queue, String)> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let mut errors = Vec::new();
    for fallback in [false, true] {
        if software && !fallback {
            continue;
        }
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter: fallback,
            compatible_surface: None,
            ..Default::default()
        }));
        match adapter {
            Ok(adapter) => {
                let info = adapter.get_info();
                let name = format!("{} ({:?}, {:?})", info.name, info.backend, info.device_type);
                match pollster::block_on(birdokulo_map::request_device(&adapter)) {
                    Ok((device, queue)) => return Ok((device, queue, name)),
                    Err(e) => errors.push(format!("{name}: {e}")),
                }
            }
            Err(e) => errors.push(format!("{} adapter: {e}", if fallback { "fallback" } else { "GPU" })),
        }
    }
    anyhow::bail!("no adapter to draw raster images: {}", errors.join("; "))
}

impl Raster {
    /// Starts the drawing thread; fails when no adapter can draw.
    pub fn start(budget: usize, software: bool) -> Result<Raster> {
        let (device, queue, adapter) = device(software)?;
        eprintln!("raster images: drawn on {adapter}");
        let (tx, rx) = channel::<Job>();
        thread::Builder::new().name("raster".into()).spawn(move || {
            // One map per tile set and pixel ratio (glyphs are rasterised for a ratio).
            let mut maps: HashMap<(String, u32), Map> = HashMap::new();
            let mut target: Option<Offscreen> = None;
            for job in rx {
                let started = Instant::now();
                let result = draw(&device, &queue, &mut maps, &mut target, &job.loaded, &job.view)
                    .map(|png| (png, started.elapsed().as_secs_f64() * 1000.0));
                let _ = job.reply.send(result);
            }
        })?;
        Ok(Raster { jobs: Mutex::new(tx), cache: Mutex::new(Cache::default()), budget })
    }

    /// Draws a view of `loaded` (or takes it from the cache): PNG bytes and milliseconds (0 from the cache).
    fn image(&self, loaded: &Arc<Loaded>, view: View, key: String) -> Result<(Arc<Vec<u8>>, f64), String> {
        if let Some(png) = self.cache.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
            return Ok((png, 0.0));
        }
        let (reply, answer) = channel();
        let job = Job { loaded: loaded.clone(), view, reply };
        self.jobs.lock().unwrap_or_else(|e| e.into_inner()).send(job).map_err(|_| "the drawing thread stopped")?;
        let (png, ms) = answer.recv().map_err(|_| "the drawing thread stopped".to_string())??;
        let png = Arc::new(png);
        self.cache.lock().unwrap_or_else(|e| e.into_inner()).put(key, png.clone(), self.budget);
        Ok((png, ms))
    }

    /// Answers `raster/…` and `static` for the set of format `format`.
    pub fn respond(&self, server: &Server, format: u16, path: &str, req: &Request) -> Response {
        if format != birdokulo_map::format::VERSION {
            let text = format!("raster images only of format {}", birdokulo_map::format::VERSION);
            return Response::text("404 Not Found", &text);
        }
        let Some(set) = server.set_of(format) else { return Response::text("404 Not Found", "no tile set") };
        let loaded = set.get();
        let query: HashMap<&str, &str> = req.query.split('&').filter_map(|p| p.split_once('=')).collect();
        let theme = query.get("theme").map(|t| t.to_string());
        if let Some(t) = &theme
            && Theme::builtin(t).is_none()
        {
            return Response::text("400 Bad Request", "theme: cigno, korvo or amtlich");
        }
        let view = if path == "static" { static_view(&query) } else { tile_view(path) };
        let Some(mut view) = view else {
            return Response::text(
                "400 Bad Request",
                "expected /raster/{z}/{x}/{y}.png, /raster/{z}/{x}/{y}@2x.png, /raster/512/{z}/{x}/{y}.png or \
                 /static?lon=&lat=&zoom=&w=&h=&ratio=",
            );
        };
        view.theme = theme;
        let key = format!(
            "{}/{}/{:.6}/{:.6}/{:.3}/{}x{}@{}",
            loaded.tag,
            view.theme.as_deref().unwrap_or(""),
            view.lon,
            view.lat,
            view.zoom,
            view.width,
            view.height,
            view.ratio
        );
        let etag = format!("\"{}-r{:016x}\"", loaded.tag, fnv(&key));
        match self.image(&loaded, view, key) {
            Ok((png, ms)) => {
                let cache = format!("public, max-age={}", server.max_age);
                let mut r = Response::cached(req, "image/png", png.to_vec(), etag, &cache);
                r.headers.push_str(&format!("Server-Timing: render;dur={ms:.1}\r\n"));
                r
            }
            Err(e) => Response::text("500 Internal Server Error", &e),
        }
    }
}

fn fnv(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

/// `raster/{z}/{x}/{y}.png`, `…@2x.png`, `raster/512/{z}/{x}/{y}.png`: the tile's centre and zoom, drawn with a
/// margin that is cut away.
fn tile_view(path: &str) -> Option<View> {
    let rest = path.strip_prefix("raster/")?;
    let (size, rest) = match rest.strip_prefix("512/") {
        Some(r) => (512, r),
        None => (256, rest),
    };
    let (stem, ratio) = match rest.strip_suffix("@2x.png") {
        Some(s) => (s, 2),
        None => (rest.strip_suffix(".png")?, 1),
    };
    let n: Vec<u32> = stem.split('/').map(|p| p.parse().ok()).collect::<Option<_>>()?;
    let [z, x, y] = n[..] else { return None };
    if z > 22 || x >= 1 << z || y >= 1 << z {
        return None;
    }
    let id = TileId::new(z as u8, x, y);
    let scale = f64::from(1u32 << z);
    let (lon, lat) = world_to_lon_lat((f64::from(id.x) + 0.5) / scale, (f64::from(id.y) + 0.5) / scale);
    // A 512-pixel tile shows the area of the 256-pixel one at twice the scale.
    let zoom = f64::from(z) + if size == 512 { 1.0 } else { 0.0 };
    let side = size + 2 * MARGIN;
    Some(View {
        lon,
        lat,
        zoom,
        width: side,
        height: side,
        ratio,
        theme: None,
        crop: Some((MARGIN * ratio, MARGIN * ratio, size * ratio, size * ratio)),
    })
}

/// `static?lon=&lat=&zoom=&w=&h=&ratio=`.
fn static_view(q: &HashMap<&str, &str>) -> Option<View> {
    let num = |k: &str| q.get(k).and_then(|v| v.parse::<f64>().ok()).filter(|v| v.is_finite());
    let (lon, lat, zoom) = (num("lon")?, num("lat")?, num("zoom")?);
    let (width, height) = (num("w").unwrap_or(600.0) as u32, num("h").unwrap_or(400.0) as u32);
    let ratio = num("ratio").unwrap_or(1.0) as u32;
    let ok = (-180.0..=180.0).contains(&lon)
        && (-85.0..=85.0).contains(&lat)
        && (0.0..=22.0).contains(&zoom)
        && (1..=4).contains(&ratio)
        && (1..=MAX_SIDE).contains(&(width * ratio))
        && (1..=MAX_SIDE).contains(&(height * ratio));
    ok.then_some(View { lon, lat, zoom, width, height, ratio, theme: None, crop: None })
}

/// Draws a view: loads the tiles it needs from the set, renders offscreen, cuts and encodes a PNG.
fn draw(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    maps: &mut HashMap<(String, u32), Map>,
    target: &mut Option<Offscreen>,
    loaded: &Loaded,
    view: &View,
) -> Result<Vec<u8>, String> {
    let (pw, ph) = (view.width * view.ratio, view.height * view.ratio);
    // Maps of a replaced set are dropped.
    maps.retain(|(tag, _), _| *tag == loaded.tag);
    let key = (loaded.tag.clone(), view.ratio);
    if !maps.contains_key(&key) {
        let meta = loaded.source.get("meta.json").map(|m| String::from_utf8_lossy(&m.0).into_owned());
        let max_zoom = meta.as_deref().and_then(meta_max_zoom).unwrap_or(14);
        let mut map = Map::new(device.clone(), queue.clone(), FORMAT, pw, ph, f64::from(view.ratio), max_zoom);
        map.set_zoom_range(0.0, 22.0);
        if let Some(meta) = &meta {
            map.set_meta(meta).map_err(|e| format!("meta.json: {e}"))?;
        }
        maps.insert(key.clone(), map);
    }
    let map = maps.get_mut(&key).expect("inserted");
    map.resize(pw, ph, f64::from(view.ratio));
    let theme = view.theme.as_deref().unwrap_or("cigno");
    if map.theme().id() != theme {
        map.set_theme(Theme::builtin(theme).ok_or("unknown theme")?);
    }
    map.set_view(view.lon, view.lat, view.zoom);
    loop {
        let wanted = map.requests();
        if wanted.is_empty() {
            break;
        }
        for id in wanted {
            match loaded.source.get(&id.path()) {
                Some((bytes, _)) if map.tile_loaded(id, &bytes).is_ok() => {}
                _ => map.tile_missing(id),
            }
        }
    }
    if target.as_ref().is_none_or(|t| t.size() != (pw, ph)) {
        *target = Some(Offscreen::new(map.device(), pw, ph));
    }
    let target = target.as_mut().expect("set");
    target.render(map).map_err(|e| e.to_string())?;
    let (cx, cy, cw, ch) = view.crop.unwrap_or((0, 0, pw, ph));
    let mut pixels = Vec::with_capacity((cw * ch * 4) as usize);
    for row in cy..cy + ch {
        let start = ((row * pw + cx) * 4) as usize;
        pixels.extend_from_slice(&target.pixels[start..start + (cw * 4) as usize]);
    }
    encode_png(&pixels, cw, ch).map_err(|e| e.to_string())
}

/// `"maxzoom": <n>` in `meta.json`.
fn meta_max_zoom(meta: &str) -> Option<u8> {
    let rest = &meta[meta.find("\"maxzoom\"")? + 9..];
    let rest = rest.trim_start().strip_prefix(':')?.trim_start();
    rest[..rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len())].parse().ok()
}

fn encode_png(rgba: &[u8], width: u32, height: u32) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().context("PNG header")?;
        writer.write_image_data(rgba).context("PNG data")?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn views() {
        let v = tile_view("raster/1/1/0@2x.png").unwrap();
        assert!((v.lon - 90.0).abs() < 1e-9 && v.lat > 0.0 && v.zoom == 1.0);
        assert_eq!((v.width, v.ratio, v.crop), (384, 2, Some((128, 128, 512, 512))));
        assert_eq!(tile_view("raster/512/3/1/2.png").map(|v| (v.zoom, v.width)), Some((4.0, 640)));
        assert!(tile_view("raster/3/8/0.png").is_none() && tile_view("raster/3/1.png").is_none());
        let q: HashMap<&str, &str> =
            [("lon", "13.4"), ("lat", "52.5"), ("zoom", "12"), ("w", "800"), ("h", "600")].into();
        assert_eq!(static_view(&q).map(|v| (v.width, v.ratio)), Some((800, 1)));
        let q: HashMap<&str, &str> = [("lon", "13.4"), ("lat", "52.5"), ("zoom", "12"), ("w", "3000")].into();
        assert!(static_view(&q).is_none());
        assert_eq!(meta_max_zoom("{\"maxzoom\": 14,"), Some(14));
    }

    #[test]
    fn cache_drops_the_oldest() {
        let mut c = Cache::default();
        for k in ["a", "b", "c"] {
            c.put(k.into(), Arc::new(vec![0; 10]), 25);
            c.get("a");
        }
        assert!(c.get("a").is_some() && c.get("b").is_none() && c.get("c").is_some());
        assert_eq!(c.bytes, 20);
    }
}
