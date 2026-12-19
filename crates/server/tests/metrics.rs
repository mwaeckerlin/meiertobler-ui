//! `/metrics` against the fake SmartGuard: the bearer token, the values of a recorder round, the
//! failures, model 1004, and the web port that never serves the exposition.

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use catalogue::{Catalogue, Unit};
use http_body_util::BodyExt;
use meiertobler_ui::app::{AppState, discover_units, router};
use meiertobler_ui::device::{Credentials, DeviceError};
use meiertobler_ui::metrics::{self, CONTENT_TYPE, monitored_series};
use meiertobler_ui::recorder::sample;
use meiertobler_ui::settings::Settings;
use serde_json::{Value, json};
use smartguard_fake::{Fake, FakeConfig, start_local};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tower::ServiceExt;

const USER: &str = "recorder";
const PASSWORD: &str = "Recorder-Secret-1!";
const TOKEN: &str = "Metrics-Token-7391";

async fn start_fake() -> Fake {
    start_local(FakeConfig { username: USER.into(), password: PASSWORD.into(), tls_name: "4242".into(), slow: Duration::from_secs(5) }).await.expect("fake starts")
}

fn token_file(content: &str) -> PathBuf {
    let directory = std::env::temp_dir().join(format!("meiertobler-ui-metrics-{}", meiertobler_ui::session::random_token()));
    std::fs::create_dir_all(&directory).unwrap();
    let file = directory.join("token");
    std::fs::write(&file, content).unwrap();
    file
}

fn settings(fake: &Fake, extra: &[(&str, &str)]) -> Settings {
    let mut map: HashMap<String, String> = HashMap::new();
    map.insert("SMARTGUARD_URL".into(), format!("https://127.0.0.1:{}", fake.device_address.port()));
    map.insert("SMARTGUARD_CERT_SHA256".into(), fake.state.leaf_sha256.clone());
    map.insert("SMARTGUARD_MIN_GAP".into(), "0ms".into());
    map.insert("SMARTGUARD_TIMEOUT".into(), "2s".into());
    for (k, v) in extra {
        map.insert(k.to_string(), v.to_string());
    }
    Settings::from_lookup(|name| map.get(name).cloned()).expect("settings")
}

/// The service with metrics on port 8619 and the recorder login of the secrets.
async fn with_metrics(fake: &Fake) -> Arc<AppState> {
    let file = token_file(&format!("{TOKEN}\n"));
    let state = meiertobler_ui::build(settings(fake, &[("METRICS_PORT", "8619"), ("METRICS_TOKEN_FILE", file.to_str().unwrap())])).await.expect("the service starts");
    std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
    state.set_secrets_login(login());
    state
}

fn login() -> Credentials {
    Credentials { username: USER.into(), password: PASSWORD.into() }
}

/// One recorder round as the recorder runs it with metrics on: discovery, then every monitored series.
async fn round(state: &AppState) -> Result<usize, meiertobler_ui::recorder::RecorderError> {
    let discovery = discover_units(state, &login()).await.expect("discovery");
    let series = monitored_series(Catalogue::embedded(), &discovery.enabled());
    sample(state, &login(), discovery.serial, &series).await
}

struct Answer {
    status: StatusCode,
    content_type: String,
    authenticate: Option<String>,
    body: String,
}

async fn get(app: axum::Router, path: &str, authorization: Option<&str>) -> Answer {
    let mut request = Request::get(path);
    if let Some(value) = authorization {
        request = request.header(header::AUTHORIZATION, value);
    }
    let response = app.oneshot(request.body(Body::empty()).unwrap()).await.unwrap();
    let text = |name| response.headers().get(name).and_then(|v: &header::HeaderValue| v.to_str().ok()).map(str::to_owned);
    let (status, content_type, authenticate) = (response.status(), text(header::CONTENT_TYPE).unwrap_or_default(), text(header::WWW_AUTHENTICATE));
    let body = String::from_utf8(response.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap();
    Answer { status, content_type, authenticate, body }
}

async fn scrape(state: &Arc<AppState>) -> String {
    let answer = get(metrics::router(state.clone()), "/metrics", Some(&format!("Bearer {TOKEN}"))).await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.body);
    assert_eq!(answer.content_type, CONTENT_TYPE);
    answer.body
}

/// The value of the sample with exactly this name and these labels.
fn sample_value(text: &str, series: &str) -> Option<f64> {
    text.lines().find_map(|line| line.strip_prefix(series).and_then(|rest| rest.strip_prefix(' ')).and_then(|v| v.parse().ok()))
}

fn number(value: Option<Value>) -> Option<f64> {
    value.and_then(|v| v.as_f64().or_else(|| v.as_bool().map(|b| if b { 1.0 } else { 0.0 })))
}

#[tokio::test]
async fn the_metrics_answer_only_with_the_bearer_token() {
    let fake = start_fake().await;
    let state = with_metrics(&fake).await;
    let app = || metrics::router(state.clone());
    for authorization in [None, Some("Bearer wrong-token".to_owned()), Some(format!("Basic {TOKEN}")), Some(format!("Bearer {TOKEN}x")), Some("Bearer ".to_owned())] {
        let answer = get(app(), "/metrics", authorization.as_deref()).await;
        assert_eq!(answer.status, StatusCode::UNAUTHORIZED, "{authorization:?}");
        assert_eq!(answer.authenticate.as_deref(), Some("Bearer realm=\"meiertobler-ui metrics\""));
        assert!(!answer.body.contains("meiertobler_") && !answer.body.contains(TOKEN), "{}", answer.body);
    }
    let answer = get(app(), "/metrics", Some(&format!("Bearer {TOKEN}"))).await;
    assert_eq!((answer.status, answer.content_type.as_str()), (StatusCode::OK, CONTENT_TYPE));
    assert!(answer.body.contains("# TYPE meiertobler_poll_errors_total counter"), "{}", answer.body);
    for path in ["/", "/metrics/", "/meiertobler/metrics", "/api/units"] {
        assert_eq!(get(app(), path, Some(&format!("Bearer {TOKEN}"))).await.status, StatusCode::NOT_FOUND, "{path}");
    }
    let post = app().oneshot(Request::post("/metrics").header(header::AUTHORIZATION, format!("Bearer {TOKEN}")).body(Body::empty()).unwrap()).await.unwrap();
    assert_eq!(post.status(), StatusCode::METHOD_NOT_ALLOWED);
    // metrics off: no token is read and the router of the metrics answers nothing
    let off = meiertobler_ui::build(settings(&fake, &[])).await.unwrap();
    assert!(off.settings.metrics.is_none() && off.metrics_token.is_none());
    assert_eq!(get(metrics::router(off), "/metrics", Some(&format!("Bearer {TOKEN}"))).await.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_missing_empty_or_unusable_token_file_stops_the_start() {
    let fake = start_fake().await;
    let missing = std::env::temp_dir().join(format!("meiertobler-ui-no-token-{}", meiertobler_ui::session::random_token()));
    let error = meiertobler_ui::build(settings(&fake, &[("METRICS_PORT", "8619"), ("METRICS_TOKEN_FILE", missing.to_str().unwrap())])).await.err().expect("no token file");
    assert!(error.contains("METRICS_TOKEN_FILE") && error.contains(missing.to_str().unwrap()), "{error}");
    let default = meiertobler_ui::build(settings(&fake, &[("METRICS_PORT", "8619")])).await.err().expect("no secret at the default path");
    assert!(default.contains("/run/secrets/meiertobler_ui_metrics_token"), "{default}");
    for content in ["\n", "Metrics Token 7391\n"] {
        let file = token_file(content);
        let error = meiertobler_ui::build(settings(&fake, &[("METRICS_PORT", "8619"), ("METRICS_TOKEN_FILE", file.to_str().unwrap())])).await.err().expect("unusable token");
        assert!(error.contains("METRICS_TOKEN_FILE") && !error.contains("Token 7391"), "{error}");
        std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
    }
}

#[tokio::test]
async fn a_scrape_shows_the_values_of_the_last_round_and_sends_no_device_request() {
    let fake = start_fake().await;
    let state = with_metrics(&fake).await;
    let before = scrape(&state).await;
    assert!(before.contains("meiertobler_recorder_login_usable 1"), "{before}");
    assert!(!before.contains("meiertobler_device_reachable") && !before.contains("meiertobler_outdoor_celsius"), "no device value before the first round:\n{before}");
    for (unit, id, value) in [
        (Unit::Controller, 1115, json!(7.3)),
        (Unit::sub(1, 1), 1001, json!(41.2)),
        (Unit::sub(1007, 1), 1009, json!(36.4)),
        (Unit::sub(1007, 1), 1049, json!(3)),
        (Unit::sub(1007, 1), 1050, json!(9)),
        (Unit::sub(1007, 1), 1168, json!(17)),
        (Unit::sub(1007, 1), 1038, json!(5300)),
        (Unit::Controller, 1005, json!(true)),
        (Unit::Controller, 2053, json!(1)),
    ] {
        fake.force(unit, id, value);
    }
    round(&state).await.expect("the round reads every series");
    fake.clear_requests();
    let text = scrape(&state).await;
    assert!(fake.requests().is_empty(), "a scrape sends no device request: {:?}", fake.requests());
    let expected: [(&str, Option<f64>); 17] = [
        ("meiertobler_device_reachable", Some(1.0)),
        ("meiertobler_heating_power_watts{heat_pump=\"1\"}", Some(9000.0)),
        ("meiertobler_outdoor_celsius", Some(7.3)),
        ("meiertobler_flow_celsius{circuit=\"50\"}", Some(41.2)),
        ("meiertobler_flow_celsius{circuit=\"heat_pump_1\"}", Some(36.4)),
        ("meiertobler_actual_celsius{circuit=\"heat_pump_1\"}", Some(36.4)),
        ("meiertobler_electrical_power_watts{heat_pump=\"1\"}", Some(3000.0)),
        ("meiertobler_heat_pump_alarm_code{heat_pump=\"1\"}", Some(17.0)),
        ("meiertobler_device_error{source=\"heat_pump_1\",code=\"17\",text=\"Alarm\"}", Some(1.0)),
        ("meiertobler_device_error{source=\"controller\",code=\"1005\",text=\"Sammelstörung Prio 1 (Eingang)\"}", Some(1.0)),
        ("meiertobler_compressor_starts_total{heat_pump=\"1\"}", Some(5300.0)),
        ("meiertobler_evu_lock", Some(1.0)),
        ("meiertobler_device_errors_known", Some(1.0)),
        ("meiertobler_reading_missing{unit=\"1/2\",datapoint=\"1002\"}", Some(1.0)),
        ("meiertobler_reading_missing{unit=\"1/1\",datapoint=\"1001\"}", Some(0.0)),
        ("meiertobler_controller_mode{mode=\"auto\"}", None),
        ("meiertobler_return_celsius{circuit=\"60\"}", None),
    ];
    for (series, value) in expected {
        assert_eq!(sample_value(&text, series), value, "{series}:\n{text}");
    }
    // every other value equals the fake's datapoint: the setpoints and limits of the circuits, the hot water
    let stable: [(&str, Unit, u32, f64); 8] = [
        ("meiertobler_room_setpoint_celsius{circuit=\"50\",mode=\"heating\"}", Unit::sub(1, 1), 5201, 1.0),
        ("meiertobler_room_setpoint_celsius{circuit=\"60\",mode=\"cooling\"}", Unit::sub(1, 2), 5202, 1.0),
        ("meiertobler_flow_limit_celsius{circuit=\"50\",limit=\"design\"}", Unit::sub(1, 1), 5222, 1.0),
        ("meiertobler_flow_limit_celsius{circuit=\"60\",limit=\"min_normal\"}", Unit::sub(1, 2), 5223, 1.0),
        ("meiertobler_flow_limit_celsius{circuit=\"50\",limit=\"max\"}", Unit::sub(1, 1), 5224, 1.0),
        ("meiertobler_flow_limit_celsius{circuit=\"60\",limit=\"min_reduced\"}", Unit::sub(1, 2), 5225, 1.0),
        ("meiertobler_setpoint_celsius{circuit=\"hot_water\"}", Unit::sub(1007, 1), 1131, 1.0),
        ("meiertobler_setpoint_celsius{circuit=\"heat_pump_1\"}", Unit::sub(1007, 1), 1026, 1.0),
    ];
    for (series, unit, id, factor) in stable {
        let device = number(fake.value(unit, id)).map(|v| v * factor);
        assert!(device.is_some(), "the fake has {}/{id}", unit.key());
        assert_eq!(sample_value(&text, series), device, "{series}:\n{text}");
    }
    let mode = sample_value(&text, "meiertobler_circuit_mode{circuit=\"50\",mode=\"standby\"}");
    assert_eq!(mode, number(fake.value(Unit::sub(1, 1), 5003)).map(|v| if v == 0.0 { 1.0 } else { 0.0 }), "{text}");
    assert!(!text.contains("circuit=\"70\""), "circuit 70 is not in use:\n{text}");
    assert!(!text.contains("meiertobler_heat_pump_status") && !text.contains("meiertobler_defrost"), "model 1007 has no 1154:\n{text}");
    assert!(!text.contains("circuit=\"room\""), "{text}");
}

#[tokio::test]
async fn a_lost_connection_leaves_reachability_0_and_counts_its_cause() {
    let fake = start_fake().await;
    let state = with_metrics(&fake).await;
    round(&state).await.expect("a first round");
    fake.drop_connections(1, Some("/datapoints/1115"));
    fake.force(Unit::sub(1, 1), 1001, json!(46.0));
    round(&state).await.expect("the device identity and other datapoints still answer");
    let partial = scrape(&state).await;
    let last_poll = sample_value(&partial, "meiertobler_last_successful_poll_timestamp_seconds");
    assert!(last_poll.is_some(), "the completed round has a timestamp:\n{partial}");
    for (series, value) in [
        ("meiertobler_device_reachable", Some(1.0)),
        ("meiertobler_device_errors_known", Some(1.0)),
        ("meiertobler_poll_errors_total{reason=\"unreachable\"}", Some(1.0)),
        ("meiertobler_recorder_errors_total{source=\"device\"}", Some(0.0)),
        ("meiertobler_flow_celsius{circuit=\"50\"}", Some(46.0)),
        ("meiertobler_outdoor_celsius", None),
        ("meiertobler_reading_missing{unit=\"controller\",datapoint=\"1115\"}", None),
    ] {
        assert_eq!(sample_value(&partial, series), value, "{series}:\n{partial}");
    }

    let credentials = login();
    let discovery = discover_units(&state, &credentials).await.expect("the device still answers");
    let series = monitored_series(Catalogue::embedded(), &discovery.enabled());
    fake.drop_connections(100, None);
    let failed = sample(&state, &credentials, discovery.serial, &series).await.expect_err("the device stopped answering");
    assert!(matches!(failed, meiertobler_ui::recorder::RecorderError::Device { error: DeviceError::Unreachable { .. } }), "{failed:?}");
    let text = scrape(&state).await;
    for (series, value) in [
        ("meiertobler_device_reachable", Some(0.0)),
        ("meiertobler_device_errors_known", Some(0.0)),
        ("meiertobler_poll_errors_total{reason=\"unreachable\"}", Some(2.0)),
        ("meiertobler_poll_errors_total{reason=\"http\"}", Some(0.0)),
        ("meiertobler_recorder_errors_total{source=\"device\"}", Some(1.0)),
        ("meiertobler_last_successful_poll_timestamp_seconds", last_poll),
        ("meiertobler_flow_celsius{circuit=\"50\"}", None),
        ("meiertobler_outdoor_celsius", None),
    ] {
        assert_eq!(sample_value(&text, series), value, "{series}:\n{text}");
    }
    assert!(!text.contains("meiertobler_reading_missing"), "{text}");
    fake.drop_connections(0, None);
    round(&state).await.expect("the device answers again");
    let recovered = scrape(&state).await;
    assert_eq!(sample_value(&recovered, "meiertobler_device_reachable"), Some(1.0));
    assert!(sample_value(&recovered, "meiertobler_outdoor_celsius").is_some(), "{recovered}");
}

#[tokio::test]
async fn a_service_without_a_database_observes_the_device_and_exposes_only_service_metrics() {
    let fake = start_fake().await;
    let token = token_file(TOKEN);
    let directory = token.parent().unwrap();
    let username = directory.join("device-user");
    let password = directory.join("device-password");
    std::fs::write(&username, USER).unwrap();
    std::fs::write(&password, PASSWORD).unwrap();
    let state = meiertobler_ui::build(settings(&fake, &[
        ("METRICS_PORT", "8619"),
        ("METRICS_TOKEN_FILE", token.to_str().unwrap()),
        ("SMARTGUARD_USERNAME_FILE", username.to_str().unwrap()),
        ("SMARTGUARD_PASSWORD_FILE", password.to_str().unwrap()),
        ("RECORDER_INTERVAL", "1s"),
    ])).await;
    std::fs::remove_dir_all(directory).unwrap();
    let state = state.expect("the service starts");
    meiertobler_ui::spawn_background(state.clone());

    tokio::time::timeout(Duration::from_secs(15), async {
        while fake.arrivals().iter().filter(|(method, path)| method == "GET" && path.ends_with("/datapoints/1115")).count() < 2 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }).await.expect("the server observes the device periodically without a browser session");
    let text = scrape(&state).await;
    assert_eq!(sample_value(&text, "meiertobler_recorder_login_usable"), Some(0.0));
    assert_eq!(sample_value(&text, "meiertobler_device_reachable"), None);
    assert_eq!(sample_value(&text, "meiertobler_outdoor_celsius"), None);
    assert_eq!(sample_value(&text, "meiertobler_last_successful_poll_timestamp_seconds"), None);
}

#[tokio::test]
async fn model_1004_reports_its_status_defrosts_and_the_setpoint_of_its_mode() {
    let fake = start_fake().await;
    fake.force(Unit::Controller, 1101, json!(1004));
    fake.set_config(Unit::sub(1004, 1), json!({ "label": "Wärmepumpe", "enabled": true }));
    let pump = Unit::sub(1004, 1);
    fake.force(pump, 1154, json!(2));
    fake.force(pump, 1024, json!(5));
    fake.force(pump, 1028, json!(18.5));
    let state = with_metrics(&fake).await;
    round(&state).await.unwrap();
    fake.force(pump, 1154, json!(10));
    round(&state).await.unwrap();
    let text = scrape(&state).await;
    for (series, value) in [
        ("meiertobler_heat_pump_status{heat_pump=\"1\",status=\"defrost\"}", Some(1.0)),
        ("meiertobler_heat_pump_status{heat_pump=\"1\",status=\"heating\"}", Some(0.0)),
        ("meiertobler_defrost_active{heat_pump=\"1\"}", Some(1.0)),
        ("meiertobler_defrosts_total{heat_pump=\"1\"}", Some(1.0)),
        ("meiertobler_setpoint_celsius{circuit=\"heat_pump_1\"}", Some(18.5)),
        ("meiertobler_compressor_starts_total{heat_pump=\"1\"}", None),
    ] {
        assert_eq!(sample_value(&text, series), value, "{series}:\n{text}");
    }
    assert!(text.contains("meiertobler_compressor_running_seconds_total{heat_pump=\"1\"}"), "{text}");
}

#[tokio::test]
async fn the_web_port_never_serves_the_exposition() {
    let fake = start_fake().await;
    for base in ["/", "/meiertobler/"] {
        let file = token_file(&format!("{TOKEN}\n"));
        let state = meiertobler_ui::build(settings(&fake, &[("METRICS_PORT", "8619"), ("METRICS_TOKEN_FILE", file.to_str().unwrap()), ("BASE_PATH", base)])).await.unwrap();
        std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
        state.set_secrets_login(login());
        round(&state).await.unwrap();
        for path in ["/metrics", "/meiertobler/metrics"] {
            let answer = get(router(state.clone()), path, Some(&format!("Bearer {TOKEN}"))).await;
            assert!(!answer.content_type.contains("version=0.0.4"), "{base} {path}: {}", answer.content_type);
            assert!(!answer.body.contains("# TYPE") && !answer.body.contains("meiertobler_outdoor_celsius"), "{base} {path}: {}", answer.body);
        }
    }
}
