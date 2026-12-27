// SPDX-License-Identifier: AGPL-3.0-or-later
//! Shapes of OpenStreetMap buildings (Simple 3D Buildings): walls with a roof of the given `roof:shape`, or a sphere
//! (`building:shape=sphere`), as a triangle mesh in tile units (x, y) and metres (height).
//!
//! Roofs made of planes (skillion, gabled, hipped, half-hipped, gambrel, mansard, round) are the lowest of a few
//! planes over the footprint's oriented bounding box: the footprint is cut into the region where each plane is the
//! lowest, and every wall gets a point where the lowest plane changes, so the wall tops follow the roof's edge.
//! Pyramidal and conical roofs rise to the centre; domes and onions are rings drawn in towards it.

use std::collections::HashMap;

/// A point in tile units.
pub type V = [f64; 2];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoofShape {
    Flat,
    Skillion,
    Gabled,
    Hipped,
    HalfHipped,
    Gambrel,
    Mansard,
    Round,
    Pyramidal,
    Cone,
    Dome,
    Onion,
}

impl RoofShape {
    pub fn from_tag(value: &str) -> RoofShape {
        match value {
            "skillion" | "lean_to" => RoofShape::Skillion,
            "gabled" | "saltbox" | "double_saltbox" | "quadruple_saltbox" | "crosspitched" | "sawtooth" => {
                RoofShape::Gabled
            }
            "hipped" | "side_hipped" => RoofShape::Hipped,
            "half-hipped" | "half_hipped" => RoofShape::HalfHipped,
            "gambrel" => RoofShape::Gambrel,
            "mansard" => RoofShape::Mansard,
            "round" | "barrel" | "arched" => RoofShape::Round,
            "pyramidal" | "tented" => RoofShape::Pyramidal,
            "cone" | "conical" => RoofShape::Cone,
            "dome" | "spherical" => RoofShape::Dome,
            "onion" => RoofShape::Onion,
            _ => RoofShape::Flat,
        }
    }
}

/// The shape of an extruded building.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Form {
    pub roof: RoofShape,
    /// `roof:height` in metres; NaN: a default from the footprint.
    pub roof_height: f32,
    /// `roof:direction` in degrees (the way the roof faces, downhill); NaN: from the footprint.
    pub direction: f32,
    /// `roof:orientation=across`: the ridge runs across the longer side.
    pub across: bool,
    /// `building:shape=sphere` (or `spherical`): the whole volume is an ellipsoid over the footprint.
    pub sphere: bool,
}

impl Default for Form {
    fn default() -> Form {
        Form { roof: RoofShape::Flat, roof_height: f32::NAN, direction: f32::NAN, across: false, sphere: false }
    }
}

impl Form {
    pub fn from_tags(tags: &HashMap<&str, &str>, metres: impl Fn(&str) -> Option<f32>) -> Form {
        let mut form = Form::default();
        let shape = tags.get("building:shape").copied().unwrap_or("");
        form.sphere = matches!(shape, "sphere" | "spherical");
        form.roof = match shape {
            "cone" => RoofShape::Cone,
            "pyramid" | "pyramidal" => RoofShape::Pyramidal,
            "dome" => RoofShape::Dome,
            _ => tags.get("roof:shape").map(|v| RoofShape::from_tag(v)).unwrap_or(RoofShape::Flat),
        };
        if matches!(shape, "cone" | "pyramid" | "pyramidal") {
            // The whole height is the roof.
            form.roof_height = f32::INFINITY;
        } else if let Some(h) = tags.get("roof:height").and_then(|v| metres(v)) {
            form.roof_height = h;
        } else if let Some(l) = tags.get("roof:levels").and_then(|v| metres(v)).filter(|l| *l > 0.0) {
            form.roof_height = l * 3.0;
        }
        form.direction = tags.get("roof:direction").and_then(|v| direction(v)).unwrap_or(f32::NAN);
        form.across = tags.get("roof:orientation").is_some_and(|v| *v == "across");
        form
    }

    /// Whether the building is more than a prism with a flat top.
    pub fn is_flat(&self) -> bool {
        self.roof == RoofShape::Flat && !self.sphere
    }
}

/// A compass direction in degrees from `roof:direction` (`90`, `NNE` …).
fn direction(value: &str) -> Option<f32> {
    const NAMES: [&str; 16] =
        ["N", "NNE", "NE", "ENE", "E", "ESE", "SE", "SSE", "S", "SSW", "SW", "WSW", "W", "WNW", "NW", "NNW"];
    let v = value.trim();
    if let Some(i) = NAMES.iter().position(|n| n.eq_ignore_ascii_case(v)) {
        return Some(i as f32 * 22.5);
    }
    v.parse::<f32>().ok().filter(|d| d.is_finite()).map(|d| d.rem_euclid(360.0))
}

/// A mesh: points in tile units and metres, and triangles.
#[derive(Debug, Default)]
pub struct Mesh {
    pub points: Vec<[f64; 3]>,
    pub triangles: Vec<u32>,
}

impl Mesh {
    fn point(&mut self, p: V, h: f64) -> u32 {
        self.points.push([p[0], p[1], h]);
        (self.points.len() - 1) as u32
    }

    fn triangle(&mut self, a: u32, b: u32, c: u32) {
        self.triangles.extend([a, b, c]);
    }

    /// A polygon (outer ring, then holes; open rings) flat at height `h`.
    fn flat(&mut self, rings: &[Vec<V>], h: f64) {
        let mut coords = Vec::new();
        let mut holes = Vec::new();
        for (i, r) in rings.iter().enumerate() {
            if i > 0 {
                holes.push(coords.len() / 2);
            }
            coords.extend(r.iter().flat_map(|p| *p));
        }
        let Some(t) = birdokulo_map_format::triangulate(&coords, &holes) else { return };
        let base = self.points.len() as u32;
        for r in rings {
            for p in r {
                self.point(*p, h);
            }
        }
        self.triangles.extend(t.into_iter().map(|i| base + i as u32));
    }

    /// A polygon (one open ring) with the height of each point from `h`.
    fn surface(&mut self, ring: &[V], h: impl Fn(V) -> f64) {
        if ring.len() < 3 {
            return;
        }
        let coords: Vec<f64> = ring.iter().flat_map(|p| *p).collect();
        let Some(t) = birdokulo_map_format::triangulate(&coords, &[]) else { return };
        let base = self.points.len() as u32;
        for p in ring {
            self.point(*p, h(*p));
        }
        self.triangles.extend(t.into_iter().map(|i| base + i as u32));
    }

    /// A wall along an edge, from `bottom` up to `top` at each of the points (`at`: positions 0..=1 on the edge).
    fn wall(&mut self, a: V, b: V, bottom: f64, at: &[f64], top: impl Fn(V) -> f64) {
        let mut prev: Option<(u32, u32)> = None;
        for t in at {
            let p = [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
            let (lo, hi) = (self.point(p, bottom), self.point(p, top(p).max(bottom)));
            if let Some((plo, phi)) = prev {
                self.triangle(plo, lo, hi);
                self.triangle(plo, hi, phi);
            }
            prev = Some((lo, hi));
        }
    }

    /// Walls of every ring with a flat top.
    fn walls(&mut self, rings: &[Vec<V>], bottom: f64, top: f64) {
        for r in rings {
            for i in 0..r.len() {
                self.wall(r[i], r[(i + 1) % r.len()], bottom, &[0.0, 1.0], |_| top);
            }
        }
    }

    /// Rings drawn in towards `c`: `profile` gives (scale of the footprint, height) from the bottom to the top.
    fn rings(&mut self, ring: &[V], c: V, profile: &[(f64, f64)]) {
        let n = ring.len() as u32;
        let base = self.points.len() as u32;
        for (s, h) in profile {
            for p in ring {
                self.point([c[0] + (p[0] - c[0]) * s, c[1] + (p[1] - c[1]) * s], *h);
            }
        }
        for k in 0..profile.len() as u32 - 1 {
            for i in 0..n {
                let j = (i + 1) % n;
                let (a, b, c, d) = (base + k * n + i, base + k * n + j, base + (k + 1) * n + i, base + (k + 1) * n + j);
                self.triangle(a, b, d);
                self.triangle(a, d, c);
            }
        }
    }
}

/// A plane over the footprint: height (metres above the top of the walls) = a·x + b·y + c (tile units).
#[derive(Clone, Copy, Debug)]
struct Plane {
    a: f64,
    b: f64,
    c: f64,
}

impl Plane {
    fn at(&self, p: V) -> f64 {
        self.a * p[0] + self.b * p[1] + self.c
    }
}

/// An oriented box over the footprint: origin, unit axes (`u` along the ridge), and extents along them.
struct Frame {
    o: V,
    u: V,
    v: V,
    u0: f64,
    u1: f64,
    v0: f64,
    v1: f64,
}

impl Frame {
    /// The box along `axis` (a unit vector) holding all points.
    fn along(points: &[V], axis: V) -> Frame {
        let o = points[0];
        let v = [-axis[1], axis[0]];
        let (mut u0, mut u1, mut v0, mut v1) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
        for p in points {
            let d = [p[0] - o[0], p[1] - o[1]];
            let (pu, pv) = (d[0] * axis[0] + d[1] * axis[1], d[0] * v[0] + d[1] * v[1]);
            (u0, u1, v0, v1) = (u0.min(pu), u1.max(pu), v0.min(pv), v1.max(pv));
        }
        Frame { o, u: axis, v, u0, u1, v0, v1 }
    }

    /// The smallest box along one of the edges of the footprint, its longer side as `u`.
    fn smallest(ring: &[V]) -> Frame {
        let hull = convex_hull(ring);
        let mut best: Option<(f64, Frame)> = None;
        for i in 0..hull.len() {
            let (a, b) = (hull[i], hull[(i + 1) % hull.len()]);
            let len = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
            if len <= 0.0 {
                continue;
            }
            let f = Frame::along(&hull, [(b[0] - a[0]) / len, (b[1] - a[1]) / len]);
            let area = (f.u1 - f.u0) * (f.v1 - f.v0);
            if best.as_ref().is_none_or(|(a, _)| area < *a) {
                best = Some((area, f));
            }
        }
        let f = best.map(|(_, f)| f).unwrap_or_else(|| Frame::along(ring, [1.0, 0.0]));
        if f.u1 - f.u0 >= f.v1 - f.v0 { f } else { f.turned() }
    }

    /// The same box with `u` and `v` swapped (the ridge across).
    fn turned(self) -> Frame {
        Frame {
            o: self.o,
            u: self.v,
            v: [-self.u[0], -self.u[1]],
            u0: self.v0,
            u1: self.v1,
            v0: -self.u1,
            v1: -self.u0,
        }
    }

    /// A plane given as height = α·u + β·(v − middle of v) + γ.
    fn plane(&self, alpha: f64, beta: f64, gamma: f64) -> Plane {
        let vc = (self.v0 + self.v1) / 2.0;
        // u = (p − o)·U, v = (p − o)·V.
        let (ou, ov) = (self.o[0] * self.u[0] + self.o[1] * self.u[1], self.o[0] * self.v[0] + self.o[1] * self.v[1]);
        Plane {
            a: alpha * self.u[0] + beta * self.v[0],
            b: alpha * self.u[1] + beta * self.v[1],
            c: -alpha * ou - beta * (ov + vc) + gamma,
        }
    }

    fn half_width(&self) -> f64 {
        (self.v1 - self.v0) / 2.0
    }
}

fn convex_hull(points: &[V]) -> Vec<V> {
    let mut p: Vec<V> = points.to_vec();
    p.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    p.dedup();
    if p.len() < 3 {
        return p;
    }
    let cross = |o: V, a: V, b: V| (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
    let mut hull: Vec<V> = Vec::new();
    for pass in 0..2 {
        let start = hull.len();
        let iter: Box<dyn Iterator<Item = &V>> = if pass == 0 { Box::new(p.iter()) } else { Box::new(p.iter().rev()) };
        for q in iter {
            while hull.len() >= start + 2 && cross(hull[hull.len() - 2], hull[hull.len() - 1], *q) <= 0.0 {
                hull.pop();
            }
            hull.push(*q);
        }
        hull.pop();
    }
    hull
}

/// The part of a polygon where `g ≤ 0` (`g` linear; Sutherland–Hodgman, which keeps concave polygons whole).
fn clip(poly: &[V], g: impl Fn(V) -> f64) -> Vec<V> {
    let mut out = Vec::new();
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
        let (ga, gb) = (g(a), g(b));
        if ga <= 0.0 {
            out.push(a);
        }
        if (ga < 0.0 && gb > 0.0) || (ga > 0.0 && gb < 0.0) {
            let t = ga / (ga - gb);
            out.push([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]);
        }
    }
    out
}

/// Area centroid of a ring (falls back to the mean of the points).
fn centroid(ring: &[V]) -> V {
    let (mut a, mut cx, mut cy) = (0.0, 0.0, 0.0);
    for i in 0..ring.len() {
        let (p, q) = (ring[i], ring[(i + 1) % ring.len()]);
        let c = p[0] * q[1] - q[0] * p[1];
        a += c;
        cx += (p[0] + q[0]) * c;
        cy += (p[1] + q[1]) * c;
    }
    if a.abs() < 1e-12 {
        let n = ring.len() as f64;
        return ring.iter().fold([0.0, 0.0], |s, p| [s[0] + p[0] / n, s[1] + p[1] / n]);
    }
    [cx / (3.0 * a), cy / (3.0 * a)]
}

/// The mesh of a building: `rings` (outer, then holes; open, in tile units), heights in metres, `unit` metres per
/// tile unit.
pub fn mesh(rings: &[Vec<V>], height: f64, min_height: f64, form: &Form, unit: f64) -> Mesh {
    let mut m = Mesh::default();
    let Some(outer) = rings.first().filter(|r| r.len() >= 3) else { return m };
    let total = (height - min_height).max(0.1);
    let c = centroid(outer);

    if form.sphere {
        // An ellipsoid between the two heights; the footprint is its widest ring.
        let (mid, half) = ((height + min_height) / 2.0, total / 2.0);
        let profile: Vec<(f64, f64)> = (0..=10)
            .map(|k| {
                let phi = std::f64::consts::PI * (k as f64 / 10.0 - 0.5);
                (phi.cos(), mid + half * phi.sin())
            })
            .collect();
        m.rings(outer, c, &profile);
        return m;
    }
    // Pitched roofs need a single ring; with courtyards the roof stays flat.
    let roof = if rings.len() > 1 { RoofShape::Flat } else { form.roof };
    if roof == RoofShape::Flat {
        m.flat(rings, height);
        m.walls(rings, min_height, height);
        return m;
    }

    let frame = if form.direction.is_finite() {
        // The roof faces this way: v points downhill, the ridge runs along u.
        let d = (form.direction as f64).to_radians();
        let v = [d.sin(), -d.cos()];
        Frame::along(outer, [v[1], -v[0]])
    } else if form.across {
        Frame::smallest(outer).turned()
    } else {
        Frame::smallest(outer)
    };
    let hw = frame.half_width().max(1e-9);
    let radius = outer.iter().map(|p| ((p[0] - c[0]).powi(2) + (p[1] - c[1]).powi(2)).sqrt()).fold(0.0, f64::max);
    let default = match roof {
        RoofShape::Dome => radius * unit,
        RoofShape::Onion => 1.5 * radius * unit,
        RoofShape::Cone => 2.0 * radius * unit,
        RoofShape::Round => hw * unit,
        // About 35°.
        _ => 0.7 * hw * unit,
    };
    let h_roof =
        if form.roof_height.is_nan() { default.min(0.6 * total) } else { (form.roof_height as f64).min(total) };
    let wall_top = height - h_roof;

    match roof {
        RoofShape::Pyramidal | RoofShape::Cone => {
            let apex = m.point(c, height);
            for i in 0..outer.len() {
                let (a, b) = (outer[i], outer[(i + 1) % outer.len()]);
                let (pa, pb) = (m.point(a, wall_top), m.point(b, wall_top));
                m.triangle(pa, pb, apex);
            }
            m.walls(rings, min_height, wall_top);
        }
        RoofShape::Dome | RoofShape::Onion => {
            let profile: Vec<(f64, f64)> = if roof == RoofShape::Dome {
                (0..=6)
                    .map(|k| {
                        let t = std::f64::consts::FRAC_PI_2 * k as f64 / 6.0;
                        (t.cos(), wall_top + h_roof * t.sin())
                    })
                    .collect()
            } else {
                [
                    (1.0, 0.0),
                    (1.15, 0.12),
                    (1.22, 0.25),
                    (1.15, 0.4),
                    (0.9, 0.55),
                    (0.55, 0.7),
                    (0.25, 0.85),
                    (0.0, 1.0),
                ]
                .iter()
                .map(|(s, z)| (*s, wall_top + h_roof * z))
                .collect()
            };
            m.rings(outer, c, &profile);
            m.walls(rings, min_height, wall_top);
        }
        _ => {
            let planes = planes(roof, &frame, h_roof, hw);
            let top = |p: V| wall_top + planes.iter().map(|q| q.at(p)).fold(f64::MAX, f64::min).clamp(0.0, h_roof);
            for (i, pi) in planes.iter().enumerate() {
                let mut region = outer.clone();
                for (j, pj) in planes.iter().enumerate() {
                    if i == j {
                        continue;
                    }
                    // Where plane i is lower than (or, for the first of equal planes, as low as) plane j.
                    let tie = if j < i { 1e-9 } else { 0.0 };
                    region = clip(&region, |p| pi.at(p) - pj.at(p) + tie);
                    if region.len() < 3 {
                        break;
                    }
                }
                m.surface(&region, |p| wall_top + pi.at(p).clamp(0.0, h_roof));
            }
            // Walls, with a point wherever the lowest plane changes along the edge.
            for i in 0..outer.len() {
                let (a, b) = (outer[i], outer[(i + 1) % outer.len()]);
                let mut at = vec![0.0, 1.0];
                for (k, pk) in planes.iter().enumerate() {
                    for pl in &planes[k + 1..] {
                        let (ga, gb) = (pk.at(a) - pl.at(a), pk.at(b) - pl.at(b));
                        if (ga < 0.0 && gb > 0.0) || (ga > 0.0 && gb < 0.0) {
                            at.push(ga / (ga - gb));
                        }
                    }
                }
                at.sort_by(f64::total_cmp);
                at.dedup_by(|x, y| (*x - *y).abs() < 1e-9);
                m.wall(a, b, min_height, &at, top);
            }
        }
    }
    m
}

/// The planes of a roof over `frame` (heights above the walls; the roof is the lowest of them).
fn planes(roof: RoofShape, f: &Frame, h: f64, hw: f64) -> Vec<Plane> {
    // Height falling from the ridge (v = middle) to the eaves (v = ±hw) on either side.
    let side = |s: f64| f.plane(0.0, -s * h / hw, h);
    // Height rising from the end u = u_end inwards with the slope of the sides (+ `lift` at the end).
    let end = |u_end: f64, dir: f64, lift: f64| f.plane(dir * h / hw, 0.0, lift - dir * h / hw * u_end);
    match roof {
        RoofShape::Skillion => {
            // Downhill along +v: high at v0, low at v1.
            let span = (f.v1 - f.v0).max(1e-9);
            vec![f.plane(0.0, -h / span, h / 2.0)]
        }
        RoofShape::Gabled => vec![side(1.0), side(-1.0)],
        RoofShape::Hipped | RoofShape::Mansard if f.u1 - f.u0 < 1e-9 => vec![side(1.0), side(-1.0)],
        RoofShape::Hipped => vec![side(1.0), side(-1.0), end(f.u1, -1.0, 0.0), end(f.u0, 1.0, 0.0)],
        RoofShape::HalfHipped => vec![side(1.0), side(-1.0), end(f.u1, -1.0, h / 2.0), end(f.u0, 1.0, h / 2.0)],
        RoofShape::Gambrel | RoofShape::Mansard => {
            // Steep up to 70 % of the height over the outer 30 % of the half width, then shallow.
            let mut p = Vec::new();
            for s in [1.0, -1.0] {
                p.push(f.plane(0.0, -s * 0.7 * h / (0.3 * hw), 0.7 * h / 0.3));
                p.push(f.plane(0.0, -s * 0.3 * h / (0.7 * hw), h));
            }
            if roof == RoofShape::Mansard {
                for (u_end, dir) in [(f.u1, -1.0), (f.u0, 1.0)] {
                    let steep = 0.7 * h / (0.3 * hw);
                    p.push(f.plane(dir * steep, 0.0, -dir * steep * u_end));
                    let shallow = 0.3 * h / (0.7 * hw);
                    p.push(f.plane(dir * shallow, 0.0, 0.7 * h - dir * shallow * (u_end + dir * 0.3 * hw)));
                }
            }
            p
        }
        RoofShape::Round => {
            // Tangent planes of a half ellipse across the width.
            [-0.92, -0.75, -0.5, -0.25, 0.0, 0.25, 0.5, 0.75, 0.92]
                .iter()
                .map(|s: &f64| {
                    let k = (1.0 - s * s).sqrt();
                    let (h0, slope) = (h * k, -h * s / (hw * k));
                    f.plane(0.0, slope, h0 - slope * s * hw)
                })
                .collect()
        }
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(w: f64, l: f64) -> Vec<V> {
        vec![[0.0, 0.0], [l, 0.0], [l, w], [0.0, w]]
    }

    fn form(roof: RoofShape) -> Form {
        Form { roof, roof_height: 4.0, ..Form::default() }
    }

    fn max_height(m: &Mesh) -> f64 {
        m.points.iter().map(|p| p[2]).fold(f64::MIN, f64::max)
    }

    #[test]
    fn gabled_ridge_along_the_long_side() {
        let m = mesh(&[rect(10.0, 20.0)], 10.0, 0.0, &form(RoofShape::Gabled), 1.0);
        assert!((max_height(&m) - 10.0).abs() < 1e-9);
        // Ridge points lie on the middle line y = 5 at the top.
        let ridge: Vec<_> = m.points.iter().filter(|p| (p[2] - 10.0).abs() < 1e-9).collect();
        assert!(ridge.iter().all(|p| (p[1] - 5.0).abs() < 1e-9), "{ridge:?}");
        assert!(ridge.iter().any(|p| p[0].abs() < 1e-9) && ridge.iter().any(|p| (p[0] - 20.0).abs() < 1e-9));
        // Eaves at 6 m.
        assert!(m.points.iter().any(|p| p[1].abs() < 1e-9 && (p[2] - 6.0).abs() < 1e-9));
    }

    #[test]
    fn hipped_ridge_is_shorter() {
        let m = mesh(&[rect(10.0, 20.0)], 10.0, 0.0, &form(RoofShape::Hipped), 1.0);
        let ridge: Vec<_> = m.points.iter().filter(|p| (p[2] - 10.0).abs() < 1e-6).collect();
        assert!(!ridge.is_empty());
        assert!(ridge.iter().all(|p| p[0] > 4.9 && p[0] < 15.1), "{ridge:?}");
        // No wall reaches above the eaves.
        assert!(m.points.iter().filter(|p| p[0].abs() < 1e-9).all(|p| p[2] <= 6.0 + 1e-9));
    }

    #[test]
    fn skillion_follows_direction() {
        // Facing south (180°): high in the north (y = 0, y down is south).
        let f = Form { direction: 180.0, ..form(RoofShape::Skillion) };
        let m = mesh(&[rect(10.0, 10.0)], 10.0, 0.0, &f, 1.0);
        let at = |y: f64| m.points.iter().filter(|p| (p[1] - y).abs() < 1e-9).map(|p| p[2]).fold(f64::MIN, f64::max);
        assert!((at(0.0) - 10.0).abs() < 1e-6 && (at(10.0) - 6.0).abs() < 1e-6, "{} {}", at(0.0), at(10.0));
    }

    #[test]
    fn sphere_and_dome() {
        let circle: Vec<V> = (0..16)
            .map(|i| {
                let a = i as f64 / 16.0 * std::f64::consts::TAU;
                [15.0 * a.cos(), 15.0 * a.sin()]
            })
            .collect();
        let s = mesh(std::slice::from_ref(&circle), 235.0, 205.0, &Form { sphere: true, ..Form::default() }, 1.0);
        assert!((max_height(&s) - 235.0).abs() < 1e-9);
        assert!(s.points.iter().all(|p| p[2] >= 205.0 - 1e-9));
        let d = mesh(&[circle], 20.0, 0.0, &Form { roof: RoofShape::Dome, ..Form::default() }, 1.0);
        assert!((max_height(&d) - 20.0).abs() < 1e-9);
    }

    #[test]
    fn tags() {
        let t: HashMap<&str, &str> =
            [("roof:shape", "gabled"), ("roof:height", "3"), ("roof:direction", "NE")].into_iter().collect();
        let f = Form::from_tags(&t, |v| v.parse().ok());
        assert_eq!((f.roof, f.roof_height, f.direction), (RoofShape::Gabled, 3.0, 45.0));
        let t: HashMap<&str, &str> = [("building:shape", "sphere")].into_iter().collect();
        assert!(Form::from_tags(&t, |v| v.parse().ok()).sphere);
    }
}
