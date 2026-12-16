// SPDX-License-Identifier: AGPL-3.0-or-later
//! Tiles into character cells (`docs/tui.md`, "Drawing"). Everything is first drawn into a raster of 2 × 4 dots per
//! cell – areas, buildings, and lines as wide as the theme makes them, with their casings – and each cell then
//! becomes a character: the two colours that matter most in it and the block character for their pattern
//! (quadrants, sextants or octants); without colours thin lines are Braille dots. Names are text over it.
//! No I/O and no terminal here: tiles and a view in, a grid of cells out – so it is tested on its own.

use birdokulo_map::Theme;
use birdokulo_map::style::label_priority;
use birdokulo_map_format::{Class, EXTENT, Icon, Tile, TileId};
use unicode_width::UnicodeWidthStr;

use super::glyphs::{OCTANTS, SEXTANTS};

/// Logical pixels across one cell: a 256-pixel tile is 32 columns wide, so a zoom level shows about as much as the
/// GPU map does on a screen of the terminal's size.
pub const CELL_PIXELS: f64 = 8.0;
/// Tile pixels at zoom 0.
const WORLD_PIXELS: f64 = 256.0;

/// An sRGB colour.
pub type Rgb = [u8; 3];

/// One cell: a character with its colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Cell {
    pub ch: char,
    pub fg: Rgb,
    pub bg: Rgb,
}

/// What is shown: the centre in world coordinates (`0..1`, Web Mercator), the zoom, the size in cells and how
/// much higher a cell is than wide.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub x: f64,
    pub y: f64,
    pub zoom: f64,
    pub cols: u16,
    pub rows: u16,
    pub aspect: f64,
}

impl View {
    /// World units per cell, across and down.
    fn cell_world(&self) -> (f64, f64) {
        let w = CELL_PIXELS / (WORLD_PIXELS * self.zoom.exp2());
        (w, w * self.aspect)
    }

    /// A world point in cells (fractional; `0, 0` the top left corner of the grid).
    pub fn to_cell(&self, x: f64, y: f64) -> (f64, f64) {
        let (cw, ch) = self.cell_world();
        ((x - self.x) / cw + f64::from(self.cols) / 2.0, (y - self.y) / ch + f64::from(self.rows) / 2.0)
    }

    /// The world point at a cell position.
    pub fn to_world(&self, col: f64, row: f64) -> (f64, f64) {
        let (cw, ch) = self.cell_world();
        (self.x + (col - f64::from(self.cols) / 2.0) * cw, self.y + (row - f64::from(self.rows) / 2.0) * ch)
    }

    /// The world rectangle shown: `x0, y0, x1, y1`.
    pub fn world_bounds(&self) -> [f64; 4] {
        let (x0, y0) = self.to_world(0.0, 0.0);
        let (x1, y1) = self.to_world(f64::from(self.cols), f64::from(self.rows));
        [x0, y0, x1, y1]
    }

    /// The tiles of level `z` that cover the view.
    pub fn tiles(&self, z: u8) -> Vec<TileId> {
        let n = 1u32 << z;
        let [x0, y0, x1, y1] = self.world_bounds();
        // The first tile a coordinate touches, and the last (a view that ends on a tile's edge does not need the next).
        let first = |v: f64| (v * f64::from(n)).floor().clamp(0.0, f64::from(n - 1)) as u32;
        let last = |v: f64| ((v * f64::from(n)).ceil() - 1.0).clamp(0.0, f64::from(n - 1)) as u32;
        let mut out = Vec::new();
        for ty in first(y0)..=last(y1) {
            for tx in first(x0)..=last(x1) {
                out.push(TileId::new(z, tx, ty));
            }
        }
        out
    }
}

/// The block characters a cell is drawn with: how finely an area's edge is shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Glyphs {
    /// 2 × 2 (`▘ ▚ ▟ …`): in every font.
    #[default]
    Quadrants,
    /// 2 × 3 (Unicode 13): in most terminals that draw block characters themselves, and many fonts.
    Sextants,
    /// 2 × 4 (Unicode 16): the full resolution; drawn by few terminals yet (`drawn_by`).
    Octants,
}

impl Glyphs {
    pub fn parse(s: &str) -> Option<Glyphs> {
        match s {
            "quadrants" | "quadrant" | "4" => Some(Glyphs::Quadrants),
            "sextants" | "sextant" | "6" => Some(Glyphs::Sextants),
            "octants" | "octant" | "8" => Some(Glyphs::Octants),
            _ => None,
        }
    }

    /// The finest a terminal draws itself, independent of its font, by its answer to XTVERSION (`ask::version`) –
    /// from each terminal's source and changelog, checked 2026-12-16: octants kitty from 0.40, Ghostty from 1.1.1,
    /// foot from 1.20, VTE from 0.78, Rio; sextants kitty from 0.19, Ghostty, WezTerm, foot from 1.7, iTerm2,
    /// Konsole, VTE from 0.60, contour. Others (xterm, xterm.js, tmux, which answers for itself; Alacritty and Windows
    /// Terminal, which do not answer) quadrants, which every font has.
    pub fn drawn_by(version: &str) -> Glyphs {
        // The first run of digits and dots after `from`, as numbers: "kitty(0.40.1)" → [0, 40, 1].
        let numbers = |from: usize| -> Vec<u32> {
            let rest = &version[from..];
            let start = rest.find(|c: char| c.is_ascii_digit()).unwrap_or(rest.len());
            rest[start..]
                .split(|c: char| !c.is_ascii_digit() && c != '.')
                .next()
                .unwrap_or("")
                .split('.')
                .map_while(|n| n.parse().ok())
                .collect()
        };
        let lower = version.to_ascii_lowercase();
        let name_len = lower.find(['(', ' ']).unwrap_or(lower.len());
        let (name, v) = (&lower[..name_len], numbers(name_len));
        let at_least = |want: &[u32]| v.as_slice() >= want;
        match name {
            "kitty" if at_least(&[0, 40]) => Glyphs::Octants,
            "kitty" if at_least(&[0, 19]) => Glyphs::Sextants,
            "ghostty" if at_least(&[1, 1, 1]) => Glyphs::Octants,
            "ghostty" => Glyphs::Sextants,
            "foot" if at_least(&[1, 20]) => Glyphs::Octants,
            "foot" if at_least(&[1, 7]) => Glyphs::Sextants,
            // VTE(n): n = (major · 100 + minor) · 100 + micro.
            "vte" if at_least(&[7800]) => Glyphs::Octants,
            "vte" if at_least(&[6000]) => Glyphs::Sextants,
            "rio" => Glyphs::Octants,
            "wezterm" | "iterm2" | "konsole" | "contour" => Glyphs::Sextants,
            _ => Glyphs::Quadrants,
        }
    }

    /// The next, for a key that switches them.
    pub fn next(self) -> Glyphs {
        match self {
            Glyphs::Quadrants => Glyphs::Sextants,
            Glyphs::Sextants => Glyphs::Octants,
            Glyphs::Octants => Glyphs::Quadrants,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Glyphs::Quadrants => "quadrants",
            Glyphs::Sextants => "sextants",
            Glyphs::Octants => "octants",
        }
    }

    /// The character for a pattern of 2 × 4 dots (bit `row * 2 + column`).
    fn char(self, mask: u8) -> char {
        // Rows of the 2 × 4 dots joined into fewer rows: a part is set where any of its dots is (the pattern is the
        // smaller of a cell's two colours, so thin things stay).
        let row = |r: u8| (mask >> (2 * r)) & 0b11;
        match self {
            Glyphs::Octants => OCTANTS[usize::from(mask)],
            Glyphs::Sextants => SEXTANTS[usize::from(row(0) | (row(1) | row(2)) << 2 | row(3) << 4)],
            Glyphs::Quadrants => QUADRANTS[usize::from(row(0) | row(1) | (row(2) | row(3)) << 2)],
        }
    }
}

/// 2 × 2 patterns (bit `row * 2 + column`).
const QUADRANTS: [char; 16] = [' ', '▘', '▝', '▀', '▖', '▌', '▞', '▛', '▗', '▚', '▐', '▜', '▄', '▙', '▟', '█'];

/// How the map is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Look {
    /// Colour fields in block characters (`glyphs`): close to the GPU map.
    #[default]
    Blocks,
    /// Characters as a drawn map: areas as patterns (`~` water, `♣` forest, `▒` buildings) on their colour, roads in
    /// box-drawing lines (double, heavy, light, dashed) where they run level or upright, Braille where they slant.
    Text,
    /// An image in the terminal's own pixels (Kitty, iTerm2 or Sixel images), names as text over it.
    Pixels,
}

impl Look {
    pub fn parse(s: &str) -> Option<Look> {
        match s {
            "blocks" => Some(Look::Blocks),
            "text" => Some(Look::Text),
            "pixels" => Some(Look::Pixels),
            _ => None,
        }
    }

    /// The next look; pixels only where the terminal shows images.
    pub fn next(self, pixels: bool) -> Look {
        match self {
            Look::Blocks => Look::Text,
            Look::Text if pixels => Look::Pixels,
            Look::Text | Look::Pixels => Look::Blocks,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Look::Blocks => "blocks",
            Look::Text => "text",
            Look::Pixels => "pixels",
        }
    }
}

/// What to draw besides areas and lines.
#[derive(Clone, Copy, Debug)]
pub struct Options {
    /// Names and house numbers.
    pub names: bool,
    pub glyphs: Glyphs,
    /// Thin lines as Braille dots instead of blocks: for a terminal without colours, where blocks show nothing.
    pub braille: bool,
    pub look: Look,
    /// Areas reduced to background, buildings, water and forest in colours of the 16 (`few_colours`): for a terminal
    /// with 16 colours, where the nearest of them would make most areas look alike or garish.
    pub few_colours: bool,
    /// The terminal draws characters of ambiguous East Asian width two cells wide (found at start): the text look's
    /// patterns take narrow stand-ins for `♣`, `·` and `▒`.
    pub wide_ambiguous: bool,
}

/// A point to mark on the map: where (world) and whether it is the selected one.
#[derive(Clone, Copy, Debug)]
pub struct Marker {
    pub x: f64,
    pub y: f64,
    pub strong: bool,
}

/// The four corners of a tile in world units: origin and size.
fn tile_frame(id: TileId) -> (f64, f64, f64) {
    let n = f64::from(1u32 << id.z);
    (f64::from(id.x) / n, f64::from(id.y) / n, 1.0 / (n * f64::from(EXTENT)))
}

fn rgb(c: [f32; 4]) -> Rgb {
    [0, 1, 2].map(|i| (c[i].clamp(0.0, 1.0) * 255.0).round() as u8)
}

fn blend(under: Rgb, over: [f32; 4]) -> Rgb {
    let a = over[3].clamp(0.0, 1.0);
    let top = rgb(over);
    [0, 1, 2].map(|i| (f32::from(top[i]) * a + f32::from(under[i]) * (1.0 - a)).round() as u8)
}

/// A line's width in logical pixels at a zoom, from `(zoom, pixels)` stops (exponential between them, as the
/// engine reads them; constant outside).
fn width_at(stops: &[(f32, f32)], zoom: f32) -> f32 {
    let (Some(first), Some(last)) = (stops.first(), stops.last()) else { return 1.0 };
    if zoom <= first.0 {
        return first.1;
    }
    for w in stops.windows(2) {
        let ((z0, a), (z1, b)) = (w[0], w[1]);
        if zoom <= z1 {
            let t = (zoom - z0) / (z1 - z0);
            return if a > 0.0 && b > 0.0 { a * (b / a).powf(t) } else { a + (b - a) * t };
        }
    }
    last.1
}

/// How far apart two colours are (squared distance in sRGB; enough to choose between two).
fn contrast(a: Rgb, b: Rgb) -> u32 {
    (0..3).map(|i| (i32::from(a[i]) - i32::from(b[i])).pow(2) as u32).sum()
}

/// Dots across and down one cell.
const DOTS: (usize, usize) = (2, 4);
/// A line whose width with its casings is less than this many dots is drawn one dot thin (as blocks, or in Braille
/// without colours).
const THIN_DOTS: f64 = 1.5;

/// What drew a dot last: it decides which colours a cell keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ink {
    Area,
    Line,
    Thin,
}

/// The raster of dots everything is drawn into, with what drew each dot.
struct Raster {
    w: usize,
    h: usize,
    px: Vec<Rgb>,
    ink: Vec<Ink>,
    /// The area or building class that covers a dot (`NO_CLASS`: none), for the text look's patterns.
    class: Vec<u8>,
}

/// No area under a dot.
const NO_CLASS: u8 = u8::MAX;

impl Raster {
    fn new(w: usize, h: usize, bg: Rgb) -> Raster {
        Raster { w, h, px: vec![bg; w * h], ink: vec![Ink::Area; w * h], class: vec![NO_CLASS; w * h] }
    }

    fn put(&mut self, i: usize, j: usize, colour: [f32; 4], ink: Ink) {
        if i < self.w && j < self.h {
            let at = j * self.w + i;
            self.px[at] = blend(self.px[at], colour);
            self.ink[at] = ink;
        }
    }

    /// Fills a triangle given in dots, by the centre of each dot.
    fn triangle(&mut self, p: [(f64, f64); 3], colour: [f32; 4], ink: Ink, class: u8) {
        let area = (p[1].0 - p[0].0) * (p[2].1 - p[0].1) - (p[2].0 - p[0].0) * (p[1].1 - p[0].1);
        if area.abs() < 1e-12 {
            return;
        }
        let min_x = p.iter().map(|q| q.0).fold(f64::INFINITY, f64::min).floor().max(0.0) as usize;
        let max_x = p.iter().map(|q| q.0).fold(f64::NEG_INFINITY, f64::max).ceil().min(self.w as f64);
        let min_y = p.iter().map(|q| q.1).fold(f64::INFINITY, f64::min).floor().max(0.0) as usize;
        let max_y = p.iter().map(|q| q.1).fold(f64::NEG_INFINITY, f64::max).ceil().min(self.h as f64);
        if max_x <= 0.0 || max_y <= 0.0 {
            return;
        }
        let edge = |a: (f64, f64), b: (f64, f64), x: f64, y: f64| (b.0 - a.0) * (y - a.1) - (b.1 - a.1) * (x - a.0);
        for j in min_y..max_y as usize {
            let y = j as f64 + 0.5;
            for i in min_x..max_x as usize {
                let x = i as f64 + 0.5;
                let (e0, e1, e2) = (edge(p[0], p[1], x, y), edge(p[1], p[2], x, y), edge(p[2], p[0], x, y));
                let inside =
                    if area > 0.0 { e0 >= 0.0 && e1 >= 0.0 && e2 >= 0.0 } else { e0 <= 0.0 && e1 <= 0.0 && e2 <= 0.0 };
                if inside {
                    self.put(i, j, colour, ink);
                    if class != NO_CLASS {
                        self.class[j * self.w + i] = class;
                    }
                }
            }
        }
    }

    /// A disc of the given radius in dots, by the centre of each dot (joins and ends of wide lines).
    fn disc(&mut self, c: (f64, f64), r: f64, colour: [f32; 4]) {
        if c.0 < -r || c.1 < -r || c.0 > self.w as f64 + r || c.1 > self.h as f64 + r {
            return;
        }
        let (x0, x1) = ((c.0 - r).floor().max(0.0) as usize, (c.0 + r).ceil().max(0.0) as usize);
        let (y0, y1) = ((c.1 - r).floor().max(0.0) as usize, (c.1 + r).ceil().max(0.0) as usize);
        for j in y0..y1.min(self.h) {
            for i in x0..x1.min(self.w) {
                let (dx, dy) = (i as f64 + 0.5 - c.0, j as f64 + 0.5 - c.1);
                if dx * dx + dy * dy <= r * r {
                    self.put(i, j, colour, Ink::Line);
                }
            }
        }
    }

    /// A line of the given width with smoothed edges: each pixel within half the width and one more of the segment is
    /// mixed in by how much of it the line covers, from its distance to the segment (a band with round ends, so
    /// segments join without gaps).
    fn smooth(&mut self, a: (f64, f64), b: (f64, f64), width: f64, colour: [f32; 4], ink: Ink) {
        let r = width / 2.0;
        let reach = r + 1.0;
        let x0 = (a.0.min(b.0) - reach).floor().max(0.0);
        let x1 = (a.0.max(b.0) + reach).ceil().min(self.w as f64);
        let y0 = (a.1.min(b.1) - reach).floor().max(0.0);
        let y1 = (a.1.max(b.1) + reach).ceil().min(self.h as f64);
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let len2 = dx * dx + dy * dy;
        for j in y0 as usize..y1 as usize {
            let y = j as f64 + 0.5;
            for i in x0 as usize..x1 as usize {
                let x = i as f64 + 0.5;
                let t = if len2 > 1e-12 { (((x - a.0) * dx + (y - a.1) * dy) / len2).clamp(0.0, 1.0) } else { 0.0 };
                let (ex, ey) = (x - a.0 - t * dx, y - a.1 - t * dy);
                let cover = (r + 0.5 - (ex * ex + ey * ey).sqrt()).clamp(0.0, 1.0);
                if cover > 0.0 {
                    let mut c = colour;
                    c[3] *= cover as f32;
                    self.put(i, j, c, ink);
                }
            }
        }
    }

    /// The raster scaled down by `k` in each direction, each pixel the mean of the `k × k` it covers.
    fn downsample(&self, k: usize) -> Raster {
        let (w, h) = (self.w / k, self.h / k);
        let mut out = Raster::new(w, h, [0; 3]);
        for j in 0..h {
            for i in 0..w {
                let mut sum = [0u32; 3];
                for v in 0..k {
                    for u in 0..k {
                        let p = self.px[(j * k + v) * self.w + i * k + u];
                        for c in 0..3 {
                            sum[c] += u32::from(p[c]);
                        }
                    }
                }
                let n = (k * k) as u32;
                out.px[j * w + i] = sum.map(|c| ((c + n / 2) / n) as u8);
            }
        }
        out
    }

    /// A line of the given width in dots: a band with round ends, so segments join without gaps.
    fn wide(&mut self, a: (f64, f64), b: (f64, f64), width: f64, colour: [f32; 4]) {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let len = (dx * dx + dy * dy).sqrt();
        let r = width / 2.0;
        if len > 1e-9 {
            let (nx, ny) = (-dy / len * r, dx / len * r);
            let q = [(a.0 + nx, a.1 + ny), (b.0 + nx, b.1 + ny), (b.0 - nx, b.1 - ny), (a.0 - nx, a.1 - ny)];
            self.triangle([q[0], q[1], q[2]], colour, Ink::Line, NO_CLASS);
            self.triangle([q[0], q[2], q[3]], colour, Ink::Line, NO_CLASS);
        }
        self.disc(a, r, colour);
        self.disc(b, r, colour);
    }

    /// A line one dot thin.
    fn thin(&mut self, a: (f64, f64), b: (f64, f64), colour: [f32; 4]) {
        let (w, h) = (self.w, self.h);
        let mut dots = Vec::new();
        segment(a, b, w as f64, h as f64, |i, j| dots.push((i, j)));
        for (i, j) in dots {
            self.put(i, j, colour, Ink::Thin);
        }
    }
}

/// Clips a segment to `0..w × 0..h` (Liang–Barsky) and walks its dots (Bresenham).
fn segment(a: (f64, f64), b: (f64, f64), w: f64, h: f64, mut put: impl FnMut(usize, usize)) {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    for (p, q) in [(-dx, a.0), (dx, w - a.0), (-dy, a.1), (dy, h - a.1)] {
        if p == 0.0 {
            if q < 0.0 {
                return;
            }
        } else {
            let r = q / p;
            if p < 0.0 {
                t0 = t0.max(r);
            } else {
                t1 = t1.min(r);
            }
        }
    }
    if t0 > t1 {
        return;
    }
    let (mut x, mut y) = ((a.0 + t0 * dx).floor() as i64, (a.1 + t0 * dy).floor() as i64);
    let (x1, y1) = ((a.0 + t1 * dx).floor() as i64, (a.1 + t1 * dy).floor() as i64);
    let (sx, sy) = ((x1 - x).signum(), (y1 - y).signum());
    let (ex, ey) = ((x1 - x).abs(), -(y1 - y).abs());
    let mut err = ex + ey;
    loop {
        if x >= 0 && y >= 0 {
            put(x as usize, y as usize);
        }
        if x == x1 && y == y1 {
            break;
        }
        let e2 = 2 * err;
        if e2 >= ey {
            err += ey;
            x += sx;
        }
        if e2 <= ex {
            err += ex;
            y += sy;
        }
    }
}

/// Braille dot bits by position in the cell (column, row): `U+2800 + bits`.
const BRAILLE: [[u8; 4]; 2] = [[0x01, 0x02, 0x04, 0x40], [0x08, 0x10, 0x20, 0x80]];

/// Whether a character is one the map draws areas with (block characters and the space): without colours they show
/// nothing useful and are left blank.
pub fn is_block(ch: char) -> bool {
    ch == ' '
        || ('\u{2580}'..='\u{259F}').contains(&ch)
        || ('\u{1FB00}'..='\u{1FBFF}').contains(&ch)
        || ('\u{1CC00}'..='\u{1CEBF}').contains(&ch)
}

/// One cell from its 2 × 4 dots: Braille where a thin line drew (only if `braille`), else
/// two colours and the block character for where the second one lies. The first is the colour that covers most of
/// the cell; the second a line's if one crosses it (roads stay roads where three colours meet), else the next most.
fn cell(dots: &[(Rgb, Ink); 8], glyphs: Glyphs, braille: bool) -> Cell {
    // The colours by how many dots they cover, most first, and whether a line drew them.
    let mut counts: Vec<(Rgb, u8, bool)> = Vec::with_capacity(8);
    for &(c, ink) in dots {
        match counts.iter_mut().find(|(k, _, _)| *k == c) {
            Some(n) => {
                n.1 += 1;
                n.2 |= ink != Ink::Area;
            }
            None => counts.push((c, 1, ink != Ink::Area)),
        }
    }
    counts.sort_by_key(|c| std::cmp::Reverse(c.1));
    let thin: u8 = (0..8).filter(|&k| dots[k].1 == Ink::Thin).map(|k| 1u8 << k).sum();
    if thin != 0 && braille {
        // A thin line: its dots in its colour on the colour that covers most of the rest.
        let fg = dots[thin.trailing_zeros() as usize].0;
        let bg = counts
            .iter()
            .map(|c| c.0)
            .find(|&c| (0..8).any(|k| dots[k].1 != Ink::Thin && dots[k].0 == c))
            .unwrap_or(fg);
        let bits: u8 = (0..8).filter(|&k| thin & 1 << k != 0).map(|k| BRAILLE[k % 2][k / 2]).fold(0, |a, b| a | b);
        return Cell { ch: char::from_u32(0x2800 + u32::from(bits)).unwrap_or(' '), fg, bg };
    }
    let bg = counts[0].0;
    let second = counts[1..].iter().find(|c| c.2).or(counts.get(1));
    let Some(&(fg, _, _)) = second else { return Cell { ch: ' ', fg: bg, bg } };
    // Every dot to the nearer of the two colours.
    let mask: u8 = (0..8).filter(|&k| contrast(dots[k].0, fg) < contrast(dots[k].0, bg)).map(|k| 1u8 << k).sum();
    Cell { ch: glyphs.char(mask), fg, bg }
}

/// A line segment to draw: class, tile, and the indices of its two centre vertices.
type Segment = (u8, TileId, u32, u32);

/// Areas and buildings into a raster of `per_cell` pixels across and down each cell, in class order; and the line
/// segments, in class order, for what draws them next.
fn areas<'t>(
    tiles: &[(TileId, &'t Tile)],
    theme: &Theme,
    view: &View,
    per_cell: (usize, usize),
    few: bool,
) -> (Raster, Vec<Segment>, std::collections::HashMap<TileId, &'t Tile>) {
    let (cols, rows) = (usize::from(view.cols), usize::from(view.rows));
    let zoom = view.zoom as f32;
    let dark = theme.is_dark();
    let colour = |class: Class, normal: [f32; 4]| if few { few_colours(Some(class), dark) } else { normal };
    let background = if few { rgb(few_colours(None, dark)) } else { rgb(theme.background()) };
    let mut raster = Raster::new(cols * per_cell.0, rows * per_cell.1, background);
    let to_px = |id: TileId, x: i16, y: i16| {
        let (ox, oy, s) = tile_frame(id);
        let (c, r) = view.to_cell(ox + f64::from(x) * s, oy + f64::from(y) * s);
        (c * per_cell.0 as f64, r * per_cell.1 as f64)
    };
    let mut fills: Vec<(u8, TileId, [u32; 3])> = Vec::new();
    for &(id, tile) in tiles {
        for t in tile.fill_indices.as_chunks::<3>().0 {
            let Some(v) = tile.fill_vertices.get(t[0] as usize) else { continue };
            fills.push((v.class as u8, id, *t));
        }
    }
    // The engine draws fills in class order: land use first, water last.
    fills.sort_by_key(|f| f.0);
    let by_id: std::collections::HashMap<TileId, &Tile> = tiles.iter().map(|&(id, t)| (id, t)).collect();
    for (class, id, t) in fills {
        let Some(class) = Class::from_u8(class) else { continue };
        let look = theme.look(class);
        if !look.shown(zoom) {
            continue;
        }
        let tile = by_id[&id];
        let p = t.map(|i| tile.fill_vertices.get(i as usize).map(|v| to_px(id, v.x, v.y)));
        if let [Some(a), Some(b), Some(c)] = p {
            raster.triangle([a, b, c], colour(class, look.color_at(zoom)), Ink::Area, class as u8);
        }
    }
    for &(id, tile) in tiles {
        for t in tile.building_indices.as_chunks::<3>().0 {
            let p = t.map(|i| tile.building_vertices.get(i as usize));
            let [Some(a), Some(b), Some(c)] = p else { continue };
            let look = theme.look(a.class);
            if look.shown(zoom) {
                raster.triangle(
                    [to_px(id, a.x, a.y), to_px(id, b.x, b.y), to_px(id, c.x, c.y)],
                    colour(a.class, look.color_at(zoom)),
                    Ink::Area,
                    a.class as u8,
                );
            }
        }
    }
    let mut segments: Vec<Segment> = Vec::new();
    for &(id, tile) in tiles {
        for q in tile.line_indices.as_chunks::<6>().0 {
            let Some(v) = tile.line_vertices.get(q[0] as usize) else { continue };
            segments.push((v.class, id, q[0], q[2]));
        }
    }
    segments.sort_by_key(|s| s.0);
    (raster, segments, by_id)
}

/// Lines into the raster: centre lines (both vertices of a pair share the point), in class order; all casings first,
/// then the lines, so crossings join as on the GPU map. A line narrower with its casing than `thin` raster pixels is
/// one pixel wide, in its colour or its casing's, whichever stands out more from what lies under its middle (a white
/// road with a grey casing on a light map: the casing), mixed in by its width as smoothed edges do – so at low zoom
/// the road network stays as light as on the GPU map. `smooth`: edges mixed in by how much of each pixel the line covers (the pixel
/// look), not by the centre of each dot.
fn lines(
    segments: &[Segment],
    by_id: &std::collections::HashMap<TileId, &Tile>,
    theme: &Theme,
    view: &View,
    raster: &mut Raster,
    (per_cell, thin, smooth): ((usize, usize), f64, bool),
) {
    let zoom = view.zoom as f32;
    // Logical pixels to raster pixels: a cell is `CELL_PIXELS` wide.
    let scale = per_cell.0 as f64 / CELL_PIXELS;
    let to_px = |id: TileId, x: i16, y: i16| {
        let (ox, oy, s) = tile_frame(id);
        let (c, r) = view.to_cell(ox + f64::from(x) * s, oy + f64::from(y) * s);
        (c * per_cell.0 as f64, r * per_cell.1 as f64)
    };
    let mut thins = Vec::new();
    let mut pieces = Vec::new();
    for casing_pass in [true, false] {
        for &(class, id, a, b) in segments {
            let Some(class) = Class::from_u8(class) else { continue };
            let look = theme.look(class);
            if !look.shown(zoom) {
                continue;
            }
            let tile = by_id[&id];
            let (Some(va), Some(vb)) = (tile.line_vertices.get(a as usize), tile.line_vertices.get(b as usize)) else {
                continue;
            };
            let (pa, pb) = (to_px(id, va.x, va.y), to_px(id, vb.x, vb.y));
            let colour = look.color_at(zoom);
            let casing = look.casing_at(zoom);
            let width = f64::from(width_at(&look.width, zoom)) * scale;
            // No casing stops: no casing (not the 1 pixel `width_at` gives a line without stops).
            let extra = if casing[3] > 0.0 && !look.casing_width.is_empty() {
                f64::from(width_at(&look.casing_width, zoom)) * scale
            } else {
                0.0
            };
            // Dashed (railways, paths): the line in pieces, each segment starting with a dash; the casing solid.
            pieces.clear();
            let dash = [f64::from(look.dash[0]) * scale, f64::from(look.dash[1]) * scale];
            if casing_pass || dash[0] <= 0.0 || dash[1] <= 0.0 {
                pieces.push((pa, pb));
            } else {
                dashes(pa, pb, dash, |a, b| pieces.push((a, b)));
            }
            if width + 2.0 * extra < thin {
                if !casing_pass && colour[3] > 0.0 {
                    for &(a, b) in &pieces {
                        thins.push((a, b, colour, (extra > 0.0).then_some(casing), width + 2.0 * extra));
                    }
                }
                continue;
            }
            for &(pa, pb) in &pieces {
                match (casing_pass, smooth) {
                    (true, _) if extra <= 0.0 => {}
                    (true, false) => raster.wide(pa, pb, width + 2.0 * extra, casing),
                    (true, true) => raster.smooth(pa, pb, width + 2.0 * extra, casing, Ink::Line),
                    (false, _) if colour[3] <= 0.0 => {}
                    (false, false) => raster.wide(pa, pb, width.max(1.0), colour),
                    (false, true) => raster.smooth(pa, pb, width.max(1.0), colour, Ink::Line),
                }
            }
        }
    }
    for (pa, pb, colour, casing, width) in thins {
        let mid = (((pa.0 + pb.0) / 2.0) as usize, ((pa.1 + pb.1) / 2.0) as usize);
        let under = if mid.0 < raster.w && mid.1 < raster.h { raster.px[mid.1 * raster.w + mid.0] } else { [0; 3] };
        let mut pick = match casing {
            Some(c) if contrast(rgb(c), under) > contrast(rgb(colour), under) => c,
            _ => colour,
        };
        pick[3] *= width.min(1.0) as f32;
        if smooth {
            raster.smooth(pa, pb, 1.0, pick, Ink::Thin);
        } else {
            raster.thin(pa, pb, pick);
        }
    }
}

/// The dashes of a segment from `a` to `b`: `dash[0]` long, `dash[1]` apart, the first at `a`.
fn dashes(a: (f64, f64), b: (f64, f64), dash: [f64; 2], mut put: impl FnMut((f64, f64), (f64, f64))) {
    let len = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
    if len <= 0.0 {
        return;
    }
    let at = |t: f64| (a.0 + (b.0 - a.0) * t / len, a.1 + (b.1 - a.1) * t / len);
    let mut t = 0.0;
    while t < len {
        put(at(t), at((t + dash[0]).min(len)));
        t += dash[0] + dash[1];
    }
}

/// Draws the tiles into a grid of `view.cols × view.rows` cells, row by row.
pub fn draw(tiles: &[(TileId, &Tile)], theme: &Theme, view: &View, options: Options, markers: &[Marker]) -> Vec<Cell> {
    let (cols, rows) = (usize::from(view.cols), usize::from(view.rows));
    let (mut raster, segments, by_id) = areas(tiles, theme, view, DOTS, options.few_colours);
    if options.look == Look::Text {
        let grid = text(&segments, &by_id, theme, view, &mut raster, options.wide_ambiguous);
        return finish(grid, tiles, theme, view, options, markers);
    }
    lines(&segments, &by_id, theme, view, &mut raster, (DOTS, THIN_DOTS, false));
    let grid: Vec<Cell> = (0..cols * rows)
        .map(|at| {
            let (c, r) = (at % cols, at / cols);
            let dots: [(Rgb, Ink); 8] = std::array::from_fn(|k| {
                let (i, j) = (c * DOTS.0 + k % 2, r * DOTS.1 + k / 2);
                (raster.px[j * raster.w + i], raster.ink[j * raster.w + i])
            });
            cell(&dots, options.glyphs, options.braille)
        })
        .collect();
    finish(grid, tiles, theme, view, options, markers)
}

/// Areas are drawn at this many times the resolution in each direction and scaled down, which smooths their edges
/// (without the seams that partly covered pixels would leave where two triangles of an area meet).
const AREA_SAMPLES: usize = 2;

/// The map as pixels, for a terminal that shows images: `per_cell` pixels across and down each cell, everything the
/// block look draws but at the terminal's own resolution, with smoothed edges – areas sampled at twice the
/// resolution, lines mixed in by how much of each pixel they cover. RGB, row by row; names and markers are not in it
/// – `overlay` gives them as text to draw over the image.
pub fn pixels(tiles: &[(TileId, &Tile)], theme: &Theme, view: &View, per_cell: (u16, u16)) -> (u32, u32, Vec<[u8; 3]>) {
    let per_cell = (usize::from(per_cell.0.max(1)), usize::from(per_cell.1.max(1)));
    let fine = (per_cell.0 * AREA_SAMPLES, per_cell.1 * AREA_SAMPLES);
    let (fine, segments, by_id) = areas(tiles, theme, view, fine, false);
    let mut raster = fine.downsample(AREA_SAMPLES);
    lines(&segments, &by_id, theme, view, &mut raster, (per_cell, 1.0, true));
    (raster.w as u32, raster.h as u32, raster.px)
}

/// A cell `overlay` leaves to the image under it.
pub const SEE_THROUGH: char = '\0';

/// Names and markers alone, for drawing over the image of `pixels`: every other cell is `SEE_THROUGH`. A name's
/// cells take the map's background colour behind them, so they read on any part of the map.
pub fn overlay(
    tiles: &[(TileId, &Tile)],
    theme: &Theme,
    view: &View,
    options: Options,
    markers: &[Marker],
) -> Vec<Cell> {
    let bg = rgb(theme.background());
    let grid = vec![Cell { ch: SEE_THROUGH, fg: bg, bg }; usize::from(view.cols) * usize::from(view.rows)];
    finish(grid, tiles, theme, view, options, markers)
}

/// Names and markers over the cells.
fn finish(
    mut grid: Vec<Cell>,
    tiles: &[(TileId, &Tile)],
    theme: &Theme,
    view: &View,
    options: Options,
    markers: &[Marker],
) -> Vec<Cell> {
    let (cols, rows) = (usize::from(view.cols), usize::from(view.rows));
    if options.names {
        labels(tiles, theme, view, &mut grid);
    }
    let (marker, halo) = theme.marker();
    for m in markers {
        let (c, r) = view.to_cell(m.x, m.y);
        if c >= 0.0 && r >= 0.0 && (c as usize) < cols && (r as usize) < rows {
            let cell = &mut grid[r as usize * cols + c as usize];
            *cell = Cell {
                ch: if m.strong { '◉' } else { '●' },
                fg: [marker[0], marker[1], marker[2]],
                bg: if m.strong { [halo[0], halo[1], halo[2]] } else { cell.bg },
            };
        }
    }
    grid
}

/// How a line class is drawn in the text look.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stroke {
    Light,
    Heavy,
    Double,
    Dashed,
    HeavyDashed,
    Dotted,
}

/// A line class's stroke and rank in the text look: where lines meet in a cell, the highest rank draws it.
fn stroke(class: Class) -> (Stroke, u8) {
    match class {
        Class::Motorway => (Stroke::Double, 20),
        Class::Trunk => (Stroke::Double, 19),
        Class::Primary => (Stroke::Heavy, 18),
        Class::Secondary => (Stroke::Heavy, 17),
        Class::Tertiary => (Stroke::Light, 16),
        Class::Rail => (Stroke::HeavyDashed, 15),
        Class::Minor => (Stroke::Light, 14),
        Class::Service => (Stroke::Light, 13),
        Class::Path => (Stroke::Dashed, 12),
        Class::River => (Stroke::Light, 11),
        Class::Canal => (Stroke::Light, 10),
        Class::Stream => (Stroke::Light, 9),
        Class::Coastline => (Stroke::Light, 8),
        Class::BoundaryCountry => (Stroke::Dotted, 7),
        Class::BoundaryState => (Stroke::Dotted, 6),
        _ => (Stroke::Dotted, 1),
    }
}

/// Box-drawing characters by the directions a cell joins (north 1, east 2, south 4, west 8).
const LIGHT: [char; 16] = [' ', '╵', '╶', '└', '╷', '│', '┌', '├', '╴', '┘', '─', '┴', '┐', '┤', '┬', '┼'];
const HEAVY: [char; 16] = [' ', '╹', '╺', '┗', '╻', '┃', '┏', '┣', '╸', '┛', '━', '┻', '┓', '┫', '┳', '╋'];
const DOUBLE: [char; 16] = [' ', '║', '═', '╚', '║', '║', '╔', '╠', '═', '╝', '═', '╩', '╗', '╣', '╦', '╬'];
const NORTH: u8 = 1;
const EAST: u8 = 2;
const SOUTH: u8 = 4;
const WEST: u8 = 8;

/// The character for a cell's joins in a stroke. Dashes and dots have no junctions: where such a line turns or
/// meets another it is drawn solid there.
fn box_char(joins: u8, stroke: Stroke) -> char {
    let level = joins & (NORTH | SOUTH) == 0;
    let upright = joins & (EAST | WEST) == 0;
    let at = usize::from(joins & 0b1111);
    match stroke {
        Stroke::Dashed if level => '╌',
        Stroke::Dashed if upright => '╎',
        Stroke::HeavyDashed if level => '╍',
        Stroke::HeavyDashed if upright => '╏',
        Stroke::Dotted if level => '┈',
        Stroke::Dotted if upright => '┊',
        Stroke::Heavy | Stroke::HeavyDashed => HEAVY[at],
        Stroke::Double => DOUBLE[at],
        _ => LIGHT[at],
    }
}

/// The pattern an area or building class is drawn with in the text look, row by row; tiled over the world so it
/// stays in place while the map moves. `♣`, `·` and `▒` are of ambiguous East Asian width: where the terminal draws
/// such characters two cells wide (`wide_ambiguous`), `^`, `.` and `%` stand in for them. (The box-drawing lines
/// are ambiguous too, as are the borders of every ratatui interface.)
fn pattern(class: u8, wide_ambiguous: bool) -> &'static [&'static str] {
    if wide_ambiguous {
        match Class::from_u8(class) {
            Some(Class::Forest) => return &["^ ^ ", " ^ ^"],
            Some(Class::Park) => return &["^   ", "  ^ "],
            Some(Class::Residential) => return &[".   ", "  . "],
            Some(Class::Pedestrian) => return &[". ", " ."],
            _ if (8..16).contains(&class) => return &["%"],
            _ => {}
        }
    }
    match Class::from_u8(class) {
        Some(Class::Water) => &["~   ", "  ~ "],
        Some(Class::Forest) => &["♣ ♣ ", " ♣ ♣"],
        Some(Class::Park) => &["♣   ", "  ♣ "],
        Some(Class::Grass) => &[",   ", "  , "],
        Some(Class::Residential) => &["·   ", "  · "],
        Some(Class::Industrial) => &["+   ", "  + "],
        Some(Class::Pitch) => &["#   ", "  # "],
        Some(Class::Pedestrian) => &["· ", " ·"],
        _ if (8..16).contains(&class) => &["▒"],
        _ => &[" "],
    }
}

/// Relative luminance of an sRGB colour (Rec. 709 weights, without linearising: enough to tell light from dark).
fn luminance(c: Rgb) -> f32 {
    (0.2126 * f32::from(c[0]) + 0.7152 * f32::from(c[1]) + 0.0722 * f32::from(c[2])) / 255.0
}

/// An area's colour where the terminal has 16 colours: the background (`None`) white on light themes and black on
/// dark ones, buildings grey, water cyan (blue on dark themes), forests and parks green, every other area the
/// background – each one of xterm's 16 as `colour::ColourMode::Basic16` maps them, so it maps to itself.
fn few_colours(class: Option<Class>, dark: bool) -> [f32; 4] {
    let c: Rgb = match (class, dark) {
        (Some(Class::Water), false) => [0, 205, 205],
        (Some(Class::Water), true) => [0, 0, 238],
        (Some(Class::Forest | Class::Park), _) => [0, 205, 0],
        (Some(c), false) if (8..16).contains(&(c as u8)) => [229, 229, 229],
        (Some(c), true) if (8..16).contains(&(c as u8)) => [127, 127, 127],
        (_, false) => [255, 255, 255],
        (_, true) => [0, 0, 0],
    };
    let f = |v: u8| f32::from(v) / 255.0;
    [f(c[0]), f(c[1]), f(c[2]), 1.0]
}

/// A colour that stands out from `c` a little: darker on light colours, lighter on dark ones.
fn shade(c: Rgb) -> Rgb {
    let (to, by) = if luminance(c) > 0.5 { (0.0, 0.35) } else { (255.0, 0.35) };
    c.map(|v| (f32::from(v) + (to - f32::from(v)) * by).round() as u8)
}

/// The text look (`Look::Text`): areas as patterns on their colour, lines as box drawing where they run within 20°
/// of level or upright (a cell joins its neighbours north, east, south, west; the highest-ranked line in a cell
/// draws it), and as Braille dots where they slant. The areas are in `raster` already.
fn text(
    segments: &[(u8, TileId, u32, u32)],
    by_id: &std::collections::HashMap<TileId, &Tile>,
    theme: &Theme,
    view: &View,
    raster: &mut Raster,
    wide_ambiguous: bool,
) -> Vec<Cell> {
    let (cols, rows) = (usize::from(view.cols), usize::from(view.rows));
    let zoom = view.zoom as f32;
    let px_to_dots = DOTS.0 as f64 / CELL_PIXELS;
    let mut joins = vec![0u8; cols * rows];
    // The line drawing a cell: rank, stroke, colour, casing, how much of a dot its width covers.
    type Drawn = (u8, Stroke, [f32; 4], Option<[f32; 4]>, f32);
    let mut ink: Vec<Option<Drawn>> = vec![None; cols * rows];
    let mut slanted = Vec::new();
    for &(class, id, a, b) in segments {
        let Some(class) = Class::from_u8(class) else { continue };
        let look = theme.look(class);
        let colour = look.color_at(zoom);
        if !look.shown(zoom) || colour[3] <= 0.0 {
            continue;
        }
        let tile = by_id[&id];
        let (Some(va), Some(vb)) = (tile.line_vertices.get(a as usize), tile.line_vertices.get(b as usize)) else {
            continue;
        };
        let (ox, oy, s) = tile_frame(id);
        let pa = view.to_cell(ox + f64::from(va.x) * s, oy + f64::from(va.y) * s);
        let pb = view.to_cell(ox + f64::from(vb.x) * s, oy + f64::from(vb.y) * s);
        let casing = look.casing_at(zoom);
        let extra =
            if casing[3] > 0.0 && !look.casing_width.is_empty() { width_at(&look.casing_width, zoom) } else { 0.0 };
        let cover = ((f64::from(width_at(&look.width, zoom) + 2.0 * extra) * px_to_dots).min(1.0)) as f32;
        let casing = (extra > 0.0).then_some(casing);
        let (stroke, rank) = stroke(class);
        let (dx, dy) = (pb.0 - pa.0, (pb.1 - pa.1) * view.aspect);
        let level = dy.atan2(dx).to_degrees().abs();
        let level = level.min(180.0 - level);
        let mut join = |c: i64, r: i64, bits: u8| {
            if c < 0 || r < 0 || c >= cols as i64 || r >= rows as i64 {
                return;
            }
            let at = r as usize * cols + c as usize;
            joins[at] |= bits;
            if ink[at].is_none_or(|i| i.0 < rank) {
                ink[at] = Some((rank, stroke, colour, casing, cover));
            }
        };
        if level <= 20.0 || level >= 70.0 {
            // Along the main axis cell by cell; where the other coordinate steps, the cell joins across.
            let upright = level >= 70.0;
            let (a, b) = if upright { ((pa.1, pa.0), (pb.1, pb.0)) } else { (pa, pb) };
            let (a, b) = if a.0 <= b.0 { (a, b) } else { (b, a) };
            let (along, across) = if upright { (SOUTH, EAST) } else { (EAST, SOUTH) };
            let back = |bits: u8| {
                if bits == SOUTH {
                    NORTH
                } else if bits == EAST {
                    WEST
                } else {
                    bits
                }
            };
            let mut put = |m: i64, n: i64, bits: u8| if upright { join(n, m, bits) } else { join(m, n, bits) };
            let (m0, m1) = (a.0.floor() as i64, b.0.floor() as i64);
            let mut n = a.1.floor() as i64;
            for m in m0..=m1 {
                let out = if m < m1 {
                    let x = (m + 1) as f64;
                    (a.1 + (b.1 - a.1) * (x - a.0) / (b.0 - a.0)).floor() as i64
                } else {
                    b.1.floor() as i64
                };
                while n != out {
                    let step = (out - n).signum();
                    put(m, n, if step > 0 { across } else { back(across) });
                    put(m, n + step, if step > 0 { back(across) } else { across });
                    n += step;
                }
                if m < m1 {
                    put(m, n, along);
                    put(m + 1, n, back(along));
                }
            }
        } else {
            slanted.push((pa, pb, colour, casing, cover));
        }
    }
    // Slanted lines as Braille dots, mixed in by their width as in the block look.
    for (pa, pb, colour, casing, cover) in slanted {
        let (da, db) = ((pa.0 * DOTS.0 as f64, pa.1 * DOTS.1 as f64), (pb.0 * DOTS.0 as f64, pb.1 * DOTS.1 as f64));
        let mid = (((da.0 + db.0) / 2.0) as usize, ((da.1 + db.1) / 2.0) as usize);
        let under = if mid.0 < raster.w && mid.1 < raster.h { raster.px[mid.1 * raster.w + mid.0] } else { [0; 3] };
        let mut pick = match casing {
            Some(c) if contrast(rgb(c), under) > contrast(rgb(colour), under) => c,
            _ => colour,
        };
        pick[3] *= cover;
        raster.thin(da, db, pick);
    }
    let (cw, ch) = view.cell_world();
    (0..cols * rows)
        .map(|at| {
            let (c, r) = (at % cols, at / cols);
            let dots: [usize; 8] = std::array::from_fn(|k| (r * DOTS.1 + k / 2) * raster.w + c * DOTS.0 + k % 2);
            // The area under the cell: the colour and class most of its dots have (lines left out).
            let mut counts: Vec<(Rgb, u8, u8)> = Vec::with_capacity(8);
            for &d in &dots {
                if raster.ink[d] == Ink::Thin {
                    continue;
                }
                match counts.iter_mut().find(|k| k.0 == raster.px[d] && k.1 == raster.class[d]) {
                    Some(k) => k.2 += 1,
                    None => counts.push((raster.px[d], raster.class[d], 1)),
                }
            }
            let (bg, class) = counts.iter().max_by_key(|k| k.2).map_or((raster.px[dots[0]], NO_CLASS), |k| (k.0, k.1));
            if let Some((_, stroke, colour, casing, cover)) = ink[at].filter(|_| joins[at] != 0) {
                let mut pick = match casing {
                    Some(k) if contrast(rgb(k), bg) > contrast(rgb(colour), bg) => k,
                    _ => colour,
                };
                pick[3] *= cover;
                return Cell { ch: box_char(joins[at], stroke), fg: blend(bg, pick), bg };
            }
            let thin: u8 = (0..8).filter(|&k| raster.ink[dots[k]] == Ink::Thin).map(|k| 1u8 << k).sum();
            if thin != 0 {
                let fg = raster.px[dots[thin.trailing_zeros() as usize]];
                let bits = (0..8).filter(|&k| thin & 1 << k != 0).map(|k| BRAILLE[k % 2][k / 2]).fold(0, |a, b| a | b);
                return Cell { ch: char::from_u32(0x2800 + u32::from(bits)).unwrap_or(' '), fg, bg };
            }
            let rows_of = pattern(class, wide_ambiguous);
            let (wx, wy) = view.to_world(c as f64 + 0.5, r as f64 + 0.5);
            let (gx, gy) = ((wx / cw).floor() as i64, (wy / ch).floor() as i64);
            let row = rows_of[gy.rem_euclid(rows_of.len() as i64) as usize];
            let ch = row.chars().nth(gx.rem_euclid(row.chars().count() as i64) as usize).unwrap_or(' ');
            Cell { ch, fg: shade(bg), bg }
        })
        .collect()
}

/// A name is left out where the same name stands within this many rows and columns.
const DUPLICATE_ROWS: i64 = 3;
const DUPLICATE_COLS: i64 = 16;

/// A name to place: priority (smaller first), rank (larger first), the row and first column, its text and colour.
struct Candidate {
    priority: u8,
    rank: u32,
    /// Where each character goes, (row, column): in a row for level names, a step down and across each for slanted
    /// street names.
    at: Vec<(i64, i64)>,
    text: String,
    colour: Rgb,
    /// The theme's halo of the name's class: mixed into the background of its cells (`haloed`).
    halo: [u8; 4],
    /// A symbol before the name (`icon`), in its colour.
    symbol: Option<(char, Rgb)>,
    /// A place or point (not a line's name): kept further apart from others at low zoom.
    point: bool,
}

/// The character for a point symbol: one cell wide in every terminal (East Asian width neutral), from the Basic
/// Multilingual Plane.
fn icon_char(icon: Icon) -> Option<char> {
    Some(match icon {
        Icon::None => return None,
        Icon::Station => '⇆',
        Icon::Halt | Icon::Stop => '◦',
        Icon::School => '✎',
        Icon::Hospital => '✚',
        Icon::Pharmacy => '℞',
        Icon::TownHall => '⌂',
        Icon::Church => '✝',
        Icon::Worship => '❖',
        Icon::Museum => '♜',
        Icon::Park => '✿',
        Icon::Food => '▪',
        Icon::Cafe => '▫',
        Icon::Shop => '⊡',
        Icon::Hotel => 'ℍ',
        Icon::Culture => '♫',
        Icon::Attraction => '✦',
        Icon::University => '⚑',
        Icon::Sport => '⊗',
        Icon::Police => '✪',
    })
}

/// How much of the theme's halo covers the cells of a name: enough that a name reads over a road or a pattern, little
/// enough that the area under it still shows.
const HALO: f32 = 0.7;

/// A name cell's background: the halo (by its alpha and `HALO`) over what the cell shows.
fn haloed(bg: Rgb, halo: [u8; 4]) -> Rgb {
    let [r, g, b, a] = halo.map(|v| f32::from(v) / 255.0);
    blend(bg, [r, g, b, a * HALO])
}

/// The cells of a name of `n` characters along a line (points in cells), centred on it: a character at each cell
/// step (the larger of the steps across and down), so it follows the line's curves. Read left to right – from the
/// end further left, else the other way –, each character in a cell next to the last one's, never further left and,
/// in the same column, never higher, so the name reads in order and no cell holds two. `None` where the line is too
/// short (a cell to spare each side), its middle lies outside the tile (`in_tile`; the neighbours carry the same
/// line) or it turns too sharply for that.
fn along(points: &[(f64, f64)], n: usize, in_tile: impl Fn((f64, f64)) -> bool) -> Option<Vec<(i64, i64)>> {
    let step = |a: (f64, f64), b: (f64, f64)| (b.0 - a.0).abs().max((b.1 - a.1).abs());
    let total: f64 = points.windows(2).map(|w| step(w[0], w[1])).sum();
    if n == 0 || total < n as f64 + 2.0 {
        return None;
    }
    let try_from = |pts: &[(f64, f64)]| -> Option<Vec<(i64, i64)>> {
        let point_at = |mut t: f64| {
            for w in pts.windows(2) {
                let l = step(w[0], w[1]);
                if t <= l && l > 0.0 {
                    let f = t / l;
                    return (w[0].0 + (w[1].0 - w[0].0) * f, w[0].1 + (w[1].1 - w[0].1) * f);
                }
                t -= l;
            }
            pts[pts.len() - 1]
        };
        let start = (total - n as f64) / 2.0;
        if !in_tile(point_at(start + n as f64 / 2.0)) {
            return None;
        }
        let at: Vec<(i64, i64)> = (0..n)
            .map(|k| {
                let p = point_at(start + k as f64 + 0.5);
                (p.1.floor() as i64, p.0.floor() as i64)
            })
            .collect();
        let readable = at.windows(2).all(|p| {
            let (dr, dc) = (p[1].0 - p[0].0, p[1].1 - p[0].1);
            dr.abs() <= 1 && (0..=1).contains(&dc) && !(dc == 0 && dr <= 0)
        });
        readable.then_some(at)
    };
    let mut pts = points.to_vec();
    if pts.last()?.0 < pts.first()?.0 {
        pts.reverse();
    }
    try_from(&pts).or_else(|| {
        pts.reverse();
        try_from(&pts)
    })
}

/// Below this zoom, places and points keep a free row above and below and two free columns each side.
const SPARSE_BELOW: f64 = 10.0;

/// Names as text: point labels by class, then rank, with their symbol before them; street names along the longest
/// segment that holds them, in a row where it runs within ±20° of level, else a character per column (or row), a
/// step down at each; where no straight segment holds them, along the curve (`along`). A name takes its cells and one free cell each side – places and points below zoom 10 a row
/// above and below and two cells each side too, so the towns of a country do not crowd –; one that would touch a
/// placed name is left out. The cells of a name get the theme's halo over their background (`haloed`).
fn labels(tiles: &[(TileId, &Tile)], theme: &Theme, view: &View, grid: &mut [Cell]) {
    let (cols, rows) = (i64::from(view.cols), i64::from(view.rows));
    let zoom = view.zoom as f32;
    let tenths = (view.zoom * 10.0).floor() as i64;
    let mut found = Vec::new();
    let to_cell = |id: TileId, x: f64, y: f64| {
        let (ox, oy, s) = tile_frame(id);
        view.to_cell(ox + x * s, oy + y * s)
    };
    let level = |w: usize, row: i64, col: i64| (0..w as i64).map(|k| (row, col + k)).collect::<Vec<_>>();
    for &(id, tile) in tiles {
        for l in &tile.labels {
            if i64::from(l.min_zoom) > tenths || l.name.is_empty() {
                continue;
            }
            let Some(look) = theme.label(l.class, zoom) else { continue };
            let symbol = icon_char(l.icon).map(|ch| {
                let c = theme.symbol_look(l.icon).background;
                (ch, rgb([c[0], c[1], c[2], 1.0]))
            });
            // With a symbol: the symbol on the point, the name after it.
            let width = l.name.width();
            let (c, r) = to_cell(id, f64::from(l.x), f64::from(l.y));
            let col = if symbol.is_some() { c.floor() as i64 + 2 } else { c.round() as i64 - width as i64 / 2 };
            found.push(Candidate {
                priority: label_priority(l.class),
                rank: l.population,
                at: level(width, r.floor() as i64, col),
                text: l.name.clone(),
                colour: [look.color[0], look.color[1], look.color[2]],
                halo: look.halo,
                symbol,
                point: true,
            });
        }
        for l in &tile.line_labels {
            if i64::from(l.min_zoom) > tenths || l.name.is_empty() {
                continue;
            }
            let Some(look) = theme.label(l.class, zoom) else { continue };
            let width = l.name.width() as f64;
            let narrow = l.name.chars().all(|ch| unicode_width::UnicodeWidthChar::width(ch) == Some(1));
            // The longest segment, whose middle lies in this tile (its neighbours carry the same line), that holds
            // the name with a cell to spare each side: level ones (within 20°) first, the name in a row; others a
            // character per column (or per row, where steeper than a row per column), a step down at each.
            let mut level_best: Option<(f64, Vec<(i64, i64)>)> = None;
            let mut slant_best: Option<(f64, Vec<(i64, i64)>)> = None;
            for w in l.points.windows(2) {
                let (a, b) = (w[0], w[1]);
                let mid = ((f64::from(a.0) + f64::from(b.0)) / 2.0, (f64::from(a.1) + f64::from(b.1)) / 2.0);
                if !((0.0..f64::from(EXTENT)).contains(&mid.0) && (0.0..f64::from(EXTENT)).contains(&mid.1)) {
                    continue;
                }
                let (ca, cb) =
                    (to_cell(id, f64::from(a.0), f64::from(a.1)), to_cell(id, f64::from(b.0), f64::from(b.1)));
                let (dx, dy) = (cb.0 - ca.0, cb.1 - ca.1);
                let angle = (dy * view.aspect).atan2(dx).to_degrees().abs();
                let angle = angle.min(180.0 - angle);
                let centre = ((ca.0 + cb.0) / 2.0, (ca.1 + cb.1) / 2.0);
                if angle <= 20.0 {
                    if dx.abs() >= width + 2.0 && level_best.as_ref().is_none_or(|b| dx.abs() > b.0) {
                        let col = centre.0.round() as i64 - width as i64 / 2;
                        level_best = Some((dx.abs(), level(width as usize, centre.1.floor() as i64, col)));
                    }
                    continue;
                }
                let n = l.name.chars().count() as f64;
                let steps = dx.abs().max(dy.abs());
                if !narrow || steps < n + 2.0 || slant_best.as_ref().is_some_and(|b| steps <= b.0) {
                    continue;
                }
                // Read left to right (top to bottom where upright): from the end further left (up).
                let (from, dir) = if dx.abs() >= dy.abs() {
                    if dx >= 0.0 { (ca, (dx, dy)) } else { (cb, (-dx, -dy)) }
                } else if dy >= 0.0 {
                    (ca, (dx, dy))
                } else {
                    (cb, (-dx, -dy))
                };
                let unit = (dir.0 / steps, dir.1 / steps);
                let start = (steps - n) / 2.0;
                let at = (0..n as usize)
                    .map(|k| {
                        let t = start + k as f64 + 0.5;
                        ((from.1 + unit.1 * t).floor() as i64, (from.0 + unit.0 * t).floor() as i64)
                    })
                    .collect::<Vec<_>>();
                // Two characters in one cell would hide one: only lines that step a column (or row) per character.
                if at.windows(2).all(|p| p[0] != p[1]) {
                    slant_best = Some((steps, at));
                }
            }
            // No straight segment holds it: along the curve, a character per cell step.
            let curved = || {
                if !narrow {
                    return None;
                }
                let points: Vec<(f64, f64)> =
                    l.points.iter().map(|p| to_cell(id, f64::from(p.0), f64::from(p.1))).collect();
                let (lo, hi) = (to_cell(id, 0.0, 0.0), to_cell(id, f64::from(EXTENT), f64::from(EXTENT)));
                let in_tile = |p: (f64, f64)| p.0 >= lo.0 && p.0 < hi.0 && p.1 >= lo.1 && p.1 < hi.1;
                along(&points, l.name.chars().count(), in_tile)
            };
            if let Some(at) = level_best.or(slant_best).map(|b| b.1).or_else(curved) {
                found.push(Candidate {
                    priority: label_priority(l.class),
                    rank: u32::from(l.rank),
                    at,
                    text: l.name.clone(),
                    colour: [look.color[0], look.color[1], look.color[2]],
                    halo: look.halo,
                    symbol: None,
                    point: false,
                });
            }
        }
    }
    found.sort_by(|a, b| a.priority.cmp(&b.priority).then(b.rank.cmp(&a.rank)));
    let sparse = view.zoom < SPARSE_BELOW;
    let mut taken = vec![false; (cols * rows) as usize];
    let mut placed: Vec<(String, i64, i64)> = Vec::new();
    let inside = |r: i64, c: i64| r >= 0 && r < rows && c >= 0 && c < cols;
    for l in found {
        let Some(&(row, col)) = l.at.first() else { continue };
        let symbol_at = l.symbol.map(|_| (row, col - 2));
        if !l.at.iter().chain(&symbol_at).all(|&(r, c)| inside(r, c)) {
            continue;
        }
        // The same name close by (a district and its station, a street in two tiles): once is enough.
        if placed
            .iter()
            .any(|(t, r, c)| *t == l.text && (r - row).abs() <= DUPLICATE_ROWS && (c - col).abs() <= DUPLICATE_COLS)
        {
            continue;
        }
        // Its cells, a free cell each side of each – and, for places at low zoom, more room around.
        let (pad_rows, pad_cols) = if sparse && l.point { (1, 2) } else { (0, 1) };
        let mut cells: Vec<(i64, i64)> = Vec::new();
        for &(r, c) in l.at.iter().chain(&symbol_at) {
            for dr in -pad_rows..=pad_rows {
                for dc in -pad_cols..=pad_cols {
                    if inside(r + dr, c + dc) {
                        cells.push((r + dr, c + dc));
                    }
                }
            }
        }
        if cells.iter().any(|&(r, c)| taken[(r * cols + c) as usize]) {
            continue;
        }
        for &(r, c) in &cells {
            taken[(r * cols + c) as usize] = true;
        }
        placed.push((l.text.clone(), row, col));
        if let (Some((ch, fg)), Some((r, c))) = (l.symbol, symbol_at) {
            let at = (r * cols + c) as usize;
            grid[at] = Cell { ch, fg, bg: grid[at].bg };
        }
        let level = l.at.windows(2).all(|p| p[1] == (p[0].0, p[0].1 + 1));
        if level {
            let mut col = col;
            for ch in l.text.chars() {
                let w = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0) as i64;
                if w == 0 || col + w > cols {
                    continue;
                }
                let at = (row * cols + col) as usize;
                let bg = haloed(grid[at].bg, l.halo);
                grid[at] = Cell { ch, fg: l.colour, bg };
                // A wide character covers the next cell too; that cell is left as a space for the terminal to
                // overdraw.
                for extra in 1..w {
                    let next = (row * cols + col + extra) as usize;
                    grid[next] = Cell { ch: ' ', fg: l.colour, bg };
                }
                col += w;
            }
        } else {
            for (ch, &(r, c)) in l.text.chars().zip(&l.at) {
                let at = (r * cols + c) as usize;
                grid[at] = Cell { ch, fg: l.colour, bg: haloed(grid[at].bg, l.halo) };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use birdokulo_map_format::{FillVertex, Label, LineVertex};

    use super::*;

    fn view(cols: u16, rows: u16) -> View {
        // Tile 1/0/0 fills the top left quarter of the world; at zoom 2 it is 512 pixels: 64 columns, 32 rows.
        View { x: 0.25, y: 0.25, zoom: 2.0, cols, rows, aspect: 2.0 }
    }

    fn render(tile: &Tile, cols: u16, rows: u16, names: bool) -> Vec<Cell> {
        let theme = Theme::builtin("cigno").unwrap();
        draw(
            &[(TileId::new(1, 0, 0), tile)],
            &theme,
            &view(cols, rows),
            Options {
                names,
                glyphs: Glyphs::Quadrants,
                braille: true,
                look: Look::Blocks,
                few_colours: false,
                wide_ambiguous: false,
            },
            &[],
        )
    }

    #[test]
    fn view_maps_world_and_cells_both_ways() {
        let v = view(64, 32);
        let (c, r) = v.to_cell(0.25, 0.25);
        assert_eq!((c, r), (32.0, 16.0));
        let (x, y) = v.to_world(0.0, 0.0);
        assert!((x - 0.0).abs() < 1e-9 && (y - 0.0).abs() < 1e-9, "{x} {y}");
        assert_eq!(v.tiles(1), vec![TileId::new(1, 0, 0)]);
        assert_eq!(v.tiles(2).len(), 4);
    }

    #[test]
    fn water_fills_half_cells_and_a_road_draws_dots() {
        let e = EXTENT as i16;
        let water = |x, y| FillVertex { x, y, class: Class::Water };
        let tile = Tile {
            // The tile's left half: water.
            fill_vertices: vec![water(0, 0), water(e / 2, 0), water(e / 2, e), water(0, e)],
            fill_indices: vec![0, 1, 2, 0, 2, 3],
            line_vertices: vec![
                LineVertex { x: e / 2 + 400, y: 0, ex: 63, ey: 0, class: Class::Minor as u8 },
                LineVertex { x: e / 2 + 400, y: 0, ex: -63, ey: 0, class: Class::Minor as u8 },
                LineVertex { x: e / 2 + 400, y: e, ex: 63, ey: 0, class: Class::Minor as u8 },
                LineVertex { x: e / 2 + 400, y: e, ex: -63, ey: 0, class: Class::Minor as u8 },
            ],
            line_indices: vec![0, 1, 2, 1, 3, 2],
            ..Tile::default()
        };
        let grid = render(&tile, 64, 32, false);
        let theme = Theme::builtin("cigno").unwrap();
        let water = rgb(theme.look(Class::Water).color_at(2.0));
        let land = rgb(theme.background());
        assert_eq!(grid[16 * 64 + 5].bg, water, "left half is water");
        assert_eq!(grid[16 * 64 + 40].bg, land, "right half is land");
        // A vertical road at 2448 of 4096 units, column 38: Braille in one column of every row.
        let column = (0..64).find(|&c| ('\u{2801}'..='\u{28ff}').contains(&grid[16 * 64 + c].ch));
        assert!(column.is_some_and(|c| (37..=39).contains(&c)), "{column:?}");
        assert!((0..32).all(|r| ('\u{2801}'..='\u{28ff}').contains(&grid[r * 64 + column.unwrap()].ch)));
    }

    #[test]
    fn names_are_placed_once_and_not_on_top_of_each_other() {
        let e = EXTENT as i16;
        let town = |x, name: &str, population| Label {
            x,
            y: e / 2,
            class: Class::Town,
            population,
            icon: birdokulo_map_format::Icon::None,
            min_zoom: 0,
            name: name.into(),
        };
        let tile = Tile {
            labels: vec![town(e / 2, "Weimar", 65_000), town(e / 2 + 40, "Erfurt", 215_000)],
            ..Tile::default()
        };
        let theme = Theme::builtin("cigno").unwrap();
        if theme.label(Class::Town, 2.0).is_none() {
            // Not shown at this zoom in this theme: nothing to test here.
            return;
        }
        let grid = render(&tile, 64, 32, true);
        let row: String = grid[16 * 64..17 * 64].iter().map(|c| c.ch).collect();
        assert!(row.contains("Erfurt"), "the larger town wins: {row:?}");
        assert!(!row.contains("Weimar"), "{row:?}");
        // The theme's halo over the background behind the name.
        let at = (16 * 64..17 * 64).find(|&at| grid[at].ch == 'E').unwrap();
        let halo = theme.label(Class::Town, 2.0).unwrap().halo;
        assert_eq!(grid[at].bg, haloed(rgb(theme.background()), halo));
        assert_eq!(haloed([0, 0, 0], [255, 255, 255, 255]), [179, 179, 179]);
        assert_eq!(haloed([10, 20, 30], [255, 255, 255, 0]), [10, 20, 30], "no halo, no change");
        let off = render(&tile, 64, 32, false);
        let row: String = off[16 * 64..17 * 64].iter().map(|c| c.ch).collect();
        assert!(!row.contains("Erfurt"), "names off: {row:?}");
    }

    #[test]
    fn names_follow_curves_where_no_straight_segment_holds_them() {
        let inside = |_: (f64, f64)| true;
        // A quarter circle of radius 12 cells, from the left going right and down, in short segments.
        let arc: Vec<(f64, f64)> = (0..=24)
            .map(|k| {
                let a = std::f64::consts::FRAC_PI_2 * f64::from(k) / 24.0;
                (10.0 + 12.0 * a.sin(), 5.0 + 12.0 - 12.0 * a.cos())
            })
            .collect();
        let at = along(&arc, 9, inside).unwrap();
        assert_eq!(at.len(), 9);
        for p in at.windows(2) {
            let (dr, dc) = (p[1].0 - p[0].0, p[1].1 - p[0].1);
            assert!(dr.abs() <= 1 && (0..=1).contains(&dc) && (dc, dr) != (0, 0), "{at:?}");
        }
        // The same read from the other end: still left to right.
        let mut back = arc.clone();
        back.reverse();
        assert_eq!(along(&back, 9, inside), Some(at));
        // Too short, or the middle in the neighbour's tile.
        assert_eq!(along(&arc, 30, inside), None);
        assert_eq!(along(&arc, 9, |_| false), None);
        // A hairpin cannot be read in order.
        let hairpin = [(0.0, 0.0), (10.0, 0.0), (10.0, 1.0), (0.0, 1.0)];
        assert_eq!(along(&hairpin, 15, inside), None);
    }

    #[test]
    fn sixteen_colours_keep_background_buildings_water_and_forest() {
        use super::super::colour::ColourMode;
        let index = |c: [f32; 4]| ColourMode::Basic16.colour(rgb(c));
        let colour = |i| Some(ratatui::style::Color::Indexed(i));
        for dark in [false, true] {
            let bg = few_colours(None, dark);
            assert_eq!(index(bg), colour(if dark { 0 } else { 15 }));
            assert_eq!(index(few_colours(Some(Class::Water), dark)), colour(if dark { 4 } else { 6 }));
            assert_eq!(index(few_colours(Some(Class::Forest), dark)), colour(2));
            assert_eq!(index(few_colours(Some(Class::BuildingResidential), dark)), colour(if dark { 8 } else { 7 }));
            assert_eq!(few_colours(Some(Class::Residential), dark), bg, "other areas: the background");
        }
        // Drawn: water on the left half (as in `water_fills_half_cells_and_a_road_draws_dots`) in cyan, the rest
        // white on cigno.
        let e = EXTENT as i16;
        let v = |x, y| FillVertex { x, y, class: Class::Water };
        let tile = Tile {
            fill_vertices: vec![v(0, 0), v(e / 2, 0), v(e / 2, e), v(0, e)],
            fill_indices: vec![0, 1, 2, 0, 2, 3],
            ..Tile::default()
        };
        let theme = Theme::builtin("cigno").unwrap();
        let options = Options {
            names: false,
            glyphs: Glyphs::Quadrants,
            braille: false,
            look: Look::Blocks,
            few_colours: true,
            wide_ambiguous: false,
        };
        let grid = draw(&[(TileId::new(1, 0, 0), &tile)], &theme, &view(64, 32), options, &[]);
        assert_eq!(grid[16 * 64 + 5].bg, [0, 205, 205]);
        assert_eq!(grid[16 * 64 + 40].bg, [255, 255, 255]);
    }

    #[test]
    fn patterns_stay_narrow_where_ambiguous_characters_are_wide() {
        use unicode_width::UnicodeWidthChar;
        for class in 0..16u8 {
            for row in pattern(class, true) {
                for ch in row.chars() {
                    assert_eq!(ch.width_cjk(), Some(1), "{ch:?} of class {class} in East Asian width");
                }
            }
        }
        assert!(pattern(Class::Forest as u8, false).concat().contains('♣'));
    }

    #[test]
    fn patterns_map_to_the_block_characters() {
        // Bit `row * 2 + column`: rows 0 and 1 are the upper half.
        assert_eq!(Glyphs::Octants.char(0b0000_1111), '▀');
        assert_eq!(Glyphs::Quadrants.char(0b0000_1111), '▀');
        assert_eq!(Glyphs::Quadrants.char(0b0101_0101), '▌');
        assert_eq!(Glyphs::Quadrants.char(0b1000_0001), '▚');
        assert_eq!(Glyphs::Sextants.char(0b0101_0101), '▌');
        // A dot in the top left: one octant, a sextant, a quadrant.
        assert_eq!(Glyphs::Octants.char(0b1), '\u{1CEA8}');
        assert_eq!(Glyphs::Sextants.char(0b1), '\u{1FB00}');
        assert_eq!(Glyphs::Quadrants.char(0b1), '▘');
        assert_eq!(Glyphs::Octants.char(0), ' ');
        assert_eq!(Glyphs::Octants.char(0xFF), '█');
        assert!(OCTANTS.iter().all(|&c| c == ' ' || is_block(c)));
        assert!(SEXTANTS.iter().all(|&c| c == ' ' || is_block(c)));
        assert_eq!(Glyphs::parse("6"), Some(Glyphs::Sextants));
        assert_eq!(Glyphs::Octants.next(), Glyphs::Quadrants);
    }

    #[test]
    fn a_wide_road_is_a_band_of_blocks_in_its_colour() {
        let e = EXTENT as i16;
        let road = |y, ex| LineVertex { x: 0, y, ex, ey: 0, class: Class::Motorway as u8 };
        let tile = Tile {
            // A motorway down the middle of tile 14/0/0, seen at zoom 17: wide, with its casing.
            line_vertices: vec![
                LineVertex { x: e / 2, ..road(0, 63) },
                LineVertex { x: e / 2, ..road(0, -63) },
                LineVertex { x: e / 2, ..road(e, 63) },
                LineVertex { x: e / 2, ..road(e, -63) },
            ],
            line_indices: vec![0, 1, 2, 1, 3, 2],
            ..Tile::default()
        };
        let theme = Theme::builtin("cigno").unwrap();
        let look = theme.look(Class::Motorway);
        if !look.shown(17.0) {
            return;
        }
        let n = f64::from(1u32 << 14);
        let view = View { x: 0.5 / n, y: 0.5 / n, zoom: 17.0, cols: 40, rows: 10, aspect: 2.0 };
        let grid = draw(
            &[(TileId::new(14, 0, 0), &tile)],
            &theme,
            &view,
            Options {
                names: false,
                glyphs: Glyphs::Octants,
                braille: false,
                look: Look::Blocks,
                few_colours: false,
                wide_ambiguous: false,
            },
            &[],
        );
        let line = rgb(look.color_at(17.0));
        let row = &grid[5 * 40..6 * 40];
        // The middle columns carry the line's colour, as background or foreground; no Braille anywhere.
        assert!(row[18..22].iter().any(|c| c.bg == line || c.fg == line), "{row:?}");
        assert!(grid.iter().all(|c| !('\u{2800}'..='\u{28FF}').contains(&c.ch)));
        // Away from the road: the map's background.
        assert_eq!(row[2].bg, rgb(theme.background()));
    }

    #[test]
    fn glyphs_by_the_terminals_name_and_version() {
        for (version, glyphs) in [
            ("kitty(0.40.1)", Glyphs::Octants),
            ("kitty(0.36.4)", Glyphs::Sextants),
            ("kitty(0.18.0)", Glyphs::Quadrants),
            ("ghostty 1.1.1", Glyphs::Octants),
            ("ghostty 1.1.0", Glyphs::Sextants),
            ("WezTerm 20240203-110809-5046fc22", Glyphs::Sextants),
            ("foot(1.20.2)", Glyphs::Octants),
            ("foot(1.16.0-5-g0e2ed4c9)", Glyphs::Sextants),
            ("VTE(8002)", Glyphs::Octants),
            ("VTE(7600)", Glyphs::Sextants),
            ("iTerm2 3.5.10", Glyphs::Sextants),
            ("Rio 0.2.10", Glyphs::Octants),
            ("XTerm(398)", Glyphs::Quadrants),
            ("tmux 3.5a", Glyphs::Quadrants),
            ("xterm.js(5.5.0)", Glyphs::Quadrants),
            ("", Glyphs::Quadrants),
        ] {
            assert_eq!(Glyphs::drawn_by(version), glyphs, "{version}");
        }
    }

    #[test]
    fn the_text_look_draws_patterns_and_box_lines() {
        let e = EXTENT as i16;
        let water = |x, y| FillVertex { x, y, class: Class::Water };
        let road = |x, y, ex| LineVertex { x, y, ex, ey: 0, class: Class::Motorway as u8 };
        let tile = Tile {
            // The left half water; a motorway across the right half, level, at a quarter of the height.
            fill_vertices: vec![water(0, 0), water(e / 2, 0), water(e / 2, e), water(0, e)],
            fill_indices: vec![0, 1, 2, 0, 2, 3],
            line_vertices: vec![
                road(e / 2 + 100, e / 4, 63),
                road(e / 2 + 100, e / 4, -63),
                road(e - 100, e / 4, 63),
                road(e - 100, e / 4, -63),
            ],
            line_indices: vec![0, 1, 2, 1, 3, 2],
            ..Tile::default()
        };
        let theme = Theme::builtin("cigno").unwrap();
        let n = f64::from(1u32 << 14);
        let view = View { x: 0.5 / n, y: 0.5 / n, zoom: 15.0, cols: 64, rows: 32, aspect: 2.0 };
        let options = Options {
            names: false,
            glyphs: Glyphs::Quadrants,
            braille: false,
            look: Look::Text,
            few_colours: false,
            wide_ambiguous: false,
        };
        let grid = draw(&[(TileId::new(14, 0, 0), &tile)], &theme, &view, options, &[]);
        let text: String = grid.iter().map(|c| c.ch).collect();
        assert!(text.contains('~'), "water as waves");
        if theme.look(Class::Motorway).shown(15.0) {
            let row: String = grid[8 * 64..9 * 64].iter().map(|c| c.ch).collect();
            assert!(row.contains("══"), "a level motorway as a double line: {row:?}");
        }
        // The pattern is fixed to the world: moved by its period (4 columns), the water looks the same.
        let moved = View { x: view.x - 4.0 * view.cell_world().0, ..view };
        let again = draw(&[(TileId::new(14, 0, 0), &tile)], &theme, &moved, options, &[]);
        assert_eq!(grid[20 * 64 + 10].ch, again[20 * 64 + 14].ch);
        assert_eq!(box_char(NORTH | EAST | SOUTH | WEST, Stroke::Heavy), '╋');
        assert_eq!(box_char(EAST | WEST, Stroke::Dashed), '╌');
        assert_eq!(box_char(NORTH | EAST, Stroke::Dashed), '└');
    }

    #[test]
    fn width_stops_interpolate_and_hold_outside() {
        let stops = [(10.0, 1.0), (14.0, 16.0)];
        assert_eq!(width_at(&stops, 8.0), 1.0);
        assert_eq!(width_at(&stops, 20.0), 16.0);
        assert!((width_at(&stops, 12.0) - 4.0).abs() < 1e-4);
        assert_eq!(width_at(&[], 12.0), 1.0);
    }
}
