// SPDX-License-Identifier: AGPL-3.0-or-later
//! Endpoints shaped like Photon's (spec § 6, docs/api.md): `GET /api` and `GET /reverse`, answering a GeoJSON
//! `FeatureCollection` with Photon's property names – so that a client of Photon can switch by changing its base URL.
//! The answers are birdokulo's; what differs from Photon is listed in docs/api.md. Like the rest of the API, they go
//! through the workspace only and log nothing.

use axum::{
    Json,
    extract::{Query, State},
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use birdokulo_service::{Hit, Options, Quality, Query as Asked};

use crate::{ApiError, Shared};

/// What `/api` takes: Photon's parameters; those birdokulo does not use (`lang`, `osm_tag`, `layer`, `zoom`,
/// `location_bias_scale`, …) are ignored.
#[derive(Debug, Clone, Deserialize)]
pub struct SearchParams {
    q: String,
    #[serde(default = "default_limit")]
    limit: usize,
    lat: Option<f64>,
    lon: Option<f64>,
    /// `minLon,minLat,maxLon,maxLat` – the order birdokulo's `bbox` has too.
    bbox: Option<String>,
}

/// What `/reverse` takes; `radius` in kilometres, as Photon has it.
#[derive(Debug, Clone, Deserialize)]
pub struct ReverseParams {
    lat: f64,
    lon: f64,
    #[serde(default = "default_limit")]
    limit: usize,
    radius: Option<f64>,
}

fn default_limit() -> usize {
    5
}

/// A GeoJSON feature collection.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FeatureCollection {
    #[serde(rename = "type")]
    pub kind: String,
    pub features: Vec<Value>,
}

/// The German names of the states, by their ISO 3166-2 code – as Photon names them without `lang`.
const STATES: [(&str, &str); 16] = [
    ("DE-BB", "Brandenburg"),
    ("DE-BE", "Berlin"),
    ("DE-BW", "Baden-Württemberg"),
    ("DE-BY", "Bayern"),
    ("DE-HB", "Bremen"),
    ("DE-HE", "Hessen"),
    ("DE-HH", "Hamburg"),
    ("DE-MV", "Mecklenburg-Vorpommern"),
    ("DE-NI", "Niedersachsen"),
    ("DE-NW", "Nordrhein-Westfalen"),
    ("DE-RP", "Rheinland-Pfalz"),
    ("DE-SH", "Schleswig-Holstein"),
    ("DE-SL", "Saarland"),
    ("DE-SN", "Sachsen"),
    ("DE-ST", "Sachsen-Anhalt"),
    ("DE-TH", "Thüringen"),
];

/// Photon's properties of one answer: `type` says what it is (`house`, `street`, `city`, `district`), `osm_key` and
/// `osm_value` are given for named places only – for an address or a street birdokulo does not know OpenStreetMap's
/// tag. birdokulo's own fields follow under their names: `quality`, `score`, `sources`, `attribution`, `distance`.
fn feature(hit: Hit) -> Value {
    let mut p = Map::new();
    let mut set = |key: &str, value: Option<String>| {
        if let Some(value) = value.filter(|v| !v.is_empty()) {
            p.insert(key.to_owned(), Value::String(value));
        }
    };
    let house = matches!(hit.quality, Quality::Exact | Quality::Block | Quality::PartialBlock | Quality::Interpolated);
    let numbers = match &hit.range {
        Some(range) => format!("{}-{}", range.from, range.to),
        None => hit.housenumbers.join(", "),
    };
    let (kind, name) = match hit.quality {
        Quality::Name => ("house", hit.name.clone()),
        Quality::Street => ("street", Some(hit.street.clone())),
        Quality::Place if hit.district.is_some() => ("district", hit.district.clone()),
        Quality::Place => ("city", Some(hit.place.clone())),
        _ => ("house", None),
    };
    set("type", Some(kind.to_owned()));
    set("name", name);
    if hit.quality != Quality::Street {
        set("street", Some(hit.street.clone()));
    }
    if house || hit.quality == Quality::Name {
        set("housenumber", Some(numbers));
    }
    set("postcode", hit.postcode.clone());
    set("city", Some(hit.place.clone()));
    if !(hit.quality == Quality::Place && hit.district.is_some()) {
        set("district", hit.district.clone());
    }
    let state = hit.state.as_deref().and_then(|code| STATES.iter().find(|(c, _)| *c == code)).map(|(_, n)| *n);
    set("state", state.map(str::to_owned));
    set("country", hit.country.as_deref().filter(|c| *c == "DE").map(|_| "Deutschland".to_owned()));
    set("countrycode", hit.country.clone());
    if let Some((key, value)) = hit.category.as_deref().and_then(|c| c.split_once('=')) {
        set("osm_key", Some(key.to_owned()));
        set("osm_value", Some(value.to_owned()));
    }
    p.insert("quality".into(), json!(crate::QualityView::from(hit.quality)));
    p.insert("score".into(), json!(hit.score));
    p.insert("sources".into(), json!(hit.sources));
    p.insert("attribution".into(), json!(hit.attribution));
    if let Some(distance) = hit.distance {
        p.insert("distance".into(), json!(distance));
    }
    json!({
        "type": "Feature",
        "geometry": { "type": "Point", "coordinates": [hit.lon, hit.lat] },
        "properties": p,
    })
}

fn collection(hits: Vec<Hit>) -> Json<FeatureCollection> {
    Json(FeatureCollection { kind: "FeatureCollection".into(), features: hits.into_iter().map(feature).collect() })
}

/// Forward geocoding of free text, answered as Photon does.
pub async fn search(
    State(workspace): State<Shared>,
    Query(params): Query<SearchParams>,
) -> Result<Json<FeatureCollection>, ApiError> {
    let near = crate::Near { lat: params.lat, lon: params.lon, bbox: params.bbox.as_deref() };
    let options: Options = near.options(params.limit, false)?;
    Ok(collection(workspace.find(Asked::Text(&params.q), options)?))
}

/// Reverse geocoding, answered as Photon does; `radius` in kilometres.
pub async fn reverse(
    State(workspace): State<Shared>,
    Query(params): Query<ReverseParams>,
) -> Result<Json<FeatureCollection>, ApiError> {
    let radius = params.radius.map(|km| km * 1000.0);
    Ok(collection(workspace.reverse(params.lat, params.lon, params.limit, radius)?))
}
