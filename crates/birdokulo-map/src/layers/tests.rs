// SPDX-License-Identifier: MIT
//! Host layers on a real map (skipped where the machine has no GPU adapter): data in, hits out, tilted and turned.

use super::*;
use crate::offscreen::{self, Offscreen};

fn map() -> Option<Map> {
    match offscreen::device() {
        Ok((device, queue, _)) => Some(Map::new(device, queue, offscreen::FORMAT, 800, 600, 2.0, 14)),
        Err(e) => {
            eprintln!("skipped: {e}");
            None
        }
    }
}

fn screen(m: &Map, lon: f64, lat: f64) -> (f64, f64) {
    let p = m.project(&[lon, lat]);
    (p[0], p[1])
}

#[test]
fn picks_points_lines_and_polygons_tilted_and_turned() {
    let Some(mut m) = map() else { return };
    m.set_view(13.4, 52.52, 16.0);
    m.set_orientation(50.0, 120.0);
    let polygons = m.layer_add(LayerKind::Polygons);
    let d = 0.0005;
    // A square with a square hole, around (13.401, 52.52).
    let (cx, cy) = (13.401, 52.52);
    let outer = [cx - d, cy - d, cx + d, cy - d, cx + d, cy + d, cx - d, cy + d];
    let inner = [
        cx - d / 3.0,
        cy - d / 3.0,
        cx + d / 3.0,
        cy - d / 3.0,
        cx + d / 3.0,
        cy + d / 3.0,
        cx - d / 3.0,
        cy + d / 3.0,
    ];
    let coords: Vec<f64> = outer.iter().chain(&inner).copied().collect();
    m.layer_set_polygons(polygons, &[7], &[0, 2], &[0, 4, 8], &coords, &[]).unwrap();
    let lines = m.layer_add(LayerKind::Lines);
    m.layer_set_lines(lines, &[8], &[0, 2], &[13.399, 52.519, 13.399, 52.521], &[]).unwrap();
    let points = m.layer_add(LayerKind::Points);
    m.layer_set_points(points, &[9, 10], &[13.4, 52.52, 13.4005, 52.5203], &[]).unwrap();
    assert_eq!(m.layer_ids(), [polygons, lines, points]);

    let ids = |hits: Vec<Hit>| hits.iter().map(|h| (h.layer, h.id)).collect::<Vec<_>>();
    // In the polygon's ring (not in its hole).
    let (x, y) = screen(&m, cx + d * 0.66, cy);
    assert_eq!(ids(m.pick(x, y, 1.0, 0)), [(polygons, 7)]);
    let (x, y) = screen(&m, cx, cy);
    assert!(m.pick(x, y, 1.0, 0).is_empty());
    let (x, y) = screen(&m, 13.399, 52.5203);
    assert_eq!(ids(m.pick(x, y, 2.0, 0)), [(lines, 8)]);
    let (x, y) = screen(&m, 13.4, 52.52);
    let hits = m.pick(x, y, 2.0, 0);
    assert_eq!(hits[0].kind, HitKind::Point);
    assert_eq!(ids(hits), [(points, 9)]);
    assert!(m.pick(x + 30.0, y + 30.0, 2.0, 0).iter().all(|h| h.layer != points));
    // Moved: found where it went.
    assert!(m.layer_move_point(points, 9, 13.4, 52.5199).unwrap());
    let (x, y) = screen(&m, 13.4, 52.5199);
    assert_eq!(ids(m.pick(x, y, 2.0, 0)), [(points, 9)]);
    // Hidden layers are not hit; removed features neither.
    m.layer_set_visible(points, false).unwrap();
    assert!(m.pick(x, y, 2.0, 0).is_empty());
    assert_eq!(m.layer_remove_features(lines, &[8, 99]).unwrap(), 1);
    let (x, y) = screen(&m, 13.399, 52.5203);
    assert!(m.pick(x, y, 2.0, 0).is_empty());
    // Drawing works with all of it (tilted, turned, terrain absent).
    let mut target = Offscreen::new(m.device(), 800, 600);
    target.render(&mut m).unwrap();
}

#[test]
fn overlapping_layers_are_hit_top_first_and_reorder() {
    let Some(mut m) = map() else { return };
    m.set_view(13.4, 52.52, 15.0);
    let square = [13.39, 52.51, 13.41, 52.51, 13.41, 52.53, 13.39, 52.53];
    let a = m.layer_add(LayerKind::Polygons);
    let b = m.layer_add(LayerKind::Polygons);
    for l in [a, b] {
        m.layer_set_polygons(l, &[l as u64], &[0, 1], &[0, 4], &square, &[]).unwrap();
    }
    let order = |hits: Vec<Hit>| hits.iter().map(|h| h.layer).collect::<Vec<_>>();
    assert_eq!(order(m.pick(300.0, 200.0, 0.0, 0)), [b, a]);
    assert!(m.layer_set_order(b, 0));
    assert_eq!(order(m.pick(300.0, 200.0, 0.0, 0)), [a, b]);
    // Above the labels comes before everything else.
    m.layer_set_style(b, r#"{"above_labels": true}"#).unwrap();
    assert_eq!(order(m.pick(300.0, 200.0, 0.0, 0)), [b, a]);
    assert!(m.layer_remove(a));
    assert_eq!(order(m.pick(300.0, 200.0, 0.0, 0)), [b]);
}

#[test]
fn clusters_are_hit_with_their_points_and_expansion_zoom() {
    let Some(mut m) = map() else { return };
    m.set_view(13.4, 52.52, 10.0);
    let l = m.layer_add(LayerKind::Points);
    let coords: Vec<f64> = (0..20).flat_map(|i| [13.4 + i as f64 * 1e-5, 52.52]).collect();
    let ids: Vec<u64> = (100..120).collect();
    m.layer_set_points(l, &ids, &coords, &[]).unwrap();
    m.layer_set_style(l, r##"{"cluster": {"radius": 40, "max_zoom": 16, "shape": "ring"}}"##).unwrap();
    let mut target = Offscreen::new(m.device(), 800, 600);
    target.render(&mut m).unwrap();
    let (x, y) = screen(&m, 13.4001, 52.52);
    let hits = m.pick(x, y, 4.0, 5);
    assert_eq!(hits.len(), 1, "{hits:?}");
    let h = &hits[0];
    assert_eq!((h.kind, h.count, h.leaves.len()), (HitKind::Cluster, 20, 5));
    assert!(h.leaves.iter().all(|id| ids.contains(id)));
    let z = h.expansion_zoom.unwrap();
    assert_eq!(m.cluster_expansion_zoom(l, h.id), Some(z));
    assert_eq!(m.cluster_leaves(l, h.id, 100).len(), 20);
    // Above the highest clustered level every point is its own.
    m.set_view(13.4001, 52.52, 17.5);
    target.render(&mut m).unwrap();
    let (x, y) = screen(&m, 13.4, 52.52);
    // Points 1e-5° apart lie about 2 px apart here: the one drawn last (on top) comes first.
    let hits = m.pick(x, y, 1.0, 5);
    assert!(hits.iter().all(|h| h.kind == HitKind::Point) && hits.iter().any(|h| h.id == 100), "{hits:?}");
    assert!(hits.windows(2).all(|w| w[0].id > w[1].id));
}

#[test]
fn refuses_what_does_not_fit() {
    let Some(mut m) = map() else { return };
    let l = m.layer_add(LayerKind::Polygons);
    assert_eq!(m.layer_set_points(l, &[1], &[13.4, 52.5], &[]), Err(LayerError::Kind(LayerKind::Polygons)));
    assert_eq!(m.layer_set_points(99, &[1], &[13.4, 52.5], &[]), Err(LayerError::NoLayer(99)));
    // Too few points in a ring, offsets not ending at the point count, odd coordinates.
    assert!(m.layer_set_polygons(l, &[1], &[0, 1], &[0, 2], &[0.0, 0.0, 1.0, 1.0], &[]).is_err());
    assert!(m.layer_set_polygons(l, &[1], &[0, 1], &[0, 3], &[0.0; 8], &[]).is_err());
    assert!(m.layer_set_polygons(l, &[1], &[0, 1], &[0, 3], &[0.0; 7], &[]).is_err());
    assert!(m.layer_set_polygons(l, &[1], &[0, 1], &[0, 3], &[0.0, 0.0, 1.0, f64::NAN, 1.0, 0.0], &[]).is_err());
    assert!(m.layer_set_polygons(l, &[1], &[0, 1], &[0, 3], &[0.0, 0.0, 1.0, 1.0, 1.0, 0.0], &[5, 6]).is_err());
    assert_eq!(m.layer_len(l), 0);
    m.layer_set_polygons(
        l,
        &[1, 1],
        &[0, 1, 2],
        &[0, 3, 6],
        &[0.0, 0.0, 1.0, 1.0, 1.0, 0.0, 2.0, 2.0, 3.0, 3.0, 3.0, 2.0],
        &[],
    )
    .unwrap();
    assert_eq!(m.layer_len(l), 2);
    // The same id again replaces both parts.
    m.layer_set_polygons(l, &[1], &[0, 1], &[0, 3], &[0.0, 0.0, 1.0, 1.0, 1.0, 0.0], &[]).unwrap();
    assert_eq!(m.layer_len(l), 1);
    assert!(m.layer_set_style(l, r#"{"widht": 2}"#).is_err());
    assert!(m.layer_set_labels(l, &[1, 2], &["a"]).is_err());
    let r = m.raster_add(0, 18);
    assert!(m.raster_loaded(r, TileId::new(1, 0, 0), &[0; 12], 2, 2).is_err());
    assert!(m.raster_loaded(l, TileId::new(1, 0, 0), &[0; 16], 2, 2).is_err());
    m.raster_loaded(r, TileId::new(1, 0, 0), &[0; 16], 2, 2).unwrap();
    assert!((m.metres_per_pixel() - m.state.camera.pixel_ratio / m.state.camera.pixels_per_metre()).abs() < 1e-12);
}

/// Points not clustered are projected on the GPU (since 0.2.6): each is drawn where `project` puts it, tilted and
/// turned, and again where it was moved to.
#[test]
fn points_are_drawn_where_they_are_projected() {
    let Some(mut m) = map() else { return };
    m.set_view(13.4, 52.52, 15.0);
    m.set_orientation(45.0, 30.0);
    let l = m.layer_add(LayerKind::Points);
    m.layer_set_points(l, &[1, 2], &[13.4, 52.52, 13.402, 52.521], &[]).unwrap();
    m.layer_set_style(l, r##"{"color": "#ff0000", "radius": 8, "stroke_width": 0}"##).unwrap();
    let mut target = Offscreen::new(m.device(), 800, 600);
    let red = |target: &Offscreen, m: &Map, lon: f64, lat: f64| {
        let (x, y) = screen(m, lon, lat);
        let (x, y) = ((x * 2.0) as usize, (y * 2.0) as usize);
        let p = &target.pixels[(y * 800 + x) * 4..][..4];
        p[0] > 200 && p[1] < 60 && p[2] < 60
    };
    target.render(&mut m).unwrap();
    assert!(red(&target, &m, 13.4, 52.52) && red(&target, &m, 13.402, 52.521));
    assert!(!red(&target, &m, 13.401, 52.5205));
    assert!(m.layer_move_point(l, 2, 13.401, 52.5205).unwrap());
    target.render(&mut m).unwrap();
    assert!(red(&target, &m, 13.401, 52.5205) && !red(&target, &m, 13.402, 52.521));
    // The depth test is a style key; without terrain (2D) nothing changes.
    m.layer_set_style(l, r#"{"depth_test": false}"#).unwrap();
    m.set_2d(true);
    target.render(&mut m).unwrap();
    assert!(red(&target, &m, 13.4, 52.52));
}

/// Clusters and their counts are projected on the GPU (since 0.3.0): the disc is drawn where `project` puts the
/// cluster, tilted and turned, with its count in the middle.
#[test]
fn clusters_are_drawn_where_they_are_projected() {
    let Some(mut m) = map() else { return };
    m.set_view(13.4001, 52.52, 12.0);
    m.set_orientation(40.0, 25.0);
    let l = m.layer_add(LayerKind::Points);
    let coords: Vec<f64> = (0..20).flat_map(|i| [13.4 + i as f64 * 1e-5, 52.52]).collect();
    let ids: Vec<u64> = (100..120).collect();
    m.layer_set_points(l, &ids, &coords, &[]).unwrap();
    m.layer_set_style(l, r##"{"cluster": {"radius": 40, "max_zoom": 16, "color": "#ff0000", "text": "#ffffff"}}"##)
        .unwrap();
    let mut target = Offscreen::new(m.device(), 800, 600);
    target.render(&mut m).unwrap();
    let (x, y) = screen(&m, 13.400095, 52.52);
    let pixel = |dx: f64, dy: f64| {
        let (px, py) = (((x + dx) * 2.0) as usize, ((y + dy) * 2.0) as usize);
        let p = &target.pixels[(py * 800 + px) * 4..][..4];
        [p[0], p[1], p[2]]
    };
    // The disc around the count, left and right of it.
    for dx in [-13.0, 13.0] {
        let p = pixel(dx, 0.0);
        assert!(p[0] > 200 && p[1] < 60 && p[2] < 60, "{p:?} at {dx}");
    }
    // The count "20": white glyphs on the disc.
    let white = (-6..=6).flat_map(|dx| (-4..=4).map(move |dy| (dx, dy))).any(|(dx, dy)| {
        let p = pixel(dx as f64, dy as f64);
        p.iter().all(|c| *c > 200)
    });
    assert!(white);
    // Far from it: not the disc.
    let p = pixel(60.0, 0.0);
    assert!(!(p[0] > 200 && p[1] < 60 && p[2] < 60));
}

/// Host labels and the marker fade in and out as the map's labels do (since 0.3.0); the first frame shows them at
/// once.
#[test]
fn host_labels_and_the_marker_fade() {
    let Some(mut m) = map() else { return };
    m.set_view(13.4, 52.52, 15.0);
    // The host's clock rules: frames do not advance time.
    m.tick(0.0);
    let l = m.layer_add(LayerKind::Points);
    m.layer_set_points(l, &[1], &[13.4, 52.52], &[]).unwrap();
    m.layer_set_labels(l, &[1], &["Hof"]).unwrap();
    m.set_marker(Some((13.41, 52.521)));
    let mut target = Offscreen::new(m.device(), 800, 600);
    target.render(&mut m).unwrap();
    let alpha = |q: &[crate::TextVertex]| q.iter().map(|v| v.color[3]).max();
    let points = Stage::Points as usize;
    assert_eq!(alpha(&m.host.fades[points].last), Some(255));
    assert_eq!(alpha(&m.state.fades.last), Some(255));
    assert!(!m.is_animating());
    // Both gone: they fade out where they were.
    m.layer_set_labels(l, &[1], &[""]).unwrap();
    m.set_marker(None);
    target.render(&mut m).unwrap();
    // Labels fade: frames are due, but the camera stands still.
    assert!(m.is_animating() && !m.is_moving());
    m.tick(100.0);
    target.render(&mut m).unwrap();
    let (label, marker) = (alpha(&m.host.fades[points].last).unwrap(), alpha(&m.state.fades.last).unwrap());
    assert!((120..=135).contains(&label) && (120..=135).contains(&marker), "{label} {marker}");
    m.tick(150.0);
    target.render(&mut m).unwrap();
    assert!(m.host.fades[points].last.is_empty() && m.state.fades.last.is_empty());
    // Back: they fade in.
    m.layer_set_labels(l, &[1], &["Hof"]).unwrap();
    target.render(&mut m).unwrap();
    assert!(m.is_animating());
    m.tick(50.0);
    target.render(&mut m).unwrap();
    let label = alpha(&m.host.fades[points].last).unwrap();
    assert!((55..=75).contains(&label), "{label}");
    // Off: at once.
    m.set_label_fade(0.0);
    target.render(&mut m).unwrap();
    assert_eq!(alpha(&m.host.fades[points].last), Some(255));
}

/// In 2D nothing is tested against depth (docs/map.md, "Depth"): a point over a building's footprint is drawn whole
/// at a high zoom, the default style (`depth_test` on) included. Before the fix the footprint hid it (since 0.2.6).
#[test]
fn points_over_footprints_are_drawn_in_2d() {
    use birdokulo_map_format::{BuildingVertex, Class, Tile};
    let Some(mut m) = map() else { return };
    let (lon, lat) = (13.4, 52.52);
    let (wx, wy) = lon_lat_to_world(lon, lat);
    let n = (1u32 << 14) as f64;
    let id = TileId::new(14, (wx * n) as u32, (wy * n) as u32);
    // One building covering the whole tile, 30 m high (flat in 2D).
    let mut tile = Tile::default();
    for (x, y) in [(0, 0), (4096, 0), (4096, 4096), (0, 4096)] {
        tile.building_vertices.push(BuildingVertex { x, y, height: 30, class: Class::Building, colour: 0 });
    }
    tile.building_indices = vec![0, 1, 2, 0, 2, 3];
    m.set_2d(true);
    m.set_view(lon, lat, 18.0);
    m.tile_loaded(id, &tile.encode(id)).unwrap();
    let l = m.layer_add(LayerKind::Points);
    m.layer_set_points(l, &[1], &[lon, lat], &[]).unwrap();
    m.layer_set_style(l, r##"{"color": "#ff0000", "radius": 8, "stroke_width": 0}"##).unwrap();
    let mut target = Offscreen::new(m.device(), 800, 600);
    target.render(&mut m).unwrap();
    let (x, y) = screen(&m, lon, lat);
    for (dx, dy) in [(0.0, 0.0), (-5.0, 0.0), (5.0, 0.0), (0.0, -5.0), (0.0, 5.0)] {
        let (px, py) = (((x + dx) * 2.0) as usize, ((y + dy) * 2.0) as usize);
        let p = &target.pixels[(py * 800 + px) * 4..][..4];
        assert!(p[0] > 200 && p[1] < 60 && p[2] < 60, "{p:?} at {dx},{dy}");
    }
}

/// The decision behind it, without a GPU: the depth test applies only in 3D (terrain shown), never in 2D or with
/// flat footprints, and never where the style turns it off.
#[test]
fn depth_is_tested_only_in_3d() {
    struct NoTile;
    impl crate::CachedTile for NoTile {
        fn bytes(&self) -> u64 {
            0
        }
        fn last_used(&self) -> u64 {
            0
        }
        fn set_last_used(&mut self, _: u64) {}
    }
    let mut s = crate::MapState::<NoTile>::new(800, 600, 2.0, 14);
    assert!(depth_tested(&s.camera, true) && !depth_tested(&s.camera, false));
    s.set_2d(true);
    assert!(!depth_tested(&s.camera, true));
    assert_eq!(depth_params(&s.camera, false)[0], 0.0);
    s.set_2d(false);
    s.set_footprints(true);
    assert!(!depth_tested(&s.camera, true));
    s.set_footprints(false);
    assert!(depth_tested(&s.camera, true));
    s.set_terrain(0.0);
    assert!(!depth_tested(&s.camera, true));
}
