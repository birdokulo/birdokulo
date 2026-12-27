// SPDX-License-Identifier: AGPL-3.0-or-later
//! Cuts features into tiles, zoom level by zoom level: level of detail by class, simplification and minimum area by
//! zoom, recursive clipping (halving the tile range each step), then line meshes and triangles per tile.

use std::fs;
use std::path::Path;
use std::time::Instant;

use birdokulo_map_format::{Class, EXTENT, Icon, LINE_LABEL_BUFFER, Label, LineLabel, Tile, TileId};
use kernoid_runtime::error::Result;
use rayon::prelude::*;

use crate::geom::{
    P, PointStore, Q, Rect, clip_line, clip_ring, push_line, push_polygon, quantize, ring_area, simplify,
};
use crate::labels;
use crate::osm::Data;
use crate::terrain::Terrain;

/// Buffer around a tile for lines, in tile units: half of the widest line at the largest scale a tile is shown.
const LINE_BUFFER: f64 = 192.0;
/// Buffer for fills (just enough that neighbouring tiles overlap by a hair).
const FILL_BUFFER: f64 = 4.0;
/// Pixels a tile is drawn at, at most, before the next zoom level takes over (for simplification and minimum area).
const TILE_PIXELS: f64 = 512.0;

enum Geom {
    Line(Vec<Q>),
    Polygon(Vec<Vec<Q>>),
    Label(Label),
    LineLabel(LineLabel),
}

struct Piece {
    x: u32,
    y: u32,
    /// The class number (lines may have classes that are not variants of [`Class`]).
    class: u8,
    geom: Geom,
}

#[derive(Debug, Default, Clone)]
pub struct ZoomStats {
    pub z: u8,
    pub tiles: usize,
    pub bytes: u64,
    pub seconds: f64,
}

struct Grid {
    z: u8,
    n: f64,
    /// The columns (tile x, inclusive) of the strip being built.
    cols: (u32, u32),
}

impl Grid {
    fn tile_rect(&self, x: u32, y: u32, buffer: f64) -> Rect {
        let b = buffer / EXTENT as f64;
        Rect {
            x0: (x as f64 - b) / self.n,
            y0: (y as f64 - b) / self.n,
            x1: (x as f64 + 1.0 + b) / self.n,
            y1: (y as f64 + 1.0 + b) / self.n,
        }
    }

    fn range_rect(&self, x0: u32, y0: u32, x1: u32, y1: u32, buffer: f64) -> Rect {
        let a = self.tile_rect(x0, y0, buffer);
        let b = self.tile_rect(x1, y1, buffer);
        Rect { x0: a.x0, y0: a.y0, x1: b.x1, y1: b.y1 }
    }

    /// Tile range covering a rectangle (inclusive), within the strip's columns; none outside them.
    fn range(&self, r: Rect, buffer: f64) -> Option<(u32, u32, u32, u32)> {
        let b = buffer / EXTENT as f64;
        let max = self.n as i64 - 1;
        let t = |v: f64| ((v * self.n).floor() as i64).clamp(0, max) as u32;
        let (bx0, by0, bx1, by1) = (r.x0 - b / self.n, r.y0 - b / self.n, r.x1 + b / self.n, r.y1 + b / self.n);
        let (x0, x1) = (t(bx0).max(self.cols.0), t(bx1).min(self.cols.1));
        (x0 <= x1).then_some((x0, t(by0), x1, t(by1)))
    }

    /// Whether a feature spanning `x0..=x1` (world x) reaches into the strip: [`Grid::range`] is none otherwise,
    /// whatever its y. Checked before a feature is unpacked and simplified – simplifying only shrinks its box – so
    /// that a level in many strips does not simplify every feature once per strip.
    fn reaches(&self, x0: f64, x1: f64, buffer: f64) -> bool {
        let b = buffer / EXTENT as f64;
        let max = self.n as i64 - 1;
        let t = |v: f64| ((v * self.n).floor() as i64).clamp(0, max) as u32;
        t(x0 - b / self.n).max(self.cols.0) <= t(x1 + b / self.n).min(self.cols.1)
    }

    fn in_strip(&self, x: u32) -> bool {
        (self.cols.0..=self.cols.1).contains(&x)
    }

    fn local(&self, x: u32, y: u32, points: &[P]) -> Vec<Q> {
        quantize(points, x as f64 / self.n, y as f64 / self.n, self.n * EXTENT as f64)
    }
}

/// Splits a line over the tile range `(x0, y0)..=(x1, y1)`, halving the range until it is one tile.
fn split_line(g: &Grid, points: &[P], (x0, y0, x1, y1): (u32, u32, u32, u32), class: u8, out: &mut Vec<Piece>) {
    if x0 == x1 && y0 == y1 {
        for piece in clip_line(points, g.tile_rect(x0, y0, LINE_BUFFER)) {
            let q = g.local(x0, y0, &piece);
            if q.len() >= 2 {
                out.push(Piece { x: x0, y: y0, class, geom: Geom::Line(q) });
            }
        }
        return;
    }
    for half in halves(x0, y0, x1, y1) {
        for piece in clip_line(points, g.range_rect(half.0, half.1, half.2, half.3, LINE_BUFFER)) {
            split_line(g, &piece, half, class, out);
        }
    }
}

fn split_polygon(
    g: &Grid,
    rings: &[Vec<P>],
    (x0, y0, x1, y1): (u32, u32, u32, u32),
    class: Class,
    out: &mut Vec<Piece>,
) {
    if x0 == x1 && y0 == y1 {
        let r = g.tile_rect(x0, y0, FILL_BUFFER);
        let clipped: Vec<Vec<Q>> = rings.iter().map(|ring| g.local(x0, y0, &clip_ring(ring, r))).collect();
        if clipped[0].len() >= 3 {
            let rings =
                clipped.into_iter().enumerate().filter(|(i, r)| *i == 0 || r.len() >= 3).map(|(_, r)| r).collect();
            out.push(Piece { x: x0, y: y0, class: class as u8, geom: Geom::Polygon(rings) });
        }
        return;
    }
    for half in halves(x0, y0, x1, y1) {
        let r = g.range_rect(half.0, half.1, half.2, half.3, FILL_BUFFER);
        let outer = clip_ring(&rings[0], r);
        if outer.len() < 3 {
            continue;
        }
        let mut clipped = vec![outer];
        clipped.extend(rings[1..].iter().map(|ring| clip_ring(ring, r)).filter(|ring| ring.len() >= 3));
        split_polygon(g, &clipped, half, class, out);
    }
}

type Range4 = (u32, u32, u32, u32);

fn halves(x0: u32, y0: u32, x1: u32, y1: u32) -> [Range4; 2] {
    if x1 - x0 >= y1 - y0 {
        let mid = x0 + (x1 - x0) / 2;
        [(x0, y0, mid, y1), (mid + 1, y0, x1, y1)]
    } else {
        let mid = y0 + (y1 - y0) / 2;
        [(x0, y0, x1, mid), (x0, mid + 1, x1, y1)]
    }
}

/// Splits a name along a line over the tiles it crosses: each tile gets the line clipped to the tile plus
/// [`LINE_LABEL_BUFFER`] (the client places a name only where its middle lies in the tile).
fn split_line_label(g: &Grid, l: &crate::labels::LineLabel, points: &[P], min_length: f64, out: &mut Vec<Piece>) {
    let buffer = LINE_LABEL_BUFFER as f64;
    let Some((x0, y0, x1, y1)) = g.range(Rect::bbox(points), buffer) else { return };
    for x in x0..=x1 {
        for y in y0..=y1 {
            for piece in clip_line(points, g.tile_rect(x, y, buffer)) {
                let length: f64 = piece.windows(2).map(|w| (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1])).sum();
                if length < min_length {
                    continue;
                }
                let q = g.local(x, y, &piece);
                if q.len() >= 2 {
                    let label = LineLabel {
                        class: l.class,
                        rank: l.rank,
                        min_zoom: l.min_zoom,
                        points: q.iter().map(|p| (p[0], p[1])).collect(),
                        name: l.name.to_string(),
                    };
                    out.push(Piece { x, y, class: l.class as u8, geom: Geom::LineLabel(label) });
                }
            }
        }
    }
}

/// Whether a label shown from `min_zoom` (tenths) belongs in the tiles of level `z`.
fn label_in(min_zoom: u8, z: u8, max_zoom: u8) -> bool {
    z >= (min_zoom / 10).min(max_zoom)
}

fn point_piece(g: &Grid, point: P, class: Class, icon: Icon, min_zoom: u8, rank: u32, name: String) -> Piece {
    let (x, y) = ((point[0] * g.n).floor() as u32, (point[1] * g.n).floor() as u32);
    let q = g.local(x, y, &[point])[0];
    let label = Label { x: q[0], y: q[1], class, population: rank, icon, min_zoom, name };
    Piece { x, y, class: class as u8, geom: Geom::Label(label) }
}

/// Points from the store; a file that cannot be read back (written by this build moments before) ends the build.
fn unpack(store: &PointStore, points: &crate::geom::Points) -> Vec<P> {
    store.unpack(points).unwrap_or_else(|e| panic!("reading back the store of points: {e}"))
}

/// Builds all tiles of one zoom level and writes them below `out`. With `terrain`, every tile gets its terrain grid
/// (tiles inside `bounds` that hold nothing else are written for their terrain alone) and its fills and lines are
/// cut along the grid.
///
/// The level is built in `strips` strips of columns across `bounds`, one after the other: the pieces of one strip
/// are in memory at a time (features reaching into several strips are cut once per strip).
#[allow(clippy::too_many_arguments)]
pub fn build_zoom(
    data: &Data,
    store: &PointStore,
    z: u8,
    max_zoom: u8,
    out: &Path,
    terrain: Option<&Terrain>,
    bounds: Rect,
    strips: u32,
) -> Result<ZoomStats> {
    let t = Instant::now();
    let n = (1u64 << z) as f64;
    let max = (1u64 << z) as i64 - 1;
    let col = |v: f64| ((v * n).floor() as i64).clamp(0, max) as u32;
    let (first, last) = (col(bounds.x0), col(bounds.x1));
    let strips = strips.clamp(1, last - first + 1);
    let width = (last - first + 1).div_ceil(strips);
    let mut stats = ZoomStats { z, ..ZoomStats::default() };
    for k in 0..strips {
        // The first strip reaches to the left edge of the world and the last to the right one, so nothing outside
        // the bounds is lost.
        let from = if k == 0 { 0 } else { first + k * width };
        let to = if k + 1 == strips { max as u32 } else { (first + (k + 1) * width - 1).min(max as u32) };
        if from > to {
            continue;
        }
        let s = build_strip(data, store, z, max_zoom, out, terrain, bounds, (from, to))?;
        stats.tiles += s.tiles;
        stats.bytes += s.bytes;
    }
    stats.seconds = t.elapsed().as_secs_f64();
    Ok(stats)
}

#[allow(clippy::too_many_arguments)]
fn build_strip(
    data: &Data,
    store: &PointStore,
    z: u8,
    max_zoom: u8,
    out: &Path,
    terrain: Option<&Terrain>,
    bounds: Rect,
    cols: (u32, u32),
) -> Result<ZoomStats> {
    let t = Instant::now();
    let g = Grid { z, n: (1u64 << z) as f64, cols };
    let units_per_world = g.n * EXTENT as f64;
    // Simplify to about half a pixel; at the highest level keep (almost) everything, it is overzoomed.
    let tolerance = if z == max_zoom { 1.0 } else { EXTENT as f64 / TILE_PIXELS * 0.5 } / units_per_world;
    let pixels_per_world = g.n * TILE_PIXELS;
    // Fills smaller than about 4 × 4 pixels and lines shorter than about 2 pixels are left out (but at the highest
    // level, which is overzoomed).
    let min_area = if z == max_zoom { 0.0 } else { 16.0 / (pixels_per_world * pixels_per_world) };
    let min_length = if z == max_zoom { 0.0 } else { 2.0 / pixels_per_world };
    let shown = |c: Class| c.min_zoom() <= z && z <= c.max_zoom();

    let mut pieces: Vec<Piece> = data
        .lines
        .par_iter()
        .filter(|f| f.min_zoom <= z && z <= f.max_zoom)
        .filter(|f| {
            let (x0, x1) = f.points.x_span();
            g.reaches(x0, x1, LINE_BUFFER)
        })
        .flat_map_iter(|f| {
            let mut out = Vec::new();
            let all = unpack(store, &f.points);
            let b = Rect::bbox(&all);
            if (b.x1 - b.x0).max(b.y1 - b.y0) < min_length {
                return out;
            }
            let points = simplify(&all, tolerance);
            if points.len() >= 2
                && let Some(range) = g.range(Rect::bbox(&points), LINE_BUFFER)
            {
                split_line(&g, &points, range, f.class, &mut out);
            }
            out
        })
        .chain(
            data.areas
                .par_iter()
                .filter(|f| f.min_zoom <= z && z <= f.max_zoom)
                .filter(|f| {
                    let (x0, x1) = f.rings[0].x_span();
                    g.reaches(x0, x1, FILL_BUFFER)
                })
                .flat_map_iter(|f| {
                    let mut out = Vec::new();
                    let all: Vec<Vec<P>> = f.rings.iter().map(|r| unpack(store, r)).collect();
                    if !f.keep_small && ring_area(&all[0]).abs() < min_area {
                        return out;
                    }
                    let rings: Vec<Vec<P>> = all
                        .iter()
                        .enumerate()
                        .filter(|(i, r)| *i == 0 || ring_area(r).abs() >= min_area)
                        .map(|(_, r)| simplify(r, tolerance))
                        .filter(|r| r.len() >= 3)
                        .collect();
                    if rings.first().is_some_and(|r| r.len() >= 3)
                        && let Some(range) = g.range(Rect::bbox(&rings[0]), FILL_BUFFER)
                    {
                        split_polygon(&g, &rings, range, f.class, &mut out);
                    }
                    out
                }),
        )
        .chain(
            data.places
                .par_iter()
                .filter(|p| shown(p.class) && z <= p.max_zoom && g.in_strip((p.point[0] * g.n).floor() as u32))
                .map(|p| {
                    let (x, y) = ((p.point[0] * g.n).floor() as u32, (p.point[1] * g.n).floor() as u32);
                    let q = g.local(x, y, &[p.point])[0];
                    let label = Label {
                        x: q[0],
                        y: q[1],
                        class: p.class,
                        population: p.population,
                        icon: Icon::None,
                        min_zoom: 0,
                        name: p.name.clone(),
                    };
                    Piece { x, y, class: p.class as u8, geom: Geom::Label(label) }
                }),
        )
        .chain(
            data.labels
                .points
                .par_iter()
                .filter(|p| label_in(p.min_zoom, z, max_zoom) && g.in_strip((p.point[0] * g.n).floor() as u32))
                .map(|p| point_piece(&g, p.point, p.class, p.icon, p.min_zoom, p.rank, p.name.to_string())),
        )
        .chain(
            data.labels
                .lines
                .par_iter()
                .filter(|l| label_in(l.min_zoom, z, max_zoom))
                .filter(|l| {
                    let (x0, x1) = l.points.x_span();
                    g.reaches(x0, x1, LINE_LABEL_BUFFER as f64)
                })
                .flat_map_iter(|l| {
                    let mut out = Vec::new();
                    // A name needs room: lines shorter than about 40 pixels at this level are left out (but at the
                    // highest level, which is overzoomed).
                    let min_length = if z == max_zoom { 0.0 } else { 40.0 / pixels_per_world };
                    let points = simplify(&unpack(store, &l.points), tolerance);
                    if points.len() >= 2 {
                        split_line_label(&g, l, &points, min_length, &mut out);
                    }
                    out
                }),
        )
        .collect();
    pieces.par_sort_by_key(|p| (p.x, p.y, p.class));

    // House numbers (21 million in Germany) go into their tiles by index, not as pieces of their own: tile and
    // index, 12 bytes each, instead of a piece with its own string.
    let mut numbers: Vec<(u32, u32, u32)> = if label_in(labels::HOUSE_NUMBER_ZOOM, z, max_zoom) {
        data.labels
            .numbers
            .list()
            .par_iter()
            .enumerate()
            .map(|(i, n)| {
                let p = n.point();
                ((p[0] * g.n).floor() as u32, (p[1] * g.n).floor() as u32, i as u32)
            })
            .filter(|(x, _, _)| g.in_strip(*x))
            .collect()
    } else {
        Vec::new()
    };
    numbers.par_sort_unstable();

    // Per tile: its pieces and its house numbers (either may be empty), in tile order.
    type Group<'a> = ((u32, u32), &'a [Piece], &'a [(u32, u32, u32)]);
    let mut groups: Vec<Group> = Vec::new();
    let (mut rest, mut rest_numbers) = (pieces.as_slice(), numbers.as_slice());
    loop {
        let key = match (rest.first(), rest_numbers.first()) {
            (Some(p), Some(n)) => (p.x, p.y).min((n.0, n.1)),
            (Some(p), None) => (p.x, p.y),
            (None, Some(n)) => (n.0, n.1),
            (None, None) => break,
        };
        let a = rest.iter().position(|p| (p.x, p.y) != key).unwrap_or(rest.len());
        let b = rest_numbers.iter().position(|n| (n.0, n.1) != key).unwrap_or(rest_numbers.len());
        groups.push((key, &rest[..a], &rest_numbers[..b]));
        rest = &rest[a..];
        rest_numbers = &rest_numbers[b..];
    }
    if terrain.is_some() {
        // Tiles with nothing but terrain, so that the ground has no holes.
        let have: std::collections::HashSet<(u32, u32)> = groups.iter().map(|g| g.0).collect();
        let (x0, y0, x1, y1) = g.range(bounds, 0.0).unwrap_or((1, 0, 0, 0));
        for x in x0..=x1 {
            for y in y0..=y1 {
                if !have.contains(&(x, y)) {
                    groups.push(((x, y), &[], &[]));
                }
            }
        }
    }
    let bytes: Vec<u64> = groups
        .par_iter()
        .map(|&((x, y), group, numbers)| -> Result<u64> {
            let mut tile = Tile { terrain: terrain.and_then(|t| t.grid(z, x, y)), ..Tile::default() };
            if tile.terrain.is_some() {
                tile.flags |= birdokulo_map_format::SOURCE_TERRAIN;
            }
            let grid = tile.terrain.clone();
            // Fills and lines may depart from the terrain by about a pixel at the largest scale the tile is drawn
            // at (it is drawn up to TILE_PIXELS across), but not less than a metre; the highest level is
            // overzoomed, there a metre. The client lifts them towards the camera by 0.3 % of the distance, which
            // covers that.
            let metres_per_unit = crate::buildings::metres_per_world((y as f64 + 0.5) / g.n) / units_per_world;
            let tolerance = if z == max_zoom { 1.0 } else { (metres_per_unit * EXTENT as f64 / TILE_PIXELS).max(1.0) };
            let on_terrain = grid.as_ref().map(|t| (t, tolerance));
            let mut labels: Vec<Label> = Vec::new();
            for (_, _, i) in numbers {
                let n = &data.labels.numbers.list()[*i as usize];
                let q = g.local(x, y, &[n.point()])[0];
                labels.push(Label {
                    x: q[0],
                    y: q[1],
                    class: Class::HouseNumber,
                    population: 0,
                    icon: Icon::None,
                    min_zoom: labels::HOUSE_NUMBER_ZOOM,
                    name: data.labels.numbers.text(*i as usize).into(),
                });
            }
            for p in group.iter() {
                match &p.geom {
                    Geom::Line(q) if let Some((t, tol)) = on_terrain => {
                        push_line(&mut tile, p.class, &birdokulo_map_format::drape::split_on_terrain(q, t, tol))
                    }
                    Geom::Line(q) => push_line(&mut tile, p.class, q),
                    Geom::Polygon(rings) => {
                        let class = Class::from_u8(p.class).expect("a fill class");
                        push_polygon(&mut tile, class, rings, on_terrain)
                    }
                    Geom::Label(l) => labels.push(l.clone()),
                    Geom::LineLabel(l) => tile.line_labels.push(l.clone()),
                }
            }
            tile.line_labels.sort_by_key(|l| (l.class, std::cmp::Reverse(l.rank)));
            // Most important labels first; the client places them in this order.
            labels.sort_by_key(|l| (l.class, std::cmp::Reverse(l.population)));
            tile.labels = labels;
            if tile.is_empty() {
                return Ok(0);
            }
            let id = TileId::new(z, x, y);
            let encoded = birdokulo_map_format::compress(&tile.encode(id));
            let path = out.join(id.path());
            fs::create_dir_all(path.parent().unwrap())?;
            fs::write(&path, &encoded)?;
            Ok(encoded.len() as u64)
        })
        .collect::<Result<_>>()?;
    let tiles = bytes.iter().filter(|b| **b > 0).count();
    Ok(ZoomStats { z: g.z, tiles, bytes: bytes.iter().sum(), seconds: t.elapsed().as_secs_f64() })
}
