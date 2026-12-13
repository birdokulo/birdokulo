// SPDX-License-Identifier: AGPL-3.0-or-later
//! Endpoints shaped like Photon's (spec § 6, docs/api.md): `GET /api` and `GET /reverse`, answering a GeoJSON
//! `FeatureCollection` with Photon's property names – so that a client of Photon can switch by changing its base URL.
//! The answers are birdokulo's; what differs from Photon is listed in docs/api.md. Like the rest of the API, they go
//! through the workspace only and log nothing.

use std::collections::HashMap;

use axum::{
    Json,
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use birdokulo_service::{Hit, LIMIT_MAX, Options, Quality, Query as Asked, RADIUS_MAX};

use crate::Shared;

/// How many results `/api` gives unless told: 15, as Photon (`RequestBase`, 2026-12-13).
const SEARCH_LIMIT: usize = 15;
/// How many results `/reverse` gives unless told: 1, as Photon (`ReverseRequest`).
const REVERSE_LIMIT: usize = 1;
/// The radius of `/reverse` unless told, in kilometres: 1, as Photon.
const REVERSE_RADIUS_KM: f64 = 1.0;
/// The largest radius Photon takes, in kilometres (its documentation): birdokulo takes it and looks
/// [`RADIUS_MAX`] metres far at most.
const PHOTON_RADIUS_MAX_KM: f64 = 5000.0;

/// An error as Photon answers it: status 400 and `{"message": "…"}` (its `GeoJsonFormatter.formatError`).
#[derive(Debug)]
pub struct PhotonError(String);

impl IntoResponse for PhotonError {
    fn into_response(self) -> Response {
        (StatusCode::BAD_REQUEST, Json(json!({ "message": self.0 }))).into_response()
    }
}

impl From<birdokulo_service::AppError> for PhotonError {
    fn from(error: birdokulo_service::AppError) -> Self {
        PhotonError(error.to_string())
    }
}

/// The parameters as given; those birdokulo does not use (`lang`, `osm_tag`, `layer`, `zoom`,
/// `location_bias_scale`, …) are ignored.
type Params = HashMap<String, String>;

/// A number parameter: none where not given, an error in Photon's words where it is not a number.
fn number<T: std::str::FromStr>(params: &Params, name: &str) -> Result<Option<T>, PhotonError> {
    params
        .get(name)
        .map(|v| v.trim().parse::<T>().map_err(|_| PhotonError(format!("Invalid value for '{name}' parameter."))))
        .transpose()
}

/// Photon's `limit`: at least 1 and at most [`LIMIT_MAX`] (Photon's default `-max-results` is 50 too), clamped rather
/// than refused, as Photon does.
fn limit(params: &Params, default: usize) -> Result<usize, PhotonError> {
    Ok(number::<i64>(params, "limit")?.map_or(default, |l| l.clamp(1, LIMIT_MAX as i64) as usize))
}

/// A point: `lat` and `lon` together, in their ranges; `required` where the endpoint needs one.
fn point(params: &Params, required: bool) -> Result<Option<(f64, f64)>, PhotonError> {
    let (lat, lon) = (number::<f64>(params, "lat")?, number::<f64>(params, "lon")?);
    let point = match (lat, lon) {
        (Some(lat), Some(lon)) => (lat, lon),
        (None, None) if !required => return Ok(None),
        (None, _) => return Err(PhotonError("Missing parameter 'lat'.".into())),
        (_, None) => return Err(PhotonError("Missing parameter 'lon'.".into())),
    };
    if !(-90.0..=90.0).contains(&point.0) {
        return Err(PhotonError("Invalid value for 'lat' parameter.".into()));
    }
    if !(-180.0..=180.0).contains(&point.1) {
        return Err(PhotonError("Invalid value for 'lon' parameter.".into()));
    }
    Ok(Some(point))
}

/// A GeoJSON feature collection.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FeatureCollection {
    #[serde(rename = "type")]
    pub kind: String,
    pub features: Vec<Value>,
}

/// The German names of the states, by their ISO 3166-2 code – as Photon names them without `lang`.
pub(crate) const STATES: [(&str, &str); 16] = [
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

/// Forward geocoding of free text, answered as Photon does: `q`, `limit` (default 15), `lat`/`lon`, `bbox`.
pub async fn search(
    State(workspace): State<Shared>,
    Query(params): Query<Params>,
) -> Result<Json<FeatureCollection>, PhotonError> {
    let q = params.get("q").map(|q| q.trim()).filter(|q| !q.is_empty());
    let q = q.ok_or_else(|| PhotonError("missing search term 'q': /?q=berlin".into()))?;
    let bbox = params.get("bbox").map(|b| birdokulo_service::bbox(b)).transpose()?;
    let options =
        Options { limit: limit(&params, SEARCH_LIMIT)?, focus: point(&params, false)?, bbox, complete: false };
    Ok(collection(workspace.find(Asked::Text(q), options)?))
}

/// Reverse geocoding, answered as Photon does: `lat`, `lon`, `limit` (default 1), `radius` in kilometres (default 1;
/// Photon takes up to 5,000, birdokulo looks 10 km far at most).
pub async fn reverse(
    State(workspace): State<Shared>,
    Query(params): Query<Params>,
) -> Result<Json<FeatureCollection>, PhotonError> {
    let (lat, lon) = point(&params, true)?.unwrap_or_default();
    let km = number::<f64>(&params, "radius")?.unwrap_or(REVERSE_RADIUS_KM);
    if !(0.0..=PHOTON_RADIUS_MAX_KM).contains(&km) {
        return Err(PhotonError("Invalid value for 'radius' parameter.".into()));
    }
    let metres = (km * 1000.0).clamp(1.0, RADIUS_MAX);
    Ok(collection(workspace.reverse(lat, lon, limit(&params, REVERSE_LIMIT)?, Some(metres))?))
}
