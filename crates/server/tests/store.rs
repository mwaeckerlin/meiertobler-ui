//! The history store and the recorder against a real database server. TEST_DATABASE_URL names
//! a database of its own for this run; the tests empty it. Run with --test-threads=1.

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use catalogue::graphs::{Series, recorded_series};
use catalogue::{Catalogue, Unit};
use http_body_util::BodyExt;
use meiertobler_ui::app::{AppState, discover_units, router};
use meiertobler_ui::device::{Credentials, Device};
use meiertobler_ui::recorder::{
    BUCKET, ChangeKey, Origin, Resolution, SERVICE_UNIT, Store, WriteOutcome, database_url, read_settings, sample, settings_units, unix_now,
};
use meiertobler_ui::settings::Settings;
use meiertobler_ui::trust::DeviceTrust;
use serde_json::{Value, json};
use smartguard_fake::{FakeConfig, Fault, FaultKind, start_local};
use sqlx::{AssertSqlSafe, Row};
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
    let raw = store.history(&["s".into(), "gap".into()], start, now, now, Some(days(30)), 1000).await.unwrap();
    assert_eq!(raw.resolution, Resolution::Raw);
    assert_eq!(raw.series["s"].len(), 30);
    assert_eq!(raw.series["s"][3].v, Some(3.0));
    assert_eq!(raw.series["gap"][0].v, None);

    store.maintain(now, Some(days(30)), Some(days(3650))).await.unwrap();
    let h = store.history(&["s".into()], start - 3 * DAY, now, now, Some(days(30)), 1000).await.unwrap();
    assert_eq!(h.resolution, Resolution::Aggregate);
    let a = &h.series["s"];
    assert_eq!(a.len(), 2, "two complete buckets of 15 minutes");
    assert_eq!((a[0].min, a[0].v, a[0].max), (Some(0.0), Some(7.0), Some(14.0)));
    assert_eq!((a[1].min, a[1].v, a[1].max), (Some(15.0), Some(22.0), Some(29.0)));
    assert_eq!(a[0].t, start + BUCKET / 2);

    store.maintain(now, Some(days(30)), Some(days(3650))).await.unwrap();
    assert_eq!(store.counts().await.unwrap(), (60, 4), "a second run aggregates no bucket twice");

    let later = start + 31 * DAY;
    store.maintain(later, Some(days(30)), Some(days(3650))).await.unwrap();
    assert_eq!(store.counts().await.unwrap(), (0, 4), "raw samples leave after the raw retention");
    let old = store.history(&["s".into()], start, start + DAY, later, Some(days(30)), 1000).await.unwrap();
    assert_eq!(old.resolution, Resolution::Aggregate);
    assert_eq!(old.series["s"].len(), 2);

    store.maintain(start + 11 * 365 * DAY, Some(days(30)), Some(days(3650))).await.unwrap();
    assert_eq!(store.counts().await.unwrap(), (0, 0), "aggregates leave after the aggregate retention");
}

#[tokio::test]
async fn aggregate_view_includes_the_latest_samples() {
    let store = Store::connect(&url()).await.expect("database");
    store.clear().await.unwrap();
    let start = 200 * DAY;
    store.insert(start + 60, &[("e".into(), Some(1.0))]).await.unwrap();
    store.maintain(start + 1000, Some(days(30)), Some(days(3650))).await.unwrap();
    store.insert(start + 1000, &[("e".into(), Some(5.0))]).await.unwrap();
    let h = store.history(&["e".into()], start - 3 * DAY, start + 1100, start + 1100, Some(days(30)), 1000).await.unwrap();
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
    let h = again.history(&["x".into()], 0, 10, 10, Some(days(30)), 1000).await.unwrap();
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
    let device = Device::new(&settings.device_url, trust, settings.operating.device_timeout, settings.operating.min_gap).unwrap();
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

#[tokio::test]
async fn settings_history_and_change_log() {
    let store = Store::connect(&url()).await.expect("database");
    store.clear().await.unwrap();
    let (unit, dp) = ("1/1", 5201);
    assert_eq!(store.observe_setting(100, unit, dp, &json!(20.0)).await.unwrap(), None, "the first read is no change");
    assert_eq!(store.observe_setting(160, unit, dp, &json!(20)).await.unwrap(), None, "an unchanged value adds nothing");
    assert_eq!(store.changes(None, None, 0).await.unwrap().1, 0);

    let outside = store.observe_setting(220, unit, dp, &json!(21.5)).await.unwrap().expect("a new value is a change");
    assert_eq!((outside.origin, outside.after, outside.at, outside.username.clone()), (Origin::Outside, Some(160), 220, None));
    assert_eq!((outside.old.clone(), outside.new.clone()), (Some(json!(20.0)), json!(21.5)));

    let tool = store.record_write(300, unit, dp, &json!(22.0), &json!(22.0), "installer", WriteOutcome::Confirmed).await.unwrap().expect("a write is a change");
    assert_eq!((tool.origin, tool.after, tool.username.as_deref()), (Origin::Tool, None, Some("installer")));
    assert_eq!(tool.old, Some(json!(21.5)));
    // a read the recorder took before the write and stores after it is older than the write
    assert_eq!(store.observe_setting(290, unit, dp, &json!(21.5)).await.unwrap(), None);
    assert_eq!(store.observe_setting(360, unit, dp, &json!(22.0)).await.unwrap(), None, "the write is not logged a second time");
    assert_eq!(store.record_write(400, unit, dp, &json!(22.0), &json!(22.0), "installer", WriteOutcome::Confirmed).await.unwrap(), None, "writing the same value is no change");

    let (entries, total) = store.changes(None, None, 0).await.unwrap();
    assert_eq!(total, 2);
    assert_eq!(entries.iter().map(|c| c.origin).collect::<Vec<_>>(), vec![Origin::Tool, Origin::Outside], "newest first");
    assert_eq!(store.changes(Some(unit), Some(dp), 0).await.unwrap().1, 2);
    assert_eq!(store.changes(Some("1/2"), None, 0).await.unwrap().1, 0);
    assert_eq!(store.changes(None, None, 1).await.unwrap().0.len(), 0, "the second page is empty");
    assert_eq!(store.change_keys().await.unwrap(), vec![ChangeKey { unit: unit.into(), datapoint: dp }]);
    assert_eq!(store.latest_changes(unit).await.unwrap(), vec![tool]);

    store.observe_setting(500, "2/1", 3106, &json!(true)).await.unwrap();
    let boolean = store.observe_setting(560, "2/1", 3106, &json!(false)).await.unwrap().expect("a switch is a change");
    assert_eq!(boolean.new, json!(false));

    // kept without limit unless a retention is set
    store.maintain(10 * DAY, None, None).await.unwrap();
    assert_eq!(store.changes(None, None, 0).await.unwrap().1, 3);
    store.prune_changes(530 + 5 * DAY, days(5)).await.unwrap();
    let (left, _) = store.changes(None, None, 0).await.unwrap();
    assert_eq!(left.iter().map(|c| c.at).collect::<Vec<_>>(), vec![560], "entries older than the retention leave");
    store.clear().await.unwrap();
}

#[tokio::test]
async fn retention_is_unlimited_without_a_setting() {
    let store = Store::connect(&url()).await.expect("database");
    store.clear().await.unwrap();
    store.insert(60, &[("u".into(), Some(1.0))]).await.unwrap();
    store.maintain(20 * 365 * DAY, None, None).await.unwrap();
    assert_eq!(store.counts().await.unwrap(), (1, 1), "raw samples and aggregates stay, the aggregation still runs");
    store.clear().await.unwrap();
}

#[tokio::test]
async fn dialog_values_are_stored_and_logged() {
    let store = Store::connect(&url()).await.expect("database");
    store.clear().await.unwrap();
    let change = store.set_dialog_value(100, "RECORDER_INTERVAL", Some("10s"), "60s", "10s", "installer").await.unwrap();
    assert_eq!((change.unit.as_str(), change.setting.as_deref(), change.username.as_deref()), (SERVICE_UNIT, Some("RECORDER_INTERVAL"), Some("installer")));
    store.set_dialog_value(110, "CHANGES_RETENTION", Some("5y"), "", "5y", "installer").await.unwrap();
    store.set_dialog_value(120, "RECORDER_INTERVAL", Some("20s"), "10s", "20s", "installer").await.unwrap();
    let values = store.dialog_values().await.unwrap();
    assert_eq!(values.get("RECORDER_INTERVAL").map(String::as_str), Some("20s"));
    assert_eq!(values.get("CHANGES_RETENTION").map(String::as_str), Some("5y"));
    store.set_dialog_value(130, "RECORDER_INTERVAL", None, "20s", "60s", "installer").await.unwrap();
    assert!(!store.dialog_values().await.unwrap().contains_key("RECORDER_INTERVAL"), "reset lets the variable apply");
    let (entries, total) = store.changes(Some(SERVICE_UNIT), None, 0).await.unwrap();
    assert_eq!(total, 4);
    assert_eq!((entries[0].old.clone(), entries[0].new.clone()), (Some(json!("20s")), json!("60s")));
    store.clear().await.unwrap();
}

/// The router with a store and the fake behind it, logged in as `recorder`.
async fn logged_in(extra: &[(&str, &str)]) -> (smartguard_fake::Fake, Arc<AppState>, String, String) {
    let fake = start_local(FakeConfig {
        username: "recorder".into(),
        password: "Recorder-Secret-1!".into(),
        tls_name: "6151".into(),
        slow: Duration::from_secs(5),
    })
    .await
    .unwrap();
    let mut map: Vec<(String, String)> = vec![
        ("SMARTGUARD_URL".into(), format!("https://127.0.0.1:{}", fake.device_address.port())),
        ("SMARTGUARD_CERT_SHA256".into(), fake.state.leaf_sha256.clone()),
        ("SMARTGUARD_MIN_GAP".into(), "0ms".into()),
    ];
    map.extend(extra.iter().map(|(k, v)| (k.to_string(), v.to_string())));
    let settings = Settings::from_lookup(|n| map.iter().find(|(k, _)| k == n).map(|(_, v)| v.clone())).unwrap();
    let trust = DeviceTrust::new(None, settings.cert_sha256, &settings.tls_name).unwrap();
    let device = Device::new(&settings.device_url, trust, settings.operating.device_timeout, settings.operating.min_gap).unwrap();
    let store = Store::connect(&url()).await.unwrap();
    store.clear().await.unwrap();
    let state = Arc::new(AppState::new(settings, device, Some(store)));
    let login = Request::post("/api/login")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(json!({ "username": "recorder", "password": "Recorder-Secret-1!" }).to_string()))
        .unwrap();
    let response = router(state.clone()).oneshot(login).await.unwrap();
    let cookie = response.headers()[header::SET_COOKIE].to_str().unwrap().split(';').next().unwrap().to_owned();
    let body: Value = serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes()).unwrap();
    let csrf = body["csrf"].as_str().unwrap().to_owned();
    (fake, state, cookie, csrf)
}

async fn call(state: &Arc<AppState>, cookie: &str, csrf: &str, method: &str, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
    let request = Request::builder().method(method).uri(uri).header(header::COOKIE, cookie).header("x-csrf-token", csrf);
    let request = match body {
        Some(b) => request.header(header::CONTENT_TYPE, "application/json").body(Body::from(b.to_string())),
        None => request.body(Body::empty()),
    }
    .unwrap();
    let response = router(state.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

#[tokio::test]
async fn writes_through_the_tool_and_changes_outside_reach_the_change_log() {
    let (fake, state, cookie, csrf) = logged_in(&[]).await;
    let credentials = Credentials { username: "recorder".into(), password: "Recorder-Secret-1!".into() };
    let discovery = discover_units(&state, &credentials).await.unwrap();
    let units = settings_units(&discovery.enabled());
    assert!(units.contains(&Unit::sub(1, 1)) && units.contains(&Unit::Controller));
    assert_eq!(read_settings(&state, &credentials, discovery.serial, &units).await.unwrap(), 0, "the first round only stores");

    let (status, body) = call(&state, &cookie, &csrf, "POST", "/api/units/1/1/datapoints/5201", Some(json!({ "value": 23.5 }))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["confirmed"], true);
    assert!(body["change_log_error"].is_null(), "{body}");
    assert_eq!(read_settings(&state, &credentials, discovery.serial, &units).await.unwrap(), 0, "the write is not seen again as outside");

    fake.panel(Unit::sub(1, 1), 5202, json!(7.5));
    assert_eq!(read_settings(&state, &credentials, discovery.serial, &units).await.unwrap(), 1);

    let (status, log) = call(&state, &cookie, &csrf, "GET", "/api/changes", None).await;
    assert_eq!(status, StatusCode::OK, "{log}");
    assert_eq!(log["total"], 2, "{log}");
    let outside = &log["entries"][0];
    assert_eq!((outside["datapoint"].as_u64(), outside["origin"].as_str(), outside["new"].as_f64()), (Some(5202), Some("outside"), Some(7.5)));
    assert!(outside["username"].is_null() && outside["after"].is_i64(), "{outside}");
    let tool = &log["entries"][1];
    assert_eq!((tool["datapoint"].as_u64(), tool["origin"].as_str(), tool["username"].as_str()), (Some(5201), Some("tool"), Some("recorder")));
    assert_eq!(tool["new"].as_f64(), Some(23.5));

    let (_, latest) = call(&state, &cookie, &csrf, "GET", "/api/changes/latest?unit=1/1", None).await;
    assert_eq!(latest["entries"].as_array().map(Vec::len), Some(2), "{latest}");
    let (_, filtered) = call(&state, &cookie, &csrf, "GET", "/api/changes?unit=1/1&datapoint=5201", None).await;
    assert_eq!(filtered["total"], 1);
    assert_eq!(filtered["keys"].as_array().map(Vec::len), Some(2), "the filters offer what the log holds");
    state.store.as_ref().unwrap().clear().await.unwrap();
}

#[tokio::test]
async fn the_settings_dialog_takes_precedence_and_can_be_switched_off() {
    let (_fake, state, cookie, csrf) = logged_in(&[("RECORDER_INTERVAL", "30s")]).await;
    let (status, view) = call(&state, &cookie, &csrf, "GET", "/api/operating", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(view["enabled"], true);
    let field = |view: &Value, name: &str| view["fields"].as_array().unwrap().iter().find(|f| f["name"] == name).cloned().unwrap();
    assert_eq!((field(&view, "RECORDER_INTERVAL")["value"].clone(), field(&view, "RECORDER_INTERVAL")["source"].clone()), (json!("30s"), json!("variable")));
    assert_eq!(field(&view, "CHANGES_RETENTION")["source"], "default");

    // a refusal is a code with the setting and its bounds, which the interface translates
    let (status, body) = call(&state, &cookie, &csrf, "POST", "/api/operating", Some(json!({ "name": "RECORDER_INTERVAL", "value": "0s" }))).await;
    assert_eq!((status, body["code"].as_str()), (StatusCode::BAD_REQUEST, Some("setting_below_minimum")), "the dialog checks like the variables");
    assert_eq!(body["params"], json!({ "setting": "RECORDER_INTERVAL", "value": "0s", "min": "1s", "max": "1d" }));
    let refused = |name: &'static str, value: &'static str| {
        let (state, cookie, csrf) = (state.clone(), cookie.clone(), csrf.clone());
        async move { call(&state, &cookie, &csrf, "POST", "/api/operating", Some(json!({ "name": name, "value": value }))).await.1["code"].clone() }
    };
    // no value locks the users out or stops the device requests
    assert_eq!(refused("SESSION_IDLE_TIMEOUT", "0s").await, "setting_below_minimum");
    assert_eq!(refused("SESSION_MAX_AGE", "10m").await, "setting_max_age_below_idle", "the default idle timeout is 30m");
    assert_eq!(refused("SMARTGUARD_TIMEOUT", "1ms").await, "setting_below_minimum");
    assert_eq!(refused("SMARTGUARD_MIN_GAP", "1000y").await, "setting_above_maximum");
    assert_eq!(refused("CHANGES_RETENTION", "1s").await, "setting_below_minimum");
    assert_eq!(refused("RECORDER_RAW_RETENTION", "1h").await, "setting_below_minimum");
    assert_eq!(refused("HISTORY_MAX_POINTS", "many").await, "setting_not_number");
    assert_eq!(refused("SETTINGS_INTERVAL", "often").await, "setting_not_duration");
    assert!(state.store.as_ref().unwrap().dialog_values().await.unwrap().is_empty(), "no refused value is stored");
    let (status, _) = call(&state, &cookie, "wrong", "POST", "/api/operating", Some(json!({ "name": "RECORDER_INTERVAL", "value": "5s" }))).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "a change needs the CSRF token");

    let (status, view) = call(&state, &cookie, &csrf, "POST", "/api/operating", Some(json!({ "name": "RECORDER_INTERVAL", "value": "5s" }))).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(field(&view, "RECORDER_INTERVAL")["source"], "dialog");
    assert_eq!(state.operating().recorder_interval, Duration::from_secs(5), "in effect without a restart");
    let (_, recorder) = call(&state, &cookie, &csrf, "GET", "/api/recorder", None).await;
    assert_eq!(recorder["interval_seconds"], 5.0);
    call(&state, &cookie, &csrf, "POST", "/api/operating", Some(json!({ "name": "SMARTGUARD_TIMEOUT", "value": "3s" }))).await;
    assert_eq!(state.device.timing().0, Duration::from_secs(3), "the device takes the new timeout");

    let (_, view) = call(&state, &cookie, &csrf, "POST", "/api/operating", Some(json!({ "name": "RECORDER_INTERVAL", "value": null }))).await;
    assert_eq!(field(&view, "RECORDER_INTERVAL")["source"], "variable");
    assert_eq!(state.operating().recorder_interval, Duration::from_secs(30));
    let (_, log) = call(&state, &cookie, &csrf, "GET", "/api/changes?unit=service", None).await;
    assert_eq!(log["total"], 3, "{log}");
    // newest first: the reset, the timeout, the first interval
    let entry = |i: usize| &log["entries"][i];
    assert_eq!((entry(0)["setting"].as_str(), entry(0)["username"].as_str()), (Some("RECORDER_INTERVAL"), Some("recorder")));
    assert_eq!((entry(0)["old"].as_str(), entry(0)["new"].as_str()), (Some("5s"), Some("30s")), "{log}");
    assert_eq!((entry(1)["setting"].as_str(), entry(1)["old"].as_str(), entry(1)["new"].as_str()), (Some("SMARTGUARD_TIMEOUT"), Some("10s"), Some("3s")));
    assert_eq!((entry(2)["old"].as_str(), entry(2)["new"].as_str()), (Some("30s"), Some("5s")));

    // switched off: the stored values are ignored and the API refuses changes
    let (_fake, off, off_cookie, off_csrf) = logged_in(&[("RECORDER_INTERVAL", "30s"), ("SETTINGS_DIALOG", "false")]).await;
    off.store.as_ref().unwrap().set_dialog_value(unix_now(), "RECORDER_INTERVAL", Some("7s"), "30s", "7s", "recorder").await.unwrap();
    let stored = off.store.as_ref().unwrap().dialog_values().await.unwrap();
    off.apply_dialog(stored).unwrap();
    assert_eq!(off.operating().recorder_interval, Duration::from_secs(30), "only the variables apply");
    let (status, body) = call(&off, &off_cookie, &off_csrf, "POST", "/api/operating", Some(json!({ "name": "RECORDER_INTERVAL", "value": "5s" }))).await;
    assert_eq!((status, body["code"].as_str()), (StatusCode::FORBIDDEN, Some("settings_dialog_off")));
    let (_, view) = call(&off, &off_cookie, &off_csrf, "GET", "/api/operating", None).await;
    assert_eq!((view["enabled"].clone(), view["reason"].clone()), (json!(false), json!("dialog_off")));
    off.store.as_ref().unwrap().clear().await.unwrap();
}

fn recorder_login() -> Credentials {
    Credentials { username: "recorder".into(), password: "Recorder-Secret-1!".into() }
}

/// The change log of one datapoint, newest first.
async fn log_of(state: &Arc<AppState>, cookie: &str, csrf: &str, unit: &str, datapoint: u32) -> Value {
    call(state, cookie, csrf, "GET", &format!("/api/changes?unit={unit}&datapoint={datapoint}"), None).await.1
}

/// A connection of its own to the test database, for statements the store does not offer.
async fn raw_database() -> sqlx::AnyPool {
    sqlx::any::install_default_drivers();
    sqlx::AnyPool::connect(&url()).await.expect("database")
}

#[tokio::test]
async fn a_write_names_the_value_it_replaces_on_the_device() {
    let (fake, state, cookie, csrf) = logged_in(&[]).await;
    let discovery = discover_units(&state, &recorder_login()).await.unwrap();
    let units = settings_units(&discovery.enabled());
    read_settings(&state, &recorder_login(), discovery.serial, &units).await.unwrap();
    // the panel sets 22 after the last settings round; the user then writes the value stored before
    fake.panel(Unit::sub(1, 1), 5201, json!(22.0));
    let (status, body) = call(&state, &cookie, &csrf, "POST", "/api/units/1/1/datapoints/5201", Some(json!({ "value": 17.5 }))).await;
    assert_eq!((status, body["confirmed"].as_bool()), (StatusCode::OK, Some(true)), "{body}");
    let log = log_of(&state, &cookie, &csrf, "1/1", 5201).await;
    assert_eq!(log["total"], 2, "the change on the panel and the write: {log}");
    let entry = |i: usize| log["entries"][i].clone();
    assert_eq!((entry(0)["origin"].clone(), entry(0)["old"].clone(), entry(0)["new"].clone(), entry(0)["username"].clone()), (json!("tool"), json!(22.0), json!(17.5), json!("recorder")));
    assert_eq!((entry(1)["origin"].clone(), entry(1)["old"].clone(), entry(1)["new"].clone()), (json!("outside"), json!(17.5), json!(22.0)));
    // the next write replaces the value the device holds
    call(&state, &cookie, &csrf, "POST", "/api/units/1/1/datapoints/5201", Some(json!({ "value": 25.0 }))).await;
    let log = log_of(&state, &cookie, &csrf, "1/1", 5201).await;
    assert_eq!((log["total"].clone(), log["entries"][0]["old"].clone(), log["entries"][0]["new"].clone()), (json!(3), json!(17.5), json!(25.0)));
    state.store.as_ref().unwrap().clear().await.unwrap();
}

#[tokio::test]
async fn writes_the_device_does_not_confirm_are_logged_with_their_user() {
    let (fake, state, cookie, csrf) = logged_in(&[("SMARTGUARD_TIMEOUT", "1s")]).await;
    let discovery = discover_units(&state, &recorder_login()).await.unwrap();
    let units = settings_units(&discovery.enabled());
    read_settings(&state, &recorder_login(), discovery.serial, &units).await.unwrap();

    // the device reports another value than it was sent, as a device that rounds does
    fake.force(Unit::sub(1, 1), 5202, json!(9.0));
    let (_, body) = call(&state, &cookie, &csrf, "POST", "/api/units/1/1/datapoints/5202", Some(json!({ "value": 12.5 }))).await;
    assert_eq!(body["confirmed"], false, "{body}");
    let log = log_of(&state, &cookie, &csrf, "1/1", 5202).await;
    let write = log["entries"][0].clone();
    assert_eq!((write["origin"].clone(), write["username"].clone(), write["outcome"].clone()), (json!("tool"), json!("recorder"), json!("differs")), "{log}");
    assert_eq!((write["new"].clone(), write["requested"].clone()), (json!(9.0), json!(12.5)));
    assert_eq!(read_settings(&state, &recorder_login(), discovery.serial, &units).await.unwrap(), 0, "the reported value is not logged again as outside");

    // the device takes the value, but its read-back times out
    fake.add_fault(Fault { kind: FaultKind::Slow, path: Some("/1/1/datapoints/5203".into()), method: Some("GET".into()) });
    let (_, body) = call(&state, &cookie, &csrf, "POST", "/api/units/1/1/datapoints/5203", Some(json!({ "value": 2.5 }))).await;
    assert_eq!(body["confirmed"], false, "{body}");
    assert!(!body["readback_error"].is_null(), "{body}");
    fake.clear_faults();
    let log = log_of(&state, &cookie, &csrf, "1/1", 5203).await;
    let write = log["entries"][0].clone();
    assert_eq!((write["origin"].clone(), write["username"].clone(), write["outcome"].clone()), (json!("tool"), json!("recorder"), json!("readback_failed")), "{log}");
    assert_eq!((write["new"].clone(), write["requested"].clone()), (json!(2.5), json!(2.5)));
    assert_eq!(read_settings(&state, &recorder_login(), discovery.serial, &units).await.unwrap(), 0, "the value sent is the value the device holds");
    let outside = log_of(&state, &cookie, &csrf, "1/1", 5203).await["entries"].as_array().unwrap().iter().filter(|e| e["origin"] == "outside").count();
    assert_eq!(outside, 0, "no write appears as a change from outside");
    state.store.as_ref().unwrap().clear().await.unwrap();
}

#[tokio::test]
async fn a_write_missing_from_the_change_log_says_so_without_the_database_error() {
    let (_fake, state, cookie, csrf) = logged_in(&[]).await;
    let database = raw_database().await;
    sqlx::query("DROP TABLE change_log").execute(&database).await.unwrap();
    let (status, body) = call(&state, &cookie, &csrf, "POST", "/api/units/1/1/datapoints/5201", Some(json!({ "value": 23.0 }))).await;
    assert_eq!((status, body["confirmed"].as_bool(), body["change_log_failed"].as_bool()), (StatusCode::OK, Some(true), Some(true)), "{body}");
    let text = body.to_string().to_lowercase();
    assert!(!text.contains("exist") && !text.contains("relation") && !text.contains("sql"), "no database error reaches the browser: {body}");
    // the next start creates the table again
    Store::connect(&url()).await.unwrap().clear().await.unwrap();
}

#[tokio::test]
async fn a_settings_round_and_a_write_at_the_same_time_log_the_write_once() {
    let (fake, state, cookie, csrf) = logged_in(&[]).await;
    let discovery = discover_units(&state, &recorder_login()).await.unwrap();
    let units = vec![Unit::sub(1, 1)];
    read_settings(&state, &recorder_login(), discovery.serial, &units).await.unwrap();
    fake.clear_requests();
    // the round holds the settings lock while its read of 5201 waits for the slow device
    fake.add_fault(Fault { kind: FaultKind::Slow, path: Some("/1/1/datapoints/5201".into()), method: Some("GET".into()) });
    let round = {
        let (state, units, serial) = (state.clone(), units.clone(), discovery.serial);
        tokio::spawn(async move { read_settings(&state, &recorder_login(), serial, &units).await })
    };
    let arrived_5201 = || fake.arrivals().iter().filter(|(m, p)| m == "GET" && p.ends_with("/1/1/datapoints/5201")).count();
    for _ in 0..200 {
        if arrived_5201() > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(arrived_5201(), 1, "the round waits for 5201");
    assert!(fake.requests().iter().all(|r| !r.path.ends_with("/1/1/datapoints/5201")), "5201 has not answered yet");
    fake.clear_faults();
    // the write starts while the round waits for 5201, and goes on after the round stored it
    let (status, body) = call(&state, &cookie, &csrf, "POST", "/api/units/1/1/datapoints/5201", Some(json!({ "value": 23.5 }))).await;
    assert_eq!((status, body["confirmed"].as_bool()), (StatusCode::OK, Some(true)), "{body}");
    assert_eq!(round.await.unwrap().unwrap(), 0, "the round saw no change");
    let arrivals = fake.arrivals();
    let first_post = arrivals.iter().position(|(m, _)| m == "POST").expect("the write reached the device");
    let round_read = arrivals.iter().position(|(m, p)| m == "GET" && p.ends_with("/1/1/datapoints/5201")).unwrap();
    assert!(round_read < first_post, "the write waited for the round");
    let log = log_of(&state, &cookie, &csrf, "1/1", 5201).await;
    assert_eq!(log["total"], 1, "the write once, and no change from outside: {log}");
    assert_eq!((log["entries"][0]["origin"].clone(), log["entries"][0]["old"].clone(), log["entries"][0]["new"].clone()), (json!("tool"), json!(17.5), json!(23.5)));
    state.store.as_ref().unwrap().clear().await.unwrap();
}

#[tokio::test]
async fn a_database_of_version_1_0_0_opens_with_its_history() {
    let database = raw_database().await;
    for table in ["change_log", "settings_history", "operating_settings", "history_meta", "history_raw", "history_aggregate"] {
        sqlx::query(AssertSqlSafe(format!("DROP TABLE IF EXISTS {table}"))).execute(&database).await.unwrap();
    }
    // the schema and data 1.0.0 leaves behind
    for statement in [
        "CREATE TABLE history_raw (series VARCHAR(64) NOT NULL, t BIGINT NOT NULL, v DOUBLE PRECISION, PRIMARY KEY (series, t))",
        "CREATE TABLE history_aggregate (series VARCHAR(64) NOT NULL, bucket BIGINT NOT NULL, vmin DOUBLE PRECISION, vavg DOUBLE PRECISION, vmax DOUBLE PRECISION, n BIGINT NOT NULL, PRIMARY KEY (series, bucket))",
        "CREATE TABLE history_meta (name VARCHAR(64) NOT NULL PRIMARY KEY, amount BIGINT NOT NULL)",
        "INSERT INTO history_meta (name, amount) VALUES ('schema_version', 1), ('aggregated_until', 0)",
        "INSERT INTO history_raw (series, t, v) VALUES ('controller/1115', 1000, 4.5), ('controller/1115', 1060, 5.0)",
    ] {
        sqlx::query(statement).execute(&database).await.unwrap();
    }
    let store = Store::connect(&url()).await.expect("a 1.0.0 database opens");
    let history = store.history(&["controller/1115".into()], 0, 2000, 2000, None, 1000).await.unwrap();
    let values: Vec<Option<f64>> = history.series["controller/1115"].iter().map(|p| p.v).collect();
    assert_eq!(values, vec![Some(4.5), Some(5.0)], "the history of 1.0.0 stays");
    let version: i64 = sqlx::query("SELECT amount FROM history_meta WHERE name = 'schema_version'").fetch_one(&database).await.unwrap().get(0);
    assert_eq!(version, 2);
    assert!(store.observe_setting(100, "1/1", 5201, &json!(20.0)).await.unwrap().is_none(), "the settings history of 1.0.1 works");
    store.set_dialog_value(100, "RECORDER_INTERVAL", Some("10s"), "60s", "10s", "recorder").await.unwrap();
    assert_eq!(store.changes(None, None, 0).await.unwrap().1, 1, "the change log works");
    store.clear().await.unwrap();
}
