// SPDX-License-Identifier: AGPL-3.0-or-later
//! Objects of the operator's own (spec § 7.5): manholes, distribution cabinets, sites – a GeoJSON file, loaded beside
//! the index. They are found by name and among the objects around a point like OpenStreetMap's named places, and
//! come with their properties. Nothing of them is written into an index.

use std::{collections::HashMap, path::Path};

use birdokulo_core::{Geo, Index, Record};
use serde_json::Value;

use crate::AppError;

/// The source of an operator's own object in an answer.
pub const OWN: &str = "own";

/// The objects of all files loaded.
#[derive(Debug, Default)]
pub struct Objects {
    /// What they are searched in; none where no file was given.
    pub index: Option<Index>,
    /// By coordinate (1e-7 degrees) and name: their properties, and what their file asks to be shown.
    pub by_place: HashMap<(i64, i64, String), (String, Option<String>)>,
    /// Objects read, per file.
    pub files: Vec<(String, usize)>,
}

pub(crate) fn at(lat: f64, lon: f64) -> (i64, i64) {
    ((lat * 1e7).round() as i64, (lon * 1e7).round() as i64)
}

/// A text or number property, as text.
fn text(v: &Value) -> Option<String> {
    match v {
        Value::String(s) if !s.trim().is_empty() => Some(s.split_whitespace().collect::<Vec<_>>().join(" ")),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// All positions of a geometry as latitude and longitude.
fn positions(coordinates: &Value, out: &mut Vec<(f64, f64)>) {
    let Some(list) = coordinates.as_array() else { return };
    if let [Value::Number(lon), Value::Number(lat), ..] = &list[..] {
        out.extend(lat.as_f64().zip(lon.as_f64()));
    } else {
        list.iter().for_each(|c| positions(c, out));
    }
}

/// Where an object lies: a point itself, a line at its middle position, anything else at the middle of its box.
fn place(geometry: &Value) -> Option<(f64, f64)> {
    let mut all = Vec::new();
    positions(geometry.get("coordinates")?, &mut all);
    let first = *all.first()?;
    let found = match geometry.get("type")?.as_str()? {
        "Point" => first,
        "LineString" => all[all.len() / 2],
        _ => {
            let b = all
                .iter()
                .fold((first, first), |(a, b), p| ((a.0.min(p.0), a.1.min(p.1)), (b.0.max(p.0), b.1.max(p.1))));
            ((b.0.0 + b.1.0) / 2.0, (b.0.1 + b.1.1) / 2.0)
        }
    };
    (found.0.abs() <= 90.0 && found.1.abs() <= 180.0).then_some(found)
}

impl Objects {
    /// Reads GeoJSON files (`FeatureCollection`, WGS 84). A feature's name is its property `name`, else `title`, `ref`
    /// or `id`, else its `id`; its category the property `category` (default `object`); its municipality `place` or,
    /// with a geo file, the one it lies in.
    pub fn read(paths: &[impl AsRef<Path>], geo: Option<&Geo>) -> Result<Self, AppError> {
        let mut objects = Objects::default();
        let mut index = Index::new();
        for path in paths {
            let path = path.as_ref();
            let fail = |e: &dyn std::fmt::Display| AppError::Objects(format!("{}: {e}", crate::file_name(path)));
            let json: Value =
                serde_json::from_str(&std::fs::read_to_string(path).map_err(|e| fail(&e))?).map_err(|e| fail(&e))?;
            let features = json
                .get("features")
                .and_then(Value::as_array)
                .ok_or_else(|| fail(&"not a GeoJSON FeatureCollection"))?;
            let stem = path.file_stem().map_or_else(String::new, |s| s.to_string_lossy().into_owned());
            let collection = json.get("name").and_then(text).unwrap_or(stem);
            let attribution = json.get("attribution").and_then(text);
            for (n, feature) in features.iter().enumerate() {
                let what = |e: &str| fail(&format!("feature {}: {e}", n + 1));
                let (lat, lon) = feature
                    .get("geometry")
                    .and_then(place)
                    .ok_or_else(|| what("no geometry in longitude and latitude (WGS 84)"))?;
                let none = Value::Null;
                let properties = feature.get("properties").unwrap_or(&none);
                let get = |k: &str| properties.get(k).and_then(text);
                let name = ["name", "title", "ref", "id"]
                    .iter()
                    .find_map(|k| get(k))
                    .or_else(|| feature.get("id").and_then(text))
                    .ok_or_else(|| what("no name, title, ref or id"))?;
                let found = geo.map(|g| g.areas_at(lat, lon)).unwrap_or_default();
                let areas = crate::locate::Areas::of(&found);
                let record = Record {
                    source: OWN.to_owned(),
                    street: get("street").unwrap_or_default(),
                    housenumber: get("housenumber").unwrap_or_default(),
                    postcode: get("postcode").or(areas.postcode).unwrap_or_default(),
                    place: get("place").or(areas.municipality).or(areas.county).unwrap_or_else(|| collection.clone()),
                    area: areas.municipality_key.unwrap_or_default(),
                    lon,
                    lat,
                    name: name.clone(),
                    category: get("category").unwrap_or_else(|| "object".to_owned()),
                    // Before a shop of the same name, after a place.
                    importance: 60,
                    ..Record::default()
                };
                // An address of an object is no address of the index: it is only shown with it.
                if !index.add_object(&record) {
                    return Err(what("a name without a letter or digit"));
                }
                let (y, x) = at(lat, lon);
                objects.by_place.insert((y, x, name), (properties.to_string(), attribution.clone()));
            }
            objects.files.push((crate::file_name(path), features.len()));
        }
        objects.index = (!paths.is_empty()).then_some(index);
        Ok(objects)
    }
}
