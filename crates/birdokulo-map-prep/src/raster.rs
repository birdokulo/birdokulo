// SPDX-License-Identifier: AGPL-3.0-or-later
//! Raster images drawn on the server by the map engine, for clients that cannot draw the map themselves (no WebGL 2
//! or WebGPU, a permanent `MapError`): `serve --raster` (feature `raster`, `docs/map.md`, "Raster images").
//!
//! - `/raster/{z}/{x}/{y}.png` – a 256-pixel XYZ tile; `@2x` doubles the pixels; `/raster/512/…` a 512-pixel tile
//!   (the area of the 256-pixel tile at the same z, one level more detail).
//! - `/static?lon=&lat=&zoom=&w=&h=&ratio=&theme=` – one image of a view (logical pixels, at most 2048 × 2048
//!   physical, ratio 1–4).
//!
//! Both take `theme=`: a built-in theme (default the engine's) or a theme of one's own given with `--style` at start
//! ([`Themes`], checked as the engine's `add_style` checks a style). One thread draws, offscreen as
//! `examples/snapshot.rs` does, on the GPU's adapter or – where there is none – on wgpu's fallback adapter (a
//! software rasteriser such as lavapipe or llvmpipe on Linux, WARP on Windows).
//!
//! Tiles are drawn as **metatiles**: up to [`META`] × [`META`] neighbouring tiles in one image, with a margin of
//! [`MARGIN`] pixels around it, cut into tiles that are all cached at once. Labels are placed once for the whole
//! metatile, so a label that crosses an edge inside it is whole and the same on both sides; at a metatile's edge the
//! margin keeps labels from being cut off by the image, but each metatile places its own (mostly the same). A metatile
//! is smaller where the adapter's largest texture or the zoom level (fewer tiles) would not hold it. Images are kept
//! in memory up to a budget, keyed by the set's tag.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Instant;

use birdokulo_map::format::{TileId, world_to_lon_lat};
use birdokulo_map::offscreen::{FORMAT, Offscreen};
use birdokulo_map::{Library, Map, Theme, wgpu};
use kernoid_runtime::error::{Context, Result};

use crate::serve::{Loaded, Request, Response, Server};

/// Logical pixels drawn around a tile or metatile and cut away.
const MARGIN: u32 = 64;
/// The largest side of a `static` image in physical pixels.
const MAX_SIDE: u32 = 2048;
/// Tiles per side of a metatile (at most).
const META: u32 = 2;

/// The longest name of a theme in a URL.
const MAX_NAME: usize = 64;

/// `serve --style` values: `<file.json>` (served under the style's `id`) or `<name>=<file.json>`. A value is read as
/// `<name>=` only where the part before the first `=` is a valid name (so a path with `=` in it still works).
pub fn parse_style(s: &str) -> Result<(Option<String>, PathBuf), String> {
    if let Some((name, path)) = s.split_once('=')
        && valid_name(name)
        && !path.is_empty()
    {
        return Ok((Some(name.to_string()), PathBuf::from(path)));
    }
    Ok((None, PathBuf::from(s)))
}

/// A theme's name in a URL (`theme=<name>`): 1–64 ASCII letters, digits, `-` and `_` – nothing to escape.
fn valid_name(name: &str) -> bool {
    (1..=MAX_NAME).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// The themes raster images can be drawn with: the built-in ones and the styles of one's own given at start, each
/// under its name in URLs.
#[derive(Debug, Default)]
pub struct Themes {
    /// Styles of one's own by name: the name in URLs and the theme (its `id` may differ with `<name>=`).
    own: Vec<(String, Theme)>,
}

impl Themes {
    /// Reads and checks styles of one's own, in order: each through the engine's style library – the check of
    /// `Map::add_style`, so a style needs an `id` that is no built-in theme's, and its `extends` may name a built-in
    /// theme or a style given before it. Names and ids must be unique.
    pub fn load(styles: &[(Option<String>, PathBuf)]) -> Result<Themes> {
        let mut library = Library::default();
        let mut own: Vec<(String, Theme)> = Vec::new();
        for (name, path) in styles {
            let json = read_style(path)?;
            let theme = library.add(&json).map_err(|e| kernoid_runtime::format_err!("{}: {e}", path.display()))?;
            if own.iter().any(|(_, t)| t.id() == theme.id()) {
                kernoid_runtime::bail!("{}: a style with the id \"{}\" was given before", path.display(), theme.id());
            }
            let name = name.clone().unwrap_or_else(|| theme.id().to_owned());
            if !valid_name(&name) {
                kernoid_runtime::bail!(
                    "{}: \"{name}\" cannot be a theme's name in URLs (1–{MAX_NAME} letters, digits, - or _): give one \
                     with <name>={}",
                    path.display(),
                    path.display()
                );
            }
            if Theme::builtin_json(&name).is_some() || own.iter().any(|(n, _)| *n == name) {
                kernoid_runtime::bail!("{}: the name \"{name}\" is taken", path.display());
            }
            own.push((name, theme));
        }
        Ok(Themes { own })
    }

    /// A theme by its name in URLs: a built-in one or one of one's own.
    pub fn get(&self, name: &str) -> Option<Theme> {
        Theme::builtin(name).or_else(|| self.own.iter().find(|(n, _)| n == name).map(|(_, t)| t.clone()))
    }

    /// Every name, the built-in ones first.
    pub fn names(&self) -> Vec<&str> {
        Theme::builtin_ids().map(|n| -> &str { n }).chain(self.own.iter().map(|(n, _)| n.as_str())).collect()
    }
}

fn read_style(path: &Path) -> Result<String> {
    let len = std::fs::metadata(path).with_context(|| path.display().to_string())?.len();
    // The engine refuses longer styles anyway; this keeps a wrong path (an archive, say) from being read whole.
    if len > birdokulo_map::theme::MAX_LEN as u64 {
        kernoid_runtime::bail!(
            "{}: longer than {} KiB – no style",
            path.display(),
            birdokulo_map::theme::MAX_LEN / 1024
        );
    }
    std::fs::read_to_string(path).with_context(|| path.display().to_string())
}

/// A part of the drawn image (physical pixels: left, top, width, height).
type Crop = (u32, u32, u32, u32);

/// A view to draw: centre, zoom, size in logical pixels, pixel ratio, theme, and the images cut from it – each a name
/// (part of its cache key) and a part; `want` is the one asked for.
#[derive(Debug, Clone)]
struct View {
    lon: f64,
    lat: f64,
    zoom: f64,
    width: u32,
    height: u32,
    ratio: u32,
    theme: Option<String>,
    images: Vec<(String, Crop)>,
    want: usize,
}

/// The image asked for and the milliseconds it took, or what went wrong.
type Reply = Result<(Arc<Vec<u8>>, f64), String>;

struct Job {
    loaded: Arc<Loaded>,
    view: View,
    keys: Vec<String>,
    reply: Sender<Reply>,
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

/// The drawing thread and the cache it fills.
#[derive(Debug)]
pub struct Raster {
    jobs: Mutex<Sender<Job>>,
    cache: Arc<Mutex<Cache>>,
    /// The largest texture side the device allows, in physical pixels: bounds a metatile.
    max_texture: u32,
    themes: Arc<Themes>,
}

/// A device on the GPU's adapter, else (or with `software`) on wgpu's fallback adapter.
fn device(software: bool) -> Result<(wgpu::Device, wgpu::Queue, String)> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let mut errors = Vec::new();
    for fallback in [false, true] {
        if software && !fallback {
            continue;
        }
        let adapter = birdokulo_map::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter: fallback,
            compatible_surface: None,
            ..Default::default()
        }));
        match adapter {
            Ok(adapter) => {
                let info = adapter.get_info();
                let name = format!("{} ({:?}, {:?})", info.name, info.backend, info.device_type);
                match birdokulo_map::block_on(birdokulo_map::request_device(&adapter)) {
                    Ok((device, queue)) => return Ok((device, queue, name)),
                    Err(e) => errors.push(format!("{name}: {e}")),
                }
            }
            Err(e) => errors.push(format!("{} adapter: {e}", if fallback { "fallback" } else { "GPU" })),
        }
    }
    kernoid_runtime::bail!("no adapter to draw raster images: {}", errors.join("; "))
}

fn lock(cache: &Mutex<Cache>) -> std::sync::MutexGuard<'_, Cache> {
    cache.lock().unwrap_or_else(|e| e.into_inner())
}

impl Raster {
    /// Starts the drawing thread with the themes `themes`; fails when no adapter can draw.
    pub fn start(budget: usize, software: bool, themes: Themes) -> Result<Raster> {
        let (device, queue, adapter) = device(software)?;
        eprintln!("raster images: drawn on {adapter}");
        eprintln!("raster images: themes {}", themes.names().join(", "));
        let themes = Arc::new(themes);
        let drawing = themes.clone();
        let max_texture = device.limits().max_texture_dimension_2d;
        let cache = Arc::new(Mutex::new(Cache::default()));
        let shared = cache.clone();
        let (tx, rx) = channel::<Job>();
        thread::Builder::new().name("raster".into()).spawn(move || {
            // One map per tile set and pixel ratio (glyphs are rasterised for a ratio).
            let mut maps: HashMap<(String, u32), Map> = HashMap::new();
            let mut target: Option<Offscreen> = None;
            for job in rx {
                // Drawn meanwhile as part of a metatile asked for just before.
                if let Some(png) = lock(&shared).get(&job.keys[job.view.want]) {
                    let _ = job.reply.send(Ok((png, 0.0)));
                    continue;
                }
                let started = Instant::now();
                let result =
                    draw(&device, &queue, &mut maps, &mut target, &drawing, &job.loaded, &job.view).map(|pngs| {
                        let ms = started.elapsed().as_secs_f64() * 1000.0;
                        let mut cache = lock(&shared);
                        let mut wanted = None;
                        for (i, (key, png)) in job.keys.into_iter().zip(pngs).enumerate() {
                            let png = Arc::new(png);
                            if i == job.view.want {
                                wanted = Some(png.clone());
                            }
                            cache.put(key, png, budget);
                        }
                        (wanted.expect("one image per key"), ms)
                    });
                let _ = job.reply.send(result);
            }
        })?;
        Ok(Raster { jobs: Mutex::new(tx), cache, max_texture, themes })
    }

    /// Draws a view of `loaded` (or takes the image asked for from the cache): PNG bytes and milliseconds (0 from the
    /// cache). `keys` name the view's images, in order.
    fn image(&self, loaded: &Arc<Loaded>, view: View, keys: Vec<String>) -> Result<(Arc<Vec<u8>>, f64), String> {
        if let Some(png) = lock(&self.cache).get(&keys[view.want]) {
            return Ok((png, 0.0));
        }
        let (reply, answer) = channel();
        let job = Job { loaded: loaded.clone(), view, keys, reply };
        self.jobs.lock().unwrap_or_else(|e| e.into_inner()).send(job).map_err(|_| "the drawing thread stopped")?;
        answer.recv().map_err(|_| "the drawing thread stopped".to_string())?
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
            && self.themes.get(t).is_none()
        {
            return Response::text("400 Bad Request", &format!("theme: one of {}", self.themes.names().join(", ")));
        }
        let view = if path == "static" { static_view(&query) } else { tile_view(path, self.max_texture) };
        let Some(mut view) = view else {
            return Response::text(
                "400 Bad Request",
                "expected /raster/{z}/{x}/{y}.png, /raster/{z}/{x}/{y}@2x.png, /raster/512/{z}/{x}/{y}.png or \
                 /static?lon=&lat=&zoom=&w=&h=&ratio=",
            );
        };
        view.theme = theme;
        let keys: Vec<String> = view
            .images
            .iter()
            .map(|(name, _)| format!("{}/{}/{name}@{}", loaded.tag, view.theme.as_deref().unwrap_or(""), view.ratio))
            .collect();
        let etag = format!("\"{}-r{:016x}\"", loaded.tag, fnv(&keys[view.want]));
        match self.image(&loaded, view, keys) {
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

/// Tiles per side of the metatile of a `size`-pixel tile at level `z` and pixel ratio `ratio`: [`META`], fewer where
/// the level has fewer tiles or the image with its margin would be larger than `max_texture` physical pixels.
fn meta_side(z: u32, size: u32, ratio: u32, max_texture: u32) -> u32 {
    let mut n = META.min(1 << z.min(31));
    while n > 1 && (n * size + 2 * MARGIN) * ratio > max_texture {
        n /= 2;
    }
    n
}

/// `raster/{z}/{x}/{y}.png`, `…@2x.png`, `raster/512/{z}/{x}/{y}.png`: the metatile the tile belongs to – its
/// centre and zoom, drawn with a margin that is cut away – and every tile in it.
fn tile_view(path: &str, max_texture: u32) -> Option<View> {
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
    let meta = meta_side(z, size, ratio, max_texture);
    let (mx, my) = (id.x / meta * meta, id.y / meta * meta);
    let scale = f64::from(1u32 << z);
    let half = f64::from(meta) / 2.0;
    let (lon, lat) = world_to_lon_lat((f64::from(mx) + half) / scale, (f64::from(my) + half) / scale);
    // A 512-pixel tile shows the area of the 256-pixel one at twice the scale.
    let zoom = f64::from(z) + if size == 512 { 1.0 } else { 0.0 };
    let side = meta * size + 2 * MARGIN;
    let mut images = Vec::with_capacity((meta * meta) as usize);
    for j in 0..meta {
        for i in 0..meta {
            let name = format!("{size}/{z}/{}/{}", mx + i, my + j);
            images.push((name, ((MARGIN + i * size) * ratio, (MARGIN + j * size) * ratio, size * ratio, size * ratio)));
        }
    }
    let want = ((id.y - my) * meta + (id.x - mx)) as usize;
    Some(View { lon, lat, zoom, width: side, height: side, ratio, theme: None, images, want })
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
    let name = format!("static/{lon:.6}/{lat:.6}/{zoom:.3}/{width}x{height}");
    let all = (0, 0, width * ratio, height * ratio);
    ok.then_some(View { lon, lat, zoom, width, height, ratio, theme: None, images: vec![(name, all)], want: 0 })
}

/// Draws a view: loads the tiles it needs from the set, renders offscreen, cuts and encodes a PNG per image.
fn draw(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    maps: &mut HashMap<(String, u32), Map>,
    target: &mut Option<Offscreen>,
    themes: &Themes,
    loaded: &Loaded,
    view: &View,
) -> Result<Vec<Vec<u8>>, String> {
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
    // Names and ids are unique (`Themes::load`): the same id is the same theme.
    let theme = themes.get(view.theme.as_deref().unwrap_or("cigno")).ok_or("unknown theme")?;
    if map.theme().id() != theme.id() {
        map.set_theme(theme);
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
    view.images
        .iter()
        .map(|(_, crop)| encode_png(&cut(&target.pixels, pw, *crop), crop.2, crop.3).map_err(|e| e.to_string()))
        .collect()
}

/// The part `crop` of an RGBA image `width` pixels wide.
fn cut(rgba: &[u8], width: u32, (cx, cy, cw, ch): Crop) -> Vec<u8> {
    let mut pixels = Vec::with_capacity((cw * ch * 4) as usize);
    for row in cy..cy + ch {
        let start = ((row * width + cx) * 4) as usize;
        pixels.extend_from_slice(&rgba[start..start + (cw * 4) as usize]);
    }
    pixels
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
    use crate::serve::{Request, Server};

    #[test]
    fn views() {
        // z1: a metatile of 2 × 2 tiles, the tile asked for at the top right; centred on the world's centre.
        let v = tile_view("raster/1/1/0@2x.png", 16384).unwrap();
        assert!(v.lon.abs() < 1e-9 && v.lat.abs() < 1e-9 && v.zoom == 1.0);
        assert_eq!((v.width, v.ratio, v.want), (640, 2, 1));
        assert_eq!(v.images[1], ("256/1/1/0".to_string(), (640, 128, 512, 512)));
        assert_eq!(tile_view("raster/512/3/1/2.png", 16384).map(|v| (v.zoom, v.width)), Some((4.0, 1152)));
        assert!(tile_view("raster/3/8/0.png", 16384).is_none() && tile_view("raster/3/1.png", 16384).is_none());
        let q: HashMap<&str, &str> =
            [("lon", "13.4"), ("lat", "52.5"), ("zoom", "12"), ("w", "800"), ("h", "600")].into();
        assert_eq!(static_view(&q).map(|v| (v.width, v.ratio, v.images[0].1)), Some((800, 1, (0, 0, 800, 600))));
        let q: HashMap<&str, &str> = [("lon", "13.4"), ("lat", "52.5"), ("zoom", "12"), ("w", "3000")].into();
        assert!(static_view(&q).is_none());
        assert_eq!(meta_max_zoom("{\"maxzoom\": 14,"), Some(14));
    }

    #[test]
    fn metatiles() {
        // Level 0 has one tile; a 512-pixel tile at ratio 2 with its neighbour would be 2304 pixels wide – too large
        // for an adapter with WebGL 2's 2048.
        assert_eq!(meta_side(0, 256, 1, 2048), 1);
        assert_eq!(meta_side(15, 256, 2, 2048), 2);
        assert_eq!(meta_side(15, 512, 2, 2048), 1);
        assert_eq!(meta_side(15, 512, 2, 8192), 2);
        // Neighbours in one metatile are cut side by side from one image; every tile of it is named once.
        let a = tile_view("raster/15/17576/10808.png", 8192).unwrap();
        let b = tile_view("raster/15/17577/10808.png", 8192).unwrap();
        assert_eq!((a.lon, a.lat, a.images.clone()), (b.lon, b.lat, b.images.clone()));
        let (ca, cb) = (a.images[a.want].1, b.images[b.want].1);
        assert_eq!((ca.0 + ca.2, ca.1), (cb.0, cb.1));
        let names: Vec<&str> = a.images.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["256/15/17576/10808", "256/15/17577/10808", "256/15/17576/10809", "256/15/17577/10809"]);
        // The next metatile to the right.
        let c = tile_view("raster/15/17578/10808.png", 8192).unwrap();
        assert!(c.lon > a.lon && (c.lat - a.lat).abs() < 1e-12 && c.want == 0);
    }

    fn decode(png: &[u8]) -> (u32, Vec<u8>) {
        let mut reader = png::Decoder::new(std::io::Cursor::new(png)).read_info().unwrap();
        let mut buf = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut buf).unwrap();
        buf.truncate(info.buffer_size());
        (info.width, buf)
    }

    /// Columns `from..to` of an RGBA image `width` pixels wide.
    fn columns(rgba: &[u8], width: u32, from: u32, to: u32) -> Vec<u8> {
        let rows = rgba.len() as u32 / 4 / width;
        cut(rgba, width, (from, 0, to - from, rows))
    }

    /// Neighbouring raster tiles drawn on a real adapter from the synthetic town (scripts/render-fixtures.sh; the
    /// tile set's directory in `BIRDOKULO_RASTER_TILES` – set by the lavapipe job in CI, skipped without it or
    /// without an adapter): the strip along the edge two tiles of one metatile share is the same as in one image of
    /// both, whichever tile is asked for first; at a metatile's edge, the strip a metatile draws beyond its edge is
    /// compared with the neighbouring tile and the share of pixels that differ is printed (labels are placed per
    /// metatile there).
    #[test]
    fn neighbours_share_their_edge() {
        let Ok(dir) = std::env::var("BIRDOKULO_RASTER_TILES") else {
            eprintln!("skipped: BIRDOKULO_RASTER_TILES not set (a tile set of scripts/render-fixtures.sh)");
            return;
        };
        let (device, queue, adapter) = match super::device(false) {
            Ok(d) => d,
            Err(e) => {
                eprintln!("skipped: {e}");
                return;
            }
        };
        eprintln!("adapter: {adapter}");
        let loaded = crate::serve::Set::open(std::path::Path::new(&dir), None).unwrap().get();
        let max = device.limits().max_texture_dimension_2d;
        // A fresh map and target for every image: nothing carried over from an earlier draw.
        let draw_view = |v: &View| {
            draw(&device, &queue, &mut HashMap::new(), &mut None, &Themes::default(), &loaded, v)
                .unwrap()
                .into_iter()
                .map(|p| decode(&p))
        };
        let path = |x: u32| format!("raster/16/{x}/21617.png");
        let tile = |x: u32| {
            let v = tile_view(&path(x), max).unwrap();
            draw_view(&v).nth(v.want).unwrap()
        };
        // The town centre at z16 (the lake, Hauptstraße): tiles 35152 and 35153 share a metatile (its lower row),
        // 35154 begins the next one – Hauptstraße's label crosses that edge.
        let (b, a) = (tile(35153), tile(35152));
        assert_eq!((a.0, b.0), (256, 256));
        let k = 32;
        let seam = [columns(&a.1, 256, 256 - k, 256), columns(&b.1, 256, 0, k)];
        // Both tiles as one image.
        let mut whole = tile_view(&path(35152), max).unwrap();
        let (left, top, _, _) = whole.images[whole.want].1;
        whole.images = vec![("whole".into(), (left, top, 512, 256))];
        whole.want = 0;
        let (w, pair) = draw_view(&whole).next().unwrap();
        assert_eq!(seam, [columns(&pair, w, 256 - k, 256), columns(&pair, w, 256, 256 + k)]);
        // Across a metatile's edge: what the metatile of 35152/35153 draws in its margin beyond 35153, and 35154.
        let mut beyond = tile_view(&path(35153), max).unwrap();
        let (left, top, _, _) = beyond.images[beyond.want].1;
        beyond.images = vec![("beyond".into(), (left + 256, top, MARGIN, 256))];
        beyond.want = 0;
        let (_, margin) = draw_view(&beyond).next().unwrap();
        let c = tile(35154);
        let next = columns(&c.1, 256, 0, MARGIN);
        let colours: std::collections::HashSet<&[u8]> = next.chunks(4).collect();
        assert!(colours.len() > 8, "the strip beyond the metatile is blank");
        let differ = margin
            .chunks(4)
            .zip(next.chunks(4))
            .filter(|(p, q)| p.iter().zip(q.iter()).any(|(x, y)| x.abs_diff(*y) > 8))
            .count();
        let share = differ as f64 / (margin.len() / 4) as f64;
        eprintln!("pixels that differ across a metatile edge (64 px strip): {:.2} %", share * 100.0);
        // Roads and areas meet; only labels may differ.
        assert!(share < 0.25, "{share}");
    }

    /// A style file in a fresh directory of its own.
    fn style_file(dir: &Path, name: &str, json: &str) -> PathBuf {
        std::fs::create_dir_all(dir).unwrap();
        let path = dir.join(name);
        std::fs::write(&path, json).unwrap();
        path
    }

    const ACME: &str = r##"{"birdokulo_style": 1, "id": "acme", "extends": "cigno", "background": "#ff00ff",
        "classes": {"water": {"color": "#ff00ff"}}}"##;

    #[test]
    fn style_arguments() {
        assert_eq!(parse_style("acme=a/b.json"), Ok((Some("acme".into()), PathBuf::from("a/b.json"))));
        assert_eq!(parse_style("a/b.json"), Ok((None, PathBuf::from("a/b.json"))));
        // Not a name before the `=`: all of it is the path.
        assert_eq!(parse_style("a/x=b.json"), Ok((None, PathBuf::from("a/x=b.json"))));
        assert_eq!(parse_style("acme="), Ok((None, PathBuf::from("acme="))));
        assert!(valid_name("Acme_2-dark") && !valid_name("") && !valid_name("a b") && !valid_name("ä"));
        assert!(!valid_name(&"a".repeat(MAX_NAME + 1)));
    }

    #[test]
    fn own_themes() {
        let dir = std::env::temp_dir().join(format!("birdokulo-raster-styles-{}", std::process::id()));
        let acme = style_file(&dir, "acme.json", ACME);
        // Extends the style given before it.
        let night = style_file(&dir, "night.json", r#"{"birdokulo_style": 1, "id": "acme-night", "extends": "acme"}"#);
        let themes = Themes::load(&[(None, acme.clone()), (Some("dark".into()), night.clone())]).unwrap();
        assert_eq!(themes.names(), ["cigno", "korvo", "amtlich", "acme", "dark"]);
        assert_eq!(themes.get("acme").map(|t| t.id().to_owned()), Some("acme".into()));
        assert_eq!(themes.get("dark").map(|t| t.id().to_owned()), Some("acme-night".into()));
        assert_eq!(themes.get("korvo").map(|t| t.id().to_owned()), Some("korvo".into()));
        assert!(themes.get("acme-night").is_none() && themes.get("nope").is_none());
        let fails = |styles: &[(Option<String>, PathBuf)]| Themes::load(styles).unwrap_err().to_string();
        // Order matters: `extends` names only styles given before.
        assert!(fails(&[(None, night.clone()), (None, acme.clone())]).contains("extends"));
        // The engine's check: an id is needed, and no built-in one; unknown keys are refused with their path.
        let no_id = style_file(&dir, "no-id.json", r#"{"birdokulo_style": 1, "extends": "cigno"}"#);
        assert!(fails(&[(Some("x".into()), no_id)]).contains("id"));
        let builtin = style_file(&dir, "cigno.json", r#"{"birdokulo_style": 1, "id": "cigno", "extends": "korvo"}"#);
        assert!(fails(&[(None, builtin)]).contains("built-in"));
        let typo =
            style_file(&dir, "typo.json", r#"{"birdokulo_style": 1, "id": "t", "extends": "cigno", "colour": 1}"#);
        assert!(fails(&[(None, typo)]).contains("colour"));
        let broken = style_file(&dir, "broken.json", "{");
        assert!(fails(&[(None, broken)]).contains("JSON"));
        // Names and ids unique, names usable in URLs, files there.
        assert!(fails(&[(None, acme.clone()), (Some("other".into()), acme.clone())]).contains("id \"acme\""));
        assert!(fails(&[(None, acme.clone()), (Some("acme".into()), night.clone())]).contains("taken"));
        assert!(fails(&[(Some("korvo".into()), acme.clone())]).contains("taken"));
        let spaced = style_file(&dir, "spaced.json", r#"{"birdokulo_style": 1, "id": "a b", "extends": "cigno"}"#);
        assert!(fails(&[(None, spaced.clone())]).contains("<name>="));
        assert!(Themes::load(&[(Some("ab".into()), spaced)]).is_ok());
        assert!(fails(&[(None, dir.join("missing.json"))]).contains("missing.json"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// `serve --raster --style`, end to end: the synthetic town's tile drawn on a real adapter through the server's
    /// answer, with a style of one's own (background and water magenta) and with cigno – the pictures differ, the own
    /// one shows its colour, an unknown theme is refused. Like `neighbours_share_their_edge` it needs
    /// `BIRDOKULO_RASTER_TILES` and an adapter (CI: lavapipe), else it is skipped.
    #[test]
    fn draws_with_an_own_style() {
        let Ok(dir) = std::env::var("BIRDOKULO_RASTER_TILES") else {
            eprintln!("skipped: BIRDOKULO_RASTER_TILES not set (a tile set of scripts/render-fixtures.sh)");
            return;
        };
        let styles = std::env::temp_dir().join(format!("birdokulo-raster-own-{}", std::process::id()));
        let acme = style_file(&styles, "acme.json", ACME);
        let themes = Themes::load(&[(Some("brand".into()), acme)]).unwrap();
        let mut server = Server::new(vec![(None, PathBuf::from(&dir))], 60).unwrap();
        server.raster = match Raster::start(16 << 20, false, themes) {
            Ok(r) => Some(r),
            Err(e) => {
                eprintln!("skipped: {e}");
                return;
            }
        };
        let get = |query: &str| {
            let req = Request {
                method: "GET".into(),
                path: "raster/15/17576/10808.png".into(),
                query: query.into(),
                ..Request::default()
            };
            crate::serve::respond(&server, &req).unwrap()
        };
        let magenta = |png: &[u8]| {
            let (_, rgba) = decode(png);
            let n = rgba.chunks(4).filter(|p| p[0] > 230 && p[1] < 40 && p[2] > 230).count();
            n as f64 / (rgba.len() / 4) as f64
        };
        let (own, cigno) = (get("theme=brand"), get("theme=cigno"));
        assert_eq!((own.status, cigno.status), ("200 OK", "200 OK"));
        assert_ne!(own.body, cigno.body);
        let share = magenta(&own.body);
        eprintln!("magenta in the own style's tile: {:.1} %", share * 100.0);
        assert!(share > 0.01 && magenta(&cigno.body) == 0.0, "{share}");
        // Its id is no name of it here; unknown names are refused with the list.
        let r = get("theme=acme");
        assert_eq!(r.status, "400 Bad Request");
        assert!(String::from_utf8_lossy(&r.body).contains("brand"));
        std::fs::remove_dir_all(&styles).unwrap();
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
