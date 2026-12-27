// SPDX-License-Identifier: MIT AND ISC
//! Polygons into triangles by cutting off ears.
//!
//! The method is that of earcut (<https://github.com/mapbox/earcut>): holes are joined to the outer ring by bridges
//! (David Eberly, "Triangulation by Ear Clipping"), then corners no other point lies in are cut off one by one; large
//! polygons look for such points along a z-order curve. Rings that touch or cross themselves are repaired as far as
//! that goes: the result is always triangles, for a broken polygon perhaps not its exact area. It decides as earcut
//! and its Rust port earcutr 0.5 (<https://github.com/frewsxcv/earcutr>) do, so the triangles are the same, one for
//! one and in the same order. For what is taken from them:
//!
//! > ISC License
//! >
//! > Copyright (c) 2016, Mapbox
//! >
//! > Copyright (c) 2018, Tree Cricket
//! >
//! > Permission to use, copy, modify, and/or distribute this software for any purpose with or without fee is hereby
//! > granted, provided that the above copyright notice and this permission notice appear in all copies.
//! >
//! > THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL WARRANTIES WITH REGARD TO THIS SOFTWARE INCLUDING
//! > ALL IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS. IN NO EVENT SHALL THE AUTHOR BE LIABLE FOR ANY SPECIAL,
//! > DIRECT, INDIRECT, OR CONSEQUENTIAL DAMAGES OR ANY DAMAGES WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR
//! > PROFITS, WHETHER IN AN ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION, ARISING OUT OF OR IN CONNECTION
//! > WITH THE USE OR PERFORMANCE OF THIS SOFTWARE.

use std::cmp::Ordering;

/// From this many points on, the z-order curve pays off.
const LARGE: usize = 40;

/// The triangles of a polygon, three indices of points each. `coords` holds x and y of every point: the outer ring,
/// then the holes; `holes` says at which point each hole starts. Rings are open (the first point is not repeated,
/// though it may be) and may run either way round.
///
/// `None` if that is no polygon: half a point, a hole that is empty or starts outside the points, a coordinate that
/// is not finite.
pub fn triangulate(coords: &[f64], holes: &[usize]) -> Option<Vec<usize>> {
    let (points, rest) = coords.as_chunks::<2>();
    if !rest.is_empty() || coords.iter().any(|c| !c.is_finite()) {
        return None;
    }
    if points.is_empty() && holes.is_empty() {
        return Some(Vec::new());
    }
    let mut starts = vec![0];
    starts.extend(holes);
    starts.push(points.len());
    if starts.windows(2).any(|w| w[0] >= w[1]) {
        return None;
    }

    let mut rings = Rings { nodes: Vec::with_capacity(points.len() + 2 * holes.len()), scale: None };
    let (mut outer, _) = rings.add(points, 0, starts[1], true);
    let mut queue: Vec<usize> = starts[1..]
        .windows(2)
        .map(|w| {
            let (last, leftmost) = rings.add(points, w[0], w[1], false);
            // A hole of one point is one that must be a corner.
            rings.nodes[last].keep = rings.nodes[last].next == last;
            leftmost
        })
        .collect();
    let x = |rings: &Rings, n: usize| rings.nodes[n].at[0];
    queue.sort_by(|a, b| x(&rings, *a).partial_cmp(&x(&rings, *b)).unwrap_or(Ordering::Equal));
    for hole in queue {
        if let Some(bridge) = rings.bridge(hole, outer) {
            let end = rings.split(bridge, hole);
            rings.tidy(end, rings.nodes[end].next);
        }
        outer = rings.tidy(outer, rings.nodes[outer].next);
    }
    if points.len() >= LARGE {
        rings.scale_to(points);
    }
    Some(rings.cut(outer))
}

type P = [f64; 2];

/// Twice the signed area of a triangle: negative for one that turns the way the outer ring does.
fn area(a: P, b: P, c: P) -> f64 {
    (b[1] - a[1]) * (c[0] - b[0]) - (b[0] - a[0]) * (c[1] - b[1])
}

/// Whether `p` lies in a triangle that turns as the outer ring does, or on its edge.
fn contains([a, b, c]: [P; 3], p: P) -> bool {
    let side = |u: P, v: P| (u[0] - p[0]) * (v[1] - p[1]) - (v[0] - p[0]) * (u[1] - p[1]) >= 0.0;
    side(c, a) && side(a, b) && side(b, c)
}

/// Whether two segments cross, or are the same one.
fn cross(a: P, b: P, c: P, d: P) -> bool {
    if (a == c && b == d) || (a == d && b == c) {
        return true;
    }
    let left = |a, b, c| area(a, b, c) > 0.0;
    left(a, b, c) != left(a, b, d) && left(c, d, a) != left(c, d, b)
}

/// A corner of a ring. A point can be several: a bridge is walked in both directions.
struct Node {
    /// The index of the point.
    point: usize,
    at: P,
    prev: usize,
    next: usize,
    /// Its place on the z-order curve and its neighbours there.
    z: u32,
    before: Option<usize>,
    after: Option<usize>,
    /// Not left out even where the ring runs straight on.
    keep: bool,
}

struct Rings {
    nodes: Vec<Node>,
    /// What coordinates are multiplied with to give 15 bits; none for a small polygon.
    scale: Option<f64>,
}

impl Rings {
    /// Adds a ring, clockwise or not; its last node and the leftmost.
    fn add(&mut self, points: &[P], start: usize, end: usize, clockwise: bool) -> (usize, usize) {
        let ring = &points[start..end];
        let mut before = ring[ring.len() - 1];
        let mut sum = 0.0;
        for p in ring {
            sum += (before[0] - p[0]) * (p[1] + before[1]);
            before = *p;
        }
        let first = self.nodes.len();
        let mut leftmost = first;
        for k in 0..ring.len() {
            let k = if clockwise == (sum > 0.0) { k } else { ring.len() - 1 - k };
            let n = self.nodes.len();
            if ring[k][0] < self.nodes.get(leftmost).map_or(f64::INFINITY, |l| l.at[0]) {
                leftmost = n;
            }
            self.push(start + k, ring[k], n.max(first + 1) - 1, n + 1);
        }
        let last = self.nodes.len() - 1;
        self.nodes[first].prev = last;
        self.nodes[last].next = first;
        if last != first && self.nodes[last].at == self.nodes[first].at {
            self.remove(last);
            return (first, leftmost);
        }
        (last, leftmost)
    }

    fn push(&mut self, point: usize, at: P, prev: usize, next: usize) {
        self.nodes.push(Node { point, at, prev, next, z: 0, before: None, after: None, keep: false });
    }

    /// Takes a node out of its ring; its own links stay.
    fn remove(&mut self, n: usize) {
        let Node { prev, next, before, after, .. } = self.nodes[n];
        self.nodes[prev].next = next;
        self.nodes[next].prev = prev;
        if let Some(before) = before {
            self.nodes[before].after = after;
        }
        if let Some(after) = after {
            self.nodes[after].before = before;
        }
    }

    fn at(&self, n: usize) -> P {
        self.nodes[n].at
    }

    /// The nodes from one to another, which is left out – unless both are the same: then the whole ring.
    fn walk(&self, from: usize, to: usize) -> impl Iterator<Item = usize> + '_ {
        std::iter::successors(Some(from), move |n| Some(self.nodes[*n].next).filter(|n| *n != to))
    }

    /// The area at a corner: negative if it points outwards.
    fn corner(&self, n: usize) -> f64 {
        area(self.at(self.nodes[n].prev), self.at(n), self.at(self.nodes[n].next))
    }

    /// Joins two nodes by a line walked in both directions: one ring becomes two, two become one. The node added at
    /// `b`, from which the other direction starts.
    fn split(&mut self, a: usize, b: usize) -> usize {
        let (next, prev) = (self.nodes[a].next, self.nodes[b].prev);
        let (a2, b2) = (self.nodes.len(), self.nodes.len() + 1);
        self.push(self.nodes[a].point, self.at(a), b2, next);
        self.push(self.nodes[b].point, self.at(b), prev, a2);
        self.nodes[a].next = b;
        self.nodes[b].prev = a;
        self.nodes[next].prev = a2;
        self.nodes[prev].next = b2;
        b2
    }

    /// Leaves out points that are double or on a straight line, from `n` to `end` and around what was left out.
    fn tidy(&mut self, mut n: usize, mut end: usize) -> usize {
        loop {
            let next = self.nodes[n].next;
            if !self.nodes[n].keep && (self.at(n) == self.at(next) || self.corner(n) == 0.0) {
                self.remove(n);
                n = self.nodes[n].prev;
                end = n;
                if self.nodes[n].next == n {
                    return n;
                }
            } else {
                n = next;
                if n == end {
                    return n;
                }
            }
        }
    }

    /// The node of the outer ring a hole is joined to, seen from its leftmost node; none if the hole is outside.
    fn bridge(&self, hole: usize, outer: usize) -> Option<usize> {
        let [hx, hy] = self.at(hole);
        // The edge a ray to the left hits first, and its end further left.
        let mut hit = f64::NEG_INFINITY;
        let mut found = None;
        for n in self.walk(outer, outer) {
            let next = self.nodes[n].next;
            let (a, b) = (self.at(n), self.at(next));
            if hy > a[1] || hy < b[1] || a[1] == b[1] {
                continue;
            }
            let x = a[0] + (hy - a[1]) * (b[0] - a[0]) / (b[1] - a[1]);
            if x <= hx && x > hit {
                hit = x;
                if x == hx && hy == a[1] {
                    return Some(n);
                }
                if x == hx && hy == b[1] {
                    return Some(next);
                }
                found = Some(if a[0] < b[0] { n } else { next });
            }
        }
        let found = found?;
        if hit == hx {
            return Some(self.nodes[found].prev); // the hole touches the edge
        }
        // A corner in the triangle of the hole, the hit and that end is in the way: the one closest to the ray is
        // seen from the hole.
        let end = self.at(found);
        let (l, r) = if hy < end[1] { (hx, hit) } else { (hit, hx) };
        let triangle = [[l, hy], end, [r, hy]];
        let (mut best, mut least) = (found, f64::MAX / 2.0);
        for n in self.walk(self.nodes[found].next, found) {
            let p = self.at(n);
            if hx > p[0] && p[0] >= end[0] && contains(triangle, p) {
                let slope = (hy - p[1]).abs() / (hx - p[0]);
                if (slope < least || (slope == least && p[0] > self.at(best)[0])) && self.opens_to(n, self.at(hole)) {
                    (best, least) = (n, slope);
                }
            }
        }
        Some(best)
    }

    /// Whether a line from `n` to `p` starts inside the polygon.
    fn opens_to(&self, n: usize, p: P) -> bool {
        let (a, prev, next) = (self.at(n), self.at(self.nodes[n].prev), self.at(self.nodes[n].next));
        if area(prev, a, next) < 0.0 {
            area(a, p, next) >= 0.0 && area(a, prev, p) >= 0.0
        } else {
            area(a, p, prev) < 0.0 || area(a, next, p) < 0.0
        }
    }

    /// Whether the line between two nodes runs inside the polygon.
    fn is_diagonal(&self, a: usize, b: usize) -> bool {
        let point = |n: usize| self.nodes[n].point;
        let ends = [point(a), point(b)];
        let (p, q) = (self.at(a), self.at(b));
        if point(self.nodes[a].next) == ends[1] || point(self.nodes[a].prev) == ends[1] {
            return false;
        }
        let crossed = self.walk(a, a).any(|n| {
            let next = self.nodes[n].next;
            !ends.contains(&point(n)) && !ends.contains(&point(next)) && cross(self.at(n), self.at(next), p, q)
        });
        if crossed || !self.opens_to(a, q) || !self.opens_to(b, p) {
            return false;
        }
        let (x, y) = ((p[0] + q[0]) / 2.0, (p[1] + q[1]) / 2.0);
        let mut inside = false;
        for n in self.walk(a, a) {
            let (p, q) = (self.at(n), self.at(self.nodes[n].next));
            if (p[1] > y) != (q[1] > y) && x < (q[0] - p[0]) * (y - p[1]) / (q[1] - p[1]) + p[0] {
                inside = !inside;
            }
        }
        inside
    }

    /// Moves the points to start at 0, 0 and says how they come onto the curve.
    fn scale_to(&mut self, points: &[P]) {
        let (mut min, mut max) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
        for p in points {
            min = [min[0].min(p[0]), min[1].min(p[1])];
            max = [max[0].max(p[0]), max[1].max(p[1])];
        }
        let size = (max[0] - min[0]).max(max[1] - min[1]);
        self.scale = Some(if size == 0.0 { 0.0 } else { 32767.0 / size });
        for n in &mut self.nodes {
            n.at = [n.at[0] - min[0], n.at[1] - min[1]];
        }
    }

    /// Links the nodes of a ring along the curve.
    fn sort(&mut self, start: usize, scale: f64) {
        let mut order: Vec<usize> = self.walk(start, start).collect();
        for n in &order {
            self.nodes[*n].z = z_order(self.at(*n), scale);
        }
        order.sort_by_key(|n| self.nodes[*n].z);
        for (k, n) in order.iter().enumerate() {
            self.nodes[*n].before = k.checked_sub(1).map(|k| order[k]);
            self.nodes[*n].after = order.get(k + 1).copied();
        }
    }

    /// Whether the triangle at a node can be cut off: it points outwards and no other corner is in it.
    fn is_ear(&self, ear: usize) -> bool {
        if self.corner(ear) >= 0.0 {
            return false;
        }
        let (prev, next) = (self.nodes[ear].prev, self.nodes[ear].next);
        let triangle = [self.at(prev), self.at(ear), self.at(next)];
        let blocks = |n: usize| n != prev && n != next && contains(triangle, self.at(n)) && self.corner(n) >= 0.0;
        let Some(scale) = self.scale else {
            return !self.walk(self.nodes[next].next, prev).any(blocks);
        };
        // Every point of the triangle's bounding box is on the curve between two of its corners. From the ear both
        // ways in turn: what blocks it is mostly near.
        let [a, b, c] = triangle;
        let low = z_order([a[0].min(b[0]).min(c[0]), a[1].min(b[1]).min(c[1])], scale);
        let high = z_order([a[0].max(b[0]).max(c[0]), a[1].max(b[1]).max(c[1])], scale);
        let (mut down, mut up) = (self.nodes[ear].before, self.nodes[ear].after);
        loop {
            down = down.filter(|n| self.nodes[*n].z >= low);
            up = up.filter(|n| self.nodes[*n].z <= high);
            if down.is_none() && up.is_none() {
                return true;
            }
            if down.is_some_and(blocks) || up.is_some_and(blocks) {
                return false;
            }
            down = down.and_then(|n| self.nodes[n].before);
            up = up.and_then(|n| self.nodes[n].after);
        }
    }

    /// Cuts a ring into triangles.
    fn cut(&mut self, ring: usize) -> Vec<usize> {
        let mut triangles = Vec::with_capacity(self.nodes.len() * 3);
        let mut rings = vec![ring];
        while let Some(ring) = rings.pop() {
            if let Some(scale) = self.scale {
                self.sort(ring, scale);
            }
            // What is left when no ear is: first without superfluous points, then without small crossings, then
            // halved.
            let Some(rest) = self.cut_ears(ring, &mut triangles) else { continue };
            let rest = self.tidy(rest, rest);
            let Some(rest) = self.cut_ears(rest, &mut triangles) else { continue };
            let rest = self.cure(rest, &mut triangles);
            let Some(rest) = self.cut_ears(rest, &mut triangles) else { continue };
            if let Some((a, b)) = self.halve(rest) {
                rings.extend([b, a]);
            }
        }
        triangles
    }

    fn triangle(&self, corners: [usize; 3], to: &mut Vec<usize>) {
        to.extend(corners.map(|n| self.nodes[n].point));
    }

    /// Cuts off ears until there are none; a node of what is left, if anything is.
    fn cut_ears(&mut self, mut ear: usize, triangles: &mut Vec<usize>) -> Option<usize> {
        let mut stop = ear;
        loop {
            let Node { prev, next, .. } = self.nodes[ear];
            if prev == next {
                return None;
            }
            if self.is_ear(ear) {
                self.triangle([prev, ear, next], triangles);
                self.remove(ear);
                // Leaving out the next corner gives fewer slivers.
                ear = self.nodes[next].next;
                stop = ear;
            } else {
                ear = next;
                if ear == stop {
                    return Some(ear);
                }
            }
        }
    }

    /// Where two edges with one between them cross, cuts off a triangle and both inner points.
    fn cure(&mut self, mut start: usize, triangles: &mut Vec<usize>) -> usize {
        let mut n = start;
        loop {
            let Node { prev: a, next, .. } = self.nodes[n];
            let b = self.nodes[next].next;
            let (p, q) = (self.at(a), self.at(b));
            if p != q && cross(p, self.at(n), self.at(next), q) && self.opens_to(a, q) && self.opens_to(b, p) {
                self.triangle([a, n, b], triangles);
                self.remove(n);
                self.remove(next);
                start = b;
                n = b;
            }
            n = self.nodes[n].next;
            if n == start {
                return n;
            }
        }
    }

    /// Two rings from one along the first diagonal there is.
    fn halve(&mut self, start: usize) -> Option<(usize, usize)> {
        let (a, b) = self.walk(start, start).find_map(|a| {
            let Node { prev, next, .. } = self.nodes[a];
            self.walk(self.nodes[next].next, a)
                .take_while(|b| *b != prev)
                .find(|b| self.nodes[a].point != self.nodes[*b].point && self.is_diagonal(a, *b))
                .map(|b| (a, b))
        })?;
        let c = self.split(a, b);
        Some((self.tidy(a, self.nodes[a].next), self.tidy(c, self.nodes[c].next)))
    }
}

/// Where a point is on the curve: the bits of x and y in turn, 15 each.
fn z_order(p: P, scale: f64) -> u32 {
    let spread = |v: f64| {
        let v = (v * scale) as u32;
        let v = (v | (v << 8)) & 0x00FF_00FF;
        let v = (v | (v << 4)) & 0x0F0F_0F0F;
        let v = (v | (v << 2)) & 0x3333_3333;
        (v | (v << 1)) & 0x5555_5555
    };
    spread(p[0]) | (spread(p[1]) << 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How far the area of the triangles is from the polygon's.
    fn deviation(coords: &[f64], holes: &[usize], triangles: &[usize]) -> f64 {
        let points = coords.as_chunks::<2>().0;
        let ring = |from: usize, to: usize| {
            let ring = &points[from..to];
            let next = |k: usize| ring[(k + 1) % ring.len()];
            ring.iter().enumerate().map(|(k, p)| (p[0] - next(k)[0]) * (p[1] + next(k)[1])).sum::<f64>().abs()
        };
        let mut starts = holes.to_vec();
        starts.push(points.len());
        let whole = ring(0, starts[0]) - starts.windows(2).map(|w| ring(w[0], w[1])).sum::<f64>();
        let parts: f64 =
            triangles.as_chunks::<3>().0.iter().map(|t| area(points[t[0]], points[t[1]], points[t[2]]).abs()).sum();
        if whole == parts { 0.0 } else { ((parts - whole) / whole).abs() }
    }

    /// The usual cases, triangle for triangle as earcutr cuts them. (Its large ones – `water`, `water-huge`, `eberly-6`,
    /// `hilbert` … – and three million random polygons were compared once, when this took its place: the same, except
    /// where a hole reaches out of the outer ring.)
    #[test]
    fn cuts_the_usual_polygons_as_earcutr_does() {
        let mut count = 0;
        for line in include_str!("testdata/polygons.txt").lines().filter(|line| !line.starts_with('#')) {
            let [name, number, hash, off, rings] = line.split('\t').collect::<Vec<_>>()[..] else { panic!("{line}") };
            let (mut coords, mut holes) = (Vec::new(), Vec::new());
            for ring in rings.split(';') {
                if !coords.is_empty() {
                    holes.push(coords.len() / 2);
                }
                coords.extend(ring.split([' ', ',']).map(|n| n.parse::<f64>().unwrap()));
            }
            let triangles = triangulate(&coords, &holes).unwrap();
            assert_eq!(triangles.len(), number.parse::<usize>().unwrap() * 3, "{name}");
            let fnv = |hash: u64, n: &usize| (hash ^ *n as u64).wrapping_mul(0x0100_0000_01b3);
            let sum = triangles.iter().fold(0xcbf2_9ce4_8422_2325, fnv);
            assert_eq!(format!("{sum:016x}"), hash, "{name}");
            let deviation = deviation(&coords, &holes, &triangles);
            assert!(deviation <= off.parse::<f64>().unwrap() * 1.1 + 1e-14, "{name}: {deviation}");
            count += 1;
        }
        assert_eq!(count, 27);
    }

    #[test]
    fn a_square_with_a_hole() {
        let square = [0.0, 0.0, 10.0, 0.0, 10.0, 10.0, 0.0, 10.0];
        assert_eq!(triangulate(&[10.0, 0.0, 0.0, 50.0, 60.0, 60.0, 70.0, 10.0], &[]).unwrap(), [1, 0, 3, 3, 2, 1]);
        let mut coords = square.to_vec();
        coords.extend([4.0, 4.0, 6.0, 4.0, 6.0, 6.0, 4.0, 6.0]);
        for turned in [false, true] {
            if turned {
                coords[8..].copy_from_slice(&[4.0, 6.0, 6.0, 6.0, 6.0, 4.0, 4.0, 4.0]);
            }
            let triangles = triangulate(&coords, &[4]).unwrap();
            assert_eq!(triangles.len(), 8 * 3);
            assert_eq!(deviation(&coords, &[4], &triangles), 0.0);
        }
    }

    #[test]
    fn refuses_what_is_no_polygon() {
        assert_eq!(triangulate(&[], &[]), Some(vec![]));
        assert_eq!(triangulate(&[1.0, 2.0], &[]), Some(vec![]));
        assert_eq!(triangulate(&[0.0, 0.0, 1.0, 1.0, 2.0, 2.0], &[]), Some(vec![]));
        let square = [0.0, 0.0, 10.0, 0.0, 10.0, 10.0, 0.0, 10.0];
        assert_eq!(triangulate(&square[..7], &[]), None, "half a point");
        for holes in [&[0][..], &[4], &[5], &[usize::MAX], &[3, 3], &[3, 2]] {
            assert_eq!(triangulate(&square, holes), None, "{holes:?}");
        }
        assert_eq!(triangulate(&[], &[0]), None);
        for wrong in [f64::NAN, f64::INFINITY] {
            assert_eq!(triangulate(&[0.0, 0.0, 10.0, wrong, 10.0, 10.0], &[]), None);
        }
    }

    /// Points at random, so that edges cross at will: it ends, with triangles of its points.
    #[test]
    fn ends_with_any_points() {
        let mut state = 88_172_645_463_325_252_u64;
        let mut random = |below: u64| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state % below
        };
        for round in 0..3000 {
            let count = 3 + random(if round % 50 == 0 { 150 } else { 25 }) as usize;
            let coords: Vec<f64> = (0..count * 2).map(|_| random(12) as f64).collect();
            let holes: Vec<usize> = (1..count).filter(|_| random(8) == 0).collect();
            let triangles = triangulate(&coords, &holes).unwrap();
            assert!(triangles.len().is_multiple_of(3) && triangles.iter().all(|n| *n < count));
        }
    }
}
