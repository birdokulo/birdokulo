// SPDX-License-Identifier: AGPL-3.0-or-later
//! Tiles into character cells (`docs/tui.md`, "Drawing"): areas as upper half blocks (1 × 2 per cell), lines as
//! Braille dots (2 × 4 per cell), names as text. No I/O and no terminal here: tiles and a view in, a grid of cells
//! out – so it is tested on its own.

use birdokulo_map::Theme;
use birdokulo_map::style::label_priority;
use birdokulo_map_format::{Class, EXTENT, Tile, TileId};
use unicode_width::UnicodeWidthStr;

/// Logical pixels across one cell: a 256-pixel tile is 32 columns wide, so a zoom level shows about as much as the
/// GPU map does on a screen of the terminal's size.
pub const CELL_PIXELS: f64 = 8.0;
/// Tile pixels at zoom 0.
const WORLD_PIXELS: f64 = 256.0;

/// An sRGB colour.
pub type Rgb = [u8; 3];

/// One cell: a character with its colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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

/// What to draw besides areas and lines.
#[derive(Clone, Copy, Debug)]
pub struct Options {
    /// Names and house numbers.
    pub names: bool,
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

/// A grid of the given resolution per cell that triangles are filled into, by the centre of each sub-cell.
struct Raster {
    w: usize,
    h: usize,
    px: Vec<Rgb>,
}

impl Raster {
    fn new(w: usize, h: usize, bg: Rgb) -> Raster {
        Raster { w, h, px: vec![bg; w * h] }
    }

    /// Fills a triangle given in raster units.
    fn triangle(&mut self, p: [(f64, f64); 3], colour: [f32; 4]) {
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
                    let at = j * self.w + i;
                    self.px[at] = blend(self.px[at], colour);
                }
            }
        }
    }

    /// A line one sub-cell thick, for roads wider than a cell.
    fn line(&mut self, a: (f64, f64), b: (f64, f64), colour: [f32; 4]) {
        let (w, h) = (self.w, self.h);
        segment(a, b, w as f64, h as f64, |i, j| {
            if i < w && j < h {
                let at = j * w + i;
                self.px[at] = blend(self.px[at], colour);
            }
        });
    }
}

/// Clips a segment to `0..w × 0..h` (Liang–Barsky) and walks its sub-cells (Bresenham).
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

/// Draws the tiles into a grid of `view.cols × view.rows` cells, row by row.
pub fn draw(tiles: &[(TileId, &Tile)], theme: &Theme, view: &View, options: Options, markers: &[Marker]) -> Vec<Cell> {
    let (cols, rows) = (usize::from(view.cols), usize::from(view.rows));
    let zoom = view.zoom as f32;
    let background = rgb(theme.background());
    // Areas and buildings at 1 × 2 per cell.
    let mut areas = Raster::new(cols, rows * 2, background);
    let to_half = |id: TileId, x: i16, y: i16| {
        let (ox, oy, s) = tile_frame(id);
        let (c, r) = view.to_cell(ox + f64::from(x) * s, oy + f64::from(y) * s);
        (c, r * 2.0)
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
        let p = t.map(|i| tile.fill_vertices.get(i as usize).map(|v| to_half(id, v.x, v.y)));
        if let [Some(a), Some(b), Some(c)] = p {
            areas.triangle([a, b, c], look.color_at(zoom));
        }
    }
    for &(id, tile) in tiles {
        for t in tile.building_indices.as_chunks::<3>().0 {
            let p = t.map(|i| tile.building_vertices.get(i as usize));
            let [Some(a), Some(b), Some(c)] = p else { continue };
            let look = theme.look(a.class);
            if look.shown(zoom) {
                areas.triangle(
                    [to_half(id, a.x, a.y), to_half(id, b.x, b.y), to_half(id, c.x, c.y)],
                    look.color_at(zoom),
                );
            }
        }
    }
    // Lines: centre lines (both vertices of a pair share the point), in class order. Wider than a cell: an area of
    // its own colour; else Braille dots.
    let mut segments: Vec<(u8, TileId, u32, u32)> = Vec::new();
    for &(id, tile) in tiles {
        for q in tile.line_indices.as_chunks::<6>().0 {
            let Some(v) = tile.line_vertices.get(q[0] as usize) else { continue };
            segments.push((v.class, id, q[0], q[2]));
        }
    }
    segments.sort_by_key(|s| s.0);
    let mut dots = vec![0u8; cols * rows];
    let mut ink: Vec<Option<Rgb>> = vec![None; cols * rows];
    for (class, id, a, b) in segments {
        let Some(class) = Class::from_u8(class) else { continue };
        let look = theme.look(class);
        if !look.shown(zoom) {
            continue;
        }
        let tile = by_id[&id];
        let (Some(va), Some(vb)) = (tile.line_vertices.get(a as usize), tile.line_vertices.get(b as usize)) else {
            continue;
        };
        let (pa, pb) = (to_half(id, va.x, va.y), to_half(id, vb.x, vb.y));
        let colour = look.color_at(zoom);
        if colour[3] <= 0.0 {
            continue;
        }
        if f64::from(width_at(&look.width, zoom)) >= CELL_PIXELS {
            areas.line(pa, pb, colour);
            continue;
        }
        // Half-cell units to dots: 2 across and 2 down per half cell. A dot is too small for a line and its casing,
        // so each cell takes whichever of the two stands out more from the area under it (a white road with a grey
        // casing on a light map: the casing).
        let (da, db) = ((pa.0 * 2.0, pa.1 * 2.0), (pb.0 * 2.0, pb.1 * 2.0));
        let line = rgb(colour);
        let casing = look.casing_at(zoom);
        let casing = (casing[3] > 0.0 && f64::from(width_at(&look.casing_width, zoom)) > 0.0).then(|| rgb(casing));
        segment(da, db, (cols * 2) as f64, (rows * 4) as f64, |i, j| {
            let (c, r) = (i / 2, j / 4);
            if c < cols && r < rows {
                let under = areas.px[(2 * r) * cols + c];
                let pick = match casing {
                    Some(casing) if contrast(casing, under) > contrast(line, under) => casing,
                    _ => line,
                };
                dots[r * cols + c] |= BRAILLE[i % 2][j % 4];
                ink[r * cols + c] = Some(pick);
            }
        });
    }
    let mut grid: Vec<Cell> = (0..cols * rows)
        .map(|at| {
            let (c, r) = (at % cols, at / cols);
            let (top, bottom) = (areas.px[(2 * r) * cols + c], areas.px[(2 * r + 1) * cols + c]);
            match ink[at] {
                Some(fg) => Cell { ch: char::from_u32(0x2800 + u32::from(dots[at])).unwrap_or(' '), fg, bg: top },
                None if top == bottom => Cell { ch: ' ', fg: top, bg: top },
                None => Cell { ch: '▀', fg: top, bg: bottom },
            }
        })
        .collect();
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

/// A name is left out where the same name stands within this many rows and columns.
const DUPLICATE_ROWS: i64 = 3;
const DUPLICATE_COLS: i64 = 16;

/// A name to place: priority (smaller first), rank (larger first), the row and first column, its text and colour.
struct Candidate {
    priority: u8,
    rank: u32,
    row: i64,
    col: i64,
    text: String,
    colour: Rgb,
}

/// Names as text: point labels by class, then rank; street names only where a segment runs within ±20° of
/// horizontal and is long enough. A name takes its cells and one free cell each side; one that would touch a placed
/// name is left out. The cells keep their background.
fn labels(tiles: &[(TileId, &Tile)], theme: &Theme, view: &View, grid: &mut [Cell]) {
    let (cols, rows) = (i64::from(view.cols), i64::from(view.rows));
    let zoom = view.zoom as f32;
    let tenths = (view.zoom * 10.0).floor() as i64;
    let mut found = Vec::new();
    let to_cell = |id: TileId, x: f64, y: f64| {
        let (ox, oy, s) = tile_frame(id);
        view.to_cell(ox + x * s, oy + y * s)
    };
    for &(id, tile) in tiles {
        for l in &tile.labels {
            if i64::from(l.min_zoom) > tenths || l.name.is_empty() {
                continue;
            }
            let Some(look) = theme.label(l.class, zoom) else { continue };
            let width = l.name.width() as i64;
            let (c, r) = to_cell(id, f64::from(l.x), f64::from(l.y));
            found.push(Candidate {
                priority: label_priority(l.class),
                rank: l.population,
                row: r.floor() as i64,
                col: c.round() as i64 - width / 2,
                text: l.name.clone(),
                colour: [look.color[0], look.color[1], look.color[2]],
            });
        }
        for l in &tile.line_labels {
            if i64::from(l.min_zoom) > tenths || l.name.is_empty() {
                continue;
            }
            let Some(look) = theme.label(l.class, zoom) else { continue };
            let width = l.name.width() as f64;
            // The longest segment that runs nearly level and holds the name with a cell to spare each side, whose
            // middle lies in this tile (its neighbours carry the same line).
            let best = l
                .points
                .windows(2)
                .filter_map(|w| {
                    let (a, b) = (w[0], w[1]);
                    let mid = ((f64::from(a.0) + f64::from(b.0)) / 2.0, (f64::from(a.1) + f64::from(b.1)) / 2.0);
                    let inside = (0.0..f64::from(EXTENT)).contains(&mid.0) && (0.0..f64::from(EXTENT)).contains(&mid.1);
                    let (ca, cb) =
                        (to_cell(id, f64::from(a.0), f64::from(a.1)), to_cell(id, f64::from(b.0), f64::from(b.1)));
                    let (dx, dy) = (cb.0 - ca.0, (cb.1 - ca.1) * view.aspect);
                    let level = dy.atan2(dx).to_degrees().abs();
                    let level = level.min(180.0 - level);
                    (inside && level <= 20.0 && dx.abs() >= width + 2.0)
                        .then(|| (dx.abs(), ((ca.0 + cb.0) / 2.0, (ca.1 + cb.1) / 2.0)))
                })
                .max_by(|a, b| a.0.total_cmp(&b.0));
            if let Some((_, (c, r))) = best {
                found.push(Candidate {
                    priority: label_priority(l.class),
                    rank: u32::from(l.rank),
                    row: r.floor() as i64,
                    col: c.round() as i64 - width as i64 / 2,
                    text: l.name.clone(),
                    colour: [look.color[0], look.color[1], look.color[2]],
                });
            }
        }
    }
    found.sort_by(|a, b| a.priority.cmp(&b.priority).then(b.rank.cmp(&a.rank)));
    let mut taken = vec![false; (cols * rows) as usize];
    let mut placed: Vec<(String, i64, i64)> = Vec::new();
    for l in found {
        let width = l.text.width() as i64;
        if l.row < 0 || l.row >= rows || l.col < 0 || l.col + width > cols {
            continue;
        }
        // The same name close by (a district and its station, a street in two tiles): once is enough.
        if placed
            .iter()
            .any(|(t, r, c)| *t == l.text && (r - l.row).abs() <= DUPLICATE_ROWS && (c - l.col).abs() <= DUPLICATE_COLS)
        {
            continue;
        }
        let (from, to) = ((l.col - 1).max(0), (l.col + width + 1).min(cols));
        if (from..to).any(|c| taken[(l.row * cols + c) as usize]) {
            continue;
        }
        for c in from..to {
            taken[(l.row * cols + c) as usize] = true;
        }
        placed.push((l.text.clone(), l.row, l.col));
        let mut col = l.col;
        for ch in l.text.chars() {
            let w = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0) as i64;
            if w == 0 {
                continue;
            }
            let at = (l.row * cols + col) as usize;
            let bg = grid[at].bg;
            grid[at] = Cell { ch, fg: l.colour, bg };
            // A wide character covers the next cell too; that cell is left as a space for the terminal to overdraw.
            for extra in 1..w {
                let next = (l.row * cols + col + extra) as usize;
                grid[next] = Cell { ch: ' ', fg: l.colour, bg };
            }
            col += w;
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
        draw(&[(TileId::new(1, 0, 0), tile)], &theme, &view(cols, rows), Options { names }, &[])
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
        let off = render(&tile, 64, 32, false);
        let row: String = off[16 * 64..17 * 64].iter().map(|c| c.ch).collect();
        assert!(!row.contains("Erfurt"), "names off: {row:?}");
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
