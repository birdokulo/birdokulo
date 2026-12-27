// SPDX-License-Identifier: AGPL-3.0-or-later
//! Terrain heights from a GeoTIFF elevation model in ETRS89 / UTM (such as the BKG DGM200: Float32, LZW, one row
//! per strip, EPSG:25832). The file comes from outside, so every offset and length is checked; only what that
//! kind of file uses is read (one band, 32-bit float, no or LZW compression, strips, no predictor).

use std::path::Path;

use kernoid_runtime::error::{Context, Result};
use kernoid_runtime::{bail, ensure};

use birdokulo_map_format::{TERRAIN_SIZE, TerrainGrid, world_to_lon_lat};

use crate::lod2::utm_from_lon_lat;

/// A grid of heights in metres (row 0 north), `NaN` where the model has no data.
#[derive(Debug)]
pub struct Terrain {
    pub zone: u8,
    width: usize,
    height: usize,
    /// Easting and northing of the north-west corner of the north-west cell, and the cell size, in metres.
    origin: [f64; 2],
    cell: f64,
    heights: Vec<f32>,
}

/// The largest grid read (about 1.6 GB of floats): far above DGM200 (14 M cells), below what breaks a machine.
const MAX_CELLS: usize = 400_000_000;

struct Ifd<'a> {
    data: &'a [u8],
    little: bool,
    entries: Vec<(u16, u16, u32, [u8; 4])>,
}

impl Ifd<'_> {
    fn u16_at(&self, at: usize) -> Option<u16> {
        let b: [u8; 2] = self.data.get(at..at + 2)?.try_into().ok()?;
        Some(if self.little { u16::from_le_bytes(b) } else { u16::from_be_bytes(b) })
    }

    fn u32_at(&self, at: usize) -> Option<u32> {
        let b: [u8; 4] = self.data.get(at..at + 4)?.try_into().ok()?;
        Some(if self.little { u32::from_le_bytes(b) } else { u32::from_be_bytes(b) })
    }

    fn f64_at(&self, at: usize) -> Option<f64> {
        let b: [u8; 8] = self.data.get(at..at + 8)?.try_into().ok()?;
        Some(if self.little { f64::from_le_bytes(b) } else { f64::from_be_bytes(b) })
    }

    /// The values of a tag as integers (SHORT or LONG), or as doubles for DOUBLE.
    fn values(&self, tag: u16) -> Option<Vec<f64>> {
        let &(_, kind, count, raw) = self.entries.iter().find(|e| e.0 == tag)?;
        let size = match kind {
            3 => 2,
            4 => 4,
            12 => 8,
            _ => return None,
        };
        let count = count as usize;
        let total = size * count;
        let base = if total <= 4 {
            None
        } else {
            let b = if self.little { u32::from_le_bytes(raw) } else { u32::from_be_bytes(raw) };
            Some(b as usize)
        };
        let mut out = Vec::with_capacity(count.min(1 << 20));
        for i in 0..count {
            let v = match (kind, base) {
                (3, None) => {
                    let b = [raw[i * 2], raw[i * 2 + 1]];
                    (if self.little { u16::from_le_bytes(b) } else { u16::from_be_bytes(b) }) as f64
                }
                (4, None) => (if self.little { u32::from_le_bytes(raw) } else { u32::from_be_bytes(raw) }) as f64,
                (3, Some(b)) => self.u16_at(b.checked_add(i * 2)?)? as f64,
                (4, Some(b)) => self.u32_at(b.checked_add(i * 4)?)? as f64,
                (12, Some(b)) => self.f64_at(b.checked_add(i * 8)?)?,
                _ => return None,
            };
            out.push(v);
        }
        Some(out)
    }

    fn one(&self, tag: u16) -> Option<usize> {
        self.values(tag)?.first().map(|v| *v as usize)
    }
}

/// TIFF LZW (most significant bit first, code width grows one code early).
fn lzw(input: &[u8], expected: usize) -> Result<Vec<u8>> {
    const CLEAR: usize = 256;
    const END: usize = 257;
    let mut out = Vec::with_capacity(expected);
    let mut table: Vec<(usize, u8, usize)> = (0..256).map(|i| (usize::MAX, i as u8, 1)).collect();
    table.push((0, 0, 0));
    table.push((0, 0, 0));
    let (mut bits, mut acc, mut nbits, mut pos) = (9u32, 0u32, 0u32, 0usize);
    let mut prev: Option<usize> = None;
    let emit = |table: &Vec<(usize, u8, usize)>, code: usize, out: &mut Vec<u8>| -> u8 {
        let start = out.len();
        let len = table[code].2;
        out.resize(start + len, 0);
        let mut c = code;
        for i in (0..len).rev() {
            out[start + i] = table[c].1;
            c = table[c].0;
        }
        out[start]
    };
    loop {
        while nbits < bits {
            let Some(&b) = input.get(pos) else { return Ok(out) };
            acc = (acc << 8) | b as u32;
            nbits += 8;
            pos += 1;
        }
        let code = ((acc >> (nbits - bits)) & ((1 << bits) - 1)) as usize;
        nbits -= bits;
        if code == END {
            return Ok(out);
        }
        if code == CLEAR {
            table.truncate(258);
            bits = 9;
            prev = None;
            continue;
        }
        let first = match prev {
            None => {
                ensure!(code < 256, "LZW: bad first code");
                emit(&table, code, &mut out)
            }
            Some(p) if code < table.len() => {
                let f = emit(&table, code, &mut out);
                table.push((p, f, table[p].2 + 1));
                f
            }
            Some(p) if code == table.len() => {
                let f = emit(&table, p, &mut out);
                out.push(f);
                table.push((p, f, table[p].2 + 1));
                f
            }
            Some(_) => bail!("LZW: code {code} past the table ({})", table.len()),
        };
        let _ = first;
        ensure!(out.len() <= expected, "LZW: more data than the strip holds");
        prev = Some(code);
        if table.len() + 1 >= 1 << bits && bits < 12 {
            bits += 1;
        }
    }
}

impl Terrain {
    pub fn read(path: &Path) -> Result<Terrain> {
        let data = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
        let little = match data.get(..4) {
            Some(b"II*\0") => true,
            Some(b"MM\0*") => false,
            _ => bail!("{}: not a TIFF (BigTIFF is not read)", path.display()),
        };
        let mut ifd = Ifd { data: &data, little, entries: Vec::new() };
        let at = ifd.u32_at(4).context("TIFF header")? as usize;
        let n = ifd.u16_at(at).context("TIFF directory")? as usize;
        for i in 0..n {
            let e = at + 2 + i * 12;
            let entry = (
                ifd.u16_at(e).context("TIFF entry")?,
                ifd.u16_at(e + 2).context("TIFF entry")?,
                ifd.u32_at(e + 4).context("TIFF entry")?,
                data.get(e + 8..e + 12).context("TIFF entry")?.try_into()?,
            );
            ifd.entries.push(entry);
        }
        let width = ifd.one(256).context("no width")?;
        let height = ifd.one(257).context("no height")?;
        ensure!(width > 1 && height > 1 && width.saturating_mul(height) <= MAX_CELLS, "grid {width} × {height}");
        ensure!(ifd.one(258) == Some(32) && ifd.one(339) == Some(3), "only 32-bit float samples are read");
        ensure!(ifd.one(277).unwrap_or(1) == 1, "only one band is read");
        ensure!(ifd.one(317).unwrap_or(1) == 1, "a predictor is not supported");
        let compression = ifd.one(259).unwrap_or(1);
        ensure!(compression == 1 || compression == 5, "compression {compression} (only none and LZW)");
        let rows_per_strip = ifd.one(278).unwrap_or(height).clamp(1, height);
        let offsets = ifd.values(273).context("no strips (tiled TIFFs are not read)")?;
        let lengths = ifd.values(279).context("no strip lengths")?;
        ensure!(offsets.len() == height.div_ceil(rows_per_strip) && lengths.len() == offsets.len(), "strip table");
        let scale = ifd.values(33550).context("no pixel scale")?;
        let tie = ifd.values(33922).context("no tie point")?;
        ensure!(
            scale.len() >= 2 && tie.len() >= 6 && scale[0] > 0.0 && (scale[0] - scale[1]).abs() < 1e-9,
            "georeference"
        );
        let keys = ifd.values(34735).unwrap_or_default();
        // The projected reference system from the GeoKeys (3072): 25832 or 25833.
        let epsg = keys.chunks(4).skip(1).find(|k| k.first() == Some(&3072.0)).and_then(|k| k.get(3)).copied();
        let zone = match epsg.map(|e| e as u32) {
            Some(25832) => 32,
            Some(25833) => 33,
            other => bail!("{}: reference system {other:?}, not EPSG:25832/25833", path.display()),
        };
        let nodata: Option<f32> = ifd.entries.iter().find(|e| e.0 == 42113).and_then(|&(_, _, count, raw)| {
            let base = if little { u32::from_le_bytes(raw) } else { u32::from_be_bytes(raw) } as usize;
            let bytes = if count <= 4 { &raw[..count as usize] } else { data.get(base..base + count as usize)? };
            std::str::from_utf8(bytes).ok()?.trim_end_matches('\0').trim().parse().ok()
        });

        let mut heights = Vec::with_capacity(width * height);
        for (i, (o, l)) in offsets.iter().zip(&lengths).enumerate() {
            let rows = rows_per_strip.min(height - i * rows_per_strip);
            let want = rows * width * 4;
            let raw =
                data.get(*o as usize..(*o as usize).checked_add(*l as usize).context("strip")?).context("strip")?;
            let bytes = if compression == 5 { lzw(raw, want)? } else { raw.to_vec() };
            ensure!(bytes.len() >= want, "strip {i}: {} of {want} bytes", bytes.len());
            for &b in bytes[..want].as_chunks::<4>().0 {
                let v = if little { f32::from_le_bytes(b) } else { f32::from_be_bytes(b) };
                heights.push(if Some(v) == nodata || !v.is_finite() || v.abs() > 10_000.0 { f32::NAN } else { v });
            }
        }
        Ok(Terrain {
            zone,
            width,
            height,
            origin: [tie[3] - tie[0] * scale[0], tie[4] + tie[1] * scale[1]],
            cell: scale[0],
            heights,
        })
    }

    /// The height at a point (bilinear between cell centres), or `None` outside the model or where it has no data.
    pub fn at(&self, lon: f64, lat: f64) -> Option<f64> {
        let (e, n) = utm_from_lon_lat(self.zone, lon, lat);
        let fx = (e - self.origin[0]) / self.cell - 0.5;
        let fy = (self.origin[1] - n) / self.cell - 0.5;
        if !(fx >= 0.0 && fy >= 0.0) {
            return None;
        }
        let (x, y) = (fx as usize, fy as usize);
        if x + 1 >= self.width || y + 1 >= self.height {
            return None;
        }
        let (tx, ty) = (fx - x as f64, fy - y as f64);
        let h = |x: usize, y: usize| self.heights[y * self.width + x] as f64;
        let v = (h(x, y) * (1.0 - tx) + h(x + 1, y) * tx) * (1.0 - ty)
            + (h(x, y + 1) * (1.0 - tx) + h(x + 1, y + 1) * tx) * ty;
        v.is_finite().then_some(v)
    }
}

impl Terrain {
    /// The terrain grid of a tile, or none where the model has no data in it. Samples further apart than a few
    /// cells of the model take the mean of a small grid around them, so that low zoom levels do not alias.
    pub fn grid(&self, z: u8, x: u32, y: u32) -> Option<TerrainGrid> {
        let n = (1u64 << z) as f64;
        let step = 1.0 / (TERRAIN_SIZE - 1) as f64;
        // Metres between samples (at the tile's centre; enough to pick the number of sub-samples).
        let (_, lat) = world_to_lon_lat((x as f64 + 0.5) / n, (y as f64 + 0.5) / n);
        let spacing = 40_075_016.686 * lat.to_radians().cos() / n * step;
        let sub = ((spacing / (self.cell * 2.0)).ceil() as usize).clamp(1, 5);
        let mut heights = vec![f64::NAN; TERRAIN_SIZE * TERRAIN_SIZE];
        let mut any = false;
        for j in 0..TERRAIN_SIZE {
            for i in 0..TERRAIN_SIZE {
                let (mut sum, mut count) = (0.0, 0);
                for sj in 0..sub {
                    for si in 0..sub {
                        // Offsets within ± half a sample spacing.
                        let o = |k: usize| if sub == 1 { 0.0 } else { (k as f64 / (sub - 1) as f64 - 0.5) * step };
                        let wx = (x as f64 + i as f64 * step + o(si)) / n;
                        let wy = (y as f64 + j as f64 * step + o(sj)) / n;
                        let (lon, lat) = world_to_lon_lat(wx, wy);
                        if let Some(h) = self.at(lon, lat) {
                            sum += h;
                            count += 1;
                        }
                    }
                }
                if count > 0 {
                    heights[j * TERRAIN_SIZE + i] = sum / count as f64;
                    any = true;
                }
            }
        }
        if !any {
            return None;
        }
        fill_holes(&mut heights);
        TerrainGrid::from_metres(&heights)
    }
}

/// Fills samples without data with the mean of their neighbours that have some, ring by ring (at the edge of the
/// model, over the sea and across the border, the terrain continues flat).
fn fill_holes(h: &mut [f64]) {
    let s = TERRAIN_SIZE as i64;
    loop {
        let mut next = h.to_vec();
        let mut open = false;
        for j in 0..s {
            for i in 0..s {
                if !h[(j * s + i) as usize].is_nan() {
                    continue;
                }
                let (mut sum, mut count) = (0.0, 0);
                for (di, dj) in [(-1, 0), (1, 0), (0, -1), (0, 1), (-1, -1), (1, 1), (-1, 1), (1, -1)] {
                    let (a, b) = (i + di, j + dj);
                    if (0..s).contains(&a) && (0..s).contains(&b) {
                        let v = h[(b * s + a) as usize];
                        if !v.is_nan() {
                            sum += v;
                            count += 1;
                        }
                    }
                }
                if count > 0 {
                    next[(j * s + i) as usize] = sum / count as f64;
                } else {
                    open = true;
                }
            }
        }
        h.copy_from_slice(&next);
        if !open {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::lzw;

    #[test]
    fn lzw_decodes() {
        // "TOBEORNOTTOBEORTOBEORNOT" in TIFF LZW (9-bit codes, MSB first), with clear and end codes.
        let codes: [u16; 18] = [256, 84, 79, 66, 69, 79, 82, 78, 79, 84, 258, 260, 262, 267, 261, 263, 265, 257];
        let mut bits = Vec::new();
        for c in codes {
            for i in (0..9).rev() {
                bits.push((c >> i) & 1);
            }
        }
        let bytes: Vec<u8> =
            bits.chunks(8).map(|c| c.iter().enumerate().fold(0u8, |a, (i, b)| a | ((*b as u8) << (7 - i)))).collect();
        assert_eq!(lzw(&bytes, 100).unwrap(), b"TOBEORNOTTOBEORTOBEORNOT");
    }

    #[test]
    fn holes_fill_from_neighbours() {
        use birdokulo_map_format::TERRAIN_SIZE;
        let mut h = vec![f64::NAN; TERRAIN_SIZE * TERRAIN_SIZE];
        h[0] = 10.0;
        super::fill_holes(&mut h);
        assert!(h.iter().all(|v| *v == 10.0));
    }
}
