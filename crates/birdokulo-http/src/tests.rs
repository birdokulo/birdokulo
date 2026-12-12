// SPDX-License-Identifier: AGPL-3.0-or-later
use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use http_body_util::BodyExt;
use tower::ServiceExt;

use super::*;

async fn get(router: &Router, uri: &str) -> (StatusCode, String) {
    let request = Request::builder().uri(uri).body(Body::empty()).unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8(bytes.to_vec()).unwrap())
}

fn workspace() -> Workspace {
    Workspace::load(&[concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/musterstadt.csv")]).unwrap()
}

#[tokio::test]
async fn search_through_the_api() {
    let router = router(workspace(), true);
    let (status, body) = get(&router, "/api/v1/search?q=Musterstra%C3%9Fe%207-9%20Musterstadt&limit=1").await;
    assert_eq!(status, StatusCode::OK);
    let hits: Vec<HitView> = serde_json::from_str(&body).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(
        (hits[0].quality, hits[0].housenumbers.clone()),
        (QualityView::Block, vec!["7".into(), "8".into(), "9".into()])
    );
    assert!(body.contains(r#""quality":"block""#));
    assert!(body.contains(r#""range":{"from":"7","to":"9","step":2}"#), "{body}");
    assert_eq!(get(&router, "/api/v1/search?q=%20").await.0, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(get(&router, "/api/v1/search?q=x&limit=0").await.0, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(get(&router, "/api/v1/search").await.0, StatusCode::BAD_REQUEST);
    assert_eq!(get(&router, "/api/v1/nothing").await.0, StatusCode::NOT_FOUND);
}

#[test]
fn the_description_names_every_route() {
    let description = openapi();
    for part in [
        "/api/v1/search",
        "/api/v1/search/structured",
        "/api/v1/reverse",
        "/api/v1/health",
        "/api/v1/data",
        "HitView",
        "partial_block",
        "distance",
    ] {
        assert!(description.contains(part), "{part}");
    }
}

#[tokio::test]
async fn options_fields_health_and_data() {
    let router = router(workspace(), true);
    let hits = |body: &str| serde_json::from_str::<Vec<HitView>>(body).unwrap();
    let (status, body) = get(&router, "/api/v1/search?q=Karl-Ma&complete=true").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(hits(&body)[0].street, "Karl-Marx-Allee");
    let (status, body) =
        get(&router, "/api/v1/search/structured?street=Musterstra%C3%9Fe&housenumber=7-9&place=Musterstadt").await;
    assert_eq!((status, hits(&body)[0].quality), (StatusCode::OK, QualityView::Block));
    assert!(body.contains(r#""municipality_key":null"#), "the new fields are always there");
    assert_eq!(get(&router, "/api/v1/search/structured?housenumber=7").await.0, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(get(&router, "/api/v1/search?q=x&lat=52").await.0, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(get(&router, "/api/v1/search?q=x&bbox=1,2").await.0, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, body) =
        get(&router, "/api/v1/search?q=Bismarckstra%C3%9Fe%201&lat=52.1&lon=13.1&bbox=13,52,14,53").await;
    assert_eq!(status, StatusCode::OK);
    assert!(hits(&body).iter().all(|h| (13.0..=14.0).contains(&h.lon)));
    assert_eq!(get(&router, "/api/v1/health").await, (StatusCode::OK, r#"{"status":"ok"}"#.to_owned()));
    let (status, body) = get(&router, "/api/v1/data").await;
    assert_eq!(status, StatusCode::OK);
    let data: DataView = serde_json::from_str(&body).unwrap();
    assert_eq!(data.version, env!("CARGO_PKG_VERSION"));
    assert_eq!(data.files[0].name, "musterstadt.csv");
    assert!(data.sources.iter().any(|s| s.id == "osm" && s.attribution.is_some() && s.addresses > 0));
    assert_eq!(data.coverage.iter().map(|s| s.addresses).sum::<usize>(), data.addresses);
    assert!(data.coverage.iter().all(|s| (s.kind == StateKindView::Official) == (s.official > 0)));
    assert!(body.contains(r#""kind":"#), "{body}");
}

#[tokio::test]
async fn reverse_through_the_api() {
    let router = router(workspace(), true);
    let (status, body) = get(&router, "/api/v1/reverse?lat=52.1001&lon=13.1001&limit=2").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let hits: Vec<HitView> = serde_json::from_str(&body).unwrap();
    assert_eq!(hits.len(), 2);
    assert_eq!((hits[0].quality, hits[0].distance), (QualityView::Exact, Some(0.0)));
    assert!(hits[1].distance.unwrap() > 0.0);
    assert_eq!(get(&router, "/api/v1/reverse?lat=52.1&lon=13.1&radius=0").await.0, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(get(&router, "/api/v1/reverse?lat=95&lon=13.1").await.0, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(get(&router, "/api/v1/reverse?lat=52").await.0, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn shaped_like_photon() {
    let router = router(workspace(), true);
    for uri in [
        "/api?q=Musterstra%C3%9Fe%207-9%20Musterstadt&limit=2&lang=de",
        "/api/?q=Musterstra%C3%9Fe%207-9%20Musterstadt",
    ] {
        let (status, body) = get(&router, uri).await;
        assert_eq!(status, StatusCode::OK, "{uri}: {body}");
        let json: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(json["type"], "FeatureCollection");
        let feature = &json["features"][0];
        assert_eq!(feature["geometry"]["type"], "Point");
        assert!(feature["geometry"]["coordinates"][0].as_f64().unwrap() > 13.0, "longitude first");
        let p = &feature["properties"];
        assert_eq!((p["type"].as_str(), p["street"].as_str()), (Some("house"), Some("Musterstraße")));
        assert_eq!((p["housenumber"].as_str(), p["city"].as_str()), (Some("7-9"), Some("Musterstadt")));
        assert_eq!(p["quality"], "block");
        assert!(p["attribution"].as_array().is_some_and(|a| !a.is_empty()));
    }
    let (status, body) = get(&router, "/api?q=Musterstadt").await;
    let json: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!((status, &json["features"][0]["properties"]["type"]), (StatusCode::OK, &serde_json::json!("city")));
    let (status, body) = get(&router, "/reverse?lat=52.1001&lon=13.1001&limit=1&radius=0.5").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let json: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(json["features"].as_array().unwrap().len(), 1);
    assert_eq!(json["features"][0]["properties"]["housenumber"], "1");
    assert_eq!(json["features"][0]["properties"]["distance"], 0.0);
    assert_eq!(get(&router, "/api?q=%20").await.0, StatusCode::UNPROCESSABLE_ENTITY);
    // Still the API under /api/v1, and the web app elsewhere.
    assert_eq!(get(&router, "/api/v1/health").await.0, StatusCode::OK);
    assert_eq!(get(&router, "/api/v1/nothing").await.0, StatusCode::NOT_FOUND);
    // Without the web app too.
    assert_eq!(get(&super::router(workspace(), false), "/api?q=Musterstadt").await.0, StatusCode::OK);
}

#[tokio::test]
async fn the_api_alone() {
    let router = router(workspace(), false);
    assert_eq!(get(&router, "/").await.0, StatusCode::NOT_FOUND);
    assert_eq!(get(&router, "/api/v1/health").await.0, StatusCode::OK);
}

/// spec § 9: the server logs nothing about a query. Without a logging crate it cannot; whoever adds one must make sure
/// it logs route, status and duration only – and then change this test.
#[test]
fn no_logging() {
    let manifest = include_str!("../Cargo.toml");
    for crate_name in ["tracing", "log ", "log=", "tower-http", "env_logger"] {
        assert!(!manifest.contains(crate_name), "{crate_name}: read spec § 9 first");
    }
}
