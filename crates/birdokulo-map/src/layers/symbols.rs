// SPDX-License-Identifier: MIT
//! Symbols the host registers by id: an image (RGBA, with its pixel ratio) or a simple shape drawn here (with 4 × 4
//! samples per pixel, at the map's pixel ratio). They live in one RGBA atlas (premultiplied alpha) the point
//! shader samples; a shape whose fill is fully transparent takes each feature's colour instead (its fill and outline
//! coverage are kept apart in the red and green channels).

use std::collections::HashMap;

/// Side of the symbol atlas in pixels.
pub const ATLAS: u32 = 1024;
/// Largest side of one symbol in pixels.
const MAX_SIDE: u32 = 256;

/// The shapes the engine draws itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Circle = 0,
    Square = 1,
    Triangle = 2,
    Diamond = 3,
    Pin = 4,
    Star = 5,
    Cross = 6,
}

impl Shape {
    pub fn from_code(code: u32) -> Option<Shape> {
        use Shape::*;
        [Circle, Square, Triangle, Diamond, Pin, Star, Cross].get(code as usize).copied()
    }
}

#[derive(Clone, Debug)]
enum Source {
    Image { rgba: Vec<u8>, width: u32, height: u32, ratio: f32 },
    Shape { shape: Shape, size: f32, fill: [u8; 4], stroke: [u8; 4], stroke_width: f32 },
}

/// A symbol in the atlas.
#[derive(Clone, Copy, Debug)]
pub struct Symbol {
    /// Atlas pixels `x0, y0, x1, y1`.
    pub uv: [f32; 4],
    /// Size in logical pixels.
    pub size: [f32; 2],
    /// Takes the feature's colour (fill) and the layer's outline colour.
    pub tint: bool,
}

#[derive(Debug)]
pub struct Symbols {
    sources: HashMap<u32, Source>,
    placed: HashMap<u32, Symbol>,
    pub pixels: Vec<u8>,
    /// Rows of the atlas changed since the last upload.
    pub dirty: Option<(u32, u32)>,
    /// Grows whenever a symbol is added, removed or moves in the atlas (point layers drawn from buffers of their
    /// own write their symbols again).
    pub rev: u64,
    shelf: (u32, u32, u32),
    ratio: f32,
}

impl Default for Symbols {
    fn default() -> Self {
        Symbols {
            sources: HashMap::new(),
            placed: HashMap::new(),
            pixels: vec![0; (ATLAS * ATLAS * 4) as usize],
            dirty: None,
            rev: 0,
            shelf: (0, 0, 0),
            ratio: 1.0,
        }
    }
}

fn inside_polygon(poly: &[(f32, f32)], x: f32, y: f32) -> bool {
    let mut inside = false;
    let mut j = poly.len() - 1;
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[j]);
        if (a.1 > y) != (b.1 > y) && x < (b.0 - a.0) * (y - a.1) / (b.1 - a.1) + a.0 {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// Whether a point (`-1..1`, y down) lies in a shape.
fn inside(shape: Shape, x: f32, y: f32) -> bool {
    match shape {
        Shape::Circle => x * x + y * y <= 1.0,
        Shape::Square => x.abs() <= 0.88 && y.abs() <= 0.88,
        Shape::Triangle => inside_polygon(&[(0.0, -0.95), (0.98, 0.75), (-0.98, 0.75)], x, y),
        Shape::Diamond => x.abs() + y.abs() <= 1.0,
        Shape::Pin => {
            x * x + (y + 0.32).powi(2) <= 0.66 * 0.66 || inside_polygon(&[(-0.57, 0.0), (0.57, 0.0), (0.0, 1.0)], x, y)
        }
        Shape::Star => {
            let star: Vec<(f32, f32)> = (0..10)
                .map(|i| {
                    let a = std::f32::consts::PI * i as f32 / 5.0 - std::f32::consts::FRAC_PI_2;
                    let r = if i % 2 == 0 { 1.0 } else { 0.45 };
                    (r * a.cos(), r * a.sin() + 0.08)
                })
                .collect();
            inside_polygon(&star, x, y)
        }
        Shape::Cross => (x.abs() <= 0.32 && y.abs() <= 0.95) || (y.abs() <= 0.32 && x.abs() <= 0.95),
    }
}

/// Fill and outline coverage (`0..1` each) of a shape of `side` pixels with an outline `stroke` pixels wide.
fn coverage(shape: Shape, side: u32, stroke: f32) -> Vec<(f32, f32)> {
    let half = side as f32 / 2.0;
    let shrink = 1.0 + stroke / (half - 1.0).max(1.0);
    let mut out = Vec::with_capacity((side * side) as usize);
    for py in 0..side {
        for px in 0..side {
            let (mut outer, mut inner) = (0u32, 0u32);
            for sy in 0..4 {
                for sx in 0..4 {
                    let x = (px as f32 + (sx as f32 + 0.5) / 4.0 - half) / (half - 1.0);
                    let y = (py as f32 + (sy as f32 + 0.5) / 4.0 - half) / (half - 1.0);
                    if inside(shape, x, y) {
                        outer += 1;
                        inner += inside(shape, x * shrink, y * shrink) as u32;
                    }
                }
            }
            out.push((inner as f32 / 16.0, (outer - inner) as f32 / 16.0));
        }
    }
    out
}

impl Symbols {
    /// The map's pixel ratio: shapes are drawn again at it.
    pub fn set_ratio(&mut self, ratio: f32) {
        if (ratio - self.ratio).abs() > 1e-3 {
            self.ratio = ratio;
            self.repack();
        }
    }

    pub fn get(&self, id: u32) -> Option<&Symbol> {
        self.placed.get(&id)
    }

    /// An image of `width` × `height` pixels, RGBA with straight alpha, drawn at `ratio` pixels per logical pixel.
    pub fn add_image(&mut self, id: u32, rgba: &[u8], width: u32, height: u32, ratio: f32) -> Result<(), String> {
        if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE {
            return Err(format!("an image symbol is 1 to {MAX_SIDE} pixels wide and high"));
        }
        if rgba.len() != (width * height * 4) as usize {
            return Err(format!("expected {} bytes of RGBA, found {}", width * height * 4, rgba.len()));
        }
        if !(ratio.is_finite() && ratio > 0.0) {
            return Err("the pixel ratio must be above 0".into());
        }
        self.sources.insert(id, Source::Image { rgba: rgba.to_vec(), width, height, ratio });
        self.place(id)
    }

    /// A shape `size` logical pixels across, filled and outlined (RGBA bytes; a fill with alpha 0 takes the
    /// feature's colour, the outline then the layer's stroke colour).
    pub fn add_shape(
        &mut self,
        id: u32,
        shape: Shape,
        size: f32,
        fill: [u8; 4],
        stroke: [u8; 4],
        stroke_width: f32,
    ) -> Result<(), String> {
        if !(size.is_finite() && (2.0..=128.0).contains(&size)) {
            return Err("a shape is 2 to 128 logical pixels across".into());
        }
        let stroke_width = if stroke_width.is_finite() { stroke_width.clamp(0.0, size / 3.0) } else { 0.0 };
        self.sources.insert(id, Source::Shape { shape, size, fill, stroke, stroke_width });
        self.place(id)
    }

    pub fn remove(&mut self, id: u32) -> bool {
        self.rev += 1;
        self.placed.remove(&id);
        self.sources.remove(&id).is_some()
    }

    /// Draws a symbol into the atlas; when it is full, all of them again from the start.
    fn place(&mut self, id: u32) -> Result<(), String> {
        self.rev += 1;
        if self.try_place(id) {
            return Ok(());
        }
        self.repack();
        if self.placed.contains_key(&id) {
            Ok(())
        } else {
            self.sources.remove(&id);
            Err("the symbol atlas is full".into())
        }
    }

    fn repack(&mut self) {
        self.rev += 1;
        self.placed.clear();
        self.pixels.fill(0);
        self.shelf = (0, 0, 0);
        self.dirty = Some((0, ATLAS));
        let mut ids: Vec<u32> = self.sources.keys().copied().collect();
        ids.sort();
        for id in ids {
            self.try_place(id);
        }
    }

    fn alloc(&mut self, w: u32, h: u32) -> Option<(u32, u32)> {
        let (mut x, mut y, mut row) = self.shelf;
        if x + w + 1 > ATLAS {
            (x, y, row) = (0, y + row + 1, 0);
        }
        if y + h + 1 > ATLAS {
            return None;
        }
        self.shelf = (x + w + 1, y, row.max(h));
        Some((x, y))
    }

    fn try_place(&mut self, id: u32) -> bool {
        let Some(source) = self.sources.get(&id).cloned() else { return false };
        let (w, h, size, tint, pixels) = match source {
            Source::Image { rgba, width, height, ratio } => {
                let premultiplied: Vec<u8> = rgba
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .flat_map(|p| {
                        let a = p[3] as u32;
                        [
                            (p[0] as u32 * a / 255) as u8,
                            (p[1] as u32 * a / 255) as u8,
                            (p[2] as u32 * a / 255) as u8,
                            p[3],
                        ]
                    })
                    .collect();
                (width, height, [width as f32 / ratio, height as f32 / ratio], false, premultiplied)
            }
            Source::Shape { shape, size, fill, stroke, stroke_width } => {
                let side = ((size * self.ratio).ceil() as u32).clamp(2, MAX_SIDE);
                let cover = coverage(shape, side, stroke_width * self.ratio);
                let tint = fill[3] == 0;
                let pixels: Vec<u8> = cover
                    .iter()
                    .flat_map(|&(f, s)| {
                        if tint {
                            return [
                                (f * 255.0).round() as u8,
                                (s * 255.0).round() as u8,
                                0,
                                ((f + s) * 255.0).round() as u8,
                            ];
                        }
                        let a = |c: [u8; 4], k: f32| c[3] as f32 / 255.0 * k;
                        let (af, as_) = (a(fill, f), a(stroke, s));
                        let ch = |i: usize| ((fill[i] as f32 * af + stroke[i] as f32 * as_).round().min(255.0)) as u8;
                        [ch(0), ch(1), ch(2), ((af + as_) * 255.0).round().min(255.0) as u8]
                    })
                    .collect();
                (side, side, [side as f32 / self.ratio; 2], tint, pixels)
            }
        };
        let Some((x, y)) = self.alloc(w, h) else { return false };
        for row in 0..h {
            let at = (((y + row) * ATLAS + x) * 4) as usize;
            self.pixels[at..at + (w * 4) as usize]
                .copy_from_slice(&pixels[(row * w * 4) as usize..((row + 1) * w * 4) as usize]);
        }
        self.dirty = Some(self.dirty.map_or((y, y + h), |(a, b)| (a.min(y), b.max(y + h))));
        let uv = [x as f32, y as f32, (x + w) as f32, (y + h) as f32];
        self.placed.insert(id, Symbol { uv, size, tint });
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shapes_and_images_are_placed() {
        let mut s = Symbols::default();
        s.set_ratio(2.0);
        for code in 0..7 {
            let shape = Shape::from_code(code).unwrap();
            s.add_shape(code, shape, 16.0, [255, 0, 0, 255], [255, 255, 255, 255], 1.5).unwrap();
            let c = coverage(shape, 32, 3.0);
            let fill = c.iter().filter(|p| p.0 > 0.99).count();
            let line = c.iter().filter(|p| p.1 > 0.5).count();
            assert!(fill > 100 && line > 30, "{shape:?}: {fill} {line}");
        }
        assert!(Shape::from_code(7).is_none());
        let sym = *s.get(4).unwrap();
        assert_eq!(sym.size, [16.0, 16.0]);
        assert!(!sym.tint);
        s.add_shape(9, Shape::Circle, 10.0, [0; 4], [0, 0, 0, 255], 1.0).unwrap();
        assert!(s.get(9).unwrap().tint);
        assert!(s.add_image(10, &[255; 8 * 4 * 4], 8, 4, 2.0).is_ok());
        assert_eq!(s.get(10).unwrap().size, [4.0, 2.0]);
        assert!(s.add_image(11, &[0; 3], 8, 4, 2.0).is_err());
        // A new pixel ratio draws the shapes again, keeping their logical size.
        s.set_ratio(3.0);
        assert_eq!(s.get(4).unwrap().size, [16.0, 16.0]);
        assert_eq!(s.get(4).unwrap().uv[2] - s.get(4).unwrap().uv[0], 48.0);
        assert!(s.remove(10) && s.get(10).is_none());
        // Full: 256-pixel images fill the atlas after 9 or so; the error says so.
        let big = vec![0u8; 256 * 256 * 4];
        let errors = (100..130).filter(|i| s.add_image(*i, &big, 256, 256, 1.0).is_err()).count();
        assert!(errors > 10);
    }
}
