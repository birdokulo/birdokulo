// SPDX-License-Identifier: AGPL-3.0-or-later
//! Kilometres of motorways where no marker stands (spec § 7.4): measured along the road between two markers whose
//! kilometres agree with the road's length between them, and onwards from the last marker.
//!
//! A motorway is two carriageways, each a chain of one-way lines. A marker counts for the carriageway it stands at and
//! for the opposite one beside it.

use std::collections::{HashMap, HashSet};

use birdokulo_core::geo::{Fixed, cos_of};

/// A piece of a carriageway, from node to node in the direction of travel.
type Edge = (i64, i64);

/// How far from its road a marker stands at most, in metres; and from the opposite carriageway.
const MARKER: f64 = 40.0;
const OPPOSITE: f64 = 70.0;
/// Between two markers further apart than this along the road nothing is estimated, in metres.
const LONGEST: f64 = 80_000.0;
/// How far beyond the last marker the count goes on.
const BEYOND: f64 = 20_000.0;
/// Markers closer than this have nothing between them to estimate.
const SHORT: f64 = 600.0;
/// Markers closer than this say nothing about the direction of the count: the two sides of the road.
const SAME: f64 = 200.0;
/// Markers that do not fit are passed over, but not more than this many: then the count is another one.
const SKIPPED: usize = 3;
/// A kilometre is estimated every so many kilometres.
const STEP: f64 = 0.5;

/// A stretch of the road ahead of a marker: the edge, its metres from the marker to where the edge begins, its length.
#[derive(Clone, Copy)]
struct Stretch {
    edge: Edge,
    from: f64,
    length: f64,
}

/// One motorway, by its number.
#[derive(Default)]
pub struct Motorway {
    at: HashMap<i64, Fixed>,
    next: HashMap<i64, Vec<i64>>,
    before: HashMap<i64, Vec<i64>>,
    cells: HashMap<(i32, i32), Vec<Edge>>,
    /// Markers on an edge: how far along it (0 to 1) and their kilometre.
    markers: HashMap<Edge, Vec<(f64, f64)>>,
    order: Vec<Edge>,
}

fn cell(p: Fixed) -> (i32, i32) {
    (p.0.div_euclid(100_000), p.1.div_euclid(100_000))
}

/// The vector from a to b in metres (east, north), on a plane.
fn vector(a: Fixed, b: Fixed) -> (f64, f64) {
    let m = 111_195.0 / 1e7;
    (f64::from(b.1 - a.1) * m * cos_of(f64::from(a.0) / 1e7), f64::from(b.0 - a.0) * m)
}

fn length(v: (f64, f64)) -> f64 {
    (v.0 * v.0 + v.1 * v.1).sqrt()
}

fn dot(a: (f64, f64), b: (f64, f64)) -> f64 {
    a.0 * b.0 + a.1 * b.1
}

/// Whether a count of kilometres fits a length along the road: 250 m and one percent.
fn fits(metres: f64, kilometres: f64) -> bool {
    (kilometres.abs() * 1000.0 - metres).abs() <= 250.0 + metres * 0.01
}

impl Motorway {
    /// Adds a line of the road, in the direction of travel.
    pub fn line(&mut self, points: &[(i64, Fixed)]) {
        for s in points.windows(2).filter(|s| s[0].0 != s[1].0) {
            let ((a, p), (b, q)) = (s[0], s[1]);
            self.at.insert(a, p);
            self.at.insert(b, q);
            let next = self.next.entry(a).or_default();
            if next.contains(&b) {
                continue;
            }
            next.push(b);
            self.before.entry(b).or_default().push(a);
            let (c, d) = (cell(p), cell(q));
            for y in c.0.min(d.0)..=c.0.max(d.0) {
                for x in c.1.min(d.1)..=c.1.max(d.1) {
                    self.cells.entry((y, x)).or_default().push((a, b));
                }
            }
        }
    }

    fn heading(&self, e: Edge) -> (f64, f64) {
        vector(self.at[&e.0], self.at[&e.1])
    }

    /// Adds a marker of this road at the edge nearest to it, and at the opposite carriageway's beside it.
    pub fn marker(&mut self, kilometre: f64, p: Fixed) {
        let c = cell(p);
        let mut near: Vec<(f64, Edge, f64)> = Vec::new();
        for y in c.0 - 1..=c.0 + 1 {
            for x in c.1 - 1..=c.1 + 1 {
                for &e in self.cells.get(&(y, x)).into_iter().flatten() {
                    let (a, d) = (vector(p, self.at[&e.0]), self.heading(e));
                    let l2 = dot(d, d);
                    let t = if l2 > 0.0 { (-dot(a, d) / l2).clamp(0.0, 1.0) } else { 0.0 };
                    let away = length((a.0 + t * d.0, a.1 + t * d.1));
                    if away <= OPPOSITE {
                        near.push((away, e, t));
                    }
                }
            }
        }
        near.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let Some(&(away, edge, t)) = near.first() else { return };
        if away > MARKER {
            return;
        }
        let heading = self.heading(edge);
        let opposite = near.iter().find(|(_, e, _)| dot(self.heading(*e), heading) < 0.0);
        for (e, t) in std::iter::once((edge, t)).chain(opposite.map(|(_, e, t)| (*e, *t))) {
            let on = self.markers.entry(e).or_default();
            if on.is_empty() {
                self.order.push(e);
            }
            on.push((t, kilometre));
        }
    }

    /// Follows the road from a point on an edge, ahead or back, always the straightest way on: what it passes, and the
    /// markers on it with their distance.
    fn follow(&self, from: Edge, t: f64, back: bool, most: f64) -> (Vec<Stretch>, Vec<(f64, f64)>) {
        let (mut path, mut met) = (Vec::new(), Vec::new());
        let mut seen: HashSet<Edge> = HashSet::new();
        let mut edge = from;
        let along = |t: f64| if back { 1.0 - t } else { t };
        let mut d = -along(t) * length(self.heading(edge));
        while d <= most && seen.insert(edge) {
            let l = length(self.heading(edge));
            path.push(Stretch { edge, from: d, length: l });
            let mut on: Vec<(f64, f64)> =
                self.markers.get(&edge).into_iter().flatten().map(|(t, km)| (d + along(*t) * l, *km)).collect();
            on.retain(|m| m.0 > 0.0);
            on.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
            met.extend(on);
            d += l;
            let (node, ways) = if back { (edge.0, &self.before) } else { (edge.1, &self.next) };
            let heading = self.heading(edge);
            let straight = |n: &i64| {
                let v = self.heading(if back { (*n, node) } else { (node, *n) });
                dot(v, heading) / (length(v) * length(heading)).max(1e-9)
            };
            let Some(on) =
                ways.get(&node).into_iter().flatten().max_by(|a, b| straight(a).total_cmp(&straight(b)).then(b.cmp(a)))
            else {
                break;
            };
            edge = if back { (*on, node) } else { (node, *on) };
        }
        (path, met)
    }

    /// The kilometres estimated, every half of one, each with its place on the road.
    pub fn estimated(&self) -> Vec<(f64, Fixed)> {
        let mut found = Vec::new();
        let mut done: HashSet<(Edge, i64)> = HashSet::new();
        // Kilometres on a path from one with `km` at its start, by `rate` kilometres a metre, up to `end` metres.
        let mut put = |path: &[Stretch], back: bool, km: f64, rate: f64, end: f64| {
            let steps = (km / STEP, (km + rate * end) / STEP);
            let (low, high) = (steps.0.min(steps.1).max(0.0), steps.0.max(steps.1));
            for n in low.ceil() as i64..=high.floor() as i64 {
                let d = (n as f64 * STEP - km) / rate;
                let Some(s) = path.iter().find(|s| d >= s.from && d <= s.from + s.length) else { continue };
                if !done.insert((s.edge, n)) {
                    continue;
                }
                let t = (d - s.from) / s.length.max(1e-9);
                let t = if back { 1.0 - t } else { t };
                let (a, b) = (self.at[&s.edge.0], self.at[&s.edge.1]);
                let between = |a: i32, b: i32| a + (f64::from(b - a) * t).round() as i32;
                found.push((n as f64 * STEP, (between(a.0, b.0), between(a.1, b.1))));
            }
        };
        for edge in &self.order {
            for &(t, km) in &self.markers[edge] {
                // The first marker that agrees, ahead and back: its distance and how the count runs.
                let look = |back: bool| {
                    let (path, met) = self.follow(*edge, t, back, LONGEST);
                    let mut others = met.iter().filter(|m| m.0 >= SAME).take(SKIPPED + 1);
                    let agrees = others.find(|m| fits(m.0, m.1 - km)).copied();
                    let alone = !met.iter().any(|m| m.0 >= SAME && m.0 <= BEYOND);
                    (path, agrees.map(|(d, other)| (d, (other - km) / d)), alone)
                };
                let (ahead, behind) = (look(false), look(true));
                if let (path, Some((d, rate)), _) = &ahead
                    && *d >= SHORT
                {
                    put(path, false, km, *rate, *d);
                }
                // Beyond the last marker the count goes on as it ran before it.
                for (end, before, back) in [(&ahead, &behind, false), (&behind, &ahead, true)] {
                    if let ((path, None, true), (_, Some((_, rate)), _)) = (end, before) {
                        let rate = -rate.signum() / 1000.0;
                        let whole = path.last().map_or(0.0, |s| s.from + s.length).min(BEYOND);
                        put(path, back, km, rate, whole);
                    }
                }
            }
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use birdokulo_core::geo::fixed;

    use super::*;

    /// Two carriageways of 60 km to the north, a node every kilometre, 30 m apart.
    fn road() -> Motorway {
        let mut m = Motorway::default();
        let at = |i: i64, east: f64| fixed(50.0 + i as f64 * 1000.0 / 111_195.0, 10.0 + east);
        let north: Vec<_> = (0..=60).map(|i| (i, at(i, 0.0))).collect();
        let south: Vec<_> = (0..=60).rev().map(|i| (100 + i, at(i, -0.0004))).collect();
        m.line(&north);
        m.line(&south);
        m
    }

    fn beside(km: f64) -> Fixed {
        fixed(50.0 + km * 1000.0 / 111_195.0, 10.0001)
    }

    #[test]
    fn a_gap_is_measured_along_the_road_on_both_carriageways() {
        let mut m = road();
        // The road counts from 100 downwards; one marker in between is wrong.
        for (at, km) in [(20.0, 80.0), (35.0, 12.0), (50.0, 50.0)] {
            m.marker(km, beside(at));
        }
        let found = m.estimated();
        let at_65: Vec<_> = found.iter().filter(|f| f.0 == 65.0).collect();
        assert_eq!(at_65.len(), 2, "{at_65:?}");
        for (_, p) in at_65 {
            assert!((f64::from(p.0) / 1e7 - (50.0 + 35_000.0 / 111_195.0)).abs() < 1e-5);
        }
        // Onwards to both ends of the road, 20 km at most.
        let all: Vec<f64> = found.iter().map(|f| f.0).collect();
        assert!(all.contains(&99.5) && all.contains(&40.5) && !all.contains(&101.0) && !all.contains(&39.0));
    }

    #[test]
    fn markers_that_disagree_estimate_nothing() {
        let mut m = road();
        m.marker(80.0, beside(20.0));
        m.marker(300.0, beside(50.0));
        assert!(m.estimated().is_empty(), "two counts, and no direction to go on in");
        let mut m = road();
        m.marker(80.0, beside(20.0));
        assert!(m.estimated().is_empty(), "one marker does not say which way the count runs");
    }
}
