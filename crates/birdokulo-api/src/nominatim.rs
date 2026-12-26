// SPDX-License-Identifier: AGPL-3.0-or-later
//! Endpoints shaped like Nominatim's (spec § 6, docs/api.md): `GET /nominatim/search` and `GET /nominatim/reverse`
//! with Nominatim's parameters and property names in the formats `json`, `jsonv2` and `geojson` – so that a client of
//! Nominatim can switch by changing its base URL to `…/nominatim`. Under a prefix of their own: Nominatim's `/reverse`
//! is the path of Photon's. The answers are birdokulo's; what differs from Nominatim is listed in docs/api.md. Like the
//! rest of the API, they go through the workspace only and log nothing.

use std::collections::HashMap;

use axum::{
    Json,
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use utoipa::{IntoParams, ToSchema};

use birdokulo_service::{Bbox, Hit, Options, Quality, Query as Asked, RADIUS_MAX, Structured};

use crate::Shared;

/// How many results a search gives unless told, and at most: 10 and 50, as Nominatim's code (`search_endpoint`,
/// 2026-12-13; its documentation still says 40).
const LIMIT: usize = 10;
const LIMIT_MAX: usize = 50;

/// An error as Nominatim's JSON formats answer it: `{"error": {"code": 400, "message": "…"}}` with that status (its
/// `_format_error`, and 400 the default of `raise_error`; read in its source 2026-12-13).
#[derive(Debug)]
pub struct NominatimError(StatusCode, String);

impl IntoResponse for NominatimError {
    fn into_response(self) -> Response {
        let body = json!({ "error": { "code": self.0.as_u16(), "message": self.1 } });
        (self.0, Json(body)).into_response()
    }
}

impl From<birdokulo_service::AppError> for NominatimError {
    fn from(error: birdokulo_service::AppError) -> Self {
        NominatimError(StatusCode::BAD_REQUEST, error.to_string())
    }
}

fn bad(message: impl Into<String>) -> NominatimError {
    NominatimError(StatusCode::BAD_REQUEST, message.into())
}

/// What `/nominatim/search` takes: free text in `q`, or the fields of a structured search – not both. Parameters
/// birdokulo does not use (`accept-language`, `polygon_*`, `extratags`, `namedetails`, `dedupe`, `email` …) are
/// accepted and ignored.
#[derive(Debug, Clone, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct SearchParams {
    /// Free text: an address, a place, a named place.
    pub q: Option<String>,
    /// Structured: a named place's name (a shop, a sight).
    pub amenity: Option<String>,
    /// Structured: house number and street, `7 Musterstraße` or `Musterstraße 7`.
    pub street: Option<String>,
    /// Structured: the place.
    pub city: Option<String>,
    /// Structured: the postcode, five digits.
    pub postalcode: Option<String>,
    /// Structured: accepted and ignored – the municipality decides.
    pub county: Option<String>,
    /// Structured: accepted and ignored.
    pub state: Option<String>,
    /// Structured: accepted and ignored.
    pub country: Option<String>,
    /// `json`, `jsonv2` (default) or `geojson`; `xml` and `geocodejson` are not served.
    pub format: Option<String>,
    /// How many results at most, 1 to 50 (default 10); outside, the nearest of them.
    pub limit: Option<String>,
    /// `1` adds the `address` object (default 0, as Nominatim).
    pub addressdetails: Option<String>,
    /// A box `x1,y1,x2,y2` (longitude, latitude of two corners): with `bounded=1` only answers inside, otherwise its
    /// centre is a focus – among equally good answers the closer first.
    pub viewbox: Option<String>,
    /// `1`: only answers inside `viewbox`.
    pub bounded: Option<String>,
    /// Comma-separated ISO 3166-1 codes (`de`): only answers in these countries.
    pub countrycodes: Option<String>,
}

/// What `/nominatim/reverse` takes: a point. `zoom`, `layer` and the other parameters of Nominatim are accepted and
/// ignored – the answer is always the nearest address.
#[derive(Debug, Clone, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ReverseParams {
    /// Latitude, WGS 84.
    pub lat: Option<String>,
    /// Longitude, WGS 84.
    pub lon: Option<String>,
    /// `json`, `jsonv2` (default) or `geojson`.
    pub format: Option<String>,
    /// `0` leaves out the `address` object (default 1, as Nominatim).
    pub addressdetails: Option<String>,
}

/// The formats served.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Format {
    Json,
    JsonV2,
    GeoJson,
}

fn format(text: Option<&str>) -> Result<Format, NominatimError> {
    match text.map(str::trim) {
        None | Some("") | Some("jsonv2") => Ok(Format::JsonV2),
        Some("json") => Ok(Format::Json),
        Some("geojson") => Ok(Format::GeoJson),
        Some(other) => Err(bad(format!(
            "Parameter 'format' must be one of: json, jsonv2, geojson – birdokulo serves no '{other}'."
        ))),
    }
}

fn flag(text: Option<&str>, default: bool) -> Result<bool, NominatimError> {
    match text.map(str::trim) {
        None | Some("") => Ok(default),
        Some("1" | "true") => Ok(true),
        Some("0" | "false") => Ok(false),
        Some(_) => Err(bad("A boolean parameter must be 0 or 1.")),
    }
}

fn number(text: Option<&str>, name: &str) -> Result<Option<f64>, NominatimError> {
    text.map(|t| t.trim().parse::<f64>().ok().filter(|v| v.is_finite()))
        .map(|v| v.ok_or_else(|| bad(format!("Parameter '{name}' must be a number."))))
        .transpose()
}

/// One place in Nominatim's JSON formats (`json`, `jsonv2`); for `geojson` the same fields are a feature's properties.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct NominatimPlace {
    /// A number for the answer: the same for the same answer of the same index file, not stable across index files –
    /// as Nominatim's, it is no identifier to keep.
    pub place_id: u64,
    /// What the sources' licences ask a client to show with the answer, joined by "; ".
    pub licence: String,
    /// Latitude, WGS 84, as a string (format `json`/`jsonv2`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lat: Option<String>,
    /// Longitude, WGS 84, as a string (format `json`/`jsonv2`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lon: Option<String>,
    /// Format `json`: what kind of object – OpenStreetMap's key for a named place (`railway`), `place` for an address,
    /// `highway` for a street, `boundary` for a place, `place` for a district.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub class: Option<String>,
    /// Formats `jsonv2` and `geojson`: what `class` is in `json`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    /// OpenStreetMap's value for a named place (`station`); `house`, `road`, `administrative`, `suburb` otherwise.
    #[serde(rename = "type")]
    pub kind: String,
    /// 30 a house or named place, 26 a street, 20 a district, 16 a place – in every format, as Nominatim's code
    /// writes it (its documentation names it for `jsonv2` only).
    pub place_rank: u8,
    /// birdokulo's score, 0 to 1 – not Nominatim's importance.
    pub importance: f64,
    /// `house`, `road`, `suburb`, `city`, or a named place's key (`railway`, `amenity`).
    pub addresstype: String,
    /// A named place's, street's or place's name; empty for a house.
    pub name: String,
    /// The whole answer in one line, from house number to country.
    pub display_name: String,
    /// The address in parts (with `addressdetails=1`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub address: Option<HashMap<String, String>>,
    /// The box around the answer, as strings: south, north, west, east – the point itself: birdokulo keeps no extent
    /// (format `json`/`jsonv2`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub boundingbox: Option<Vec<String>>,
    /// birdokulo's own: how good the answer is (`exact`, `interpolated`, `street`, `place`, `name` …).
    pub quality: String,
    /// birdokulo's own: reverse only, metres from the point.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub distance: Option<f64>,
}

/// A number that stays the same for the same answer: FNV-1a over its label and coordinate, within the integers a
/// JavaScript number holds exactly.
fn place_id(hit: &Hit) -> u64 {
    let text = format!("{}|{:.7}|{:.7}", hit.label, hit.lat, hit.lon);
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash & ((1 << 53) - 1)
}

fn place(hit: Hit, format: Format, details: bool) -> NominatimPlace {
    let numbers = match &hit.range {
        Some(range) => format!("{}-{}", range.from, range.to),
        None => hit.housenumbers.join(", "),
    };
    let (key, value) = hit.category.as_deref().and_then(|c| c.split_once('=')).unwrap_or(("", ""));
    let district = hit.district.clone().unwrap_or_default();
    let (class, kind, rank, addresstype, name) = match hit.quality {
        Quality::Name => (key, value, 30, key, hit.name.clone().unwrap_or_default()),
        Quality::Street => ("highway", "road", 26, "road", hit.street.clone()),
        Quality::Place if hit.district.is_some() => ("place", "suburb", 20, "suburb", district.clone()),
        Quality::Place => ("boundary", "administrative", 16, "city", hit.place.clone()),
        Quality::Area => {
            let name = hit.name.clone().unwrap_or_else(|| hit.place.clone());
            match hit.category.as_deref().and_then(|c| c.strip_prefix("area=")) {
                Some("country") => ("boundary", "administrative", 4, "country", name),
                Some("state") => ("boundary", "administrative", 8, "state", name),
                Some("region") => ("boundary", "administrative", 10, "state_district", name),
                Some("county") => ("boundary", "administrative", 12, "county", name),
                Some("district") => ("boundary", "administrative", 20, "suburb", name),
                Some("postcode") => ("place", "postcode", 21, "postcode", name),
                Some("national_park") => ("boundary", "national_park", 25, "boundary", name),
                Some("protected_area") => ("boundary", "protected_area", 25, "boundary", name),
                _ => ("boundary", "administrative", 16, "city", name),
            }
        }
        Quality::Point => ("place", "point", 30, "place", String::new()),
        Quality::Crossing | Quality::Kilometre => ("highway", "road", 26, "road", hit.name.clone().unwrap_or_default()),
        _ => ("place", "house", 30, "house", String::new()),
    };
    let state = hit.state.as_deref().and_then(birdokulo_service::state_name);
    let country = hit.country.as_deref().filter(|c| *c == "DE").map(|_| "Deutschland");
    let mut address = HashMap::new();
    let mut put = |k: &str, v: &str| {
        if !v.is_empty() {
            address.insert(k.to_owned(), v.to_owned());
        }
    };
    if hit.quality == Quality::Name {
        put(key, &name);
    }
    if !matches!(hit.quality, Quality::Place | Quality::Area) {
        put("house_number", &numbers);
        put("road", &hit.street);
    }
    put("suburb", &district);
    put("city", &hit.place);
    put("county", hit.county.as_deref().unwrap_or(""));
    put("postcode", hit.postcode.as_deref().unwrap_or(""));
    put("state", state.unwrap_or(""));
    put("ISO3166-2-lvl4", hit.state.as_deref().unwrap_or(""));
    put("country", country.unwrap_or(""));
    put("country_code", &hit.country.as_deref().unwrap_or("").to_lowercase());
    // From the most particular to the country, as Nominatim writes it: name, number, street, district, place, state,
    // postcode, country.
    let mut line: Vec<&str> = Vec::new();
    if hit.quality == Quality::Name {
        line.push(&name);
    }
    if !matches!(hit.quality, Quality::Place | Quality::Area) {
        line.extend([numbers.as_str(), hit.street.as_str()]);
    }
    if matches!(hit.quality, Quality::Area | Quality::Crossing | Quality::Kilometre) {
        line.push(&name);
    }
    let county = hit.county.as_deref().unwrap_or("");
    let postcode = hit.postcode.as_deref().unwrap_or("");
    line.extend([district.as_str(), hit.place.as_str(), county, state.unwrap_or(""), postcode]);
    line.push(country.unwrap_or(""));
    line.retain(|part| !part.is_empty());
    line.dedup();
    let display_name = line.join(", ");
    let geo = format == Format::GeoJson;
    let (lat, lon) = (format!("{:.7}", hit.lat), format!("{:.7}", hit.lon));
    NominatimPlace {
        place_id: place_id(&hit),
        licence: hit.attribution.join("; "),
        boundingbox: (!geo).then(|| match hit.bbox {
            // South, north, west, east, as Nominatim.
            Some([w, s, e, n]) => [s, n, w, e].map(|v| format!("{v:.7}")).to_vec(),
            None => vec![lat.clone(), lat.clone(), lon.clone(), lon.clone()],
        }),
        lat: (!geo).then_some(lat),
        lon: (!geo).then_some(lon),
        class: (format == Format::Json).then(|| class.to_owned()),
        category: (format != Format::Json).then(|| class.to_owned()),
        kind: kind.to_owned(),
        place_rank: rank,
        importance: hit.score,
        addresstype: addresstype.to_owned(),
        name,
        display_name,
        address: details.then_some(address),
        quality: serde_json::to_value(crate::QualityView::from(hit.quality))
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_default(),
        distance: hit.distance,
    }
}

/// A GeoJSON feature of a place: its properties without the coordinate, a point and a box.
fn feature(hit: Hit, details: bool) -> Value {
    let (lat, lon) = (hit.lat, hit.lon);
    let bbox = hit.bbox.unwrap_or([lon, lat, lon, lat]);
    json!({
        "type": "Feature",
        "properties": place(hit, Format::GeoJson, details),
        "bbox": bbox,
        "geometry": { "type": "Point", "coordinates": [lon, lat] },
    })
}

fn answer(hits: Vec<Hit>, format: Format, details: bool) -> Value {
    match format {
        Format::GeoJson => {
            let licence = hits.iter().flat_map(|h| h.attribution.clone()).collect::<std::collections::BTreeSet<_>>();
            json!({
                "type": "FeatureCollection",
                "licence": licence.into_iter().collect::<Vec<_>>().join("; "),
                "features": hits.into_iter().map(|h| feature(h, details)).collect::<Vec<_>>(),
            })
        }
        _ => json!(hits.into_iter().map(|h| place(h, format, details)).collect::<Vec<_>>()),
    }
}

/// A box of two corners in any order: `x1,y1,x2,y2`.
fn viewbox(text: &str) -> Result<Bbox, NominatimError> {
    let wrong = || bad("Bad parameter 'viewbox'. Expected 4 coordinates.");
    let n: Vec<f64> =
        text.split(',').map(|v| v.trim().parse::<f64>()).collect::<Result<_, _>>().map_err(|_| wrong())?;
    match n[..] {
        [x1, y1, x2, y2] if n.iter().all(|v| v.is_finite()) && x1 != x2 && y1 != y2 => {
            Ok(Bbox { west: x1.min(x2), south: y1.min(y2), east: x1.max(x2), north: y1.max(y2) })
        }
        _ => Err(wrong()),
    }
}

/// A house number and a street, either way round: `7 Musterstraße` or `Musterstraße 7`.
fn street_and_number(text: &str) -> (String, String) {
    let text = text.trim();
    let number = |w: &str| w.chars().next().is_some_and(|c| c.is_ascii_digit());
    if let Some((first, rest)) = text.split_once(' ')
        && number(first)
    {
        return (rest.trim().to_owned(), first.to_owned());
    }
    if let Some((rest, last)) = text.rsplit_once(' ')
        && number(last)
    {
        return (rest.trim().to_owned(), last.to_owned());
    }
    (text.to_owned(), String::new())
}

/// Forward geocoding shaped like Nominatim's `/search`: free text or structured, in `json`, `jsonv2` (default) or
/// `geojson` – an array of places, or a GeoJSON `FeatureCollection`.
#[utoipa::path(get, path = "/nominatim/search", operation_id = "nominatim_search", params(SearchParams), tag = "nominatim",
    responses(
        (status = 200, body = Vec<NominatimPlace>,
            description = "An array of places (`json`, `jsonv2`); with `format=geojson` a FeatureCollection whose features carry these fields as properties."),
        (status = 400, description = "`{\"error\": {\"code\": 400, \"message\": \"…\"}}`")))]
pub async fn search(
    State(workspace): State<Shared>,
    Query(params): Query<SearchParams>,
) -> Result<Json<Value>, NominatimError> {
    let format = format(params.format.as_deref())?;
    let details = flag(params.addressdetails.as_deref(), false)?;
    let limit = match params.limit.as_deref().map(str::trim) {
        None | Some("") => LIMIT,
        Some(text) => {
            text.parse::<i64>().map_err(|_| bad("Parameter 'limit' must be a number."))?.clamp(1, LIMIT_MAX as i64)
                as usize
        }
    };
    let mut options = Options::limit(limit);
    if let Some(text) = params.viewbox.as_deref().filter(|t| !t.trim().is_empty()) {
        let bbox = viewbox(text)?;
        if flag(params.bounded.as_deref(), false)? {
            options.bbox = Some(bbox);
        } else {
            options.focus = Some(((bbox.south + bbox.north) / 2.0, (bbox.west + bbox.east) / 2.0));
        }
    }
    let field = |f: &Option<String>| f.as_deref().map(str::trim).filter(|v| !v.is_empty()).map(str::to_owned);
    // County, state and country make a search structured too, as in Nominatim; the municipality decides, so they are
    // not compared.
    let structured = [&params.amenity, &params.street, &params.city, &params.postalcode]
        .iter()
        .chain([&params.county, &params.state, &params.country].iter())
        .any(|f| field(f).is_some());
    let q = field(&params.q);
    let hits = match (q, structured) {
        // Nominatim's words, its missing space included (`search_endpoint`, 2026-12-13).
        (Some(_), true) => {
            return Err(bad("Structured query parameters(amenity, street, city, county, state, postalcode, country) \
                 cannot be used together with 'q' parameter."));
        }
        (Some(q), false) => workspace.find(Asked::Text(&q), options)?,
        (None, true) => {
            let place = field(&params.city).unwrap_or_default();
            let postcode = field(&params.postalcode).unwrap_or_default();
            match field(&params.amenity) {
                // A named place: its name and the place, as free text.
                Some(name) => {
                    let text = [name, place, postcode].into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>();
                    workspace.find(Asked::Text(&text.join(", ")), options)?
                }
                None => {
                    let (street, housenumber) = street_and_number(&field(&params.street).unwrap_or_default());
                    let fields = Structured { street, housenumber, postcode, place };
                    workspace.find(Asked::Structured(&fields), options)?
                }
            }
        }
        (None, false) => return Err(bad("Nothing to search for: give 'q' or the fields of a structured search.")),
    };
    let hits = match params.countrycodes.as_deref().filter(|c| !c.trim().is_empty()) {
        Some(codes) => {
            let codes: Vec<String> = codes.split(',').map(|c| c.trim().to_ascii_uppercase()).collect();
            hits.into_iter().filter(|h| h.country.as_ref().is_some_and(|c| codes.contains(c))).collect()
        }
        None => hits,
    };
    Ok(Json(answer(hits, format, details)))
}

/// Reverse geocoding shaped like Nominatim's `/reverse`: the one address nearest to the point, at most 10 km away, in
/// `json`, `jsonv2` (default) or `geojson`. Nothing there: `{"error": "Unable to geocode"}` with status 200, as
/// Nominatim answers.
#[utoipa::path(get, path = "/nominatim/reverse", operation_id = "nominatim_reverse", params(ReverseParams), tag = "nominatim",
    responses(
        (status = 200, body = NominatimPlace,
            description = "One place (`json`, `jsonv2`); with `format=geojson` a FeatureCollection of one feature; nothing near: `{\"error\": \"Unable to geocode\"}`."),
        (status = 400, description = "`{\"error\": {\"code\": 400, \"message\": \"…\"}}`")))]
pub async fn reverse(
    State(workspace): State<Shared>,
    Query(params): Query<ReverseParams>,
) -> Result<Json<Value>, NominatimError> {
    let format = format(params.format.as_deref())?;
    let details = flag(params.addressdetails.as_deref(), true)?;
    let lat = number(params.lat.as_deref(), "lat")?.ok_or_else(|| bad("Need coordinates or OSM object to lookup."))?;
    let lon = number(params.lon.as_deref(), "lon")?.ok_or_else(|| bad("Need coordinates or OSM object to lookup."))?;
    let hits = workspace.reverse(lat, lon, 1, Some(RADIUS_MAX))?;
    if hits.is_empty() {
        return Ok(Json(json!({ "error": "Unable to geocode" })));
    }
    Ok(Json(match format {
        Format::GeoJson => answer(hits, format, details),
        _ => json!(hits.into_iter().next().map(|h| place(h, format, details))),
    }))
}

/// What `/nominatim/status` takes: `format`, `text` (default) or `json`.
#[derive(Debug, Clone, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct StatusParams {
    /// `text` (default) or `json`.
    pub format: Option<String>,
}

/// Whether the server answers, shaped like Nominatim's `/status` (its `status_endpoint`, 2026-12-13): `OK` as text, or
/// with `format=json` `{"status": 0, "message": "OK", "data_updated": …, "software_version": …}` – the date of the
/// OpenStreetMap data where the index file has one, the version birdokulo's.
#[utoipa::path(get, path = "/nominatim/status", operation_id = "nominatim_status", params(StatusParams), tag = "nominatim",
    responses(
        (status = 200, description = "`OK` (text), or with `format=json` `{\"status\": 0, \"message\": \"OK\", \"data_updated\": \"…\", \"software_version\": \"…\"}`"),
        (status = 400, description = "`{\"error\": {\"code\": 400, \"message\": \"…\"}}`")))]
pub async fn status(State(workspace): State<Shared>, Query(params): Query<StatusParams>) -> Response {
    match params.format.as_deref().map(str::trim) {
        None | Some("") | Some("text") => "OK".into_response(),
        Some("json") => {
            let info = workspace.data();
            let mut body = json!({ "status": 0, "message": "OK", "software_version": info.version });
            if let Some(date) = info.dates.get("osm") {
                body["data_updated"] = json!(format!("{date}T00:00:00+00:00"));
            }
            Json(body).into_response()
        }
        Some(_) => bad("Parameter 'format' must be one of: text, json.").into_response(),
    }
}
