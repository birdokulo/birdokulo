// SPDX-License-Identifier: MIT
//! Labels: glyphs rasterised on the CPU (fontdue) into an atlas with a halo channel, laid out on one line, placed
//! by priority without overlaps. The font is embedded – nothing is loaded from elsewhere.

use std::collections::HashMap;

use birdokulo_map_format::Icon;
use fontdue::{Font, FontSettings};

/// Noto Sans (SIL Open Font License 1.1), see `../assets/fonts/`.
static FONT: &[u8] = include_bytes!("../assets/fonts/NotoSans.ttf");

pub const ATLAS_SIZE: u32 = 2048;
/// Halo radius in physical pixels.
const HALO: i32 = 2;

#[derive(Clone, Copy, Debug)]
pub struct Glyph {
    /// Position in the atlas (pixels).
    pub u: u32,
    pub v: u32,
    pub w: u32,
    pub h: u32,
    /// Offset of the bitmap's top-left from the pen position on the baseline.
    pub dx: f32,
    pub dy: f32,
    pub advance: f32,
}

/// The glyph atlas: RGBA8, red = glyph coverage, green = halo coverage. Rows are filled shelf by shelf.
pub struct Atlas {
    font: Font,
    glyphs: HashMap<(char, u32), Glyph>,
    pub pixels: Vec<u8>,
    /// Rows changed since the GPU texture was last updated.
    pub dirty: Option<(u32, u32)>,
    shelf_x: u32,
    shelf_y: u32,
    shelf_h: u32,
    marker_radius: f32,
    /// Grows whenever the atlas starts over: glyph positions kept elsewhere (the host's cluster counts) are stale.
    pub generation: u64,
}

impl std::fmt::Debug for Atlas {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Atlas").field("glyphs", &self.glyphs.len()).finish()
    }
}

impl Default for Atlas {
    fn default() -> Self {
        Self::new(1.0)
    }
}

impl Atlas {
    /// An atlas for a screen with `pixel_ratio` physical pixels per logical pixel (sizes the marker).
    pub fn new(pixel_ratio: f32) -> Atlas {
        let font = Font::from_bytes(FONT, FontSettings::default()).expect("embedded font");
        let mut atlas = Atlas {
            font,
            glyphs: HashMap::new(),
            pixels: vec![0; (ATLAS_SIZE * ATLAS_SIZE * 4) as usize],
            dirty: Some((0, ATLAS_SIZE)),
            shelf_x: 0,
            shelf_y: 0,
            shelf_h: 0,
            marker_radius: 7.0 * pixel_ratio.max(1.0),
            generation: 0,
        };
        atlas.add_marker();
        atlas
    }

    /// The marker is glyph `'\u{0}'` at size 0: a filled circle, its halo the white ring around it.
    fn add_marker(&mut self) {
        let r = self.marker_radius;
        let size = (2.0 * r) as usize + 2;
        let mut coverage = vec![0u8; size * size];
        for y in 0..size {
            for x in 0..size {
                let d = ((x as f32 + 0.5 - size as f32 / 2.0).powi(2) + (y as f32 + 0.5 - size as f32 / 2.0).powi(2))
                    .sqrt();
                coverage[y * size + x] = ((r - d + 0.5).clamp(0.0, 1.0) * 255.0) as u8;
            }
        }
        let halo = (r / 4.0).round() as i32;
        self.insert(('\u{0}', 0), size, size, &coverage, 0.0, 0.0, 0.0, halo);
    }

    pub fn marker(&self) -> Glyph {
        self.glyphs[&('\u{0}', 0)]
    }

    /// The glyph for a character at a size (physical pixels, in quarter pixels), rasterised on first use.
    pub fn glyph(&mut self, c: char, px: f32) -> Option<Glyph> {
        let key = (c, (px * 4.0).round() as u32);
        if let Some(g) = self.glyphs.get(&key) {
            return Some(*g);
        }
        let (m, coverage) = self.font.rasterize(c, px);
        let (dx, dy) = (m.xmin as f32, -(m.ymin as f32 + m.height as f32));
        self.insert(key, m.width, m.height, &coverage, dx, dy, m.advance_width, HALO)
    }

    #[allow(clippy::too_many_arguments)]
    fn insert(
        &mut self,
        key: (char, u32),
        width: usize,
        height: usize,
        coverage: &[u8],
        dx: f32,
        dy: f32,
        advance: f32,
        halo: i32,
    ) -> Option<Glyph> {
        let (w, h) = (width as u32 + 2 * halo as u32, height as u32 + 2 * halo as u32);
        if self.shelf_x + w + 1 > ATLAS_SIZE {
            self.shelf_x = 0;
            self.shelf_y += self.shelf_h + 1;
            self.shelf_h = 0;
        }
        if self.shelf_y + h > ATLAS_SIZE {
            // Full: start over (labels on screen rasterise again on the next frames).
            let marker = self.glyphs.get(&('\u{0}', 0)).copied();
            self.glyphs.clear();
            self.pixels.fill(0);
            self.shelf_x = 0;
            self.shelf_y = 0;
            self.shelf_h = 0;
            self.dirty = Some((0, ATLAS_SIZE));
            self.generation += 1;
            if marker.is_some() {
                self.add_marker();
            }
            return None;
        }
        let (u, v) = (self.shelf_x, self.shelf_y);
        self.shelf_x += w + 1;
        self.shelf_h = self.shelf_h.max(h);
        for y in 0..h as i32 {
            for x in 0..w as i32 {
                let at = |gx: i32, gy: i32| -> u8 {
                    if gx < 0 || gy < 0 || gx >= width as i32 || gy >= height as i32 {
                        0
                    } else {
                        coverage[gy as usize * width + gx as usize]
                    }
                };
                let (gx, gy) = (x - halo, y - halo);
                let mut halo_value = 0u8;
                for oy in -halo..=halo {
                    for ox in -halo..=halo {
                        if ox * ox + oy * oy <= halo * halo + 1 {
                            halo_value = halo_value.max(at(gx + ox, gy + oy));
                        }
                    }
                }
                let i = (((v + y as u32) * ATLAS_SIZE + u + x as u32) * 4) as usize;
                self.pixels[i] = at(gx, gy);
                self.pixels[i + 1] = halo_value;
                self.pixels[i + 2] = 0;
                self.pixels[i + 3] = 255;
            }
        }
        self.dirty = Some(match self.dirty {
            Some((a, b)) => (a.min(v), b.max(v + h)),
            None => (v, v + h),
        });
        let glyph = Glyph { u, v, w, h, dx: dx - halo as f32, dy: dy - halo as f32, advance };
        self.glyphs.insert(key, glyph);
        Some(glyph)
    }

    /// A part of a point-of-interest symbol at a size (physical pixels): its background (a disc or a rounded
    /// square, with a halo) or the symbol on it (no halo). Drawn here from simple shapes – no icon font.
    pub fn icon(&mut self, icon: Icon, part: IconPart, px: f32) -> Option<Glyph> {
        let c = char::from_u32(0xE000 + 0x100 * part as u32 + icon as u32)?;
        let key = (c, (px * 4.0).round() as u32);
        if let Some(g) = self.glyphs.get(&key) {
            return Some(*g);
        }
        let size = px.round().max(4.0) as usize;
        let coverage = icon_coverage(icon, part, size);
        let halo = if part == IconPart::Background { HALO } else { 0 };
        let half = size as f32 / 2.0;
        self.insert(key, size, size, &coverage, -half, -half, size as f32, halo)
    }

    pub fn kern(&self, a: char, b: char, px: f32) -> f32 {
        self.font.horizontal_kern(a, b, px).unwrap_or(0.0)
    }
}

/// The two parts of a point-of-interest symbol.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IconPart {
    Background = 0,
    Symbol = 1,
}

/// Whether the icon is drawn on a disc (else on a rounded square).
fn on_disc(icon: Icon) -> bool {
    matches!(
        icon,
        Icon::Stop
            | Icon::Church
            | Icon::Worship
            | Icon::Museum
            | Icon::Park
            | Icon::Food
            | Icon::Cafe
            | Icon::Shop
            | Icon::Hotel
            | Icon::Culture
            | Icon::Attraction
            | Icon::Sport
    )
}

/// Coverage (0–255) of an icon part, `size` × `size` pixels, 4 × 4 samples per pixel. Shapes are described in
/// `u, v` from -1 to 1 (v pointing down).
fn icon_coverage(icon: Icon, part: IconPart, size: usize) -> Vec<u8> {
    let rect = |u: f32, v: f32, u0: f32, v0: f32, u1: f32, v1: f32| u >= u0 && u <= u1 && v >= v0 && v <= v1;
    let disc = |u: f32, v: f32, cu: f32, cv: f32, r: f32| (u - cu).powi(2) + (v - cv).powi(2) <= r * r;
    // Triangle with apex (0, top) and base from (-w, bottom) to (w, bottom).
    let roof = |u: f32, v: f32, top: f32, bottom: f32, w: f32| {
        v >= top && v <= bottom && u.abs() <= w * (v - top) / (bottom - top)
    };
    let inside = |u: f32, v: f32| -> bool {
        if part == IconPart::Background {
            return if on_disc(icon) {
                disc(u, v, 0.0, 0.0, 0.98)
            } else {
                let (du, dv) = ((u.abs() - 0.62).max(0.0), (v.abs() - 0.62).max(0.0));
                du * du + dv * dv <= 0.36 * 0.36
            };
        }
        match icon {
            Icon::None => false,
            // A train seen from the front: body with a window, two wheels.
            Icon::Station | Icon::Halt => {
                (rect(u, v, -0.42, -0.62, 0.42, 0.32) && !rect(u, v, -0.27, -0.47, 0.27, -0.1))
                    || rect(u, v, -0.38, 0.42, -0.18, 0.64)
                    || rect(u, v, 0.18, 0.42, 0.38, 0.64)
            }
            // The "H" of German bus and tram stop signs.
            Icon::Stop => {
                rect(u, v, -0.42, -0.55, -0.2, 0.55)
                    || rect(u, v, 0.2, -0.55, 0.42, 0.55)
                    || rect(u, v, -0.42, -0.1, 0.42, 0.1)
            }
            // A house with a door.
            Icon::School => {
                (roof(u, v, -0.68, -0.08, 0.62) || rect(u, v, -0.45, -0.1, 0.45, 0.6))
                    && !rect(u, v, -0.12, 0.2, 0.12, 0.6)
            }
            Icon::Hospital | Icon::Pharmacy => {
                rect(u, v, -0.19, -0.62, 0.19, 0.62) || rect(u, v, -0.62, -0.19, 0.62, 0.19)
            }
            // A building with a tower.
            Icon::TownHall => {
                rect(u, v, -0.55, -0.05, 0.55, 0.62) && !rect(u, v, -0.1, 0.25, 0.1, 0.62)
                    || rect(u, v, -0.17, -0.6, 0.17, -0.05)
                    || roof(u, v, -0.78, -0.6, 0.24)
            }
            Icon::Church => rect(u, v, -0.12, -0.68, 0.12, 0.68) || rect(u, v, -0.45, -0.36, 0.45, -0.14),
            Icon::Worship => disc(u, v, 0.0, 0.0, 0.36),
            // A temple front: pediment, three columns, base.
            Icon::Museum => {
                roof(u, v, -0.62, -0.25, 0.6)
                    || rect(u, v, -0.5, -0.18, -0.32, 0.38)
                    || rect(u, v, -0.09, -0.18, 0.09, 0.38)
                    || rect(u, v, 0.32, -0.18, 0.5, 0.38)
                    || rect(u, v, -0.6, 0.44, 0.6, 0.58)
            }
            // A tree: crown and trunk.
            Icon::Park => disc(u, v, 0.0, -0.18, 0.46) || rect(u, v, -0.09, 0.1, 0.09, 0.66),
            // Fork and knife.
            Icon::Food => {
                rect(u, v, -0.5, -0.6, -0.42, -0.18)
                    || rect(u, v, -0.36, -0.6, -0.28, -0.18)
                    || rect(u, v, -0.22, -0.6, -0.14, -0.18)
                    || rect(u, v, -0.5, -0.2, -0.14, -0.08)
                    || rect(u, v, -0.38, -0.08, -0.26, 0.62)
                    || (rect(u, v, 0.16, -0.6, 0.42, 0.04) && disc(u, v, 0.16, -0.1, 0.52))
                    || rect(u, v, 0.22, 0.0, 0.36, 0.62)
            }
            // A cup with a handle on a saucer.
            Icon::Cafe => {
                rect(u, v, -0.5, -0.3, 0.26, 0.32)
                    || (disc(u, v, 0.3, 0.0, 0.24) && !disc(u, v, 0.3, 0.0, 0.12))
                    || rect(u, v, -0.62, 0.42, 0.5, 0.54)
            }
            // A shopping bag with its handle.
            Icon::Shop => {
                rect(u, v, -0.48, -0.18, 0.48, 0.6)
                    || (disc(u, v, 0.0, -0.2, 0.32) && !disc(u, v, 0.0, -0.2, 0.19) && v < -0.18)
            }
            // A bed: headboard, pillow, mattress, foot.
            Icon::Hotel => {
                rect(u, v, -0.62, -0.5, -0.48, 0.55)
                    || disc(u, v, -0.26, -0.12, 0.15)
                    || rect(u, v, -0.48, 0.02, 0.62, 0.26)
                    || rect(u, v, 0.48, 0.26, 0.62, 0.55)
            }
            // A note.
            Icon::Culture => {
                disc(u, v, -0.18, 0.36, 0.22)
                    || rect(u, v, -0.02, -0.62, 0.1, 0.36)
                    || rect(u, v, 0.1, -0.62, 0.42, -0.42)
            }
            // A five-pointed star (edges bent a little: radius linear in the angle between points).
            Icon::Attraction => {
                let a = u.atan2(-v).rem_euclid(std::f32::consts::TAU / 5.0) / (std::f32::consts::TAU / 5.0);
                let r = 0.7 + (0.3 - 0.7) * (1.0 - (2.0 * a - 1.0).abs());
                u * u + (v + 0.04) * (v + 0.04) <= r * r
            }
            // A mortarboard with its tassel.
            Icon::University => {
                (u.abs() / 0.72 + (v + 0.2).abs() / 0.3 <= 1.0)
                    || rect(u, v, -0.36, -0.05, 0.36, 0.34)
                    || rect(u, v, 0.52, -0.2, 0.6, 0.36)
            }
            // A ball with its seams.
            Icon::Sport => disc(u, v, 0.0, 0.0, 0.56) && !rect(u, v, -1.0, -0.05, 1.0, 0.05) && u.abs() > 0.05,
            // A shield.
            Icon::Police => {
                rect(u, v, -0.46, -0.62, 0.46, 0.08)
                    || ((0.08..=0.66).contains(&v) && u.abs() <= 0.46 * (0.66 - v) / 0.58)
            }
        }
    };
    let mut out = vec![0u8; size * size];
    for y in 0..size {
        for x in 0..size {
            let mut hits = 0;
            for sy in 0..4 {
                for sx in 0..4 {
                    let u = ((x as f32 + (sx as f32 + 0.5) / 4.0) / size as f32) * 2.0 - 1.0;
                    let v = ((y as f32 + (sy as f32 + 0.5) / 4.0) / size as f32) * 2.0 - 1.0;
                    hits += inside(u, v) as u32;
                }
            }
            out[y * size + x] = (hits * 255 / 16) as u8;
        }
    }
    out
}

/// A vertex of a label quad: position (physical pixels), atlas position (pixels), text and halo colour.
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct TextVertex {
    pub pos: [f32; 2],
    pub uv: [f32; 2],
    pub color: [u8; 4],
    pub halo: [u8; 4],
}

pub const TEXT_VERTEX_LEN: usize = 24;

impl TextVertex {
    pub fn write(&self, out: &mut Vec<u8>) {
        for f in self.pos.iter().chain(&self.uv) {
            out.extend_from_slice(&f.to_le_bytes());
        }
        out.extend_from_slice(&self.color);
        out.extend_from_slice(&self.halo);
    }
}

/// The glyphs of one line of text with their pen positions, and its width.
pub fn shape(atlas: &mut Atlas, text: &str, px: f32, spacing: f32) -> (Vec<(f32, Glyph)>, f32) {
    let mut glyphs = Vec::new();
    let mut pen = 0.0f32;
    let mut prev: Option<char> = None;
    for c in text.chars() {
        if let Some(p) = prev {
            pen += atlas.kern(p, c, px);
        }
        let Some(g) = atlas.glyph(c, px) else { continue };
        glyphs.push((pen, g));
        pen += g.advance + spacing;
        prev = Some(c);
    }
    (glyphs, (pen - spacing).max(0.0))
}

/// How far an italic label leans: horizontal shift per unit of height above the baseline (about 12°, the angle of
/// Noto Sans Italic; the oblique is drawn from the upright face, the only one embedded).
pub const SLANT: f32 = 0.21;

/// Quads (six vertices each) for one line of text centred on `(x, y)`, and its bounding box.
#[allow(clippy::too_many_arguments)]
pub fn layout(
    atlas: &mut Atlas,
    text: &str,
    px: f32,
    spacing: f32,
    x: f32,
    y: f32,
    color: [u8; 4],
    halo: [u8; 4],
) -> (Vec<TextVertex>, [f32; 4]) {
    layout_slanted(atlas, text, px, spacing, x, y, color, halo, 0.0)
}

/// As [`layout`], with the glyphs leaning right by `slant` (0 upright, [`SLANT`] italic).
#[allow(clippy::too_many_arguments)]
pub fn layout_slanted(
    atlas: &mut Atlas,
    text: &str,
    px: f32,
    spacing: f32,
    x: f32,
    y: f32,
    color: [u8; 4],
    halo: [u8; 4],
    slant: f32,
) -> (Vec<TextVertex>, [f32; 4]) {
    let (glyphs, width) = shape(atlas, text, px, spacing);
    let (left, baseline) = ((x - width / 2.0).round(), (y + px * 0.35).round());
    let mut out = Vec::with_capacity(glyphs.len() * 6);
    for (pen, g) in glyphs {
        if g.w == 0 || g.h == 0 {
            continue;
        }
        let x0 = left + pen.round() + g.dx;
        let y0 = baseline + g.dy;
        let (x1, y1) = (x0 + g.w as f32, y0 + g.h as f32);
        if slant == 0.0 {
            quad(&mut out, [x0, y0, x1, y1], g, color, halo);
        } else {
            let lean = |y: f32| (baseline - y) * slant;
            let c = [[x0 + lean(y0), y0], [x1 + lean(y0), y0], [x0 + lean(y1), y1], [x1 + lean(y1), y1]];
            quad_at(&mut out, c, g, color, halo);
        }
    }
    let bbox = [left - 2.0, baseline - px * 0.95, left + width + 2.0, baseline + px * 0.3];
    (out, bbox)
}

/// A glyph quad with its corners anywhere (top-left, top-right, bottom-left, bottom-right): text along a line.
pub fn quad_at(out: &mut Vec<TextVertex>, c: [[f32; 2]; 4], g: Glyph, color: [u8; 4], halo: [u8; 4]) {
    let (u0, v0, u1, v1) = (g.u as f32, g.v as f32, (g.u + g.w) as f32, (g.v + g.h) as f32);
    let v = |p: [f32; 2], u, w| TextVertex { pos: p, uv: [u, w], color, halo };
    let (a, b, cc, d) = (v(c[0], u0, v0), v(c[1], u1, v0), v(c[2], u0, v1), v(c[3], u1, v1));
    out.extend_from_slice(&[a, b, cc, b, d, cc]);
}

pub fn quad(out: &mut Vec<TextVertex>, r: [f32; 4], g: Glyph, color: [u8; 4], halo: [u8; 4]) {
    let (u0, v0, u1, v1) = (g.u as f32, g.v as f32, (g.u + g.w) as f32, (g.v + g.h) as f32);
    let v = |x, y, u, w| TextVertex { pos: [x, y], uv: [u, w], color, halo };
    let (a, b, c, d) = (v(r[0], r[1], u0, v0), v(r[2], r[1], u1, v0), v(r[0], r[3], u0, v1), v(r[2], r[3], u1, v1));
    out.extend_from_slice(&[a, b, c, b, d, c]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lays_out_umlauts() {
        let mut atlas = Atlas::new(2.0);
        let (quads, bbox) = layout(&mut atlas, "Müncheberg", 16.0, 0.0, 100.0, 100.0, [0; 4], [255; 4]);
        assert_eq!(quads.len(), 10 * 6);
        assert!(bbox[2] - bbox[0] > 60.0 && bbox[2] - bbox[0] < 110.0);
        assert!(atlas.glyph('ß', 16.0).is_some());
    }

    #[test]
    fn italic_leans_right() {
        let mut atlas = Atlas::new(1.0);
        let (upright, _) = layout(&mut atlas, "l", 20.0, 0.0, 50.0, 50.0, [0; 4], [255; 4]);
        let (italic, _) = layout_slanted(&mut atlas, "l", 20.0, 0.0, 50.0, 50.0, [0; 4], [255; 4], SLANT);
        // Vertices: top left, top right, bottom left, …: the top moves right, the bottom (below the baseline) left.
        assert!(italic[0].pos[0] > upright[0].pos[0] + 2.0);
        assert!(italic[2].pos[0] < upright[2].pos[0] + 1.0);
        assert_eq!(italic[0].uv, upright[0].uv);
    }

    #[test]
    fn icons_have_shape() {
        let mut atlas = Atlas::new(2.0);
        for icon in Icon::ALL.into_iter().skip(1) {
            let full = icon_coverage(icon, IconPart::Background, 32).iter().filter(|c| **c == 255).count();
            let symbol = icon_coverage(icon, IconPart::Symbol, 32).iter().filter(|c| **c == 255).count();
            assert!(full > 600 && symbol > 40 && symbol < full, "{icon:?}: {full} {symbol}");
            assert!(atlas.icon(icon, IconPart::Symbol, 32.0).is_some());
        }
    }
}
