//! The history store and the recorder against a real database server. TEST_DATABASE_URL names
//! a database of its own for this run; the tests empty it. Run with --test-threads=1.

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use catalogue::graphs::{Series, recorded_series};
use catalogue::{Catalogue, Unit};
use http_body_util::BodyExt;
use meiertobler_ui::app::{AppState, discover_units, router};
use meiertobler_ui::device::{Credentials, Device};
use meiertobler_ui::recorder::{BUCKET, Resolution, Store, database_url, sample, unix_now};
use meiertobler_ui::settings::Settings;
use meiertobler_ui::trust::DeviceTrust;
use serde_json::{Value, json};
use smartguard_fake::{FakeConfig, start_local};
use std::sync::Arc;
use std::time::Duration;
use tower::ServiceExt;

const DAY: i64 = 86400;

fn url() -> String {
    std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL names the test database")
}

fn days(n: i64) -> Duration {
    Duration::from_secs((n * DAY) as u64)
}

#[tokio::test]
async fn raw_samples_aggregation_and_retention() {
    let store = Store::connect(&url()).await.expect("database");
    store.clear().await.unwrap();
    let start = 100 * DAY;
    for i in 0..30 {
        store.insert(start + i * 60, &[("s".into(), Some(i as f64)), ("gap".into(), None)]).await.unwrap();
    }
    let now = start + 40 * 60;
    let raw = store.history(&["s".into(), "gap".into()], start, now, now, days(30), 1000).await.unwrap();
    assert_eq!(raw.resolution, Resolution::Raw);
    assert_eq!(raw.series["s"].len(), 30);
    assert_eq!(raw.series["s"][3].v, Some(3.0));
    assert_eq!(raw.series["gap"][0].v, None);

    store.maintain(now, days(30), days(3650)).await.unwrap();
    let h = store.history(&["s".into()], start - 3 * DAY, now, now, days(30), 1000).await.unwrap();
    assert_eq!(h.resolution, Resolution::Aggregate);
    let a = &h.series["s"];
    assert_eq!(a.len(), 2, "two complete buckets of 15 minutes");
    assert_eq!((a[0].min, a[0].v, a[0].max), (Some(0.0), Some(7.0), Some(14.0)));
    assert_eq!((a[1].min, a[1].v, a[1].max), (Some(15.0), Some(22.0), Some(29.0)));
    assert_eq!(a[0].t, start + BUCKET / 2);

    store.maintain(now, days(30), days(3650)).await.unwrap();
    assert_eq!(store.counts().await.unwrap(), (60, 4), "a second run aggregates no bucket twice");

    let later = start + 31 * DAY;
    store.maintain(later, days(30), days(3650)).await.unwrap();
    assert_eq!(store.counts().await.unwrap(), (0, 4), "raw samples leave after the raw retention");
    let old = store.history(&["s".into()], start, start + DAY, later, days(30), 1000).await.unwrap();
    assert_eq!(old.resolution, Resolution::Aggregate);
    assert_eq!(old.series["s"].len(), 2);

    store.maintain(start + 11 * 365 * DAY, days(30), days(3650)).await.unwrap();
    assert_eq!(store.counts().await.unwrap(), (0, 0), "aggregates leave after the aggregate retention");
}

#[tokio::test]
async fn aggregate_view_includes_the_latest_samples() {
    let store = Store::connect(&url()).await.expect("database");
    store.clear().await.unwrap();
    let start = 200 * DAY;
    store.insert(start + 60, &[("e".into(), Some(1.0))]).await.unwrap();
    store.maintain(start + 1000, days(30), days(3650)).await.unwrap();
    store.insert(start + 1000, &[("e".into(), Some(5.0))]).await.unwrap();
    let h = store.history(&["e".into()], start - 3 * DAY, start + 1100, start + 1100, days(30), 1000).await.unwrap();
    assert_eq!(h.resolution, Resolution::Aggregate);
    let points: Vec<(i64, Option<f64>)> = h.series["e"].iter().map(|p| (p.t, p.v)).collect();
    assert_eq!(points, vec![(start + BUCKET / 2, Some(1.0)), (start + BUCKET + BUCKET / 2, Some(5.0))]);
    store.clear().await.unwrap();
}

#[tokio::test]
async fn schema_survives_a_reconnect() {
    let store = Store::connect(&url()).await.expect("database");
    store.clear().await.unwrap();
    store.insert(5, &[("x".into(), Some(3.5))]).await.unwrap();
    drop(store);
    let again = Store::connect(&url()).await.expect("database again");
    let h = again.history(&["x".into()], 0, 10, 10, days(30), 1000).await.unwrap();
    assert_eq!(h.series["x"][0].v, Some(3.5));
    again.clear().await.unwrap();
}

#[tokio::test]
async fn password_from_its_own_secret_file() {
    let full = url();
    let mut parsed = reqwest::Url::parse(&full).unwrap();
    let password = parsed.password().expect("TEST_DATABASE_URL holds the password").to_owned();
    parsed.set_password(None).unwrap();
    let directory = std::env::temp_dir().join(format!("meiertobler-ui-db-{}", meiertobler_ui::session::random_token()));
    std::fs::create_dir_all(&directory).unwrap();
    let file = directory.join("database_password");
    std::fs::write(&file, format!("{password}\n")).unwrap();
    let combined = database_url(Some(parsed.to_string()), None, Some(&file)).unwrap().unwrap();
    let store = Store::connect(&combined).await.expect("the password from the file opens the database");
    store.insert(7, &[("p".into(), Some(1.0))]).await.unwrap();
    store.clear().await.unwrap();
    let both = database_url(Some(full), None, Some(&file)).unwrap_err();
    assert!(both.contains("already holds a password") && !both.contains(&password), "{both}");
    std::fs::remove_dir_all(&directory).unwrap();
}

#[tokio::test]
async fn recorder_samples_the_fake_into_history() {
    let fake = start_local(FakeConfig {
        username: "recorder".into(),
        password: "Recorder-Secret-1!".into(),
        tls_name: "6151".into(),
        slow: Duration::from_secs(5),
    })
    .await
    .unwrap();
    let map = [
        ("SMARTGUARD_URL", format!("https://127.0.0.1:{}", fake.device_address.port())),
        ("SMARTGUARD_CERT_SHA256", fake.state.leaf_sha256.clone()),
        ("SMARTGUARD_MIN_GAP", "0ms".into()),
    ];
    let settings = Settings::from_lookup(|n| map.iter().find(|(k, _)| *k == n).map(|(_, v)| v.clone())).unwrap();
    let trust = DeviceTrust::new(None, settings.cert_sha256, &settings.tls_name).unwrap();
    let device = Device::new(&settings.device_url, trust, settings.device_timeout, settings.min_gap).unwrap();
    let store = Store::connect(&url()).await.unwrap();
    store.clear().await.unwrap();
    let state = Arc::new(AppState::new(settings, device, Some(store)));
    let credentials = Credentials { username: "recorder".into(), password: "Recorder-Secret-1!".into() };

    let discovery = discover_units(&state, &credentials).await.unwrap();
    let series = recorded_series(Catalogue::embedded(), &discovery.enabled());
    assert!(series.contains(&Series::new(Unit::sub(1007, 1), 1049)));
    assert!(!series.iter().any(|s| s.unit == Unit::sub(1, 3)), "a disabled circuit is not recorded");
    assert_eq!(sample(&state, &credentials, discovery.serial, &series).await.unwrap(), series.len());

    let login = Request::post("/api/login")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(json!({ "username": "recorder", "password": "Recorder-Secret-1!" }).to_string()))
        .unwrap();
    let response = router(state.clone()).oneshot(login).await.unwrap();
    let cookie = response.headers()[header::SET_COOKIE].to_str().unwrap().split(';').next().unwrap().to_owned();
    let now = unix_now();
    let uri = format!("/api/history?series=controller/1115,1/2/1002,1007/1/1050&from={}&to={}", now - 600, now + 5);
    let response = router(state.clone())
        .oneshot(Request::get(&uri).header(header::COOKIE, &cookie).body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value = serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(body["resolution"], "raw");
    assert!(body["series"]["controller/1115"][0]["v"].is_f64(), "{body}");
    assert!(body["series"]["1/2/1002"][0]["v"].is_null(), "a missing sensor is a gap");
    assert!(body["series"]["1007/1/1050"][0]["v"].is_f64());
    state.store.as_ref().unwrap().clear().await.unwrap();
}
