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
    let router = router(workspace());
    let (status, body) = get(&router, "/api/v1/search?q=Musterstra%C3%9Fe%207-9%20Musterstadt&limit=1").await;
    assert_eq!(status, StatusCode::OK);
    let hits: Vec<HitView> = serde_json::from_str(&body).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(
        (hits[0].quality, hits[0].housenumbers.clone()),
        (QualityView::Block, vec!["7".into(), "8".into(), "9".into()])
    );
    assert!(body.contains(r#""quality":"block""#));
    assert_eq!(get(&router, "/api/v1/search?q=%20").await.0, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(get(&router, "/api/v1/search?q=x&limit=0").await.0, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(get(&router, "/api/v1/search").await.0, StatusCode::BAD_REQUEST);
    assert_eq!(get(&router, "/api/v1/nothing").await.0, StatusCode::NOT_FOUND);
}

#[test]
fn the_description_names_every_route() {
    let description = openapi();
    for part in ["/api/v1/search", "HitView", "partial_block"] {
        assert!(description.contains(part), "{part}");
    }
}
