// SPDX-License-Identifier: AGPL-3.0-or-later
//! Lines from a GeoJSON file (RFC 7946: WGS 84 longitude and latitude) as an extra layer: parcels from a cadastre,
//! say (`build --overlay <file>:<class>`). Line strings are drawn as they are, polygons as their outlines; points
//! are left out. The whole file is read into memory (fine for a district's parcels; a state's are OPEN).

use std::path::{Path, PathBuf};

use birdokulo_map_format::{ADDED_LINE_CLASSES, lon_lat_to_world};
use kernoid_runtime::bail;
use kernoid_runtime::error::{Context, Result};
use serde_json::Value;

use crate::geom::{P, PointStore};
use crate::osm::LineFeature;

/// `<file>:<class>` with a class of [`ADDED_LINE_CLASSES`] by its style name.
pub fn parse_arg(s: &str) -> Result<(PathBuf, u8), String> {
    let (file, name) = s.rsplit_once(':').ok_or("expected <file.geojson>:<class>, e.g. parcels.geojson:parcel")?;
    let names = || ADDED_LINE_CLASSES.iter().map(|c| c.1).collect::<Vec<_>>().join(", ");
    let class = ADDED_LINE_CLASSES
        .iter()
        .find(|c| c.1 == name)
        .ok_or_else(|| format!("unknown overlay class {name:?} (classes: {})", names()))?;
    Ok((PathBuf::from(file), class.0))
}

/// The lines of a GeoJSON file (a FeatureCollection, a Feature or a bare geometry) in class `class`, their points in
/// `store`.
pub fn read(path: &Path, class: u8, store: &PointStore) -> Result<Vec<LineFeature>> {
    let text = std::fs::read_to_string(path).with_context(|| path.display().to_string())?;
    let value: Value = serde_json::from_str(&text)?;
    let min_zoom = birdokulo_map_format::line_min_zoom(class).unwrap_or(14);
    let mut lines = Vec::new();
    collect(&value, &mut lines, 0)?;
    lines
        .into_iter()
        .map(|points| Ok(LineFeature { class, min_zoom, max_zoom: u8::MAX, points: store.put(&points)? }))
        .collect()
}

fn collect(v: &Value, out: &mut Vec<Vec<P>>, depth: usize) -> Result<()> {
    if depth > 16 {
        bail!("GeoJSON nested too deep");
    }
    let kind = v.get("type").and_then(Value::as_str).unwrap_or("");
    let coords = || v.get("coordinates").context("geometry without coordinates");
    match kind {
        "FeatureCollection" => {
            for f in v.get("features").and_then(Value::as_array).context("FeatureCollection without features")? {
                collect(f, out, depth + 1)?;
            }
        }
        "Feature" => {
            if let Some(g) = v.get("geometry").filter(|g| !g.is_null()) {
                collect(g, out, depth + 1)?;
            }
        }
        "GeometryCollection" => {
            for g in v.get("geometries").and_then(Value::as_array).context("GeometryCollection without geometries")? {
                collect(g, out, depth + 1)?;
            }
        }
        "LineString" => out.push(line(coords()?)?),
        "MultiLineString" | "Polygon" => {
            for l in array(coords()?)? {
                out.push(line(l)?);
            }
        }
        "MultiPolygon" => {
            for polygon in array(coords()?)? {
                for ring in array(polygon)? {
                    out.push(line(ring)?);
                }
            }
        }
        "Point" | "MultiPoint" => {}
        other => bail!("unknown GeoJSON type {other:?}"),
    }
    out.retain(|l| l.len() >= 2);
    Ok(())
}

fn array(v: &Value) -> Result<&Vec<Value>> {
    v.as_array().context("expected an array of coordinates")
}

/// A line of `[lon, lat]` positions, in world coordinates.
fn line(v: &Value) -> Result<Vec<P>> {
    array(v)?
        .iter()
        .map(|p| {
            let p = array(p)?;
            let (lon, lat) = (p.first().and_then(Value::as_f64), p.get(1).and_then(Value::as_f64));
            match (lon, lat) {
                (Some(lon), Some(lat)) if (-180.0..=180.0).contains(&lon) && (-85.06..=85.06).contains(&lat) => {
                    let (x, y) = lon_lat_to_world(lon, lat);
                    Ok([x, y])
                }
                _ => bail!("not a position in WGS 84: {}", Value::Array(p.clone())),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_polygons_as_outlines() {
        let dir = std::env::temp_dir().join(format!("birdokulo-overlay-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("parcels.geojson");
        std::fs::write(
            &file,
            r#"{"type": "FeatureCollection", "features": [
              {"type": "Feature", "properties": {"id": "1"}, "geometry": {"type": "Polygon", "coordinates":
                [[[13.40, 52.52], [13.401, 52.52], [13.401, 52.521], [13.40, 52.52]]]}},
              {"type": "Feature", "properties": {}, "geometry": {"type": "MultiLineString", "coordinates":
                [[[13.40, 52.52], [13.41, 52.53]], [[13.42, 52.52], [13.43, 52.53], [13.44, 52.52]]]}},
              {"type": "Feature", "properties": {}, "geometry": {"type": "Point", "coordinates": [13.4, 52.5]}},
              {"type": "Feature", "properties": {}, "geometry": null}
            ]}"#,
        )
        .unwrap();
        let (path, class) = parse_arg(&format!("{}:parcel", file.display())).unwrap();
        assert_eq!(class, birdokulo_map_format::PARCEL);
        let store = PointStore::memory();
        let lines = read(&path, class, &store).unwrap();
        assert_eq!(lines.iter().map(|l| l.points.len()).collect::<Vec<_>>(), vec![4, 2, 3]);
        assert!(lines.iter().all(|l| l.min_zoom == 14 && l.class == class));
        assert!(parse_arg("x.geojson:road").is_err());
        std::fs::write(&file, r#"{"type": "LineString", "coordinates": [[200, 0], [0, 0]]}"#).unwrap();
        assert!(read(&file, class, &store).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
