// SPDX-License-Identifier: AGPL-3.0-or-later
//! The sea from ready-made water polygons (`--water`): OpenStreetMap's coastline processed into polygons by
//! osmdata.openstreetmap.de (`water-polygons-split-4326.zip`, unpacked; ODbL, © OpenStreetMap contributors).
//!
//! A small reader of ESRI shapefiles (`.shp`), only what those files use: polygons (shape type 5) in WGS 84
//! degrees. The file is untrusted data: every length is checked against the record and the file before anything
//! is read or allocated, coordinates must be finite degrees, and a broken record stops the run with its number.
//! The attribute table (`.dbf`) is not needed and not read.

use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use birdokulo_map_format::{lon_lat_to_world, world_to_lon_lat};
use kernoid_runtime::bail;
use kernoid_runtime::error::{Context, Result};

use crate::geom::{P, Rect, clip_ring, point_in_ring, ring_area};

/// Shape types: none (allowed anywhere) and polygon.
const NULL_SHAPE: i32 = 0;
const POLYGON: i32 = 5;
/// A record larger than this is refused (the largest in the split file is a few MB).
const MAX_RECORD: u64 = 256 << 20;

/// What was read.
#[derive(Debug, Default)]
pub struct Stats {
    pub records: usize,
    pub inside: usize,
    pub polygons: usize,
    pub points: usize,
}

/// The `.shp` file for `--water <path>`: the file itself, or a directory holding `water_polygons.shp` (directly or
/// in `water-polygons-split-4326/`, as the ZIP unpacks).
pub fn find(path: &Path) -> Result<PathBuf> {
    if path.is_file() {
        return Ok(path.to_path_buf());
    }
    for candidate in [path.join("water_polygons.shp"), path.join("water-polygons-split-4326/water_polygons.shp")] {
        if candidate.is_file() {
            return Ok(candidate);
        }
    }
    bail!("{}: no water_polygons.shp (unpack water-polygons-split-4326.zip there)", path.display())
}

fn be_i32(b: &[u8]) -> i32 {
    i32::from_be_bytes([b[0], b[1], b[2], b[3]])
}

fn le_i32(b: &[u8]) -> i32 {
    i32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

fn le_f64(b: &[u8]) -> f64 {
    f64::from_le_bytes(b[..8].try_into().expect("8 bytes"))
}

/// The polygons of `shp` that reach into `area` (world coordinates), clipped to it, in world coordinates: outer
/// ring first, then its holes (islands).
pub fn read(shp: &Path, area: Rect) -> Result<(Vec<Vec<Vec<P>>>, Stats)> {
    let file = File::open(shp).with_context(|| format!("opening {}", shp.display()))?;
    let file_len = file.metadata()?.len();
    let mut r = BufReader::with_capacity(1 << 20, file);
    let mut header = [0u8; 100];
    r.read_exact(&mut header).context("shapefile header")?;
    if be_i32(&header[0..4]) != 9994 || le_i32(&header[28..32]) != 1000 {
        bail!("{} is not a shapefile", shp.display());
    }
    let declared = be_i32(&header[24..28]) as i64 * 2;
    if declared < 100 || declared as u64 > file_len {
        bail!("{}: the header's length ({declared} bytes) does not fit the file ({file_len})", shp.display());
    }
    let kind = le_i32(&header[32..36]);
    if kind != POLYGON {
        bail!("{}: shape type {kind}, expected polygons (5)", shp.display());
    }
    // The area in degrees, for skipping records by their box.
    let (west, north) = world_to_lon_lat(area.x0, area.y0);
    let (east, south) = world_to_lon_lat(area.x1, area.y1);
    let mut stats = Stats::default();
    let mut out = Vec::new();
    let mut at: u64 = 100;
    let end = declared as u64;
    let mut content = Vec::new();
    while at + 8 <= end {
        let mut rec = [0u8; 8];
        r.read_exact(&mut rec).with_context(|| format!("record header at byte {at}"))?;
        let number = be_i32(&rec[0..4]);
        let len = be_i32(&rec[4..8]);
        if len < 2 || (len as u64) * 2 > MAX_RECORD || at + 8 + len as u64 * 2 > end {
            bail!("{}: record {number} at byte {at} has a bad length ({len} words)", shp.display());
        }
        let len = len as u64 * 2;
        stats.records += 1;
        // Shape type and box first: most records lie elsewhere and are skipped unread.
        let head = len.min(36) as usize;
        let mut first = [0u8; 36];
        r.read_exact(&mut first[..head])?;
        let kind = le_i32(&first[0..4]);
        let skip = |r: &mut BufReader<File>, n: u64| r.seek(SeekFrom::Current(n as i64));
        if kind == NULL_SHAPE {
            skip(&mut r, len - head as u64)?;
            at += 8 + len;
            continue;
        }
        if kind != POLYGON || head < 36 {
            bail!("{}: record {number} has shape type {kind}, expected polygons", shp.display());
        }
        let b = [le_f64(&first[4..]), le_f64(&first[12..]), le_f64(&first[20..]), le_f64(&first[28..])];
        if !b.iter().all(|v| v.is_finite()) {
            bail!("{}: record {number} has a box that is not finite", shp.display());
        }
        if b[2] < west || b[0] > east || b[3] < south || b[1] > north {
            skip(&mut r, len - 36)?;
            at += 8 + len;
            continue;
        }
        content.clear();
        content.resize((len - 36) as usize, 0);
        r.read_exact(&mut content)?;
        let rings = polygon(&content).with_context(|| format!("{}: record {number}", shp.display()))?;
        stats.inside += 1;
        for polygon in assemble(rings) {
            let mut clipped: Vec<Vec<P>> = Vec::with_capacity(polygon.len());
            for (i, ring) in polygon.iter().enumerate() {
                let ring = clip_ring(ring, area);
                if ring.len() >= 3 && ring_area(&ring).abs() > 0.0 {
                    clipped.push(ring);
                } else if i == 0 {
                    break;
                }
            }
            if !clipped.is_empty() {
                stats.points += clipped.iter().map(Vec::len).sum::<usize>();
                stats.polygons += 1;
                out.push(clipped);
            }
        }
        at += 8 + len;
    }
    Ok((out, stats))
}

/// The rings of a polygon record after its shape type and box (world coordinates; the closing point dropped).
fn polygon(b: &[u8]) -> Result<Vec<Vec<P>>> {
    if b.len() < 8 {
        bail!("too short");
    }
    let (parts, points) = (le_i32(&b[0..4]), le_i32(&b[4..8]));
    if parts < 1 || points < 0 {
        bail!("{parts} parts, {points} points");
    }
    let (parts, points) = (parts as usize, points as usize);
    let need = parts.checked_mul(4).and_then(|p| points.checked_mul(16).and_then(|q| q.checked_add(p + 8)));
    if need != Some(b.len()) {
        bail!("{parts} parts and {points} points do not fill its {} bytes", b.len());
    }
    let starts: Vec<usize> =
        b[8..8 + parts * 4].as_chunks::<4>().0.iter().map(|c| le_i32(c).max(-1) as usize).collect();
    let coords = &b[8 + parts * 4..];
    let mut rings = Vec::with_capacity(parts);
    for k in 0..parts {
        let (from, to) = (starts[k], if k + 1 < parts { starts[k + 1] } else { points });
        if from > to || to > points || (k == 0 && from != 0) {
            bail!("part {k} runs from point {from} to {to} of {points}");
        }
        let mut ring: Vec<P> = Vec::with_capacity(to - from);
        for c in coords[from * 16..to * 16].as_chunks::<16>().0 {
            let (lon, lat) = (le_f64(c), le_f64(&c[8..]));
            if !(lon.is_finite() && lat.is_finite() && (-180.0..=180.0).contains(&lon) && (-90.0..=90.0).contains(&lat))
            {
                bail!("a point outside the world: {lon}, {lat}");
            }
            let (x, y) = lon_lat_to_world(lon, lat);
            ring.push([x, y]);
        }
        if ring.len() > 1 && ring.first() == ring.last() {
            ring.pop();
        }
        if ring.len() >= 3 {
            rings.push(ring);
        }
    }
    Ok(rings)
}

/// Rings to polygons. Shapefiles wind outer rings clockwise and holes anticlockwise with y pointing north; world
/// coordinates point y south, so here outer rings have a positive [`ring_area`]. Each hole goes to the smallest
/// outer ring containing it.
fn assemble(rings: Vec<Vec<P>>) -> Vec<Vec<Vec<P>>> {
    let (outers, holes): (Vec<_>, Vec<_>) = rings.into_iter().partition(|r| ring_area(r) > 0.0);
    let mut polygons: Vec<Vec<Vec<P>>> = outers.into_iter().map(|o| vec![o]).collect();
    polygons.sort_by(|a, b| ring_area(&a[0]).abs().total_cmp(&ring_area(&b[0]).abs()));
    for hole in holes {
        if let Some(p) = polygons.iter_mut().find(|p| point_in_ring(hole[0], &p[0])) {
            p.push(hole);
        }
    }
    polygons
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A shapefile with the given polygon records (rings in degrees, outer clockwise as seen with y north).
    fn shapefile(records: &[Vec<Vec<[f64; 2]>>]) -> Vec<u8> {
        let mut body = Vec::new();
        for (n, rings) in records.iter().enumerate() {
            let mut c = Vec::new();
            c.extend_from_slice(&POLYGON.to_le_bytes());
            let all: Vec<[f64; 2]> = rings.iter().flatten().copied().collect();
            let (x0, y0) = all.iter().fold((f64::MAX, f64::MAX), |a, p| (a.0.min(p[0]), a.1.min(p[1])));
            let (x1, y1) = all.iter().fold((f64::MIN, f64::MIN), |a, p| (a.0.max(p[0]), a.1.max(p[1])));
            for v in [x0, y0, x1, y1] {
                c.extend_from_slice(&v.to_le_bytes());
            }
            c.extend_from_slice(&(rings.len() as i32).to_le_bytes());
            c.extend_from_slice(&(all.len() as i32).to_le_bytes());
            let mut start = 0i32;
            for r in rings {
                c.extend_from_slice(&start.to_le_bytes());
                start += r.len() as i32;
            }
            for p in &all {
                c.extend_from_slice(&p[0].to_le_bytes());
                c.extend_from_slice(&p[1].to_le_bytes());
            }
            body.extend_from_slice(&(n as i32 + 1).to_be_bytes());
            body.extend_from_slice(&((c.len() / 2) as i32).to_be_bytes());
            body.extend_from_slice(&c);
        }
        let mut h = vec![0u8; 100];
        h[0..4].copy_from_slice(&9994i32.to_be_bytes());
        h[24..28].copy_from_slice((((100 + body.len()) / 2) as i32).to_be_bytes().as_slice());
        h[28..32].copy_from_slice(&1000i32.to_le_bytes());
        h[32..36].copy_from_slice(&POLYGON.to_le_bytes());
        h.extend_from_slice(&body);
        h
    }

    fn world(w: f64, s: f64, e: f64, n: f64) -> Rect {
        let (x0, y0) = lon_lat_to_world(w, n);
        let (x1, y1) = lon_lat_to_world(e, s);
        Rect { x0, y0, x1, y1 }
    }

    #[test]
    fn reads_clips_and_skips() {
        // A sea cell 8–9° E, 54–55° N with an island (anticlockwise), and one far away.
        let cell = vec![[8.0, 54.0], [8.0, 55.0], [9.0, 55.0], [9.0, 54.0], [8.0, 54.0]];
        let island = vec![[8.4, 54.4], [8.6, 54.4], [8.6, 54.6], [8.4, 54.6], [8.4, 54.4]];
        let far = vec![vec![[100.0, 0.0], [100.0, 1.0], [101.0, 1.0], [101.0, 0.0], [100.0, 0.0]]];
        let dir = std::env::temp_dir().join(format!("birdokulo-water-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("water_polygons.shp");
        std::fs::write(&path, shapefile(&[vec![cell, island], far])).unwrap();
        assert_eq!(find(&dir).unwrap(), path);
        // Clipped to 8.5–10° E: half the cell, the island cut in half too.
        let (polygons, stats) = read(&path, world(8.5, 53.0, 10.0, 56.0)).unwrap();
        assert_eq!((stats.records, stats.inside, stats.polygons), (2, 1, 1));
        assert_eq!(polygons[0].len(), 2);
        let (w, _) = world_to_lon_lat(polygons[0][0].iter().map(|p| p[0]).fold(f64::MAX, f64::min), 0.0);
        assert!((w - 8.5).abs() < 1e-9);
        assert!(ring_area(&polygons[0][0]) > 0.0 && ring_area(&polygons[0][1]) < 0.0);
        // Nothing there.
        assert!(read(&path, world(20.0, 40.0, 21.0, 41.0)).unwrap().0.is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn broken_records_are_refused() {
        let cell = vec![[8.0, 54.0], [8.0, 55.0], [9.0, 55.0], [9.0, 54.0], [8.0, 54.0]];
        let good = shapefile(&[vec![cell]]);
        let dir = std::env::temp_dir().join(format!("birdokulo-water-bad-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("bad.shp");
        let area = world(0.0, 40.0, 20.0, 60.0);
        // More points claimed than the record holds.
        let mut bad = good.clone();
        bad[100 + 8 + 40..100 + 8 + 44].copy_from_slice(&1000i32.to_le_bytes());
        std::fs::write(&path, &bad).unwrap();
        assert!(read(&path, area).is_err());
        // A record longer than the file.
        let mut bad = good.clone();
        bad[104..108].copy_from_slice(&0x7fff_ffffi32.to_be_bytes());
        std::fs::write(&path, &bad).unwrap();
        assert!(read(&path, area).is_err());
        // A point that is not a number.
        let mut bad = good.clone();
        let at = bad.len() - 16;
        bad[at..at + 8].copy_from_slice(&f64::NAN.to_le_bytes());
        std::fs::write(&path, &bad).unwrap();
        assert!(read(&path, area).is_err());
        // Not a shapefile.
        std::fs::write(&path, [0u8; 100]).unwrap();
        assert!(read(&path, area).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
