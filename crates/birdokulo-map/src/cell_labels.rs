// SPDX-License-Identifier: MIT
//! Label placement on a grid of character cells (`docs/map.md`, "Labels in cells"), for a host that writes names as
//! text – the terminal interface (`docs/tui.md`). The same labels as the GPU map's ([`crate::labels`]): the same
//! layers, classes, zoom levels and order (priority, then population or rank), but a name takes whole cells and no
//! two names share one. The camera's physical pixels are the cells ([`crate::Camera`] with `pixel_aspect`, the
//! cell's height over its width); nothing fades.
//!
//! Point labels sit centred on their point, or with their symbol on the point and the name two cells to its right.
//! Names along lines take the longest straight segment that holds them – in a row where it runs within 20° of level,
//! else a character per column (or row) –, and where none does, the line's curve, a character per cell step
//! ([`along`]). Each name keeps a free cell to either side; places and points below zoom 10 a free row above and
//! below and two cells each side, so a country's towns do not crowd. The same name close by is placed once.

use birdokulo_map_format::{Class, EXTENT, Icon};

use crate::labels::{TileLabels, layer};
use crate::style::label_priority;
use crate::{Camera, Theme};

/// Below this zoom, places and points keep a free row above and below and two free columns each side.
pub const SPARSE_BELOW: f64 = 10.0;
/// A name is left out where the same name stands within this many rows and columns.
const DUPLICATE_ROWS: i64 = 3;
const DUPLICATE_COLS: i64 = 16;
/// Steepest a line may run (degrees from level, on the screen) for its name to stand in one row.
const LEVEL_DEGREES: f64 = 20.0;

/// A name placed in cells.
#[derive(Clone, Debug, PartialEq)]
pub struct CellLabel {
    pub class: Class,
    pub text: String,
    /// The cells it takes, `(row, column)`, in reading order: for a name in a row one per column of its width (a
    /// character two cells wide takes two), else one per character.
    pub cells: Vec<(i64, i64)>,
    /// In one row, left to right.
    pub level: bool,
    /// The theme's colours of its class (sRGB, alpha).
    pub color: [u8; 4],
    pub halo: [u8; 4],
    /// Its symbol and the cell it stands in (two cells left of the name).
    pub symbol: Option<(Icon, (i64, i64))>,
}

/// What the host adds to placement in cells.
#[derive(Clone, Copy)]
pub struct CellOptions<'a> {
    /// Label layers shown (`LABELS_*` bits).
    pub mask: u32,
    /// How many cells a text takes in the host's terminal.
    pub width: &'a dyn Fn(&str) -> usize,
    /// World points (markers) whose cells names keep clear of.
    pub keep_clear: &'a [(f64, f64)],
}

impl std::fmt::Debug for CellOptions<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CellOptions").field("mask", &self.mask).field("keep_clear", &self.keep_clear).finish()
    }
}

struct Candidate {
    priority: u8,
    rank: u32,
    class: Class,
    at: Vec<(i64, i64)>,
    text: String,
    color: [u8; 4],
    halo: [u8; 4],
    icon: Option<Icon>,
    /// A place or point (not a line's name): kept further apart from others at low zoom.
    point: bool,
}

/// The height (metres, exaggerated) of a point of a tile on its terrain.
fn height(camera: &Camera, terrain: Option<&birdokulo_map_format::TerrainGrid>, u: f64, v: f64) -> f64 {
    terrain.map_or(0.0, |t| t.at(u, v) * camera.exaggeration)
}

/// The cells of a name of `n` characters along a line (points in cells), centred on it: a character at each cell
/// step (the larger of the steps across and down), so it follows the line's curves. Read left to right – from the
/// end further left, else the other way –, each character in a cell next to the last one's, never further left and,
/// in the same column, never higher, so the name reads in order and no cell holds two. `None` where the line is too
/// short (a cell to spare each side), its middle lies outside the tile (`in_tile`; the neighbours carry the same
/// line) or it turns too sharply for that.
pub fn along(points: &[(f64, f64)], n: usize, in_tile: impl Fn((f64, f64)) -> bool) -> Option<Vec<(i64, i64)>> {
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

/// Places the labels of `tiles` on the camera's grid of cells (its physical pixels, `camera.width` columns by
/// `camera.height` rows): most important first, none touching another.
pub fn place(camera: &Camera, theme: &Theme, tiles: &[TileLabels<'_>], options: CellOptions<'_>) -> Vec<CellLabel> {
    let (cols, rows) = (i64::from(camera.width), i64::from(camera.height));
    let zoom = camera.zoom as f32;
    let zoom10 = (camera.zoom * 10.0 + 1e-6) as u32;
    let width = options.width;
    let shown = |class: Class, min_zoom: u8| options.mask & layer(class) != 0 && zoom10 >= u32::from(min_zoom);
    let level = |w: usize, row: i64, col: i64| (0..w as i64).map(|k| (row, col + k)).collect::<Vec<_>>();
    let mut found = Vec::new();
    for (id, points, lines, terrain) in tiles {
        let n = (1u64 << id.z) as f64;
        let e = f64::from(EXTENT);
        let world = |u: f64, v: f64| ((f64::from(id.x) + u / e) / n, (f64::from(id.y) + v / e) / n);
        let to_cell = |u: f64, v: f64| {
            let (wx, wy) = world(u, v);
            camera.to_screen_at(wx, wy, height(camera, *terrain, u, v))
        };
        for l in points.iter() {
            if !shown(l.class, l.min_zoom) || l.name.is_empty() {
                continue;
            }
            let Some(look) = theme.label(l.class, zoom) else { continue };
            let Some((c, r)) = to_cell(f64::from(l.x), f64::from(l.y)) else { continue };
            let icon = (l.icon != Icon::None).then_some(l.icon);
            // With a symbol: the symbol on the point, the name after it.
            let w = width(&l.name);
            let col = if icon.is_some() { c.floor() as i64 + 2 } else { c.round() as i64 - w as i64 / 2 };
            found.push(Candidate {
                priority: label_priority(l.class),
                rank: l.population,
                class: l.class,
                at: level(w, r.floor() as i64, col),
                text: l.name.clone(),
                color: look.color,
                halo: look.halo,
                icon,
                point: true,
            });
        }
        for l in lines.iter() {
            if !shown(l.class, l.min_zoom) || l.name.is_empty() {
                continue;
            }
            let Some(look) = theme.label(l.class, zoom) else { continue };
            let Some(cells) =
                l.points.iter().map(|p| to_cell(f64::from(p.0), f64::from(p.1))).collect::<Option<Vec<_>>>()
            else {
                continue;
            };
            let w = width(&l.name) as f64;
            let mut buf = [0u8; 4];
            let narrow = l.name.chars().all(|ch| width(ch.encode_utf8(&mut buf)) == 1);
            // The longest segment, whose middle lies in this tile (its neighbours carry the same line), that holds
            // the name with a cell to spare each side: level ones first, the name in a row; others a character per
            // column (or per row, where steeper than a row per column), a step down at each.
            let mut level_best: Option<(f64, Vec<(i64, i64)>)> = None;
            let mut slant_best: Option<(f64, Vec<(i64, i64)>)> = None;
            for (k, s) in l.points.windows(2).enumerate() {
                let (a, b) = (s[0], s[1]);
                let mid = ((f64::from(a.0) + f64::from(b.0)) / 2.0, (f64::from(a.1) + f64::from(b.1)) / 2.0);
                if !((0.0..e).contains(&mid.0) && (0.0..e).contains(&mid.1)) {
                    continue;
                }
                let (ca, cb) = (cells[k], cells[k + 1]);
                let (dx, dy) = (cb.0 - ca.0, cb.1 - ca.1);
                let angle = (dy * camera.pixel_aspect).atan2(dx).to_degrees().abs();
                let angle = angle.min(180.0 - angle);
                let centre = ((ca.0 + cb.0) / 2.0, (ca.1 + cb.1) / 2.0);
                if angle <= LEVEL_DEGREES {
                    if dx.abs() >= w + 2.0 && level_best.as_ref().is_none_or(|b| dx.abs() > b.0) {
                        let col = centre.0.round() as i64 - w as i64 / 2;
                        level_best = Some((dx.abs(), level(w as usize, centre.1.floor() as i64, col)));
                    }
                    continue;
                }
                let count = l.name.chars().count() as f64;
                let steps = dx.abs().max(dy.abs());
                if !narrow || steps < count + 2.0 || slant_best.as_ref().is_some_and(|b| steps <= b.0) {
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
                let start = (steps - count) / 2.0;
                let at = (0..count as usize)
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
                let (x0, y0) = world(0.0, 0.0);
                let (x1, y1) = world(e, e);
                let in_tile = |p: (f64, f64)| {
                    camera.to_world(p.0, p.1).is_some_and(|(x, y)| x >= x0 && x < x1 && y >= y0 && y < y1)
                };
                along(&cells, l.name.chars().count(), in_tile)
            };
            if let Some(at) = level_best.or(slant_best).map(|b| b.1).or_else(curved) {
                found.push(Candidate {
                    priority: label_priority(l.class),
                    rank: u32::from(l.rank),
                    class: l.class,
                    at,
                    text: l.name.clone(),
                    color: look.color,
                    halo: look.halo,
                    icon: None,
                    point: false,
                });
            }
        }
    }
    // Stable: within a key, the tiles' own order (most important first) holds.
    found.sort_by(|a, b| a.priority.cmp(&b.priority).then(b.rank.cmp(&a.rank)));
    let sparse = camera.zoom < SPARSE_BELOW;
    let mut taken = vec![false; (cols * rows).max(0) as usize];
    let inside = |r: i64, c: i64| r >= 0 && r < rows && c >= 0 && c < cols;
    for &(x, y) in options.keep_clear {
        if let Some((c, r)) = camera.to_screen(x, y) {
            let (r, c) = (r.floor() as i64, c.floor() as i64);
            if inside(r, c) {
                taken[(r * cols + c) as usize] = true;
            }
        }
    }
    let mut placed: Vec<CellLabel> = Vec::new();
    for l in found {
        let Some(&(row, col)) = l.at.first() else { continue };
        let symbol_at = l.icon.map(|_| (row, col - 2));
        if !l.at.iter().chain(&symbol_at).all(|&(r, c)| inside(r, c)) {
            continue;
        }
        // The same name close by (a district and its station, a street in two tiles): once is enough.
        if placed.iter().any(|p| {
            let (r, c) = p.cells[0];
            p.text == l.text && (r - row).abs() <= DUPLICATE_ROWS && (c - col).abs() <= DUPLICATE_COLS
        }) {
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
        let level = l.at.windows(2).all(|p| p[1] == (p[0].0, p[0].1 + 1));
        placed.push(CellLabel {
            class: l.class,
            text: l.text,
            cells: l.at,
            level,
            color: l.color,
            halo: l.halo,
            symbol: l.icon.zip(symbol_at),
        });
    }
    placed
}

#[cfg(test)]
mod tests {
    use birdokulo_map_format::{Label, LineLabel, TileId};

    use super::*;
    use crate::LABELS_ALL;

    /// The tile's square in world coordinates contains the point.
    fn in_square(id: TileId, (x, y): (f64, f64)) -> bool {
        let n = (1u64 << id.z) as f64;
        (x * n).floor() == f64::from(id.x) && (y * n).floor() == f64::from(id.y)
    }

    /// A terminal of `cols` × `rows` cells twice as high as wide, looking at the middle of tile 2/1/1.
    fn camera(cols: u32, rows: u32) -> Camera {
        Camera {
            x: 0.375,
            y: 0.375,
            zoom: 2.0,
            pitch: 0.0,
            bearing: 0.0,
            width: cols,
            height: rows,
            pixel_ratio: 1.0 / 8.0,
            elevation: 0.0,
            exaggeration: 0.0,
            pixel_aspect: 2.0,
            wrap: false,
        }
    }

    fn chars(s: &str) -> usize {
        s.chars().count()
    }

    fn options(keep_clear: &[(f64, f64)]) -> CellOptions<'_> {
        CellOptions { mask: LABELS_ALL, width: &chars, keep_clear }
    }

    fn town(x: i16, name: &str, population: u32, icon: Icon) -> Label {
        let e = EXTENT as i16;
        Label { x, y: e / 2, class: Class::Town, population, icon, min_zoom: 0, name: name.into() }
    }

    #[test]
    fn the_larger_place_wins_and_names_keep_clear() {
        let theme = Theme::builtin("cigno").unwrap();
        if theme.label(Class::Town, 2.0).is_none() {
            return;
        }
        let e = EXTENT as i16;
        let id = TileId::new(2, 1, 1);
        let points = [town(e / 2, "Weimar", 65_000, Icon::None), town(e / 2 + 40, "Erfurt", 215_000, Icon::None)];
        let tiles = [(id, &points[..], &[][..], None)];
        let cam = camera(64, 32);
        let placed = place(&cam, &theme, &tiles, options(&[]));
        assert_eq!(placed.len(), 1);
        let p = &placed[0];
        assert_eq!((p.text.as_str(), p.level, p.cells.len()), ("Erfurt", true, 6));
        assert_eq!(p.cells[0].0, 16, "in the middle row");
        assert_eq!(p.color, theme.label(Class::Town, 2.0).unwrap().color);
        // A marker on its cells: left out. Its layer off: nothing.
        let (x, y) = cam.to_world(p.cells[2].1 as f64 + 0.5, p.cells[2].0 as f64 + 0.5).unwrap();
        assert!(in_square(id, (x, y)));
        let placed = place(&cam, &theme, &tiles, options(&[(x, y)]));
        assert!(placed.iter().all(|p| p.text != "Erfurt"), "{placed:?}");
        let off = CellOptions { mask: LABELS_ALL & !crate::LABELS_PLACES, ..options(&[]) };
        assert!(place(&cam, &theme, &tiles, off).is_empty());
    }

    #[test]
    fn a_symbol_stands_on_the_point_and_the_name_after_it() {
        let theme = Theme::builtin("cigno").unwrap();
        if theme.label(Class::Town, 2.0).is_none() {
            return;
        }
        let e = EXTENT as i16;
        let id = TileId::new(2, 1, 1);
        let points = [town(e / 2, "Bahnhof", 1, Icon::Station)];
        let tiles = [(id, &points[..], &[][..], None)];
        let placed = place(&camera(64, 32), &theme, &tiles, options(&[]));
        let p = &placed[0];
        let (r, c) = p.symbol.unwrap().1;
        assert_eq!(p.symbol.unwrap().0, Icon::Station);
        assert_eq!((r, c), (16, 32));
        assert_eq!(p.cells[0], (16, 34));
    }

    #[test]
    fn street_names_take_a_row_or_a_slant() {
        let theme = Theme::builtin("cigno").unwrap();
        let zoom = 17.0;
        if theme.label(Class::RoadName, zoom as f32).is_none() {
            return;
        }
        let id = TileId::new(14, 8800, 5400);
        let n = f64::from(1u32 << 14);
        let mut cam = camera(80, 40);
        (cam.x, cam.y, cam.zoom) = ((8800.5) / n, (5400.5) / n, zoom);
        let e = EXTENT as i16;
        let road = |points: Vec<(i16, i16)>, name: &str| LineLabel {
            class: Class::RoadName,
            rank: 3,
            min_zoom: 0,
            points,
            name: name.into(),
        };
        // Level across the middle; steep down the side.
        let lines = [
            road(vec![(0, e / 2), (e, e / 2)], "Marktstraße"),
            road(vec![(e / 2 + e / 32, 0), (e / 2 + e / 16, e)], "Steile"),
        ];
        let tiles = [(id, &[][..], &lines[..], None)];
        let placed = place(&cam, &theme, &tiles, options(&[]));
        let level = placed.iter().find(|p| p.text == "Marktstraße").unwrap();
        assert!(level.level && level.cells.len() == 11 && level.cells.iter().all(|c| c.0 == 20), "{level:?}");
        let slant = placed.iter().find(|p| p.text == "Steile").unwrap();
        assert!(!slant.level && slant.cells.len() == 6, "{slant:?}");
        assert!(slant.cells.windows(2).all(|p| p[1].0 == p[0].0 + 1), "a row down per character: {slant:?}");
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
}
