// SPDX-License-Identifier: MIT
//! Gestures and animations as engine functions (`docs/map.md`, "Gestures without an SDK", "Animated flights"):
//! turning and tilting around a screen point, inertia after a drag (`fling`), and animated moves of the camera
//! (`ease_to`, `fit_bounds_animated`) – eased, or along a fly-to arc for long distances. Animations advance with
//! [`Map::tick`] (the host's clock) or, natively, on their own when a frame is drawn; any direct move of the camera
//! (`set_view`, `pan`, `zoom_around`, `set_orientation`, `fit_bounds` …) cancels them.

use birdokulo_map_format::{lon_lat_to_world, world_to_lon_lat};

use crate::Camera;
#[cfg(feature = "gpu")]
use crate::Map;
use crate::state::{CachedTile, MapState};

/// Inertia: the velocity falls by `e` every this many milliseconds (exponential decay; a drag released at
/// 1000 px/s glides on for 250 px).
pub const FLING_TIME_CONSTANT_MS: f64 = 250.0;
/// A fling stops below this speed (logical pixels per second).
const FLING_STOP: f64 = 8.0;
/// The fly-to arc: `rho` of van Wijk and Nuij's "Smooth and efficient zooming and panning" (2003), as other web maps
/// use it, and its speed in screenfuls per second when the host asks for an automatic duration.
const RHO: f64 = 1.42;
const FLY_SPEED: f64 = 1.2;
/// Moves longer than this many viewport sizes (at the lower of the two zooms) fly along the arc; shorter ones ease.
const FLY_FROM: f64 = 1.5;
/// Automatic durations of eased moves (milliseconds).
const EASE_MS: f64 = 500.0;
const MAX_AUTO_MS: f64 = 4000.0;

/// Where an animation ends: centre (degrees), zoom, pitch and bearing (degrees).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraTarget {
    pub lon: f64,
    pub lat: f64,
    pub zoom: f64,
    pub pitch: f64,
    pub bearing: f64,
}

#[derive(Clone, Copy, Debug)]
struct Flight {
    from: Camera,
    to: (f64, f64, f64, f64, f64),
    duration: f64,
    elapsed: f64,
    /// The fly-to arc (`w0`, `u1`, `r0`, `s`), or none for an eased move.
    arc: Option<Arc>,
}

#[derive(Clone, Copy, Debug)]
struct Arc {
    w0: f64,
    u1: f64,
    r0: f64,
    s: f64,
}

/// The running animation of a map, if any.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Motion {
    flight: Option<Flight>,
    /// Pan velocity in logical pixels per second.
    fling: Option<(f64, f64)>,
    /// The host's clock at the last step (milliseconds), for [`Map::advance_to`].
    clock: Option<f64>,
    /// The host advances animations itself ([`Map::tick`]); frames do not.
    manual: bool,
    /// Labels are fading ([`Map::set_label_fade`]); the milliseconds passed since the last frame placed them, and the
    /// clock of the last step for them (kept when a direct move stops flights: labels go on fading while dragging).
    fading: bool,
    fade_ms: f64,
    fade_clock: Option<f64>,
}

impl Motion {
    pub(crate) fn active(&self) -> bool {
        self.moving() || self.fading
    }

    /// A flight or fling moves the camera (fading labels do not).
    pub(crate) fn moving(&self) -> bool {
        self.flight.is_some() || self.fling.is_some()
    }

    /// The milliseconds labels have to fade by in this frame.
    pub(crate) fn take_fade_ms(&mut self) -> f64 {
        std::mem::take(&mut self.fade_ms)
    }

    pub(crate) fn set_fading(&mut self, on: bool) {
        self.fading = on;
        if !on {
            self.fade_clock = None;
        }
    }

    /// Ends any animation (the clock starts afresh with the next one).
    pub(crate) fn stop(&mut self) {
        self.flight = None;
        self.fling = None;
        self.clock = None;
    }
}

/// Ease in and out (cubic): slow at both ends.
pub fn ease(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 { 4.0 * t * t * t } else { 1.0 - (-2.0 * t + 2.0).powi(3) / 2.0 }
}

/// The shortest turn from one bearing to another, in degrees (−180 to 180).
fn turn(from: f64, to: f64) -> f64 {
    (to - from + 540.0).rem_euclid(360.0) - 180.0
}

impl Arc {
    /// The arc from a view `w0` wide to one `w1` wide, `u1` apart (world units); none where they barely differ.
    fn new(w0: f64, w1: f64, u1: f64) -> Option<Arc> {
        let rho2 = RHO * RHO;
        if u1 < 1e-12 {
            return None;
        }
        let b = |w: f64, sign: f64| (w1 * w1 - w0 * w0 + sign * rho2 * rho2 * u1 * u1) / (2.0 * w * rho2 * u1);
        let r = |b: f64| ((b * b + 1.0).sqrt() - b).ln();
        let (r0, r1) = (r(b(w0, 1.0)), r(b(w1, -1.0)));
        let s = (r1 - r0) / RHO;
        (s.is_finite() && s > 0.0).then_some(Arc { w0, u1, r0, s })
    }

    /// Width of the view and the share of the way covered at arc length `s`.
    fn at(&self, s: f64) -> (f64, f64) {
        let (r0, rs) = (self.r0, self.r0 + RHO * s);
        let w = self.w0 * r0.cosh() / rs.cosh();
        let u = self.w0 * (r0.cosh() * rs.tanh() - r0.sinh()) / (RHO * RHO);
        (w, (u / self.u1).clamp(0.0, 1.0))
    }
}

impl<T: CachedTile> MapState<T> {
    /// Turns the map by `bearing` and tilts it by `pitch` degrees around a screen point (logical pixels): the ground
    /// under that point stays where it is (a twist of two fingers turns around their middle). Ignored in 2D.
    pub fn rotate_tilt_around(&mut self, bearing: f64, pitch: f64, x: f64, y: f64) {
        let r = self.camera.pixel_ratio;
        let before = self.camera.to_world(x * r, y * r);
        self.rotate_tilt(bearing, pitch);
        if let (Some(b), Some(a)) = (before, self.camera.to_world(x * r, y * r)) {
            self.camera.x = self.camera.settle_x(self.camera.x + b.0 - a.0);
            self.camera.y = (self.camera.y + b.1 - a.1).clamp(0.0, 1.0);
        }
    }

    /// Lets the map glide on after a drag: `vx`, `vy` the pointer's velocity in logical pixels per second when it
    /// was lifted. The velocity decays exponentially ([`FLING_TIME_CONSTANT_MS`]); advanced like every animation.
    pub fn fling(&mut self, vx: f64, vy: f64) {
        self.cancel_animation();
        if vx.is_finite() && vy.is_finite() && vx.hypot(vy) >= FLING_STOP {
            self.motion.fling = Some((vx, vy));
            self.dirty = true;
        }
    }

    /// Moves the camera to `target` in `duration_ms` (0: at once; below 0: a duration from the distance). Short moves
    /// ease in and out; moves of more than 1.5 viewports (at the lower zoom) zoom out and in again along a fly-to
    /// arc. Zoom within the zoom range; in 2D pitch and bearing stay 0. A direct move of the camera cancels it.
    pub fn ease_to(&mut self, target: CameraTarget, duration_ms: f64) {
        self.cancel_animation();
        let zoom = target.zoom.clamp(self.zoom_range.0, self.zoom_range.1);
        let (x, y) = lon_lat_to_world(target.lon, target.lat);
        let (x, y) = (x.clamp(0.0, 1.0), y.clamp(0.0, 1.0));
        // Round the world: the shorter way, across 180° where that is shorter (the centre is wrapped on the way).
        let x = if self.camera.wrap { x - (x - self.camera.x).round() } else { x };
        let (pitch, bearing) = if self.two_d {
            (0.0, 0.0)
        } else {
            (target.pitch.clamp(0.0, crate::MAX_PITCH), target.bearing.rem_euclid(360.0))
        };
        if !(x.is_finite() && y.is_finite() && zoom.is_finite() && pitch.is_finite() && bearing.is_finite()) {
            return;
        }
        let from = self.camera;
        // Viewport sizes in world units at both ends, and the distance between the centres.
        let size =
            (from.width as f64).max(from.height as f64 * from.pixel_aspect) / from.pixel_ratio / crate::WORLD_PIXELS;
        let (w0, w1) = (size / from.zoom.exp2(), size / zoom.exp2());
        let u1 = (x - from.x).hypot(y - from.y);
        let arc = if u1 > FLY_FROM * w0.max(w1) { Arc::new(w0, w1, u1) } else { None };
        let duration = if duration_ms.is_finite() && duration_ms >= 0.0 {
            duration_ms
        } else {
            match arc {
                Some(a) => (1000.0 * a.s / FLY_SPEED).min(MAX_AUTO_MS),
                None => EASE_MS,
            }
        };
        let flight = Flight { from, to: (x, y, zoom, pitch, bearing), duration, elapsed: 0.0, arc };
        if duration <= 0.0 {
            self.fly(&flight, 1.0);
            return;
        }
        self.motion.flight = Some(flight);
        self.dirty = true;
    }

    /// [`Map::ease_to`] the view of [`Map::fit_bounds`] (at the current pitch and bearing). Returns the zoom it
    /// will end at.
    pub fn fit_bounds_animated(
        &mut self,
        west: f64,
        south: f64,
        east: f64,
        north: f64,
        padding: f64,
        duration_ms: f64,
    ) -> f64 {
        let (camera, revision, dirty) = (self.camera, self.revision, self.dirty);
        let zoom = self.fit(west, south, east, north, padding);
        let (lon, lat) = world_to_lon_lat(self.camera.x, self.camera.y);
        (self.camera, self.revision, self.dirty) = (camera, revision, dirty);
        let (pitch, bearing) = (camera.pitch, camera.bearing);
        self.ease_to(CameraTarget { lon, lat, zoom, pitch, bearing }, duration_ms);
        zoom
    }

    /// Stops a running flight or fling where it is.
    pub fn cancel_animation(&mut self) {
        self.motion.stop();
    }

    /// Whether a flight or a fling is running or labels fade (hosts keep drawing frames while it is).
    pub fn is_animating(&self) -> bool {
        self.motion.active()
    }

    /// Whether the camera moves by itself: a flight (`ease_to`, `fly_to`, animated fits) or a fling is running. Unlike
    /// [`Self::is_animating`] it is false while only labels fade – the signal that the camera stands still (to load
    /// data for the view, for instance). Direct moves (`pan`, `zoom_at`, `set_view` …, a host's gestures) take effect
    /// at once and are the host's to know; [`Self::view_revision`] counts them. Since 0.3.1.
    pub fn is_moving(&self) -> bool {
        self.motion.moving()
    }

    /// Advances animations by `dt_ms` milliseconds; returns whether one is still running. Once a host calls this,
    /// frames no longer advance animations on their own: the host's clock rules.
    pub fn tick(&mut self, dt_ms: f64) -> bool {
        self.motion.manual = true;
        if self.motion.fading && dt_ms.is_finite() {
            self.motion.fade_ms += dt_ms.max(0.0);
        }
        self.step(dt_ms)
    }

    /// Advances animations to the host's clock `now_ms` (any monotonic milliseconds; the first call after an
    /// animation starts only sets the clock). Returns whether one is still running.
    pub fn advance_to(&mut self, now_ms: f64) -> bool {
        if self.motion.fading {
            if let Some(last) = self.motion.fade_clock {
                self.motion.fade_ms += (now_ms - last).max(0.0);
            }
            self.motion.fade_clock = Some(now_ms);
        }
        let dt = self.motion.clock.map_or(0.0, |last| (now_ms - last).max(0.0));
        let running = self.step(dt);
        if running {
            self.motion.clock = Some(now_ms);
        }
        running
    }

    /// What a frame does: advances animations to `now_ms` unless the host ticks them itself ([`Map::tick`]).
    /// Native frames call it with the monotonic clock; the web binding with the page's clock.
    pub fn advance_with_frame(&mut self, now_ms: f64) {
        if self.motion.active() && !self.motion.manual {
            self.advance_to(now_ms);
        }
    }

    fn step(&mut self, dt: f64) -> bool {
        let dt = if dt.is_finite() { dt.max(0.0) } else { 0.0 };
        if let Some(mut f) = self.motion.flight {
            f.elapsed += dt;
            let t = (f.elapsed / f.duration).min(1.0);
            let clock = self.motion.clock;
            self.fly(&f, t);
            self.motion.flight = (t < 1.0).then_some(f);
            self.motion.clock = clock;
        }
        if let Some((vx, vy)) = self.motion.fling {
            let k = (-dt / FLING_TIME_CONSTANT_MS).exp();
            // The distance covered while the velocity decays from v to v·k: v·τ·(1 − k).
            let s = FLING_TIME_CONSTANT_MS / 1000.0 * (1.0 - k);
            let clock = self.motion.clock;
            let motion = std::mem::take(&mut self.motion);
            self.pan(vx * s, vy * s);
            self.motion = motion;
            self.motion.clock = clock;
            let v = (vx * k, vy * k);
            self.motion.fling = (v.0.hypot(v.1) >= FLING_STOP).then_some(v);
        }
        let running = self.motion.active();
        if !running {
            self.motion.clock = None;
        }
        running
    }

    /// Puts the camera where flight `f` is at time `t` (0 to 1).
    fn fly(&mut self, f: &Flight, t: f64) {
        let k = ease(t);
        let (x1, y1, z1, p1, b1) = f.to;
        let a = f.from;
        let (share, zoom) = match f.arc {
            Some(arc) if t < 1.0 => {
                let (w, u) = arc.at(k * arc.s);
                (u, a.zoom + (arc.w0 / w).log2())
            }
            _ => (k, a.zoom + (z1 - a.zoom) * k),
        };
        self.camera.x = a.x + (x1 - a.x) * share;
        if self.camera.wrap {
            self.camera.x = self.camera.x.rem_euclid(1.0);
        }
        self.camera.y = a.y + (y1 - a.y) * share;
        self.camera.zoom = zoom.clamp(self.zoom_range.0, self.zoom_range.1);
        if !self.two_d {
            self.camera.pitch = a.pitch + (p1 - a.pitch) * k;
            self.camera.bearing = (a.bearing + turn(a.bearing, b1) * k).rem_euclid(360.0);
        }
        self.moved();
    }
}

#[cfg(feature = "gpu")]
impl Map {
    /// Turns the map by `bearing` and tilts it by `pitch` degrees around a screen point (logical pixels): the ground
    /// under that point stays where it is (a twist of two fingers turns around their middle). Ignored in 2D.
    pub fn rotate_tilt_around(&mut self, bearing: f64, pitch: f64, x: f64, y: f64) {
        self.state.rotate_tilt_around(bearing, pitch, x, y);
    }

    /// Lets the map glide on after a drag: `vx`, `vy` the pointer's velocity in logical pixels per second when it
    /// was lifted. The velocity decays exponentially ([`FLING_TIME_CONSTANT_MS`]); advanced like every animation.
    pub fn fling(&mut self, vx: f64, vy: f64) {
        self.state.fling(vx, vy);
    }

    /// Moves the camera to `target` in `duration_ms` (0: at once; below 0: a duration from the distance). Short moves
    /// ease in and out; moves of more than 1.5 viewports (at the lower zoom) zoom out and in again along a fly-to
    /// arc. Zoom within the zoom range; in 2D pitch and bearing stay 0. A direct move of the camera cancels it.
    pub fn ease_to(&mut self, target: CameraTarget, duration_ms: f64) {
        self.state.ease_to(target, duration_ms);
    }

    /// [`Map::ease_to`] the view of [`Map::fit_bounds`] (at the current pitch and bearing). Returns the zoom it
    /// will end at.
    pub fn fit_bounds_animated(
        &mut self,
        west: f64,
        south: f64,
        east: f64,
        north: f64,
        padding: f64,
        duration_ms: f64,
    ) -> f64 {
        self.state.fit_bounds_animated(west, south, east, north, padding, duration_ms)
    }

    /// Stops a running flight or fling where it is.
    pub fn cancel_animation(&mut self) {
        self.state.cancel_animation();
    }

    /// Whether a flight or a fling is running or labels fade (hosts keep drawing frames while it is).
    pub fn is_animating(&self) -> bool {
        self.state.is_animating()
    }

    /// Whether the camera moves by itself (a flight or a fling), not while only labels fade: see
    /// [`MapState::is_moving`]. Since 0.3.1.
    pub fn is_moving(&self) -> bool {
        self.state.is_moving()
    }

    /// Advances animations by `dt_ms` milliseconds; returns whether one is still running. Once a host calls this,
    /// frames no longer advance animations on their own: the host's clock rules.
    pub fn tick(&mut self, dt_ms: f64) -> bool {
        self.state.tick(dt_ms)
    }

    /// Advances animations to the host's clock `now_ms` (any monotonic milliseconds; the first call after an
    /// animation starts only sets the clock). Returns whether one is still running.
    pub fn advance_to(&mut self, now_ms: f64) -> bool {
        self.state.advance_to(now_ms)
    }

    /// What a frame does: advances animations to `now_ms` unless the host ticks them itself ([`Map::tick`]).
    /// Native frames call it with the monotonic clock; the web binding with the page's clock.
    pub fn advance_with_frame(&mut self, now_ms: f64) {
        self.state.advance_with_frame(now_ms);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn easing_and_turns() {
        assert_eq!((ease(0.0), ease(0.5), ease(1.0)), (0.0, 0.5, 1.0));
        assert!(ease(0.1) < 0.1 && ease(0.9) > 0.9);
        assert_eq!(turn(350.0, 10.0), 20.0);
        assert_eq!(turn(10.0, 350.0), -20.0);
    }

    #[test]
    fn the_arc_ends_where_it_should() {
        let (w0, w1, u1) = (0.01, 0.002, 0.3);
        let a = Arc::new(w0, w1, u1).unwrap();
        let (w, u) = a.at(0.0);
        assert!((w - w0).abs() < 1e-12 && u.abs() < 1e-12);
        let (w, u) = a.at(a.s);
        assert!((w - w1).abs() < 1e-9 && (u - 1.0).abs() < 1e-9, "{w} {u}");
        // Zooms out on the way: wider than both ends in the middle.
        assert!(a.at(a.s / 2.0).0 > w0);
    }

    /// A tile of a host that keeps none.
    struct NoTile;

    impl CachedTile for NoTile {
        fn bytes(&self) -> u64 {
            0
        }
        fn last_used(&self) -> u64 {
            0
        }
        fn set_last_used(&mut self, _: u64) {}
    }

    /// The camera's state alone: animations need no GPU.
    fn map() -> Option<MapState<NoTile>> {
        Some(MapState::new(800, 600, 2.0, 14))
    }

    #[test]
    fn flights_ease_and_fly() {
        let Some(mut m) = map() else { return };
        m.set_view(13.4, 52.52, 14.0);
        // Short: eased, ends exactly there, the revision grows on the way.
        let target = CameraTarget { lon: 13.41, lat: 52.52, zoom: 15.0, pitch: 30.0, bearing: 350.0 };
        m.ease_to(target, 400.0);
        assert!(m.is_animating() && m.is_moving() && m.needs_redraw());
        let r = m.view_revision();
        assert!(m.tick(200.0));
        let (lon, _, zoom) = m.view();
        assert!(lon > 13.4 && lon < 13.41 && zoom > 14.0 && zoom < 15.0);
        assert!(m.view_revision() > r);
        assert!(!m.tick(250.0));
        assert!(!m.is_moving());
        let (lon, lat, zoom) = m.view();
        assert!((lon - 13.41).abs() < 1e-9 && (lat - 52.52).abs() < 1e-9 && zoom == 15.0);
        assert_eq!(m.orientation(), (30.0, 350.0));
        // Long (Berlin to Munich): along the arc, zoomed out on the way; an automatic duration.
        m.ease_to(CameraTarget { lon: 11.58, lat: 48.14, zoom: 15.0, pitch: 0.0, bearing: 0.0 }, -1.0);
        let mut lowest: f64 = 15.0;
        let mut steps = 0;
        while m.tick(16.0) {
            lowest = lowest.min(m.view().2);
            steps += 1;
        }
        assert!(lowest < 10.0 && steps > 20 && steps < 300, "{lowest} {steps}");
        assert!((m.view().0 - 11.58).abs() < 1e-9);
        // A direct move cancels.
        m.ease_to(target, 1000.0);
        m.pan(1.0, 0.0);
        assert!(!m.is_animating() && !m.is_moving());
    }

    #[test]
    fn fling_glides_and_stops() {
        let Some(mut m) = map() else { return };
        m.set_view(13.4, 52.52, 15.0);
        let before = m.project(&[13.4, 52.52]);
        m.fling(1000.0, 0.0);
        assert!(m.is_moving());
        let mut t = 0;
        while m.tick(16.0) {
            t += 16;
        }
        let after = m.project(&[13.4, 52.52]);
        // v·τ = 250 logical pixels in all.
        assert!((after[0] - before[0] - 250.0).abs() < 3.0, "{before:?} {after:?}");
        assert!(t > 500 && t < 2000, "{t}");
        m.fling(1.0, 1.0);
        assert!(!m.is_animating());
    }

    #[test]
    fn turning_around_a_point_keeps_it() {
        let Some(mut m) = map() else { return };
        m.set_view(13.4, 52.52, 15.0);
        let ground = m.unproject(&[100.0, 120.0]);
        m.rotate_tilt_around(30.0, 20.0, 100.0, 120.0);
        let back = m.project(&ground);
        assert!((back[0] - 100.0).abs() < 1e-6 && (back[1] - 120.0).abs() < 1e-6, "{back:?}");
        assert_eq!(m.orientation(), (20.0, 30.0));
    }
}
