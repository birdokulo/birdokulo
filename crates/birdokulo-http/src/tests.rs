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
        "/api/v1/locate",
        "/api/v1/batch",
        "/api/v1/health",
        "/api/v1/data",
        "HitView",
        "partial_block",
        "distance",
        "/nominatim/search",
        "/nominatim/reverse",
        "NominatimPlace",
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
    assert!(body.contains(r#""former_name":null"#));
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
    // Photon's errors: status 400, `{"message": …}`; its defaults: 15 results, reverse 1 within 1 km.
    for uri in
        ["/api?q=%20", "/api", "/api?q=x&limit=x", "/api?q=x&lat=52", "/reverse?lat=95&lon=13", "/reverse?lon=13"]
    {
        let (status, body) = get(&router, uri).await;
        let json: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(status, StatusCode::BAD_REQUEST, "{uri}");
        assert!(json["message"].is_string(), "{uri}: {body}");
    }
    let message = |uri: &'static str| {
        let router = router.clone();
        async move { serde_json::from_str::<serde_json::Value>(&get(&router, uri).await.1).unwrap()["message"].clone() }
    };
    assert_eq!(message("/api").await, "q parameter is required when no include categories are specified");
    assert!(message("/api?q=x&bbox=1,2,3").await.as_str().unwrap().starts_with("Invalid number of supplied"));
    assert!(message("/api?q=x&bbox=1,2,3,95").await.as_str().unwrap().starts_with("Invalid bounds"));
    assert_eq!(get(&router, "/api?q=Musterstadt&bbox=13,52,14,53").await.0, StatusCode::OK);
    // Photon's status.
    let (status, body) = get(&router, "/status").await;
    let json: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(
        (status, &json["status"], json["version"].is_string()),
        (StatusCode::OK, &serde_json::json!("Ok"), true)
    );
    let (_, body) = get(&router, "/reverse?lat=52.1001&lon=13.1001").await;
    let json: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(json["features"].as_array().unwrap().len(), 1, "one by default");
    let (_, body) = get(&router, "/api?q=Bismarckstra%C3%9Fe&limit=500").await;
    assert_eq!(get(&router, "/reverse?lat=52.1&lon=13.1&radius=6000").await.0, StatusCode::BAD_REQUEST);
    assert_eq!(get(&router, "/reverse?lat=52.1&lon=13.1&radius=100").await.0, StatusCode::OK, "looks 10 km far");
    let json: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert!(json["features"].as_array().is_some_and(|f| !f.is_empty()), "a limit too big is clamped");
    // Still the API under /api/v1, and the web app elsewhere.
    assert_eq!(get(&router, "/api/v1/health").await.0, StatusCode::OK);
    assert_eq!(get(&router, "/api/v1/nothing").await.0, StatusCode::NOT_FOUND);
    // Without the web app too.
    assert_eq!(get(&super::router(workspace(), false), "/api?q=Musterstadt").await.0, StatusCode::OK);
}

#[tokio::test]
async fn shaped_like_nominatim() {
    let router = router(workspace(), true);
    let json = |body: &str| serde_json::from_str::<serde_json::Value>(body).unwrap();
    // jsonv2 by default: an array, lat/lon as strings, category and place_rank.
    let (status, body) =
        get(&router, "/nominatim/search?q=Musterstra%C3%9Fe%207-9%20Musterstadt&addressdetails=1").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let first = &json(&body)[0];
    assert_eq!((first["category"].as_str(), first["type"].as_str()), (Some("place"), Some("house")));
    assert_eq!(first["place_rank"], 30);
    assert!(first["lat"].as_str().unwrap().starts_with("52."), "{first}");
    assert_eq!(first["address"]["road"], "Musterstraße");
    assert_eq!(first["address"]["house_number"], "7-9");
    assert_eq!(first["boundingbox"].as_array().unwrap().len(), 4);
    assert!(first["display_name"].as_str().unwrap().starts_with("7-9, Musterstraße"), "{first}");
    assert!(first["licence"].as_str().is_some_and(|l| !l.is_empty()));
    assert!(first["place_id"].as_u64().is_some());
    // json: class instead of category, place_rank too (as Nominatim's code), no address unless asked.
    let (_, body) = get(&router, "/nominatim/search?q=Musterstadt&format=json").await;
    let first = &json(&body)[0];
    assert_eq!((first["class"].as_str(), first["category"].as_str()), (Some("boundary"), None));
    assert_eq!(first["place_rank"], 16);
    assert!(first.get("address").is_none());
    // Nominatim's status: text, or json.
    assert_eq!(get(&router, "/nominatim/status").await, (StatusCode::OK, "OK".to_owned()));
    let (_, body) = get(&router, "/nominatim/status?format=json").await;
    assert_eq!((json(&body)["status"].as_u64(), json(&body)["message"].as_str()), (Some(0), Some("OK")));
    assert_eq!(get(&router, "/nominatim/status?format=xml").await.0, StatusCode::BAD_REQUEST);
    // Structured, either order of number and street.
    for street in ["Musterstra%C3%9Fe%207", "7%20Musterstra%C3%9Fe"] {
        let (status, body) = get(&router, &format!("/nominatim/search?street={street}&city=Musterstadt")).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(json(&body)[0]["type"], "house", "{body}");
    }
    // geojson: a FeatureCollection, properties without lat/lon, a box per feature.
    let (_, body) = get(&router, "/nominatim/search?q=Musterstadt&format=geojson&limit=1").await;
    let collection = json(&body);
    assert_eq!(collection["type"], "FeatureCollection");
    let feature = &collection["features"][0];
    assert_eq!(feature["bbox"].as_array().unwrap().len(), 4);
    assert!(feature["properties"].get("lat").is_none() && feature["properties"]["category"].is_string());
    // Reverse: one object, with the address by default; nothing near: Nominatim's answer.
    let (status, body) = get(&router, "/nominatim/reverse?lat=52.1001&lon=13.1001&format=jsonv2").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let place = json(&body);
    assert_eq!((place["address"]["house_number"].as_str(), place["distance"].as_f64()), (Some("1"), Some(0.0)));
    let (status, body) = get(&router, "/nominatim/reverse?lat=10&lon=10").await;
    assert_eq!((status, json(&body)), (StatusCode::OK, serde_json::json!({"error": "Unable to geocode"})));
    let (_, body) = get(&router, "/nominatim/reverse?lat=52.1001&lon=13.1001&format=geojson").await;
    assert_eq!(json(&body)["features"].as_array().unwrap().len(), 1);
    // Errors: 400 and `{"error": {"code", "message"}}`.
    for uri in [
        "/nominatim/search",
        "/nominatim/search?q=x&format=xml",
        "/nominatim/search?q=x&street=y",
        "/nominatim/search?q=x&viewbox=1,2",
        "/nominatim/reverse?lat=52",
        "/nominatim/reverse?lat=x&lon=13",
    ] {
        let (status, body) = get(&router, uri).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{uri}: {body}");
        assert_eq!(json(&body)["error"]["code"], 400, "{uri}");
    }
    // A box: bounded keeps only what lies inside; country codes.
    let (_, body) = get(&router, "/nominatim/search?q=Musterstadt&viewbox=0,0,1,1&bounded=1").await;
    assert_eq!(json(&body), serde_json::json!([]));
    let (_, body) = get(&router, "/nominatim/search?q=Musterstadt&countrycodes=fr").await;
    assert_eq!(json(&body), serde_json::json!([]));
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

fn with_geo() -> Workspace {
    let dir = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures"));
    let files = birdokulo_service::Files {
        data: vec![dir.join("musterstadt.csv")],
        geo: Some(dir.join("musterstadt.birdogeo")),
        objects: Vec::new(),
    };
    Workspace::load_files(files, birdokulo_service::Memory::Disk).unwrap()
}

#[tokio::test]
async fn locate_through_the_api() {
    let router = router(with_geo(), true);
    let (status, body) = get(&router, "/api/v1/locate?lat=52.5&lon=13.2").await;
    assert_eq!(status, StatusCode::OK);
    let l: LocatedView = serde_json::from_str(&body).unwrap();
    assert_eq!(l.label, "12346, Landkreis Musterland, Brandenburg");
    assert_eq!(l.areas.unwrap().protected[0].name, "Nationalpark Musterwald");
    assert!(body.contains(r#""municipality":null"#), "{body}");
    let (_, body) = get(&router, "/api/v1/locate?lat=52.1&lon=13.1&include=areas").await;
    let l: LocatedView = serde_json::from_str(&body).unwrap();
    assert!(l.address.is_none() && l.road.is_none() && l.areas.is_some());
    for bad in ["lat=95&lon=13", "lat=52&lon=13&include=x", "lat=52&lon=13&radius=0", "lat=52&lon=13&limit=51"] {
        assert_eq!(get(&router, &format!("/api/v1/locate?{bad}")).await.0, StatusCode::UNPROCESSABLE_ENTITY, "{bad}");
    }
    let (_, body) = get(&router, "/api/v1/data").await;
    assert!(body.contains(r#""name":"musterstadt.birdogeo""#), "{body}");
    // Photon and Nominatim: an area where no address is near, the county, the box.
    let (_, body) = get(&router, "/reverse?lat=52.5&lon=13.2&radius=1").await;
    assert!(body.contains(r#""county":"Landkreis Musterland""#), "{body}");
    let (_, body) = get(&router, "/api?q=Landkreis%20Musterland").await;
    let json: serde_json::Value = serde_json::from_str(&body).unwrap();
    let p = &json["features"][0]["properties"];
    assert_eq!((p["type"].as_str(), p["name"].as_str()), (Some("county"), Some("Landkreis Musterland")));
    assert_eq!(p["extent"][1], 52.7);
    let (_, body) = get(&router, "/nominatim/search?q=Landkreis%20Musterland&format=jsonv2&addressdetails=1").await;
    let json: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(json[0]["address"]["county"], "Landkreis Musterland");
    assert_eq!(json[0]["boundingbox"][1], "52.7000000");
}

#[tokio::test]
async fn a_batch_through_the_api() {
    let router = router(with_geo(), true);
    let ask = async |body: String| {
        let request = Request::post("/api/v1/batch").header("content-type", "application/json");
        let response = router.clone().oneshot(request.body(Body::from(body)).unwrap()).await.unwrap();
        let status = response.status();
        (status, response.into_body().collect().await.unwrap().to_bytes())
    };
    let items = r#"{"items": [{"q": "Bismarckstraße 27"}, {"lat": 52.5, "lon": 13.2}, {"q": " "}, {"lat": 1}]}"#;
    let (status, body) = ask(items.to_owned()).await;
    assert_eq!(status, StatusCode::OK);
    let r = serde_json::from_slice::<BatchAnswers>(&body).unwrap().results;
    assert_eq!(r.len(), 4);
    assert_eq!(r[0].hits.as_ref().unwrap()[0].housenumbers, ["27"]);
    assert_eq!(r[1].located.as_ref().unwrap().label, "12346, Landkreis Musterland, Brandenburg");
    assert!(r[2].error.is_some() && r[3].error.is_some());
    // Many, in the order asked.
    let many: Vec<_> = (0..BATCH_MAX).map(|i| format!(r#"{{"q": "Bismarckstraße {}"}}"#, i % 9 + 1)).collect();
    let (_, body) = ask(format!(r#"{{"items": [{}]}}"#, many.join(","))).await;
    let r = serde_json::from_slice::<BatchAnswers>(&body).unwrap().results;
    assert!(r.iter().enumerate().all(|(i, a)| a.hits.as_ref().unwrap()[0].housenumbers == [(i % 9 + 1).to_string()]));
    let one_more = vec!["{}"; BATCH_MAX + 1].join(",");
    assert_eq!(ask(format!(r#"{{"items": [{one_more}]}}"#)).await.0, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(ask("{".into()).await.0, StatusCode::BAD_REQUEST);
}
