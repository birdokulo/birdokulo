// SPDX-License-Identifier: AGPL-3.0-or-later
//! Geometry for tiling: simplification, clipping to rectangles, line meshes and triangulation.

use birdokulo_map_format::{Class, EXTRUDE_SCALE, FillVertex, LineVertex, TerrainGrid, Tile};

pub type P = [f64; 2];

/// A point as two 32-bit fixed-point world coordinates (2³² across the world, about 1 cm): half the memory of a
/// [`P`]; how lines and areas are kept between reading and tiling.
pub type Packed = u64;

const FIXED: f64 = 4_294_967_296.0;

/// Packs a point (the largest value, `u64::MAX`, is never produced: it marks a node not found).
pub fn pack(p: P) -> Packed {
    let f = |v: f64| (v * FIXED).clamp(0.0, FIXED - 2.0) as u64;
    f(p[0]) << 32 | f(p[1])
}

pub fn unpack(c: Packed) -> P {
    [(c >> 32) as f64 / FIXED, (c & 0xffff_ffff) as f64 / FIXED]
}

pub fn unpack_all(points: &[Packed]) -> Vec<P> {
    points.iter().map(|c| unpack(*c)).collect()
}

pub fn pack_all(points: &[P]) -> Vec<Packed> {
    points.iter().map(|p| pack(*p)).collect()
}

/// The points of a line or ring as they are kept between reading and tiling: where they lie in a [`PointStore`],
/// their number, and the least and greatest x, so that tiling finds the strips a feature reaches into without
/// reading it. No allocation of its own: millions of small blocks, once freed, stay with the allocator.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Points {
    x: [u32; 2],
    at: u64,
    bytes: u32,
    n: u32,
}

impl Points {
    pub fn len(&self) -> usize {
        self.n as usize
    }

    pub fn is_empty(&self) -> bool {
        self.n == 0
    }

    /// Bytes the points take in the store.
    #[cfg(test)]
    pub fn encoded_len(&self) -> usize {
        self.bytes as usize
    }

    /// The least and greatest x (world coordinates).
    pub fn x_span(&self) -> (f64, f64) {
        (self.x[0] as f64 / FIXED, self.x[1] as f64 / FIXED)
    }
}

/// Per point its x and y as zig-zag varints of the difference to the point before ([`Packed`] coordinates;
/// neighbours along an OSM way lie metres apart, so about 4 bytes a point instead of 8); the least and greatest x.
fn encode_points(points: &[Packed], bytes: &mut Vec<u8>) -> [u32; 2] {
    let (mut x, mut y, mut lo, mut hi) = (0i64, 0i64, u32::MAX, 0u32);
    for c in points {
        let (cx, cy) = ((c >> 32) as i64, (c & 0xffff_ffff) as i64);
        varint(zigzag(cx - x), bytes);
        varint(zigzag(cy - y), bytes);
        (x, y) = (cx, cy);
        (lo, hi) = (lo.min(cx as u32), hi.max(cx as u32));
    }
    [lo, hi]
}

fn decode_points(bytes: &[u8], n: usize, out: &mut Vec<Packed>) {
    let (mut at, mut x, mut y) = (0, 0i64, 0i64);
    out.reserve_exact(n);
    for _ in 0..n {
        x += unzigzag(read_varint(bytes, &mut at));
        y += unzigzag(read_varint(bytes, &mut at));
        out.push((x as u64) << 32 | y as u64);
    }
}

/// Where the points of lines, areas and named lines wait between reading and tiling (0.3.0): a temporary file,
/// written as they are resolved and read back with positional reads while the tiles are cut – for Germany about a
/// gigabyte that is no longer in memory beside everything else (the system keeps what it reads back in its file
/// cache, which it can drop when memory runs short). Or, for tests and small extracts, a buffer in memory.
#[derive(Debug)]
pub struct PointStore {
    id: u64,
    file: Option<(std::fs::File, std::path::PathBuf)>,
    pending: std::sync::Mutex<Pending>,
    /// Bytes in the file (below this, reads need no lock).
    written: std::sync::atomic::AtomicU64,
}

#[derive(Debug, Default)]
struct Pending {
    /// Bytes not yet in the file (in memory: all of them).
    buf: Vec<u8>,
    /// Where `buf` starts.
    start: u64,
}

/// Bytes gathered before they go to the file in one write.
const STORE_FLUSH: usize = 4 << 20;

/// Bytes read from the file at a time ([`PointStore::packed`]).
const READ_WINDOW: u64 = 16 << 10;

/// A thread's window of a store's file: which store, where it starts, its bytes.
#[derive(Default)]
struct Window {
    store: u64,
    start: u64,
    bytes: Vec<u8>,
}

thread_local! {
    static WINDOW: std::cell::RefCell<Window> = std::cell::RefCell::default();
}

/// Numbers the stores, for the windows (from 1: a window of 0 belongs to none).
static STORES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

impl PointStore {
    /// A store in a new file at `path` (replaced if it exists), removed when the store is dropped.
    pub fn file(path: &std::path::Path) -> std::io::Result<PointStore> {
        let file = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(true).open(path)?;
        Ok(PointStore {
            id: STORES.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            file: Some((file, path.to_owned())),
            pending: Default::default(),
            written: Default::default(),
        })
    }

    /// A store in memory.
    pub fn memory() -> PointStore {
        PointStore { id: 0, file: None, pending: Default::default(), written: Default::default() }
    }

    pub fn put_packed(&self, points: &[Packed]) -> std::io::Result<Points> {
        if points.is_empty() {
            return Ok(Points::default());
        }
        let mut bytes = Vec::with_capacity(points.len() * 4);
        let x = encode_points(points, &mut bytes);
        let mut p = self.pending.lock().expect("the point store");
        let at = p.start + p.buf.len() as u64;
        p.buf.extend_from_slice(&bytes);
        if let Some((file, _)) = &self.file
            && p.buf.len() >= STORE_FLUSH
        {
            self.flush(file, &mut p)?;
        }
        Ok(Points { x, at, bytes: bytes.len() as u32, n: points.len() as u32 })
    }

    pub fn put(&self, points: &[P]) -> std::io::Result<Points> {
        self.put_packed(&pack_all(points))
    }

    fn flush(&self, file: &std::fs::File, p: &mut Pending) -> std::io::Result<()> {
        crate::serve::write_all_at(file, &p.buf, p.start)?;
        p.start += p.buf.len() as u64;
        p.buf.clear();
        self.written.store(p.start, std::sync::atomic::Ordering::Release);
        Ok(())
    }

    /// The points, packed.
    pub fn packed(&self, points: &Points) -> std::io::Result<Vec<Packed>> {
        let mut out = Vec::new();
        if points.is_empty() {
            return Ok(out);
        }
        let (at, len) = (points.at, points.bytes as usize);
        let in_file = |w: u64| at + len as u64 <= w;
        match &self.file {
            Some((file, _)) if in_file(self.written.load(std::sync::atomic::Ordering::Acquire)) => {
                // Through a window of the file per thread: features read one after the other mostly lie close
                // together in the file, and one read for many saves the system calls (a read per feature took more
                // time in the system than all else).
                WINDOW.with_borrow_mut(|w| -> std::io::Result<()> {
                    if w.store != self.id || at < w.start || at + len as u64 > w.start + w.bytes.len() as u64 {
                        let end = (at + (len as u64).max(READ_WINDOW))
                            .min(self.written.load(std::sync::atomic::Ordering::Acquire));
                        w.bytes.resize((end - at) as usize, 0);
                        crate::serve::read_exact_at(file, &mut w.bytes, at)?;
                        (w.store, w.start) = (self.id, at);
                    }
                    let from = (at - w.start) as usize;
                    decode_points(&w.bytes[from..from + len], points.len(), &mut out);
                    Ok(())
                })?;
            }
            Some((file, _)) => {
                let mut p = self.pending.lock().expect("the point store");
                self.flush(file, &mut p)?;
                drop(p);
                return self.packed(points);
            }
            None => {
                let p = self.pending.lock().expect("the point store");
                decode_points(&p.buf[at as usize..at as usize + len], points.len(), &mut out);
            }
        }
        Ok(out)
    }

    /// The points.
    pub fn unpack(&self, points: &Points) -> std::io::Result<Vec<P>> {
        Ok(unpack_all(&self.packed(points)?))
    }

    /// Bytes stored.
    pub fn len(&self) -> u64 {
        let p = self.pending.lock().expect("the point store");
        p.start + p.buf.len() as u64
    }
}

impl Drop for PointStore {
    fn drop(&mut self) {
        if let Some((_, path)) = &self.file {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn zigzag(v: i64) -> u64 {
    ((v << 1) ^ (v >> 63)) as u64
}

fn unzigzag(z: u64) -> i64 {
    ((z >> 1) as i64) ^ -((z & 1) as i64)
}

fn varint(mut v: u64, out: &mut Vec<u8>) {
    while v >= 0x80 {
        out.push((v as u8) | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

fn read_varint(bytes: &[u8], at: &mut usize) -> u64 {
    let (mut v, mut shift) = (0u64, 0);
    loop {
        let b = bytes[*at];
        *at += 1;
        v |= ((b & 0x7f) as u64) << shift;
        if b < 0x80 {
            return v;
        }
        shift += 7;
    }
}

/// Douglas–Peucker simplification (iterative, keeps first and last point).
pub fn simplify(points: &[P], tolerance: f64) -> Vec<P> {
    if points.len() <= 2 || tolerance <= 0.0 {
        return points.to_vec();
    }
    let mut keep = vec![false; points.len()];
    keep[0] = true;
    keep[points.len() - 1] = true;
    let mut stack = vec![(0usize, points.len() - 1)];
    let t2 = tolerance * tolerance;
    while let Some((a, b)) = stack.pop() {
        if b <= a + 1 {
            continue;
        }
        let (mut best, mut best_d) = (0, -1.0);
        for i in a + 1..b {
            let d = segment_distance2(points[i], points[a], points[b]);
            if d > best_d {
                best = i;
                best_d = d;
            }
        }
        if best_d > t2 {
            keep[best] = true;
            stack.push((a, best));
            stack.push((best, b));
        }
    }
    points.iter().zip(keep).filter(|(_, k)| *k).map(|(p, _)| *p).collect()
}

fn segment_distance2(p: P, a: P, b: P) -> f64 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0.0 { (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len2).clamp(0.0, 1.0) } else { 0.0 };
    let (x, y) = (a[0] + t * dx - p[0], a[1] + t * dy - p[1]);
    x * x + y * y
}

/// Signed area of a ring (shoelace; positive when clockwise in y-down coordinates).
pub fn ring_area(ring: &[P]) -> f64 {
    let mut a = 0.0;
    for i in 0..ring.len() {
        let (p, q) = (ring[i], ring[(i + 1) % ring.len()]);
        a += p[0] * q[1] - q[0] * p[1];
    }
    a / 2.0
}

pub fn point_in_ring(p: P, ring: &[P]) -> bool {
    let mut inside = false;
    let mut j = ring.len().wrapping_sub(1);
    for i in 0..ring.len() {
        let (a, b) = (ring[i], ring[j]);
        if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0] {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// Points inside a polygon (outer ring, then holes; even-odd): on horizontal lines at 30, 50 and 70 % of its
/// height, the middle of the widest stretch inside. Unlike the centroid they never fall into a courtyard or beside
/// an L-shaped outline.
pub fn interior_points(rings: &[Vec<P>]) -> Vec<P> {
    let Some(outer) = rings.first().filter(|r| r.len() >= 3) else { return Vec::new() };
    let (y0, y1) = outer.iter().fold((f64::MAX, f64::MIN), |(a, b), p| (a.min(p[1]), b.max(p[1])));
    let mut out = Vec::new();
    for t in [0.5, 0.3, 0.7] {
        let y = y0 + (y1 - y0) * t;
        let mut xs: Vec<f64> = Vec::new();
        for r in rings {
            for i in 0..r.len() {
                let (a, b) = (r[i], r[(i + 1) % r.len()]);
                if (a[1] > y) != (b[1] > y) {
                    xs.push(a[0] + (y - a[1]) * (b[0] - a[0]) / (b[1] - a[1]));
                }
            }
        }
        xs.sort_by(f64::total_cmp);
        if let Some(w) = xs.as_chunks::<2>().0.iter().max_by(|a, b| (a[1] - a[0]).total_cmp(&(b[1] - b[0]))) {
            out.push([(w[0] + w[1]) / 2.0, y]);
        }
    }
    out
}

#[derive(Clone, Copy, Debug)]
pub struct Rect {
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
}

impl Rect {
    pub fn bbox(points: &[P]) -> Rect {
        let mut r = Rect { x0: f64::MAX, y0: f64::MAX, x1: f64::MIN, y1: f64::MIN };
        for p in points {
            r.x0 = r.x0.min(p[0]);
            r.y0 = r.y0.min(p[1]);
            r.x1 = r.x1.max(p[0]);
            r.y1 = r.y1.max(p[1]);
        }
        r
    }
}

/// Clips a polyline to a rectangle (Liang–Barsky per segment); returns the pieces inside.
pub fn clip_line(points: &[P], r: Rect) -> Vec<Vec<P>> {
    let mut out: Vec<Vec<P>> = Vec::new();
    let mut current: Vec<P> = Vec::new();
    for w in points.windows(2) {
        match clip_segment(w[0], w[1], r) {
            Some((a, b, a_moved, b_moved)) => {
                if current.is_empty() || a_moved {
                    if current.len() >= 2 {
                        out.push(std::mem::take(&mut current));
                    }
                    current.clear();
                    current.push(a);
                }
                current.push(b);
                if b_moved {
                    if current.len() >= 2 {
                        out.push(std::mem::take(&mut current));
                    }
                    current.clear();
                }
            }
            None => {
                if current.len() >= 2 {
                    out.push(std::mem::take(&mut current));
                }
                current.clear();
            }
        }
    }
    if current.len() >= 2 {
        out.push(current);
    }
    out
}

fn clip_segment(a: P, b: P, r: Rect) -> Option<(P, P, bool, bool)> {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    for (p, q) in [(-dx, a[0] - r.x0), (dx, r.x1 - a[0]), (-dy, a[1] - r.y0), (dy, r.y1 - a[1])] {
        if p == 0.0 {
            if q < 0.0 {
                return None;
            }
        } else {
            let t = q / p;
            if p < 0.0 {
                if t > t1 {
                    return None;
                }
                t0 = t0.max(t);
            } else {
                if t < t0 {
                    return None;
                }
                t1 = t1.min(t);
            }
        }
    }
    let pa = [a[0] + t0 * dx, a[1] + t0 * dy];
    let pb = [a[0] + t1 * dx, a[1] + t1 * dy];
    Some((pa, pb, t0 > 0.0, t1 < 1.0))
}

/// Clips a ring to a rectangle (Sutherland–Hodgman). Concave rings may get edges along the border; for fills that
/// is harmless.
pub fn clip_ring(ring: &[P], r: Rect) -> Vec<P> {
    let mut poly = ring.to_vec();
    type Inside = fn(P, Rect) -> bool;
    type Cross = fn(P, P, Rect) -> P;
    let edges: [(Inside, Cross); 4] = [
        (|p, r| p[0] >= r.x0, |a, b, r| lerp_x(a, b, r.x0)),
        (|p, r| p[0] <= r.x1, |a, b, r| lerp_x(a, b, r.x1)),
        (|p, r| p[1] >= r.y0, |a, b, r| lerp_y(a, b, r.y0)),
        (|p, r| p[1] <= r.y1, |a, b, r| lerp_y(a, b, r.y1)),
    ];
    for (inside, cross) in edges {
        if poly.is_empty() {
            break;
        }
        let input = std::mem::take(&mut poly);
        let mut prev = *input.last().unwrap();
        for &p in &input {
            match (inside(p, r), inside(prev, r)) {
                (true, true) => poly.push(p),
                (true, false) => {
                    poly.push(cross(prev, p, r));
                    poly.push(p);
                }
                (false, true) => poly.push(cross(prev, p, r)),
                (false, false) => {}
            }
            prev = p;
        }
    }
    poly
}

fn lerp_x(a: P, b: P, x: f64) -> P {
    let t = (x - a[0]) / (b[0] - a[0]);
    [x, a[1] + t * (b[1] - a[1])]
}

fn lerp_y(a: P, b: P, y: f64) -> P {
    let t = (y - a[1]) / (b[1] - a[1]);
    [a[0] + t * (b[0] - a[0]), y]
}

/// Quantised tile-local point.
pub type Q = [i16; 2];

pub fn quantize(points: &[P], ox: f64, oy: f64, scale: f64) -> Vec<Q> {
    let mut out: Vec<Q> = Vec::with_capacity(points.len());
    for p in points {
        let q = [
            ((p[0] - ox) * scale).round().clamp(-32768.0, 32767.0) as i16,
            ((p[1] - oy) * scale).round().clamp(-32768.0, 32767.0) as i16,
        ];
        if out.last() != Some(&q) {
            out.push(q);
        }
    }
    out
}

/// Appends a line as a strip of quads: two vertices per point, moved apart by the (mitred) normal.
pub fn push_line(tile: &mut Tile, class: u8, pts: &[Q]) {
    if pts.len() < 2 {
        return;
    }
    let base = tile.line_vertices.len() as u32;
    let f = |q: Q| [q[0] as f32, q[1] as f32];
    let dir = |a: Q, b: Q| {
        let (a, b) = (f(a), f(b));
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let len = (dx * dx + dy * dy).sqrt().max(1e-6);
        [dx / len, dy / len]
    };
    let n = pts.len();
    for i in 0..n {
        let normal = if i == 0 {
            let d = dir(pts[0], pts[1]);
            [-d[1], d[0]]
        } else if i == n - 1 {
            let d = dir(pts[n - 2], pts[n - 1]);
            [-d[1], d[0]]
        } else {
            let (d1, d2) = (dir(pts[i - 1], pts[i]), dir(pts[i], pts[i + 1]));
            let (n1, n2) = ([-d1[1], d1[0]], [-d2[1], d2[0]]);
            let m = [n1[0] + n2[0], n1[1] + n2[1]];
            let len = (m[0] * m[0] + m[1] * m[1]).sqrt();
            if len < 1e-3 {
                n1
            } else {
                let m = [m[0] / len, m[1] / len];
                let miter = (1.0 / (m[0] * n1[0] + m[1] * n1[1]).max(0.5)).min(2.0);
                [m[0] * miter, m[1] * miter]
            }
        };
        let ex = (normal[0] * EXTRUDE_SCALE).round().clamp(-127.0, 127.0) as i8;
        let ey = (normal[1] * EXTRUDE_SCALE).round().clamp(-127.0, 127.0) as i8;
        let [x, y] = pts[i];
        tile.line_vertices.push(LineVertex { x, y, ex, ey, class });
        tile.line_vertices.push(LineVertex { x, y, ex: -ex, ey: -ey, class });
    }
    for i in 0..n as u32 - 1 {
        let (a, b, c, d) = (base + 2 * i, base + 2 * i + 1, base + 2 * i + 2, base + 2 * i + 3);
        tile.line_indices.extend_from_slice(&[a, b, c, b, d, c]);
    }
}

/// Triangulates a polygon (outer ring and holes, tile-local) with earcut and appends it; with a terrain grid and a
/// tolerance (metres), cut along the grid where the terrain under it bends (see `birdokulo_map_format::drape`).
pub fn push_polygon(tile: &mut Tile, class: Class, rings: &[Vec<Q>], terrain: Option<(&TerrainGrid, f64)>) {
    let mut coords: Vec<f64> = Vec::new();
    let mut holes: Vec<usize> = Vec::new();
    for (i, ring) in rings.iter().enumerate() {
        let mut ring = ring.as_slice();
        if ring.len() > 1 && ring.first() == ring.last() {
            ring = &ring[..ring.len() - 1];
        }
        if ring.len() < 3 {
            if i == 0 {
                return;
            }
            continue;
        }
        if i > 0 {
            holes.push(coords.len() / 2);
        }
        for q in ring {
            coords.push(q[0] as f64);
            coords.push(q[1] as f64);
        }
    }
    let Ok(triangles) = earcutr::earcut(&coords, &holes, 2) else { return };
    if triangles.is_empty() {
        return;
    }
    let (points, triangles) = if let Some((grid, tolerance)) = terrain {
        birdokulo_map_format::drape::triangles_on_terrain(coords.as_chunks::<2>().0, &triangles, grid, tolerance)
    } else {
        (coords.as_chunks::<2>().0.to_vec(), triangles)
    };
    let base = tile.fill_vertices.len() as u32;
    for c in &points {
        tile.fill_vertices.push(FillVertex { x: c[0] as i16, y: c[1] as i16, class });
    }
    tile.fill_indices.extend(triangles.into_iter().map(|i| base + i as u32));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_points() {
        let packed: Vec<Packed> = [[0.53, 0.33], [0.5300001, 0.3300002], [0.1, 0.9], [0.99, 0.0], [0.53, 0.33]]
            .iter()
            .map(|p| pack(*p))
            .collect();
        let path = std::env::temp_dir().join(format!("birdokulo-map-prep-test-{}.points", std::process::id()));
        for store in [PointStore::memory(), PointStore::file(&path).unwrap()] {
            let empty = store.put_packed(&[]).unwrap();
            assert!(empty.is_empty() && store.packed(&empty).unwrap().is_empty());
            let points = store.put_packed(&packed).unwrap();
            assert_eq!(points.len(), 5);
            // Read back before and after the bytes went to the file.
            assert_eq!(store.packed(&points).unwrap(), packed);
            assert_eq!(store.unpack(&points).unwrap(), unpack_all(&packed));
            let (x0, x1) = points.x_span();
            assert_eq!((x0, x1), (unpack(pack([0.1, 0.0]))[0], unpack(pack([0.99, 0.0]))[0]));
            // Close neighbours take two bytes a coordinate.
            let near: Vec<Packed> = (0..100u64).map(|i| (1_000_000 + i * 900) << 32 | (2_000_000 + i * 700)).collect();
            let near_points = store.put_packed(&near).unwrap();
            assert!(near_points.encoded_len() < 100 * 4 + 8);
            // Enough to go to the file in pieces.
            let many: Vec<Points> =
                (0..20_000u64).map(|k| store.put_packed(&near[..(k % 99 + 1) as usize]).unwrap()).collect();
            for (k, p) in many.iter().enumerate().rev() {
                assert_eq!(store.packed(p).unwrap(), near[..k % 99 + 1]);
            }
            assert_eq!(store.packed(&points).unwrap(), packed);
        }
        assert!(!path.exists(), "the file goes with the store");
    }
    use birdokulo_map_format::drape::{departure, split_on_terrain};

    #[test]
    fn interior_points_of_an_l_and_a_courtyard() {
        // An L: its centroid (about 1.17, 1.17) is outside.
        let l = vec![[0.0, 0.0], [3.0, 0.0], [3.0, 1.0], [1.0, 1.0], [1.0, 3.0], [0.0, 3.0]];
        let points = interior_points(std::slice::from_ref(&l));
        assert_eq!(points.len(), 3);
        assert!(points.iter().all(|p| point_in_ring(*p, &l)));
        // A block with a courtyard: no point in the hole.
        let outer = vec![[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0]];
        let hole = vec![[1.0, 1.0], [3.0, 1.0], [3.0, 3.0], [1.0, 3.0]];
        let points = interior_points(&[outer.clone(), hole.clone()]);
        assert!(points.iter().all(|p| point_in_ring(*p, &outer) && !point_in_ring(*p, &hole)));
    }

    #[test]
    fn simplify_keeps_corners() {
        let line = [[0.0, 0.0], [1.0, 0.01], [2.0, 0.0], [2.0, 2.0]];
        assert_eq!(simplify(&line, 0.1), vec![[0.0, 0.0], [2.0, 0.0], [2.0, 2.0]]);
    }

    #[test]
    fn clip_line_splits() {
        let r = Rect { x0: 0.0, y0: 0.0, x1: 10.0, y1: 10.0 };
        let pieces = clip_line(&[[-5.0, 5.0], [5.0, 5.0], [5.0, 15.0], [8.0, 15.0], [8.0, 5.0]], r);
        assert_eq!(pieces.len(), 2);
        assert_eq!(pieces[0], vec![[0.0, 5.0], [5.0, 5.0], [5.0, 10.0]]);
        assert_eq!(pieces[1], vec![[8.0, 10.0], [8.0, 5.0]]);
    }

    #[test]
    fn clip_ring_square() {
        let r = Rect { x0: 0.0, y0: 0.0, x1: 10.0, y1: 10.0 };
        let ring = [[-5.0, -5.0], [15.0, -5.0], [15.0, 15.0], [-5.0, 15.0]];
        assert!((ring_area(&clip_ring(&ring, r)).abs() - 100.0).abs() < 1e-9);
    }

    #[test]
    fn polygon_triangulates() {
        let mut tile = Tile::default();
        push_polygon(&mut tile, Class::Water, &[vec![[0, 0], [10, 0], [10, 10], [0, 10]]], None);
        assert_eq!(tile.fill_indices.len(), 6);
        push_line(&mut tile, Class::Minor as u8, &[[0, 0], [10, 0], [10, 10]]);
        assert_eq!(tile.line_vertices.len(), 6);
        assert_eq!(tile.line_indices.len(), 12);
    }

    #[test]
    fn lines_split_on_the_terrain_grid() {
        use birdokulo_map_format::TERRAIN_SIZE;
        // A ridge along x = 256 (sample column 1): a line across it bends there, and only there; on flat ground
        // (or within the tolerance) it stays straight.
        let ridge: Vec<f64> =
            (0..TERRAIN_SIZE * TERRAIN_SIZE).map(|i| if i % TERRAIN_SIZE == 1 { 10.0 } else { 0.0 }).collect();
        let t = TerrainGrid::from_metres(&ridge).unwrap();
        assert_eq!(split_on_terrain(&[[0, 100], [512, 100]], &t, 0.5), vec![[0, 100], [256, 100], [512, 100]]);
        assert_eq!(split_on_terrain(&[[0, 100], [512, 100]], &t, 20.0), vec![[0, 100], [512, 100]]);
        let flat = TerrainGrid::from_metres(&vec![3.0; TERRAIN_SIZE * TERRAIN_SIZE]).unwrap();
        assert_eq!(split_on_terrain(&[[0, 100], [4000, 3000]], &flat, 0.1).len(), 2);
    }

    #[test]
    fn fills_split_on_the_terrain_grid() {
        // Two cells over a bumpy grid: the area kept.
        use birdokulo_map_format::TERRAIN_SIZE;
        let bumps: Vec<f64> = (0..TERRAIN_SIZE * TERRAIN_SIZE).map(|i| ((i * 7) % 5) as f64).collect();
        let t = TerrainGrid::from_metres(&bumps).unwrap();
        let mut tile = Tile::default();
        push_polygon(&mut tile, Class::Water, &[vec![[0, 0], [512, 0], [512, 256], [0, 256]]], Some((&t, 0.1)));
        let p = |i: u32| {
            let v = tile.fill_vertices[i as usize];
            [v.x as f64, v.y as f64]
        };
        // Every piece lies on the terrain within the tolerance; the bumps needed many.
        for tri in tile.fill_indices.as_chunks::<3>().0 {
            assert!(departure(&tri.map(p), &t) <= 0.1, "{:?}", tri.map(p));
        }
        assert!(tile.fill_indices.len() >= 12);
        let area: f64 = tile
            .fill_indices
            .as_chunks::<3>()
            .0
            .iter()
            .map(|t| {
                let (a, b, c) = (p(t[0]), p(t[1]), p(t[2]));
                ((b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1])).abs() / 2.0
            })
            .sum();
        assert!((area - 512.0 * 256.0).abs() < 1e-6);
        // Flat ground: the two triangles of earcut stay.
        let flat = TerrainGrid::from_metres(&vec![3.0; TERRAIN_SIZE * TERRAIN_SIZE]).unwrap();
        let mut tile = Tile::default();
        push_polygon(&mut tile, Class::Water, &[vec![[0, 0], [512, 0], [512, 256], [0, 256]]], Some((&flat, 0.1)));
        assert_eq!(tile.fill_indices.len(), 6);
    }
}
