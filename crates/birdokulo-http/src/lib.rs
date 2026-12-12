// SPDX-License-Identifier: AGPL-3.0-or-later
//! The open API of birdokulo: HTTP and JSON under `/api/v1`, described in OpenAPI (`api/openapi.json`), and the web
//! app around it, embedded into the binary. Like every interface, it works through the workspace of `birdokulo-service`
//! only. It listens on the device itself; OPEN: authentication and TLS before it listens anywhere else.

use std::{net::SocketAddr, sync::Arc};

use axum::{
    Json, Router,
    extract::{Query, State},
    http::{StatusCode, header},
    response::{Html, IntoResponse, Response},
    routing::get,
};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, OpenApi, ToSchema};

use birdokulo_service::{AppError, Quality, Workspace};

/// The description of the API in OpenAPI.
#[derive(Debug, OpenApi)]
#[openapi(
    info(
        title = "birdokulo",
        description = "The open API of birdokulo: free, self-hosted geocoding – official address data and OpenStreetMap, in Rust."
    ),
    paths(search),
    components(schemas(Problem, HitView, QualityView))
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
}

impl From<birdokulo_core::Hit> for HitView {
    fn from(hit: birdokulo_core::Hit) -> Self {
        HitView {
            label: hit.label,
            street: hit.street,
            housenumbers: hit.housenumbers,
            missing: hit.missing,
            postcode: hit.postcode,
            place: hit.place,
            district: hit.district,
            lat: hit.lat,
            lon: hit.lon,
            quality: hit.quality.into(),
            score: hit.score,
            sources: hit.sources,
            attribution: hit.attribution,
        }
    }
}

/// What a search asks.
#[derive(Debug, Clone, Deserialize, IntoParams)]
pub struct SearchParams {
    /// The address as typed: `Bismarckstraße 27, 50672 Köln`, `Musterstraße 7-9 Berlin`.
    pub q: String,
    /// How many results at most, 1 to 50.
    #[serde(default = "default_limit")]
    pub limit: usize,
}

fn default_limit() -> usize {
    5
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
    let hits = workspace.search(&params.q, params.limit)?;
    Ok(Json(hits.into_iter().map(HitView::from).collect()))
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

/// The router: the API under `/api/v1`, and the web app around it.
pub fn router(workspace: Workspace) -> Router {
    let api = Router::new()
        .route("/openapi.json", get(openapi_json))
        .route("/search", get(search))
        .fallback(|| async { ApiError(StatusCode::NOT_FOUND, "no such route of the API".into()) });
    Router::new().nest("/api/v1", api).fallback(web_app).with_state(Arc::new(workspace))
}

/// Serves a workspace on the device itself, at `port`, until interrupted; `ready` is told the address.
pub async fn serve(workspace: Workspace, port: u16, ready: impl FnOnce(SocketAddr)) -> std::io::Result<()> {
    let listener = tokio::net::TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], port))).await?;
    ready(listener.local_addr()?);
    axum::serve(listener, router(workspace))
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await
}

#[cfg(test)]
mod tests;
