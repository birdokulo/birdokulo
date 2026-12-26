// SPDX-License-Identifier: AGPL-3.0-or-later
//! The open API of birdokulo: HTTP and JSON under `/api/v1`, described in OpenAPI (`api/openapi.json`), and the web
//! app around it, embedded into the binary. Like every interface, it works through the workspace of `birdokulo-service`
//! only. It listens on the device itself by default; anywhere else only behind a reverse proxy that brings TLS and,
//! where wanted, authentication (docs/operation.md) – it has neither itself.
//!
//! It logs nothing: no query, no coordinate, no header, no address of a client (spec § 9). If access logs ever come,
//! they hold route, status and duration only.

use std::{collections::BTreeMap, net::SocketAddr, sync::Arc};

use axum::{
    Json, Router,
    extract::{Query, State},
    http::{StatusCode, header},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, OpenApi, ToSchema};

use birdokulo_service::{AppError, LocateOptions, Options, Quality, Query as Asked, Structured, Workspace};

/// The description of the API in OpenAPI.
#[derive(Debug, OpenApi)]
#[openapi(
    info(
        title = "birdokulo",
        description = "The open API of birdokulo: free, self-hosted geocoding – official address data and OpenStreetMap, in Rust.",
        license(name = "MIT", identifier = "MIT")
    ),
    paths(
        search,
        structured,
        reverse,
        locate,
        batch,
        health,
        data,
        nominatim::search,
        nominatim::reverse,
        nominatim::status
    ),
    components(schemas(
        Problem,
        HitView,
        QualityView,
        HouseRangeView,
        LocatedView,
        AreasView,
        ProtectedView,
        RoadView,
        BatchAsked,
        BatchItem,
        BatchAnswers,
        BatchAnswer,
        GeoView,
        ObjectsView,
        Health,
        DataView,
        FileView,
        SourceView,
        StateView,
        StateKindView,
        nominatim::NominatimPlace
    ))
)]
pub struct ApiDoc;

/// The description of the API in OpenAPI, as pretty JSON – what `api/openapi.json` holds.
pub fn openapi() -> String {
    ApiDoc::openapi().to_pretty_json().expect("the description in JSON")
}

/// How good a result is (spec § 5.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum QualityView {
    /// The house number exists in a source.
    Exact,
    /// Every house number of a block or list exists; the coordinate is their mean.
    Block,
    /// Some house numbers of a block or list exist; `missing` names the others.
    PartialBlock,
    /// The number does not exist; the coordinate lies between neighbours on the same side.
    Interpolated,
    /// Only the street was found; the coordinate is the mean of its addresses.
    Street,
    /// Only the place or district was found – the query names nothing more; the coordinate is the mean of its
    /// addresses.
    Place,
    /// A named place – a shop, a sight, an office – found by its name: `name` and `category` say what it is, the
    /// address fields where it is; the coordinate is the object's.
    Name,
    /// An area – a county, a state, a postcode, a national park – found by its name, with its `bbox`; or, in a reverse
    /// search with no address near, what the point lies in. Needs a geo file. Since 0.4.
    Area,
    /// The query is a coordinate: this is that point, with where it lies; the addresses nearest to it follow. Since 0.4.
    Point,
    /// The crossing of two streets (`Hauptstraße / Nebenweg, Berlin`). Needs a geo file. Since 0.4.
    Crossing,
    /// A kilometre of a motorway (`A9 km 120`); `sources` starts with `interpolated` where no marker stands there.
    /// Needs a geo file. Since 0.4.
    Kilometre,
}

impl From<Quality> for QualityView {
    fn from(quality: Quality) -> Self {
        match quality {
            Quality::Exact => QualityView::Exact,
            Quality::Block => QualityView::Block,
            Quality::PartialBlock => QualityView::PartialBlock,
            Quality::Interpolated => QualityView::Interpolated,
            Quality::Street => QualityView::Street,
            Quality::Place => QualityView::Place,
            Quality::Name => QualityView::Name,
            Quality::Area => QualityView::Area,
            Quality::Point => QualityView::Point,
            Quality::Crossing => QualityView::Crossing,
            Quality::Kilometre => QualityView::Kilometre,
        }
    }
}

/// One result of a search (spec § 6).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct HitView {
    /// The address in one line.
    pub label: String,
    /// The street as the source writes it.
    pub street: String,
    /// The house numbers found.
    pub housenumbers: Vec<String>,
    /// House numbers asked for and not found.
    pub missing: Vec<String>,
    /// The block of house numbers asked for (`7-9`), machine-readable – no need to parse `label`; none for one
    /// number or a list (`housenumbers` and `missing` name those).
    pub range: Option<HouseRangeView>,
    /// The postcode, if the found addresses share one.
    pub postcode: Option<String>,
    /// The place.
    pub place: String,
    /// The district, if there is one.
    pub district: Option<String>,
    /// Latitude, WGS 84.
    pub lat: f64,
    /// Longitude, WGS 84.
    pub lon: f64,
    /// How good the result is – what a client should check.
    pub quality: QualityView,
    /// 0 to 1, for ranking.
    pub score: f64,
    /// Where the found addresses come from: `osm` or an official source; `interpolated` first where the coordinate is
    /// estimated from neighbouring houses.
    pub sources: Vec<String>,
    /// What the sources' licences ask a client to show with the result.
    pub attribution: Vec<String>,
    /// The municipality's official key – in Germany the *Amtlicher Gemeindeschlüssel*, 8 digits – where the found
    /// addresses share one; none where the data has none.
    pub municipality_key: Option<String>,
    /// The state as an ISO 3166-2 code (`DE-BE`), from the municipality key. For a place (quality `place`) whose
    /// addresses lie in several municipalities – OpenStreetMap gives addresses around Kassel the postal place
    /// Kassel – from the key with the most addresses, `municipality_key` then none. None only where no address has a
    /// key: in Germany, a place with OpenStreetMap addresses alone and outside the municipal boundaries the data has.
    pub state: Option<String>,
    /// The country as an ISO 3166-1 code (`DE`), from the municipality key, as `state`.
    pub country: Option<String>,
    /// The name of a named place (quality `name`), as OpenStreetMap writes it.
    pub name: Option<String>,
    /// What a named place is, as OpenStreetMap's `key=value`: `tourism=attraction`, `shop=bakery`, `amenity=school`.
    pub category: Option<String>,
    /// How far the address lies from the point of a reverse search, in metres; none for a search.
    pub distance: Option<f64>,
    /// Where the query named the street by a former name (OpenStreetMap's `old_name`): that name, as written –
    /// `street` and `label` give today's. None otherwise. Since 0.3.1; needs an index built by 0.3.1 or later.
    pub former_name: Option<String>,
    /// The county (*Landkreis*), or the city that is one (*kreisfreie Stadt*). Needs a geo file (`--geo`); none
    /// without. Since 0.4.
    pub county: Option<String>,
    /// The county's official key, in Germany 5 digits. Since 0.4.
    pub county_key: Option<String>,
    /// True where the source has no postcode and `postcode` is that of the postcode area the coordinate lies in.
    /// Since 0.4.
    pub postcode_from_area: bool,
    /// The box of an area (quality `area` found by name): west, south, east, north in degrees. Since 0.4.
    pub bbox: Option<Vec<f64>>,
    /// The properties of an object the operator loaded (`--objects`; `sources` then holds `own`), as in the file. Since 0.4.
    #[schema(value_type = Option<Object>)]
    pub properties: Option<serde_json::Value>,
}

impl From<birdokulo_core::Hit> for HitView {
    fn from(hit: birdokulo_core::Hit) -> Self {
        HitView {
            label: hit.label,
            street: hit.street,
            housenumbers: hit.housenumbers,
            missing: hit.missing,
            range: hit.range.map(|r| HouseRangeView { from: r.from, to: r.to, step: r.step }),
            postcode: hit.postcode,
            place: hit.place,
            district: hit.district,
            lat: hit.lat,
            lon: hit.lon,
            quality: hit.quality.into(),
            score: hit.score,
            sources: hit.sources,
            attribution: hit.attribution,
            municipality_key: hit.municipality_key,
            state: hit.state,
            country: hit.country,
            name: hit.name,
            category: hit.category,
            distance: hit.distance,
            former_name: hit.former_name,
            county: hit.county,
            county_key: hit.county_key,
            postcode_from_area: hit.postcode_from_area,
            bbox: hit.bbox.map(Vec::from),
            properties: hit.properties.and_then(|p| serde_json::from_str(&p).ok()),
        }
    }
}

/// A block of house numbers asked for (spec § 4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct HouseRangeView {
    /// The first house number, as birdokulo writes it: `7`, `12a`.
    pub from: String,
    /// The last house number.
    pub to: String,
    /// 2 where both ends are numbers on the same side of the street – the block needs every second number (`7-9`: 7
    /// and 9); 1 otherwise – every number (`7-10`: its two ends must exist) or every letter (`12a-c`).
    pub step: u32,
}

/// What a search asks.
#[derive(Debug, Clone, Deserialize, IntoParams)]
pub struct SearchParams {
    /// The address as typed: `Bismarckstraße 27, 50672 Köln`, `Musterstraße 7-9 Berlin`.
    pub q: String,
    /// How many results at most, 1 to 50.
    #[serde(default = "default_limit")]
    pub limit: usize,
    /// Search as you type: the last word may be unfinished – the start of a street or place name, or after a house
    /// number the start of a postcode. For a search box that asks with every key.
    #[serde(default)]
    pub complete: bool,
    /// With `lon`: a point – among equally good answers the closer comes first (namesake streets).
    pub lat: Option<f64>,
    /// With `lat`: a point – among equally good answers the closer comes first.
    pub lon: Option<f64>,
    /// Only answers inside the box `west,south,east,north`, in degrees (WGS 84).
    pub bbox: Option<String>,
}

/// Where answers should lie.
struct Near<'a> {
    lat: Option<f64>,
    lon: Option<f64>,
    bbox: Option<&'a str>,
}

/// What a structured search asks: fields instead of free text. A street or a place is needed.
#[derive(Debug, Clone, Deserialize, IntoParams)]
pub struct StructuredParams {
    /// The street.
    #[serde(default)]
    pub street: String,
    /// The house number, a block (`7-9`) or a list (`72/74`).
    #[serde(default)]
    pub housenumber: String,
    /// Five digits.
    #[serde(default)]
    pub postcode: String,
    /// The place or district.
    #[serde(default)]
    pub place: String,
    /// How many results at most, 1 to 50.
    #[serde(default = "default_limit")]
    pub limit: usize,
    /// With `lon`: a point – among equally good answers the closer comes first (namesake streets).
    pub lat: Option<f64>,
    /// With `lat`: a point – among equally good answers the closer comes first.
    pub lon: Option<f64>,
    /// Only answers inside the box `west,south,east,north`, in degrees (WGS 84).
    pub bbox: Option<String>,
}

/// What a reverse search asks: a point.
#[derive(Debug, Clone, Deserialize, IntoParams)]
pub struct ReverseParams {
    /// Latitude, WGS 84.
    pub lat: f64,
    /// Longitude, WGS 84.
    pub lon: f64,
    /// How many addresses at most, 1 to 50.
    #[serde(default = "default_limit")]
    pub limit: usize,
    /// Only addresses at most this many metres away, 1 to 10,000 (default 1,000).
    pub radius: Option<f64>,
}

fn default_limit() -> usize {
    5
}

impl Near<'_> {
    fn options(&self, limit: usize, complete: bool) -> Result<Options, ApiError> {
        let focus = match (self.lat, self.lon) {
            (Some(lat), Some(lon)) => Some((lat, lon)),
            (None, None) => None,
            _ => return Err(ApiError(StatusCode::UNPROCESSABLE_ENTITY, "lat and lon come together".into())),
        };
        let bbox = self.bbox.map(birdokulo_service::bbox).transpose()?;
        Ok(Options { limit, focus, bbox, complete })
    }
}

/// An error: what was refused or went wrong.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct Problem {
    /// What happened, in English.
    pub error: String,
}

/// An answer that went wrong: a status and what to say.
#[derive(Debug)]
pub struct ApiError(StatusCode, String);

impl From<AppError> for ApiError {
    fn from(error: AppError) -> Self {
        let status = match &error {
            AppError::Store(_) => StatusCode::INTERNAL_SERVER_ERROR,
            _ => StatusCode::UNPROCESSABLE_ENTITY,
        };
        ApiError(status, error.to_string())
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(Problem { error: self.1 })).into_response()
    }
}

/// The state of the server: one workspace, read only.
type Shared = Arc<Workspace>;

/// Forward geocoding of free text: the best results first.
#[utoipa::path(get, path = "/api/v1/search", params(SearchParams),
    responses((status = 200, body = Vec<HitView>), (status = 422, body = Problem)))]
async fn search(
    State(workspace): State<Shared>,
    Query(params): Query<SearchParams>,
) -> Result<Json<Vec<HitView>>, ApiError> {
    let near = Near { lat: params.lat, lon: params.lon, bbox: params.bbox.as_deref() };
    let options = near.options(params.limit, params.complete)?;
    let hits = workspace.find(Asked::Text(&params.q), options)?;
    Ok(Json(hits.into_iter().map(HitView::from).collect()))
}

/// Forward geocoding of an address in fields: no splitting into readings, each field is what it says.
#[utoipa::path(get, path = "/api/v1/search/structured", params(StructuredParams),
    responses((status = 200, body = Vec<HitView>), (status = 422, body = Problem)))]
async fn structured(
    State(workspace): State<Shared>,
    Query(params): Query<StructuredParams>,
) -> Result<Json<Vec<HitView>>, ApiError> {
    let near = Near { lat: params.lat, lon: params.lon, bbox: params.bbox.as_deref() };
    let options = near.options(params.limit, false)?;
    let fields = Structured {
        street: params.street,
        housenumber: params.housenumber,
        postcode: params.postcode,
        place: params.place,
    };
    let hits = workspace.find(Asked::Structured(&fields), options)?;
    Ok(Json(hits.into_iter().map(HitView::from).collect()))
}

/// Reverse geocoding: the addresses nearest to a point, the nearest first, each with its distance in metres.
/// With a geo file and no address within the radius: one answer of quality `area` – what the point lies in.
#[utoipa::path(get, path = "/api/v1/reverse", params(ReverseParams),
    responses((status = 200, body = Vec<HitView>), (status = 422, body = Problem)))]
async fn reverse(
    State(workspace): State<Shared>,
    Query(params): Query<ReverseParams>,
) -> Result<Json<Vec<HitView>>, ApiError> {
    let hits = workspace.reverse(params.lat, params.lon, params.limit, params.radius)?;
    Ok(Json(hits.into_iter().map(HitView::from).collect()))
}

/// What to say about a point.
#[derive(Debug, Clone, Deserialize, IntoParams)]
pub struct LocateParams {
    /// Latitude, WGS 84.
    pub lat: f64,
    /// Longitude, WGS 84.
    pub lon: f64,
    /// What to answer, separated by commas: `areas`, `address`, `road`, `objects` (default: all). `areas` alone is the
    /// quick question: postcode, municipality, county, state, country.
    #[serde(default)]
    pub include: String,
    /// How many objects at most, 0 to 50 (default 5).
    pub limit: Option<usize>,
    /// Only objects at most this many metres away, 1 to 10,000 (default 1,000). The nearest address may lie up to
    /// 10,000 metres away, the nearest street 2,000.
    pub radius: Option<f64>,
    /// Only objects of these categories, separated by commas: OpenStreetMap's key (`tourism`) or key and value
    /// (`natural=peak`).
    #[serde(default)]
    pub category: String,
}

impl LocateParams {
    fn options(&self) -> Result<LocateOptions, AppError> {
        let mut options = LocateOptions::include(&self.include)?;
        if options.objects > 0 {
            options.objects = self.limit.unwrap_or(options.objects);
        }
        options.radius = self.radius.unwrap_or(options.radius);
        let categories = self.category.split(',').map(str::trim).filter(|c| !c.is_empty());
        options.categories = categories.map(str::to_owned).collect();
        Ok(options)
    }
}

/// The areas a point lies in. A field is null where the point lies in no such area: the coastal sea belongs to a state
/// but to no municipality, not every state has regions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct AreasView {
    /// The postcode.
    pub postcode: Option<String>,
    /// The locality (*Ortsteil*), where OpenStreetMap has its boundary.
    pub district: Option<String>,
    /// The borough (*Stadtbezirk*), where there is one beside the locality.
    pub borough: Option<String>,
    /// The municipality.
    pub municipality: Option<String>,
    /// Its official key, 8 digits in Germany.
    pub municipality_key: Option<String>,
    /// The county (*Landkreis*), or the city that is one.
    pub county: Option<String>,
    /// Its official key, 5 digits in Germany.
    pub county_key: Option<String>,
    /// The administrative region (*Regierungsbezirk*).
    pub region: Option<String>,
    /// The state as an ISO 3166-2 code (`DE-BY`).
    pub state: Option<String>,
    /// The state's name.
    pub state_name: Option<String>,
    /// The country as an ISO 3166-1 code (`DE`).
    pub country: Option<String>,
    /// The country's name.
    pub country_name: Option<String>,
    /// National parks, nature reserves and other protected areas, the smallest first.
    pub protected: Vec<ProtectedView>,
}

/// A protected area.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ProtectedView {
    /// Its name.
    pub name: String,
    /// `national_park` or `protected_area`.
    pub kind: String,
    /// What the law calls it (`Naturschutzgebiet`), where OpenStreetMap says so.
    pub title: Option<String>,
}

/// The street or road nearest to a point.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct RoadView {
    /// Its name; none where it has a number only.
    pub name: Option<String>,
    /// Its number: `A 9`, `B 96`.
    pub number: Option<String>,
    /// OpenStreetMap's `highway`: `motorway`, `residential`, `track` …
    pub class: String,
    /// Metres from the point to its line.
    pub distance: f64,
    /// The nearest point on it: latitude.
    pub lat: f64,
    /// The nearest point on it: longitude.
    pub lon: f64,
    /// The kilometre of a motorway, estimated between its markers.
    pub kilometre: Option<f64>,
}

/// What lies at and around a point.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct LocatedView {
    /// The point asked for: latitude.
    pub lat: f64,
    /// The point asked for: longitude.
    pub lon: f64,
    /// Where it lies, in one line: `83471 Schönau am Königssee, Landkreis Berchtesgadener Land, Bayern`. Empty without
    /// a geo file.
    pub label: String,
    /// The areas it lies in; null without a geo file, or where not asked for.
    pub areas: Option<AreasView>,
    /// Whether it lies in a building; null where the geo file holds no buildings, or the address was not asked for.
    pub in_building: Option<bool>,
    /// The nearest address, with its `distance` – the building's own where the point lies in one that has one.
    pub address: Option<HitView>,
    /// Whether `address` is that of the building the point lies in.
    pub address_of_building: bool,
    /// The nearest street or road; null without a geo file.
    pub road: Option<RoadView>,
    /// The nearest named places and the operator's own objects, the nearest first, each with its `distance`.
    pub objects: Vec<HitView>,
    /// What the sources' licences ask a client to show with the result.
    pub attribution: Vec<String>,
}

impl From<birdokulo_service::Located> for LocatedView {
    fn from(l: birdokulo_service::Located) -> Self {
        let some = |t: String| (!t.is_empty()).then_some(t);
        LocatedView {
            lat: l.lat,
            lon: l.lon,
            label: l.label,
            areas: l.areas.map(|a| AreasView {
                postcode: a.postcode,
                district: a.district,
                borough: a.borough,
                municipality: a.municipality,
                municipality_key: a.municipality_key,
                county: a.county,
                county_key: a.county_key,
                region: a.region,
                state: a.state,
                state_name: a.state_name,
                country: a.country,
                country_name: a.country_name,
                protected: a
                    .protected
                    .into_iter()
                    .map(|p| ProtectedView { name: p.name, kind: p.kind.to_owned(), title: p.title })
                    .collect(),
            }),
            in_building: l.in_building,
            address: l.address.map(HitView::from),
            address_of_building: l.address_of_building,
            road: l.road.map(|r| RoadView {
                name: some(r.name),
                number: some(r.number),
                class: r.class.to_owned(),
                distance: r.distance,
                lat: r.at.0,
                lon: r.at.1,
                kilometre: r.kilometre,
            }),
            objects: l.objects.into_iter().map(HitView::from).collect(),
            attribution: l.attribution,
        }
    }
}

/// What lies at and around any point, whether a building stands there or not: postcode, municipality, county, state
/// and country, protected areas, the nearest address, street and objects. Areas and streets need a geo file (`--geo`).
/// Since 0.4.
#[utoipa::path(get, path = "/api/v1/locate", params(LocateParams),
    responses((status = 200, body = LocatedView), (status = 422, body = Problem)))]
async fn locate(
    State(workspace): State<Shared>,
    Query(params): Query<LocateParams>,
) -> Result<Json<LocatedView>, ApiError> {
    Ok(Json(workspace.locate(params.lat, params.lon, &params.options()?)?.into()))
}

/// The most items one batch takes.
pub const BATCH_MAX: usize = 10_000;
/// The most bytes one batch takes.
const BATCH_BYTES: usize = 4 << 20;
/// One batch at a time, so that it leaves processors to single queries.
static BATCH: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);

/// One question of a batch: a text to search (`q`), or a point (`lat`, `lon`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema)]
pub struct BatchItem {
    /// An address or a place as typed, as for `/api/v1/search`.
    #[serde(default)]
    pub q: Option<String>,
    /// With `lon`: a point, as for `/api/v1/locate`.
    #[serde(default)]
    pub lat: Option<f64>,
    /// With `lat`.
    #[serde(default)]
    pub lon: Option<f64>,
}

/// Many questions at once.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct BatchAsked {
    /// The questions, at most 10,000.
    pub items: Vec<BatchItem>,
    /// Results per text, 1 to 50 (default 1).
    #[serde(default)]
    pub limit: Option<usize>,
    /// What to say of each point, as `include` of `/api/v1/locate` (default `areas,address`).
    #[serde(default)]
    pub include: Option<String>,
}

/// The answer to one question of a batch; one of the three is set.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct BatchAnswer {
    /// The results for a text, the best first; empty where nothing was found.
    pub hits: Option<Vec<HitView>>,
    /// What lies at a point.
    pub located: Option<LocatedView>,
    /// Why this question has no answer; the others have theirs all the same.
    pub error: Option<String>,
}

/// The answers of a batch, in the order asked.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct BatchAnswers {
    /// One per question.
    pub results: Vec<BatchAnswer>,
}

/// Answers many questions, on several threads.
pub fn answer_batch(workspace: &Workspace, asked: &BatchAsked) -> Result<BatchAnswers, AppError> {
    let options = LocateOptions::include(asked.include.as_deref().unwrap_or("areas,address"))?;
    let limit = asked.limit.unwrap_or(1);
    // Half the processors, at most four: single queries keep the rest.
    let threads = std::thread::available_parallelism().map_or(1, |n| (n.get() / 2).clamp(1, 4));
    let results = birdokulo_service::each(&asked.items, threads, |item| {
        let mut answer = BatchAnswer { hits: None, located: None, error: None };
        match (&item.q, item.lat, item.lon) {
            (Some(q), None, None) => match workspace.find(Asked::Text(q), Options::limit(limit)) {
                Ok(hits) => answer.hits = Some(hits.into_iter().map(HitView::from).collect()),
                Err(e) => answer.error = Some(e.to_string()),
            },
            (None, Some(lat), Some(lon)) => match workspace.locate(lat, lon, &options) {
                Ok(located) => answer.located = Some(located.into()),
                Err(e) => answer.error = Some(e.to_string()),
            },
            _ => answer.error = Some("an item has either q, or lat and lon".into()),
        }
        answer
    });
    Ok(BatchAnswers { results })
}

/// Many questions in one call: texts to search and points to locate, mixed as wanted, at most 10,000 and 4 MB. A
/// question that cannot be answered says why; the others are answered. One batch is worked on at a time. Since 0.4.
#[utoipa::path(post, path = "/api/v1/batch", request_body = BatchAsked,
    responses((status = 200, body = BatchAnswers), (status = 422, body = Problem)))]
async fn batch(
    State(workspace): State<Shared>,
    asked: Result<Json<BatchAsked>, axum::extract::rejection::JsonRejection>,
) -> Result<Json<BatchAnswers>, ApiError> {
    let Json(asked) = asked.map_err(|e| ApiError(e.status(), e.body_text()))?;
    if asked.items.len() > BATCH_MAX {
        let said = format!("a batch takes at most {BATCH_MAX} items");
        return Err(ApiError(StatusCode::UNPROCESSABLE_ENTITY, said));
    }
    let failed = |e: &dyn std::fmt::Display| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
    let _one = BATCH.acquire().await.map_err(|e| failed(&e))?;
    let answers = tokio::task::spawn_blocking(move || answer_batch(&workspace, &asked)).await;
    Ok(Json(answers.map_err(|e| failed(&e))??))
}

/// Whether the server answers.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct Health {
    /// Always `ok`: the server listens only once its data is loaded.
    pub status: String,
}

/// Whether the server is ready: it listens only once its data is loaded, so any answer means ready – for a reverse
/// proxy or a service manager to wait for after a restart (docs/operation.md).
#[utoipa::path(get, path = "/api/v1/health", responses((status = 200, body = Health)))]
async fn health() -> Json<Health> {
    Json(Health { status: "ok".into() })
}

/// A file served.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct FileView {
    /// Its name, without the directories.
    pub name: String,
    /// The layout of an index file (3 since 0.2.1); none for a file in the intermediate format.
    pub layout: Option<u8>,
    /// Its streets; for the intermediate format, those of all such files together.
    pub streets: usize,
    /// Its addresses; for the intermediate format, those of all such files together.
    pub addresses: usize,
    /// Its named places; for the intermediate format, those of all such files together.
    pub names: usize,
}

/// A source of the data.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SourceView {
    /// Its code: `osm`, or the official source (`be`, `bb`, …).
    pub id: String,
    /// The date of its data (`YYYY-MM-DD`), as the index file says; none where the build was not told.
    pub date: Option<String>,
    /// What its licence asks a client to show; none where none is on record.
    pub attribution: Option<String>,
    /// Its addresses; an address from two sources counts for each.
    pub addresses: usize,
}

/// Where the addresses of a state come from (docs/data.md, "What is delivered, per state").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum StateKindView {
    /// The state's official house coordinates are loaded, OpenStreetMap beside them: an address the state knows has
    /// its official coordinate.
    Official,
    /// OpenStreetMap only: no official data of this state is loaded – `quality` then says what OpenStreetMap has.
    Osm,
}

/// What the data covers in one state.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct StateView {
    /// The state as an ISO 3166-2 code; none for addresses without a municipality key.
    pub state: Option<String>,
    /// Whether the state's official data is loaded, or OpenStreetMap only.
    pub kind: StateKindView,
    /// Its addresses.
    pub addresses: usize,
    /// Of them, those with an official coordinate.
    pub official: usize,
    /// Its addresses per source; an address from two sources counts for each.
    pub sources: BTreeMap<String, usize>,
}

/// What the server serves.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct DataView {
    /// The version of birdokulo.
    pub version: String,
    /// The files loaded: index files in the order given, then files in the intermediate format.
    pub files: Vec<FileView>,
    /// Streets in all; a street in two files counts twice.
    pub streets: usize,
    /// Addresses in all; an address in two files counts twice.
    pub addresses: usize,
    /// Named places in all – shops, sights, offices … from OpenStreetMap.
    pub names: usize,
    /// The sources, with date, attribution and addresses.
    pub sources: Vec<SourceView>,
    /// What the data covers, per state.
    pub coverage: Vec<StateView>,
    /// The geo file; null without one – then points have no areas. Since 0.4.
    pub geo: Option<GeoView>,
    /// The files of the operator's own objects. Since 0.4.
    pub objects: Vec<ObjectsView>,
}

/// A geo file served.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct GeoView {
    /// Its name, without the directories.
    pub name: String,
    /// The date of its data (`YYYY-MM-DD`), where the build was told.
    pub date: Option<String>,
    /// Areas: countries to localities, postcodes, protected areas.
    pub areas: usize,
    /// Names of streets and numbers of roads.
    pub streets: usize,
    /// Crossings of two streets.
    pub crossings: usize,
    /// Kilometre markers of motorways.
    pub markers: usize,
    /// Whether it holds the outlines of buildings.
    pub buildings: bool,
}

/// A file of the operator's own objects.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ObjectsView {
    /// Its name, without the directories.
    pub name: String,
    /// Its objects.
    pub objects: usize,
}

/// What the server serves: version, files, each source with the date of its data and its attribution, and the
/// addresses per state and source. The first call after a start reads every address (about a second for Germany).
#[utoipa::path(get, path = "/api/v1/data", responses((status = 200, body = DataView)))]
async fn data(State(workspace): State<Shared>) -> Json<DataView> {
    let (info, coverage) = workspace.data_and_coverage();
    let coverage = &coverage;
    let mut per_source: BTreeMap<String, usize> = BTreeMap::new();
    for state in &coverage.states {
        for (source, n) in &state.sources {
            *per_source.entry(source.clone()).or_default() += n;
        }
    }
    for source in info.dates.keys() {
        per_source.entry(source.clone()).or_default();
    }
    Json(DataView {
        version: info.version.to_owned(),
        files: info
            .files
            .into_iter()
            .map(|f| FileView {
                name: f.name,
                layout: f.layout,
                streets: f.size.0,
                addresses: f.size.1,
                names: f.names,
            })
            .collect(),
        streets: info.size.0,
        addresses: info.size.1,
        names: info.names,
        sources: per_source
            .into_iter()
            .map(|(id, addresses)| SourceView {
                date: info.dates.get(&id).cloned(),
                attribution: birdokulo_core::attribution::attribution(&id).map(str::to_owned),
                id,
                addresses,
            })
            .collect(),
        coverage: coverage
            .states
            .iter()
            .map(|s| StateView {
                state: s.state.clone(),
                kind: if s.official > 0 { StateKindView::Official } else { StateKindView::Osm },
                addresses: s.addresses,
                official: s.official,
                sources: s.sources.clone(),
            })
            .collect(),
        geo: info.geo.map(|(name, date, size)| GeoView {
            name,
            date,
            areas: size.areas,
            streets: size.streets,
            crossings: size.crossings,
            markers: size.markers,
            buildings: size.buildings,
        }),
        objects: info.objects.into_iter().map(|(name, objects)| ObjectsView { name, objects }).collect(),
    })
}

async fn openapi_json() -> Json<utoipa::openapi::OpenApi> {
    Json(ApiDoc::openapi())
}

/// The web app, built by `pnpm build` in the repository's `web/` into this crate's `web/` (packed with the crate for
/// crates.io) and embedded into the binary; a build without it serves the API alone.
#[derive(rust_embed::Embed)]
#[folder = "web/"]
#[allow_missing = true]
struct WebApp;

/// What the web app may load: itself only – no script, style, font or connection elsewhere, no frames.
const POLICY: &str = "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:; \
font-src 'self'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'";

/// The page shown where the web app is not built into the binary.
const NO_WEB_APP: &str = "<!doctype html><html lang=\"en\"><meta charset=\"utf-8\"><title>birdokulo</title>\
<body style=\"font-family:system-ui;max-width:40rem;margin:4rem auto;padding:0 1rem\"><h1>birdokulo</h1>\
<p>The API runs at <code>/api/v1</code>, described at <code>/api/v1/openapi.json</code>. This build has no web app \
– run <code>pnpm build</code> in <code>web/</code> and build again.</p>";

/// A file of the web app; any other path is the app itself, which routes by the address.
async fn web_app(uri: axum::http::Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    let (file, path) = match WebApp::get(path) {
        Some(file) if !path.is_empty() => (file, path),
        _ => match WebApp::get("index.html") {
            Some(file) => (file, "index.html"),
            None => return Html(NO_WEB_APP).into_response(),
        },
    };
    // Built files carry their hash in their name and never change; the page itself is asked for every time.
    let cache = if path.starts_with("assets/") { "public, max-age=31536000, immutable" } else { "no-cache" };
    (
        [
            (header::CONTENT_TYPE, file.metadata.mimetype().to_owned()),
            (header::CACHE_CONTROL, cache.to_owned()),
            (header::CONTENT_SECURITY_POLICY, POLICY.to_owned()),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_owned()),
            (header::REFERRER_POLICY, "no-referrer".to_owned()),
        ],
        file.data,
    )
        .into_response()
}

/// The answer where the web app is switched off: not found, so that nothing but the API is served.
async fn no_web() -> ApiError {
    ApiError(StatusCode::NOT_FOUND, "this server serves the API alone, under /api/v1".into())
}

/// The router: the API under `/api/v1`, endpoints shaped like Photon's at `/api` and `/reverse` and like Nominatim's
/// under `/nominatim`, and – with `web` –
/// the web app around them.
pub fn router(workspace: Workspace, web: bool) -> Router {
    shared_router(Arc::new(workspace), web)
}

fn shared_router(workspace: Shared, web: bool) -> Router {
    let api = Router::new()
        .route("/openapi.json", get(openapi_json))
        .route("/search", get(search))
        .route("/search/structured", get(structured))
        .route("/reverse", get(reverse))
        .route("/locate", get(locate))
        .route("/batch", post(batch).layer(axum::extract::DefaultBodyLimit::max(BATCH_BYTES)))
        .route("/health", get(health))
        .route("/data", get(data))
        .fallback(|| async { ApiError(StatusCode::NOT_FOUND, "no such route of the API".into()) });
    // Shaped like Photon's (docs/api.md): `/api` is this path alone – `/api/v1/…` is the API above.
    let router = Router::new()
        .nest("/api/v1", api)
        .route("/api", get(photon::search))
        .route("/api/", get(photon::search))
        .route("/reverse", get(photon::reverse))
        .route("/reverse/", get(photon::reverse))
        // Shaped like Nominatim's (docs/api.md): under a prefix, since `/reverse` is Photon's.
        .route("/nominatim/search", get(nominatim::search))
        .route("/nominatim/reverse", get(nominatim::reverse))
        .route("/nominatim/status", get(nominatim::status))
        .route("/status", get(photon::status));
    let router = if web { router.fallback(web_app) } else { router.fallback(no_web) };
    router.with_state(workspace)
}

/// Serves a workspace at `address` until interrupted or terminated (SIGTERM, as a service manager stops it); `ready`
/// is told the address. Without `web`, the API alone. On Unix, SIGHUP loads the data files again while the old data
/// serves, and swaps them once loaded; if loading fails, the old data stays (docs/operation.md).
pub async fn serve(
    workspace: Workspace,
    address: SocketAddr,
    web: bool,
    ready: impl FnOnce(SocketAddr),
) -> std::io::Result<()> {
    let workspace = Arc::new(workspace);
    let listener = tokio::net::TcpListener::bind(address).await?;
    ready(listener.local_addr()?);
    #[cfg(unix)]
    tokio::spawn(reload_on_hangup(workspace.clone()));
    axum::serve(listener, shared_router(workspace, web)).with_graceful_shutdown(stopped()).await
}

/// Loads the data again on every SIGHUP, one load at a time, and says on stderr what came of it – the files, never a
/// query.
#[cfg(unix)]
async fn reload_on_hangup(workspace: Shared) {
    let Ok(mut hangup) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::hangup()) else { return };
    while hangup.recv().await.is_some() {
        let started = std::time::Instant::now();
        let workspace = workspace.clone();
        match tokio::task::spawn_blocking(move || workspace.reload()).await {
            Ok(Ok(info)) => eprintln!(
                "birdokulo: reloaded – {} addresses in {} streets, {} named places, in {:.1?}",
                info.size.1,
                info.size.0,
                info.names,
                started.elapsed()
            ),
            Ok(Err(e)) => eprintln!("birdokulo: reload failed, the old data stays: {e}"),
            Err(e) => eprintln!("birdokulo: reload failed, the old data stays: {e}"),
        }
    }
}

/// Until Ctrl-C, or on Unix SIGTERM.
async fn stopped() {
    #[cfg(unix)]
    {
        let mut term = match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(term) => term,
            Err(_) => return std::future::pending().await,
        };
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = term.recv() => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

mod nominatim;
mod photon;
#[cfg(test)]
mod tests;
