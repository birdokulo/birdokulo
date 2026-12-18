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
    routing::get,
};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, OpenApi, ToSchema};

use birdokulo_service::{AppError, Options, Quality, Query as Asked, Structured, Workspace};

/// The description of the API in OpenAPI.
#[derive(Debug, OpenApi)]
#[openapi(
    info(
        title = "birdokulo",
        description = "The open API of birdokulo: free, self-hosted geocoding – official address data and OpenStreetMap, in Rust."
    ),
    paths(search, structured, reverse, health, data, nominatim::search, nominatim::reverse, nominatim::status),
    components(schemas(
        Problem,
        HitView,
        QualityView,
        HouseRangeView,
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
#[utoipa::path(get, path = "/api/v1/reverse", params(ReverseParams),
    responses((status = 200, body = Vec<HitView>), (status = 422, body = Problem)))]
async fn reverse(
    State(workspace): State<Shared>,
    Query(params): Query<ReverseParams>,
) -> Result<Json<Vec<HitView>>, ApiError> {
    let hits = workspace.reverse(params.lat, params.lon, params.limit, params.radius)?;
    Ok(Json(hits.into_iter().map(HitView::from).collect()))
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
