//! The backend against the fake SmartGuard over real TLS: trust, login, sessions, reads,
//! validated writes with read-back, every device failure and the recorder.

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use catalogue::Unit;
use http_body_util::BodyExt;
use meiertobler_ui::app::{AppState, IDENTITY_PATH, VERSIONS_PATH, discover, router};
use meiertobler_ui::device::{Credentials, Device, DeviceError};
use meiertobler_ui::recorder::Store;
use meiertobler_ui::settings::Settings;
use meiertobler_ui::trust::{DeviceTrust, fingerprint, hex};
use serde_json::{Value, json};
use smartguard_fake::{Fake, FakeConfig, Fault, FaultKind, start_local};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tower::ServiceExt;

const USER: &str = "installer";
const PASSWORD: &str = "Correct-Horse-42!";
const SERIAL: u64 = 42424242;

fn credentials() -> Credentials {
    Credentials { username: USER.into(), password: PASSWORD.into() }
}

async fn start_fake() -> Fake {
    start_local(FakeConfig {
        username: USER.into(),
        password: PASSWORD.into(),
        tls_name: "4242".into(),
        slow: Duration::from_secs(5),
    })
    .await
    .expect("fake starts")
}

fn settings(fake: &Fake, extra: &[(&str, &str)]) -> Settings {
    let mut map: HashMap<String, String> = HashMap::new();
    map.insert("SMARTGUARD_URL".into(), format!("https://127.0.0.1:{}", fake.device_address.port()));
    map.insert("SMARTGUARD_CERT_SHA256".into(), fake.state.leaf_sha256.clone());
    map.insert("SMARTGUARD_MIN_GAP".into(), "0ms".into());
    map.insert("SMARTGUARD_TIMEOUT".into(), "2s".into());
    for (k, v) in extra {
        if v.is_empty() {
            map.remove(*k);
        } else {
            map.insert(k.to_string(), v.to_string());
        }
    }
    Settings::from_lookup(|name| map.get(name).cloned()).expect("settings")
}

fn state_with(settings: Settings, store: Option<Store>) -> Arc<AppState> {
    let trust = DeviceTrust::new(settings.cert_sha256);
    let device = Device::new(&settings.device_url, trust, settings.operating.device_timeout, settings.operating.min_gap).expect("device");
    Arc::new(AppState::new(settings, device, store))
}

struct Client {
    state: Arc<AppState>,
    cookie: Option<String>,
    csrf: Option<String>,
}

impl Client {
    fn new(state: Arc<AppState>) -> Client {
        Client { state, cookie: None, csrf: None }
    }

    async fn call(&self, method: &str, path: &str, body: Option<Value>, csrf: bool) -> (StatusCode, Value, Option<String>) {
        let mut request = Request::builder().method(method).uri(path);
        if let Some(cookie) = &self.cookie {
            request = request.header(header::COOKIE, cookie);
        }
        if csrf {
            if let Some(token) = &self.csrf {
                request = request.header("x-csrf-token", token);
            }
        }
        let request = match body {
            Some(body) => request.header(header::CONTENT_TYPE, "application/json").body(Body::from(body.to_string())),
            None => request.body(Body::empty()),
        }
        .unwrap();
        let response = router(self.state.clone()).oneshot(request).await.unwrap();
        let status = response.status();
        let set_cookie = response.headers().get(header::SET_COOKIE).map(|v| v.to_str().unwrap().to_owned());
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, value, set_cookie)
    }

    async fn login(&mut self, password: &str) -> (StatusCode, Value) {
        let (status, body, cookie) =
            self.call("POST", "/api/login", Some(json!({ "username": USER, "password": password })), false).await;
        if let Some(cookie) = cookie {
            self.cookie = cookie.split(';').next().map(str::to_owned);
        }
        self.csrf = body.get("csrf").and_then(Value::as_str).map(str::to_owned);
        (status, body)
    }

    async fn read(&self, path: &str) -> axum::response::Response {
        let request = Request::get(path).header(header::COOKIE, self.cookie.as_ref().unwrap()).body(Body::empty()).unwrap();
        router(self.state.clone()).oneshot(request).await.unwrap()
    }
}

fn code(body: &Value) -> &str {
    body["code"].as_str().unwrap_or_default()
}

#[tokio::test]
async fn export_job_reports_real_device_observations_before_its_attachment_is_ready() {
    let fake = start_fake().await;
    let state = state_with(settings(&fake, &[("SMARTGUARD_MIN_GAP", "10ms")]), None);
    let mut client = Client::new(state.clone());
    assert_eq!(client.login(PASSWORD).await.0, StatusCode::OK);
    let request = Request::post("/api/export/jobs").header(header::COOKIE, client.cookie.as_ref().unwrap())
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from(format!("areas=current&csrf={}", client.csrf.as_ref().unwrap()))).unwrap();
    let response = router(state.clone()).oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::ACCEPTED);
    let mut observed_total = None;
    let ready = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let progress = client.call("GET", "/api/export/jobs", None, false).await.1;
            assert_ne!(progress["state"], "failed", "{progress}");
            if progress["phase"] == "device" && progress["completed"].as_u64().unwrap() > 0 {
                let total = progress["total"].as_u64().unwrap();
                assert!(progress["completed"].as_u64().unwrap() <= total);
                observed_total = Some(total);
            }
            if progress["state"] == "ready" { break progress; }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }).await.expect("the fake answers all selected datapoints");
    let file = format!("/api/export/jobs/{}/file", ready["id"].as_str().unwrap());
    let (status, data, _) = client.call("GET", &file, None, false).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(observed_total.expect("live device progress"), data["current"]["observations"].as_array().unwrap().len() as u64);
}

#[tokio::test]
async fn export_job_survives_navigation_and_exposes_progress_only_to_its_session() {
    let fake = start_fake().await;
    let state = state_with(settings(&fake, &[]), None);
    let mut owner = Client::new(state.clone());
    let mut other = Client::new(state.clone());
    assert_eq!(owner.login(PASSWORD).await.0, StatusCode::OK);
    assert_eq!(other.login(PASSWORD).await.0, StatusCode::OK);
    let post = |token: String| {
        let req = Request::post("/api/export/jobs")
            .header(header::COOKIE, owner.cookie.as_ref().unwrap())
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from(format!("areas=config,series&csrf={token}"))).unwrap();
        router(state.clone()).oneshot(req)
    };
    assert_eq!(post("wrong".into()).await.unwrap().status(), StatusCode::FORBIDDEN);
    let permit = state.export_slots.clone().acquire_owned().await.unwrap();
    let queued = post(owner.csrf.clone().unwrap()).await.unwrap();
    assert_eq!(queued.status(), StatusCode::ACCEPTED);
    let started: Value = serde_json::from_slice(&queued.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(started["state"], "waiting");
    assert_eq!(started["created"], true);
    assert_eq!(started["refused"], json!(["series"]));
    let file_path = format!("/api/export/jobs/{}/file", started["id"].as_str().unwrap());
    let duplicate = post(owner.csrf.clone().unwrap()).await.unwrap();
    let duplicate: Value = serde_json::from_slice(&duplicate.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(duplicate["id"], started["id"]);
    assert_eq!(duplicate["created"], false);
    assert_eq!(other.call("GET", "/api/export/jobs", None, false).await.1["state"], "idle");
    assert_eq!(other.call("GET", &file_path, None, false).await.0, StatusCode::NOT_FOUND);
    drop(permit);
    let ready = tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let progress = owner.call("GET", "/api/export/jobs", None, false).await.1;
            assert_eq!(progress["id"], started["id"]);
            assert_ne!(progress["state"], "failed", "{progress}");
            if progress["state"] == "ready" { break progress; }
            tokio::task::yield_now().await;
        }
    }).await.expect("the export completes before the test deadline");
    assert!(ready["bytes"].as_u64().unwrap() > 0);
    assert_eq!(owner.call("HEAD", &file_path, None, false).await.0, StatusCode::OK);
    assert_eq!(owner.call("GET", "/api/export/jobs", None, false).await.1["phase"], "complete");
    let get_file = || {
        let req = Request::get(&file_path).header(header::COOKIE, owner.cookie.as_ref().unwrap()).body(Body::empty()).unwrap();
        router(state.clone()).oneshot(req)
    };
    let abandoned = get_file().await.unwrap();
    assert_eq!(abandoned.status(), StatusCode::OK);
    assert_eq!(owner.call("GET", "/api/export/jobs", None, false).await.1["state"], "downloading");
    assert_eq!(get_file().await.unwrap().status(), StatusCode::CONFLICT);
    drop(abandoned);
    assert_eq!(owner.call("GET", "/api/export/jobs", None, false).await.1["phase"], "interrupted");
    let response = get_file().await.unwrap();
    assert_eq!(response.headers()[header::CONTENT_LENGTH].to_str().unwrap(), ready["bytes"].to_string());
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let exported: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(exported["integrity"]["complete"], true);
    assert_eq!(owner.call("GET", "/api/export/jobs", None, false).await.1["state"], "downloaded");
}

#[tokio::test]
async fn a_stale_export_request_cannot_replace_a_file_another_tab_has_just_prepared() {
    async fn submit(client: &Client, areas: &str, previous: Option<&str>) -> Value {
        let mut body = format!("areas={areas}&csrf={}", client.csrf.as_ref().unwrap());
        if let Some(id) = previous { body.push_str(&format!("&previous={id}")); }
        let request = Request::post("/api/export/jobs")
            .header(header::COOKIE, client.cookie.as_ref().unwrap())
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded").body(Body::from(body)).unwrap();
        let answer = router(client.state.clone()).oneshot(request).await.unwrap();
        assert_eq!(answer.status(), StatusCode::ACCEPTED);
        serde_json::from_slice(&answer.into_body().collect().await.unwrap().to_bytes()).unwrap()
    }
    let fake = start_fake().await;
    let mut client = Client::new(state_with(settings(&fake, &[]), None));
    assert_eq!(client.login(PASSWORD).await.0, StatusCode::OK);
    let first = submit(&client, "config", Some("previous-file-already-expired")).await;
    assert_eq!(first["created"], true);
    let first_id = first["id"].as_str().unwrap();
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let status = client.call("GET", "/api/export/jobs", None, false).await.1;
            assert_ne!(status["state"], "failed", "{status}");
            if status["state"] == "ready" { break; }
            tokio::task::yield_now().await;
        }
    }).await.expect("the first tab has a complete file");
    for previous in [None, Some("another-file")] {
        let joined = submit(&client, "current", previous).await;
        assert_eq!(joined["created"], false);
        assert_eq!(joined["id"], first_id);
        assert_eq!(joined["areas"], json!(["config"]));
    }
    let file = format!("/api/export/jobs/{first_id}/file");
    assert_eq!(client.call("GET", &file, None, false).await.1["integrity"]["complete"], true);
    let stale = submit(&client, "config", None).await;
    assert_eq!(stale["state"], "downloaded");
    assert_eq!(stale["created"], false);
    let next = submit(&client, "config", Some(first_id)).await;
    assert_eq!(next["created"], true);
    assert_ne!(next["id"], first_id);
    assert_eq!(client.call("GET", &file, None, false).await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn the_fingerprint_must_match_exactly() {
    let fake = start_fake().await;
    let mut client = Client::new(state_with(settings(&fake, &[]), None));
    assert_eq!(client.login(PASSWORD).await.0, StatusCode::OK);
    let wrong_pin = settings(&fake, &[("SMARTGUARD_CERT_SHA256", &hex(&fingerprint(b"other")))]);
    let mut client = Client::new(state_with(wrong_pin, None));
    let (status, body) = client.login(PASSWORD).await;
    assert_eq!((status, code(&body)), (StatusCode::BAD_GATEWAY, "tls_trust"), "{body}");
}

#[tokio::test]
async fn without_a_fingerprint_every_certificate_is_trusted() {
    // the certificate of the fake comes from a CA that no client knows
    let fake = start_fake().await;
    let open = settings(&fake, &[("SMARTGUARD_CERT_SHA256", "")]);
    assert_eq!(open.cert_sha256, None);
    let state = meiertobler_ui::build(open).await.expect("the service starts without a certificate setting");
    let mut client = Client::new(state);
    assert_eq!(client.login(PASSWORD).await.0, StatusCode::OK);
    assert_eq!(client.call("GET", "/api/session", None, false).await.0, StatusCode::OK);
    // a variable of the removed CA option has no effect
    let removed = settings(
        &fake,
        &[("SMARTGUARD_CERT_SHA256", ""), ("SMARTGUARD_CA_FILE", "/unused"), ("SMARTGUARD_TLS_NAME", "6152")],
    );
    assert_eq!(removed.removed_variables, vec!["SMARTGUARD_CA_FILE", "SMARTGUARD_TLS_NAME"]);
    let mut client = Client::new(meiertobler_ui::build(removed).await.expect("a removed variable does not stop the start"));
    assert_eq!(client.login(PASSWORD).await.0, StatusCode::OK);
}

#[tokio::test]
async fn an_http_address_works_and_the_fingerprint_has_no_effect_there() {
    let fake = start_fake().await;
    let plain = fake.serve_plain().await.expect("plain http listener");
    let url = format!("http://127.0.0.1:{}", plain.port());
    let http = settings(&fake, &[("SMARTGUARD_URL", &url), ("SMARTGUARD_CERT_SHA256", "")]);
    let mut client = Client::new(meiertobler_ui::build(http).await.expect("an http address starts"));
    assert_eq!(client.login(PASSWORD).await.0, StatusCode::OK);
    let (status, body) = client.login("wrong").await;
    assert_eq!((status, code(&body)), (StatusCode::UNAUTHORIZED, "login_refused"), "{body}");
    // a fingerprint of another certificate changes nothing over http
    let other = settings(&fake, &[("SMARTGUARD_URL", &url), ("SMARTGUARD_CERT_SHA256", &hex(&fingerprint(b"other")))]);
    let mut client = Client::new(meiertobler_ui::build(other).await.expect("an http address starts"));
    assert_eq!(client.login(PASSWORD).await.0, StatusCode::OK);
}

#[tokio::test]
async fn login_session_cookie_logout_and_rate_limit() {
    let fake = start_fake().await;
    let state = state_with(settings(&fake, &[("LOGIN_RATE_LIMIT", "3")]), None);
    let mut client = Client::new(state.clone());
    let (status, body) = client.login("wrong").await;
    assert_eq!((status, code(&body)), (StatusCode::UNAUTHORIZED, "login_refused"));
    let (status, body, cookie) =
        client.call("POST", "/api/login", Some(json!({ "username": USER, "password": PASSWORD })), false).await;
    assert_eq!(status, StatusCode::OK);
    let cookie = cookie.expect("session cookie");
    for flag in ["HttpOnly", "Secure", "SameSite=Strict", "Path=/"] {
        assert!(cookie.contains(flag), "{cookie}");
    }
    assert_eq!(body["identity"]["serialNumber"], json!(42424242));
    assert!(!body.to_string().contains(PASSWORD));
    client.cookie = cookie.split(';').next().map(str::to_owned);
    client.csrf = body["csrf"].as_str().map(str::to_owned);
    assert_eq!(client.call("GET", "/api/session", None, false).await.0, StatusCode::OK);
    // logout needs the token
    assert_eq!(code(&client.call("POST", "/api/logout", None, false).await.1), "csrf");
    let (status, body, cleared) = client.call("POST", "/api/logout", None, true).await;
    assert_eq!((status, &body["logout_url"]), (StatusCode::OK, &Value::Null));
    assert!(cleared.unwrap().contains("Max-Age=0"));
    assert_eq!(code(&client.call("GET", "/api/session", None, false).await.1), "no_session");
    // the third attempt was the last one allowed
    let (status, body) = client.login(PASSWORD).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = client.login(PASSWORD).await;
    assert_eq!((status, code(&body)), (StatusCode::TOO_MANY_REQUESTS, "rate_limited"));
    // the device never saw the password in a log line of the fake
    assert!(fake.requests().iter().all(|r| r.user.as_deref() == Some(USER)));
}

#[tokio::test]
async fn forged_forwarded_addresses_share_the_limit() {
    let fake = start_fake().await;
    let state = state_with(settings(&fake, &[("LOGIN_RATE_LIMIT", "2"), ("CLIENT_ADDRESS_HEADER", "X-Forwarded-For")]), None);
    let attempt = |forged: &str, proxy_saw: &str| {
        Request::post("/api/login")
            .header(header::CONTENT_TYPE, "application/json")
            .header("x-forwarded-for", format!("{forged}, {proxy_saw}"))
            .body(Body::from(json!({ "username": USER, "password": "wrong" }).to_string()))
            .unwrap()
    };
    let mut statuses = Vec::new();
    for forged in ["1.1.1.1", "2.2.2.2", "3.3.3.3"] {
        statuses.push(router(state.clone()).oneshot(attempt(forged, "10.0.0.7")).await.unwrap().status());
    }
    assert_eq!(statuses, vec![StatusCode::UNAUTHORIZED, StatusCode::UNAUTHORIZED, StatusCode::TOO_MANY_REQUESTS]);
    let other = router(state.clone()).oneshot(attempt("1.1.1.1", "10.0.0.8")).await.unwrap().status();
    assert_eq!(other, StatusCode::UNAUTHORIZED, "another client behind the proxy has its own limit");
    assert_eq!(meiertobler_ui::app::forwarded_client("a, b, c", 2).as_deref(), Some("b"));
    assert_eq!(meiertobler_ui::app::forwarded_client("a", 2), None);
}

#[tokio::test]
async fn session_expires_when_idle() {
    let fake = start_fake().await;
    let state = state_with(settings(&fake, &[]), None);
    state.sessions.set_timeouts(Some(Duration::from_secs(1)), Some(Duration::from_secs(3600)));
    let mut client = Client::new(state);
    client.login(PASSWORD).await;
    assert_eq!(client.call("GET", "/api/session", None, false).await.0, StatusCode::OK);
    tokio::time::sleep(Duration::from_millis(600)).await;
    for path in [
        "/api/session?renew=false", "/api/device/identity?renew=false", "/api/device/versions?renew=false", "/api/units?renew=false",
        "/api/units/controller/config?renew=false", "/api/units/1/1/config?renew=false",
    ] {
        let (status, body, _) = client.call("GET", path, None, false).await;
        assert!(status == StatusCode::OK || code(&body) == "device_data_pending", "{path}: {status} {body}");
    }
    tokio::time::sleep(Duration::from_millis(600)).await;
    let (status, body, _) = client.call("GET", "/api/session", None, false).await;
    assert_eq!((status, code(&body)), (StatusCode::UNAUTHORIZED, "session_expired"));
}

#[tokio::test]
async fn reads_interpret_what_the_device_sends() {
    let fake = start_fake().await;
    let state = state_with(settings(&fake, &[]), None);
    let mut client = Client::new(state.clone());
    client.login(PASSWORD).await;
    let credentials = credentials();
    for (unit, id) in [(Unit::Controller, 2053), (Unit::sub(1, 2), 1002), (Unit::sub(1007, 1), 1049), (Unit::Controller, 1101)] {
        state.device.get_value(&credentials, &unit.datapoint_path(SERIAL, id)).await.unwrap();
    }
    state.device.get(&credentials, VERSIONS_PATH).await.unwrap();
    let (status, body, _) = client.call("GET", "/api/units/controller/datapoints/2053", None, false).await;
    assert_eq!(status, StatusCode::OK);
    // the device answers a boolean where the document names an integer; it stays a boolean and carries no note
    assert_eq!(body["reading"], json!({ "state": "value", "value": false, "notes": [] }));
    let (_, body, _) = client.call("GET", "/api/units/1/2/datapoints/1002", None, false).await;
    assert_eq!(body["reading"]["state"], "missing");
    let (_, body, _) = client.call("GET", "/api/units/1007/1/datapoints/1049", None, false).await;
    assert_eq!(body["reading"]["state"], "value");
    assert!(body["reading"]["value"].is_i64());
    let (_, body, _) = client.call("GET", "/api/device/versions", None, false).await;
    assert_eq!(body["firmware"], "1.15.4");
    fake.clear_requests();
    let (status, body, _) = client.call("GET", "/api/units/controller/datapoints/101001", None, false).await;
    assert_eq!((status, code(&body)), (StatusCode::NOT_FOUND, "unknown_datapoint"));
    let (status, body, _) = client.call("GET", "/api/units/1006/1/config", None, false).await;
    assert_eq!((status, code(&body)), (StatusCode::NOT_FOUND, "unknown_unit"));
    assert!(fake.requests().is_empty(), "unknown addresses never reach the device");
    // 1106 is refused with 416 on the measured device, and the answer says so
    let refused = Unit::Controller.datapoint_path(SERIAL, 1106);
    assert_eq!(state.device.get_value(&credentials, &refused).await.unwrap_err(), DeviceError::NotAvailable);
    let (status, body, _) = client.call("GET", "/api/units/controller/datapoints/1106", None, false).await;
    assert_eq!((status, code(&body), body["params"]["status"].clone()), (StatusCode::BAD_GATEWAY, "device_not_available", json!(416)));
    // the list of the page «Fehler» names it with its part and number
    let (_, listed, _) = client.call("GET", "/api/problems", None, false).await;
    assert_eq!(listed["problems"][0]["unit"], "controller");
    assert_eq!(listed["problems"][0]["id"], 1106);
    assert_eq!(listed["problems"][0]["code"], "device_not_available");
    // a datapoint the device does not offer on this installation
    fake.add_fault(Fault { kind: FaultKind::NotFound, path: Some("/datapoints/1106".into()), method: None });
    assert_eq!(state.device.get_value(&credentials, &refused).await.unwrap_err(), DeviceError::NotFound);
    let (_, body, _) = client.call("GET", "/api/units/controller/datapoints/1106", None, false).await;
    assert_eq!(code(&body), "device_not_found");
    assert_eq!(client.call("GET", "/api/units/controller/datapoints/1101", None, false).await.1["reading"]["value"], 1007);
}

#[tokio::test]
async fn units_follow_their_configuration() {
    let fake = start_fake().await;
    let state = state_with(settings(&fake, &[]), None);
    let mut client = Client::new(state.clone());
    client.login(PASSWORD).await;
    discover(&state, &credentials(), SERIAL).await.unwrap();
    let (status, body, _) = client.call("GET", "/api/units", None, false).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["heat_pump"], 1007);
    let units = body["units"].as_array().unwrap();
    assert_eq!(units.len(), 1 + 7 + 9);
    let enabled = |key: &str| units.iter().find(|u| u["key"] == key).unwrap()["config"]["enabled"].clone();
    assert_eq!(enabled("1007/1"), json!(true));
    assert_eq!(enabled("1007/2"), json!(false));
    assert_eq!(enabled("1/3"), json!(false));
    assert_eq!(units.iter().find(|u| u["key"] == "1007/1").unwrap()["config"]["label"], "Panasonic");
}

#[tokio::test]
async fn writes_are_validated_sent_and_read_back() {
    let fake = start_fake().await;
    let mut client = Client::new(state_with(settings(&fake, &[]), None));
    client.login(PASSWORD).await;
    let path = "/api/units/1/1/datapoints/5004";
    assert_eq!(code(&client.call("POST", path, Some(json!({ "value": 4 })), false).await.1), "csrf");
    fake.clear_requests();
    for (value, reason) in [(json!(6), "not_an_option"), (json!("4"), "wrong_type"), (json!(1.5), "wrong_type")] {
        let (status, body, _) = client.call("POST", path, Some(json!({ "value": value })), true).await;
        assert_eq!((status, code(&body)), (StatusCode::UNPROCESSABLE_ENTITY, "validation"));
        assert_eq!(body["params"]["reason"], reason);
    }
    let (_, body, _) = client.call("POST", "/api/units/1/1/datapoints/5201", Some(json!({ "value": 31 })), true).await;
    assert_eq!(body["params"], json!({ "reason": "above_maximum", "max": 30.0 }));
    let (_, body, _) = client.call("POST", "/api/units/controller/datapoints/1115", Some(json!({ "value": 3 })), true).await;
    assert_eq!(body["params"]["reason"], "read_only");
    assert!(fake.requests().iter().all(|r| r.method != "POST"), "a refused value never reaches the device");

    let (status, body, _) = client.call("POST", path, Some(json!({ "value": 4 })), true).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["confirmed"], true);
    assert_eq!(body["change_log_unavailable"], true, "a successful device write without a database has no durable audit entry");
    assert_eq!(body["change_log_failed"], false, "the database was not configured");
    assert_eq!(body["reading"]["value"], 4);
    let observed_at = body["observed_at"].as_str().expect("server time of the write read-back");
    let cached = client.read(path).await;
    assert_eq!(cached.status(), StatusCode::OK);
    assert_eq!(cached.headers()["x-smartguard-observed-at"], observed_at);
    let cached: Value = serde_json::from_slice(&cached.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(cached["reading"]["value"], 4);
    let post = fake.requests().into_iter().find(|r| r.method == "POST").expect("one POST");
    assert_eq!(post.path, "/api/v1/1001/42424242/1/1/datapoints/5004");
    assert_eq!(serde_json::from_str::<Value>(post.body.as_deref().unwrap()).unwrap(), json!({ "value": 4 }));
    assert_eq!(fake.value(Unit::sub(1, 1), 5004), Some(json!(4)));
    let (status, next, _) = client.call("POST", path, Some(json!({ "value": 4 })), true).await;
    assert_eq!(status, StatusCode::OK);
    let next_at = next["observed_at"].as_str().unwrap().parse::<f64>().unwrap();
    assert!(next_at > observed_at.parse::<f64>().unwrap(), "successive read-backs have distinct observation times");

    for (path, value) in [
        ("/api/units/1/1/datapoints/5201", json!(21.5)),
        ("/api/units/2/1/datapoints/3106", json!(true)),
        ("/api/units/controller/datapoints/2702", json!(3)),
    ] {
        let (status, body, _) = client.call("POST", path, Some(json!({ "value": value })), true).await;
        assert_eq!((status, &body["confirmed"]), (StatusCode::OK, &json!(true)), "{path} {body}");
    }

    fake.add_fault(Fault { kind: FaultKind::Refuse, path: Some("/5004".into()), method: Some("POST".into()) });
    let (status, body, _) = client.call("POST", path, Some(json!({ "value": 2 })), true).await;
    assert_eq!((status, code(&body)), (StatusCode::CONFLICT, "value_refused"));
    assert_eq!(body["params"]["status"], 400);
    assert_eq!(fake.value(Unit::sub(1, 1), 5004), Some(json!(4)));
}

#[tokio::test]
async fn every_writable_datapoint_writes_and_refuses_its_boundary() {
    use catalogue::{Catalogue, DataType};
    let fake = start_fake().await;
    let mut client = Client::new(state_with(settings(&fake, &[]), None));
    client.login(PASSWORD).await;
    let writable: Vec<_> = Catalogue::embedded().datapoints.iter().filter(|d| d.writable()).collect();
    assert_eq!(writable.len(), 32);
    for dp in writable {
        let unit = match dp.subsystem {
            None => "controller".to_owned(),
            Some(s) => format!("{s}/1"),
        };
        let path = format!("/api/units/{unit}/datapoints/{}", dp.id);
        let (valid, refused) = match (dp.data_type, dp.options().last(), dp.max) {
            (DataType::Boolean, _, _) => (json!(true), json!(1)),
            (_, Some((last, _)), _) => (json!(last), json!(last + 1)),
            (DataType::Integer, None, Some(max)) => (json!(max as i64), json!(max as i64 + 1)),
            (DataType::Decimal, None, Some(max)) => (json!(max), json!(max + 0.5)),
            (_, None, None) => (json!(1), json!("1")),
        };
        let (status, body, _) = client.call("POST", &path, Some(json!({ "value": valid })), true).await;
        assert_eq!((status, &body["confirmed"]), (StatusCode::OK, &json!(true)), "{path} {valid}: {body}");
        let (status, body, _) = client.call("POST", &path, Some(json!({ "value": refused })), true).await;
        assert_eq!((status, code(&body)), (StatusCode::UNPROCESSABLE_ENTITY, "validation"), "{path} {refused}: {body}");
    }
    let posts = fake.requests().iter().filter(|r| r.method == "POST").count();
    assert_eq!(posts, 32, "only the valid values reached the device");
}

#[tokio::test]
async fn ordinary_reads_only_use_the_server_snapshot() {
    let fake = start_fake().await;
    let state = state_with(settings(&fake, &[("SMARTGUARD_TIMEOUT", "4s")]), None);
    let mut first = Client::new(state.clone());
    let mut second = Client::new(state.clone());
    assert_eq!(first.login(PASSWORD).await.0, StatusCode::OK);
    assert_eq!(second.login(PASSWORD).await.0, StatusCode::OK);
    let point = "/api/units/controller/datapoints/1115";
    let device_point = Unit::Controller.datapoint_path(SERIAL, 1115);
    let paths = ["/api/device/versions", "/api/units", "/api/units/controller/config", "/api/units/1/1/config", point];
    fake.clear_requests();
    for path in paths {
        let (status, body, _) = first.call("GET", path, None, false).await;
        assert_eq!((status, code(&body)), (StatusCode::SERVICE_UNAVAILABLE, "device_data_pending"), "{path}");
    }
    assert!(fake.arrivals().is_empty(), "even a cold browser request must never query the device");

    let credentials = credentials();
    fake.force(Unit::Controller, 1115, json!(6.5));
    discover(&state, &credentials, SERIAL).await.unwrap();
    state.device.get(&credentials, VERSIONS_PATH).await.unwrap();
    state.device.get_value(&credentials, &device_point).await.unwrap();
    fake.clear_requests();
    for path in paths.into_iter().chain(["/api/device/identity"]) {
        let (a, b) = tokio::join!(first.read(path), second.read(path));
        assert_eq!(a.status(), StatusCode::OK, "{path}");
        assert_eq!(b.status(), StatusCode::OK, "{path}");
        assert_eq!(a.headers()["x-smartguard-observed-at"], b.headers()["x-smartguard-observed-at"], "{path}");
    }
    let distinct = state.sessions.create(Credentials { username: USER.into(), password: "another password".into() }, SERIAL, USER.into(), None, true);
    let third = Client { state: state.clone(), cookie: Some(format!("sid={}", distinct.id)), csrf: Some(distinct.csrf) };
    let (status, body, _) = third.call("GET", point, None, false).await;
    assert_eq!((status, code(&body)), (StatusCode::SERVICE_UNAVAILABLE, "device_data_pending"), "another device login cannot use the first login's snapshot");
    assert!(fake.arrivals().is_empty(), "the server snapshot serves both tabs without hardware requests");

    fake.add_fault(Fault { kind: FaultKind::Slow, path: Some(device_point.clone()), method: None });
    let refresh = tokio::spawn(async move { state.device.get_value(&credentials, &device_point).await });
    tokio::time::timeout(Duration::from_secs(2), async {
        while fake.arrivals().is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }).await.expect("the fake starts processing the refresh");
    let (_, value, _) = tokio::time::timeout(Duration::from_secs(1), second.call("GET", point, None, false))
        .await.expect("cached reads do not wait for the device connection");
    assert_eq!(value["reading"]["value"], 6.5);
    assert_eq!(fake.arrivals().len(), 1);
    assert!(!refresh.is_finished());
    refresh.abort();
}

#[tokio::test]
async fn background_refreshes_device_data_without_a_store_or_browser_reads() {
    let fake = start_fake().await;
    let state = state_with(settings(&fake, &[("RECORDER_INTERVAL", "1s")]), None);
    let mut client = Client::new(state.clone());
    let point = "/api/units/controller/datapoints/1115";
    let device_point = Unit::Controller.datapoint_path(SERIAL, 1115);
    let samples = || fake.arrivals().iter().filter(|(method, path)| method == "GET" && path == &device_point).count();
    fake.force(Unit::Controller, 1115, json!(6.5));
    meiertobler_ui::spawn_background(state);
    assert_eq!(client.login(PASSWORD).await.0, StatusCode::OK);
    tokio::time::timeout(Duration::from_secs(15), async {
        while samples() == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }).await.expect("the server observes the reading without browser reads");

    let initial = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let (status, body, _) = client.call("GET", point, None, false).await;
            if status == StatusCode::OK {
                break body;
            }
            assert_eq!((status, code(&body)), (StatusCode::SERVICE_UNAVAILABLE, "device_data_pending"));
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }).await.expect("the observation is available in the server cache");
    assert_eq!(initial["reading"]["value"], 6.5);

    fake.force(Unit::Controller, 1115, json!(9.5));
    let before = samples();
    tokio::time::timeout(Duration::from_secs(15), async {
        while samples() <= before {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }).await.expect("the next server refresh runs on schedule without browser reads");
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let (status, body, _) = client.call("GET", point, None, false).await;
            assert_eq!(status, StatusCode::OK, "{body}");
            if body["reading"]["value"] == 9.5 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }).await.expect("the server cache contains the changed value");
}

#[tokio::test]
async fn device_reads_keep_original_observations_during_an_outage_and_resume_afterwards() {
    let fake = start_fake().await;
    let state = state_with(settings(&fake, &[]), None);
    let mut client = Client::new(state.clone());
    let (status, login) = client.login(PASSWORD).await;
    assert_eq!(status, StatusCode::OK);
    let scope = login["cache_scope"].as_str().expect("cache namespace");
    assert_eq!(login["serial"], SERIAL);
    assert_eq!(scope.len(), 64);
    assert_eq!(client.call("GET", "/api/session", None, false).await.1["cache_scope"], scope);
    let (_, other_login) = Client::new(state.clone()).login(PASSWORD).await;
    assert_ne!(other_login["cache_scope"], scope, "each session has its own browser cache");
    let credentials = credentials();
    let point = Unit::Controller.datapoint_path(SERIAL, 1115);
    state.device.get(&credentials, VERSIONS_PATH).await.unwrap();
    discover(&state, &credentials, SERIAL).await.unwrap();
    state.device.get_value(&credentials, &point).await.unwrap();
    let paths = [
        "/api/device/identity", "/api/device/versions", "/api/units", "/api/units/1/1/config",
        "/api/units/controller/datapoints/1115",
    ];
    let mut saved = Vec::new();
    for path in paths {
        let response = client.read(path).await;
        assert_eq!(response.status(), StatusCode::OK, "{path}");
        assert_eq!(response.headers()["x-smartguard-source"], "live");
        let at = response.headers()["x-smartguard-observed-at"].to_str().unwrap().parse::<f64>().unwrap();
        let value: Value = serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes()).unwrap();
        saved.push((at, value));
    }
    let recorder_path = Unit::Controller.datapoint_path(SERIAL, 2053);
    state.device.get_value(&credentials, &recorder_path).await.expect("recorder reads the current datapoint");
    tokio::time::sleep(Duration::from_secs(1)).await;
    fake.drop_connections(100, None);
    assert!(state.device.get(&credentials, IDENTITY_PATH).await.is_err());
    for (path, (live_at, value)) in paths.into_iter().zip(saved) {
        let response = client.read(path).await;
        assert_eq!(response.status(), StatusCode::OK, "{path}");
        assert_eq!(response.headers()["x-smartguard-source"], "cache", "{path}");
        assert_eq!(response.headers()["x-smartguard-observed-at"].to_str().unwrap().parse::<f64>().unwrap(), live_at, "{path}");
        assert_eq!(serde_json::from_slice::<Value>(&response.into_body().collect().await.unwrap().to_bytes()).unwrap(), value, "{path}");
    }
    let from_recorder = client.read("/api/units/controller/datapoints/2053").await;
    assert_eq!(from_recorder.headers()["x-smartguard-source"], "cache");
    assert!(state.device.get_value(&credentials, &recorder_path).await.is_err(), "recording uses fresh data only");
    let missing = client.read("/api/units/1/1/datapoints/5004").await;
    assert_eq!(missing.status(), StatusCode::BAD_GATEWAY, "a datapoint with no observation stays unavailable");
    let (status, error) = Client::new(state.clone()).login(PASSWORD).await;
    assert_eq!((status, code(&error)), (StatusCode::BAD_GATEWAY, "device_unreachable"));
    fake.clear_requests();
    let write = "/api/units/1/1/datapoints/5004";
    let (status, body, _) = client.call("POST", write, Some(json!({"value":4})), true).await;
    assert_eq!((status, code(&body)), (StatusCode::SERVICE_UNAVAILABLE, "device_unreachable"));
    assert!(fake.requests().iter().all(|r| r.method != "POST"));
    fake.drop_connections(0, None);
    state.device.get(&credentials, IDENTITY_PATH).await.unwrap();
    assert_eq!(client.read(paths[0]).await.headers()["x-smartguard-source"], "live");
    assert_eq!(client.call("POST", write, Some(json!({"value":4})), true).await.1["confirmed"], true);
    fake.add_fault(Fault { kind: FaultKind::NotFound, path: Some("/1115".into()), method: None });
    assert_eq!(state.device.get_value(&credentials, &point).await.unwrap_err(), DeviceError::NotFound);
    assert_eq!(code(&client.call("GET", paths[4], None, false).await.1), "device_not_found");
    fake.clear_faults();
    fake.drop_connections(1, Some("/1115"));
    assert!(state.device.get_value(&credentials, &point).await.is_err());
    assert_eq!(code(&client.call("GET", paths[4], None, false).await.1), "device_unreachable");
    fake.add_fault(Fault { kind: FaultKind::Unauthorized, path: Some("/versions".into()), method: None });
    assert_eq!(state.device.get(&credentials, VERSIONS_PATH).await.unwrap_err(), DeviceError::Unauthorized);
    assert_eq!(client.call("GET", paths[1], None, false).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(client.call("GET", paths[0], None, false).await.0, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn failure_of_one_datapoint_leaves_other_reads_and_writes_available() {
    let fake = start_fake().await;
    let state = state_with(settings(&fake, &[("SMARTGUARD_TIMEOUT", "1s")]), None);
    let mut client = Client::new(state.clone());
    client.login(PASSWORD).await;
    let point = "/api/units/controller/datapoints/1115";
    let device_point = Unit::Controller.datapoint_path(SERIAL, 1115);
    let credentials = credentials();
    state.device.get_value(&credentials, &device_point).await.unwrap();
    state.device.get(&credentials, VERSIONS_PATH).await.unwrap();
    let (_, original, _) = client.call("GET", point, None, false).await;
    fake.add_fault(Fault { kind: FaultKind::Slow, path: Some("/1115".into()), method: None });
    assert_eq!(state.device.get_value(&credentials, &device_point).await.unwrap_err(), DeviceError::Timeout { seconds: 1.0 });
    let timeout = client.read(point).await;
    assert_eq!(timeout.headers()["x-smartguard-error"], "device_timeout");
    assert_eq!(timeout.headers()["x-smartguard-timeout-seconds"], "1");
    let (slow, other) = tokio::join!(
        client.call("GET", point, None, false),
        client.call("GET", "/api/device/versions", None, false)
    );
    assert_eq!(slow.1, original);
    assert_eq!(other.1["firmware"], "1.15.4");
    assert_eq!(client.read("/api/device/versions").await.headers()["x-smartguard-source"], "live");
    let write = client.call("POST", "/api/units/1/1/datapoints/5004", Some(json!({"value":4})), true).await;
    assert_eq!(write.1["confirmed"], true);
    fake.clear_faults();
    let control = format!("http://{}/_fake/status", fake.control_address);
    reqwest::Client::new().post(&control).json(&json!({"unit":"controller","id":1115,"status":503}))
        .send().await.unwrap().error_for_status().unwrap();
    assert_eq!(state.device.get_value(&credentials, &device_point).await.unwrap_err(), DeviceError::Status { status: 503 });
    let fault = client.call("GET", point, None, false).await;
    assert_eq!(code(&fault.1), "device_status");
    assert_eq!(fault.1["params"]["status"], 503);
    fake.drop_connections(1, Some("/1115"));
    assert!(state.device.get_value(&credentials, &device_point).await.is_err());
    assert_eq!(client.call("GET", point, None, false).await.1, original);
}

#[tokio::test]
async fn a_session_for_a_replaced_device_cannot_read_or_write_the_new_installation() {
    let fake = start_fake().await;
    let state = state_with(settings(&fake, &[]), None);
    let credentials = credentials();
    state.device.get(&credentials, IDENTITY_PATH).await.unwrap();
    let old_path = Unit::sub(1, 1).datapoint_path(99, 5004);
    assert!(matches!(state.device.post_value(&credentials, 99, &old_path, &json!(4)).await, Err(DeviceError::InvalidResponse { .. })));
    let old = state.sessions.create(credentials, 99, USER.into(), None, true);
    let client = Client { state, cookie: Some(format!("sid={}", old.id)), csrf: Some(old.csrf) };
    let identity = client.call("GET", "/api/device/identity", None, false).await;
    assert_eq!((identity.0, code(&identity.1)), (StatusCode::UNAUTHORIZED, "no_session"));
    let session = client.call("GET", "/api/session", None, false).await;
    assert_eq!(session.0, StatusCode::UNAUTHORIZED);
    let write = client.call("POST", "/api/units/1/1/datapoints/5004", Some(json!({"value":4})), true).await;
    assert_eq!(write.0, StatusCode::UNAUTHORIZED);
    assert!(fake.requests().iter().all(|r| r.method != "POST"));
}

#[tokio::test]
async fn device_failures_are_told_apart() {
    let fake = start_fake().await;
    let state = state_with(settings(&fake, &[("SMARTGUARD_TIMEOUT", "1s")]), None);
    let mut client = Client::new(state.clone());
    client.login(PASSWORD).await;
    let read = "/api/units/controller/datapoints/1115";
    let other = "/api/units/controller/datapoints/1101";
    let device_point = Unit::Controller.datapoint_path(SERIAL, 1115);
    let credentials = credentials();
    state.device.get_value(&credentials, &Unit::Controller.datapoint_path(SERIAL, 1101)).await.unwrap();

    fake.add_fault(Fault { kind: FaultKind::Slow, path: Some("/1115".into()), method: None });
    let started = Instant::now();
    assert_eq!(state.device.get_value(&credentials, &device_point).await.unwrap_err(), DeviceError::Timeout { seconds: 1.0 });
    let (status, body, _) = client.call("GET", read, None, false).await;
    assert_eq!((status, code(&body)), (StatusCode::GATEWAY_TIMEOUT, "device_timeout"));
    assert!(started.elapsed() < Duration::from_secs(4));
    fake.clear_faults();

    fake.drop_connections(1, Some("/datapoints/1115"));
    assert!(state.device.get_value(&credentials, &device_point).await.is_err());
    assert_eq!(client.call("GET", other, None, false).await.0, StatusCode::OK, "a drop for one path leaves the others");
    let (status, body, _) = client.call("GET", read, None, false).await;
    assert_eq!((status, code(&body)), (StatusCode::BAD_GATEWAY, "device_unreachable"), "{body}");
    state.device.get_value(&credentials, &device_point).await.unwrap();
    assert_eq!(client.call("GET", read, None, false).await.0, StatusCode::OK);

    fake.add_fault(Fault { kind: FaultKind::Unauthorized, path: None, method: None });
    assert_eq!(state.device.get(&credentials, IDENTITY_PATH).await.unwrap_err(), DeviceError::Unauthorized);
    let (status, body, _) = client.call("GET", read, None, false).await;
    assert_eq!((status, code(&body)), (StatusCode::UNAUTHORIZED, "device_login_refused"));
    for later in ["/api/session", other, read, "/api/changes/latest?unit=controller"] {
        let (status, body, _) = client.call("GET", later, None, false).await;
        assert_eq!((status, code(&body)), (StatusCode::UNAUTHORIZED, "device_login_refused"), "{later}: a 401 ends the session, and every request after it names the refusal");
    }
    fake.clear_faults();

    let closed = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = closed.local_addr().unwrap().port();
    drop(closed);
    let down = settings(&fake, &[("SMARTGUARD_URL", &format!("https://127.0.0.1:{port}"))]);
    let mut client = Client::new(state_with(down, None));
    let (status, body) = client.login(PASSWORD).await;
    assert_eq!((status, code(&body)), (StatusCode::BAD_GATEWAY, "device_unreachable"));
}

#[tokio::test]
async fn requests_are_paced_one_at_a_time() {
    let fake = start_fake().await;
    let state = state_with(settings(&fake, &[("SMARTGUARD_MIN_GAP", "150ms")]), None);
    let credentials = credentials();
    let started = Instant::now();
    state.device.get(&credentials, IDENTITY_PATH).await.unwrap();
    let point = Unit::Controller.datapoint_path(SERIAL, 1115);
    let read = || state.device.get_value(&credentials, &point);
    let (a, b, c, d) = tokio::join!(read(), read(), read(), read());
    assert!([a, b, c, d].iter().all(Result::is_ok));
    assert!(started.elapsed() >= Duration::from_millis(4 * 150), "{:?}", started.elapsed());
}

#[tokio::test]
async fn a_shorter_gap_applies_to_a_waiting_request() {
    let fake = start_fake().await;
    let state = state_with(settings(&fake, &[]), None);
    let credentials = credentials();
    state.device.get(&credentials, IDENTITY_PATH).await.expect("first request");
    // a gap of a day: the next request waits in front of the device
    let timeout = state.device.timing().0;
    state.device.set_timing(timeout, Duration::from_secs(86_400));
    let waiting = {
        let state = state.clone();
        let credentials = credentials.clone();
        tokio::spawn(async move { state.device.get(&credentials, IDENTITY_PATH).await })
    };
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!waiting.is_finished(), "the request waits out the gap");
    let changed = Instant::now();
    state.device.set_timing(timeout, Duration::ZERO);
    let answer = tokio::time::timeout(Duration::from_secs(3), waiting).await.expect("the shorter gap applies at once").unwrap();
    assert!(answer.is_ok(), "{answer:?}");
    assert!(changed.elapsed() < Duration::from_secs(3));
}

#[tokio::test]
async fn base_path_and_cookie_flags() {
    let fake = start_fake().await;
    let mut client = Client::new(state_with(settings(&fake, &[]), None));
    let (_, _, cookie) = client.call("POST", "/api/login", Some(json!({ "username": USER, "password": PASSWORD })), false).await;
    let cookie = cookie.unwrap();
    assert!(cookie.contains("; Secure") && cookie.contains("Path=/;"), "{cookie}");
    client.login(PASSWORD).await;

    let state = state_with(settings(&fake, &[("BASE_PATH", "/meiertobler"), ("SESSION_COOKIE_SECURE", "false")]), None);
    let mut client = Client::new(state);
    let (status, _, cookie) =
        client.call("POST", "/meiertobler/api/login", Some(json!({ "username": USER, "password": PASSWORD })), false).await;
    assert_eq!(status, StatusCode::OK);
    let cookie = cookie.unwrap();
    assert!(!cookie.contains("Secure") && cookie.contains("Path=/meiertobler/;"), "{cookie}");
    client.cookie = cookie.split(';').next().map(str::to_owned);
    assert_eq!(client.call("GET", "/meiertobler/api/session", None, false).await.0, StatusCode::OK);
    assert_eq!(client.call("GET", "/api/session", None, false).await.0, StatusCode::NOT_FOUND);
    assert_eq!(client.call("GET", "/meiertobler/api/auth", None, false).await.1["mode"], "device");
    // the page at the prefix itself, where the browser lands after a sign-in, and below it
    for uri in ["/meiertobler/", "/meiertobler/?login_error=oidc_state", "/meiertobler", "/meiertobler/unit/1/1"] {
        let request = Request::builder().uri(uri).body(Body::empty()).unwrap();
        let response = router(client.state.clone()).oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{uri}");
        let html = String::from_utf8(response.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap();
        assert!(html.contains("<base href=\"/meiertobler/\">"), "{uri}: {html}");
    }
}

#[tokio::test]
async fn oidc_mode_disables_the_form_and_refuses_a_foreign_state() {
    let fake = start_fake().await;
    let directory = std::env::temp_dir().join(format!("meiertobler-ui-oidc-{}", meiertobler_ui::session::random_token()));
    std::fs::create_dir_all(&directory).unwrap();
    let secret = directory.join("secret");
    std::fs::write(&secret, "client-secret\n").unwrap();
    let mut s = settings(&fake, &[]);
    s.public_url = Some("http://127.0.0.1:1".into());
    s.oidc = Some(meiertobler_ui::settings::OidcSettings {
        issuer: "http://127.0.0.1:1/application/o/meiertobler/".into(),
        client_id: "meiertobler".into(),
        client_secret_file: secret,
        scopes: "openid profile email".into(),
        required_group: None,
        admin_group: None,
        jwks_file: None,
    });
    let oidc = meiertobler_ui::oidc::Oidc::new(s.oidc.clone().unwrap(), "http://127.0.0.1:1", "/").unwrap();
    let trust = DeviceTrust::new(s.cert_sha256);
    let device = Device::new(&s.device_url, trust, s.operating.device_timeout, s.operating.min_gap).unwrap();
    let mut state = AppState::new(s, device, None);
    state.oidc = Some(oidc);
    let mut client = Client::new(Arc::new(state));
    assert_eq!(client.call("GET", "/api/auth", None, false).await.1["mode"], "oidc");
    let (status, body) = client.login(PASSWORD).await;
    assert_eq!((status, code(&body)), (StatusCode::FORBIDDEN, "login_disabled"));
    let request = Request::builder().uri("/auth/callback?code=x&state=forged").body(Body::empty()).unwrap();
    let response = router(client.state.clone()).oneshot(request).await.unwrap();
    let html = String::from_utf8(response.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap();
    assert!(html.contains("login_error=oidc_state"), "{html}");
    let request = Request::builder().uri("/auth/login").body(Body::empty()).unwrap();
    let response = router(client.state.clone()).oneshot(request).await.unwrap();
    let html = String::from_utf8(response.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap();
    assert!(html.contains("login_error=oidc_unreachable"), "an unreachable provider is named: {html}");
    std::fs::remove_dir_all(&directory).unwrap();
}

#[tokio::test]
async fn history_without_recorder_is_inactive() {
    let fake = start_fake().await;
    let state = state_with(settings(&fake, &[]), None);
    let url = "/api/history?series=controller/1115&from=0&to=10";
    assert_eq!(Client::new(state.clone()).call("GET", url, None, false).await.0, StatusCode::UNAUTHORIZED);
    let mut client = Client::new(state);
    client.login(PASSWORD).await;
    let (status, body, _) = client.call("GET", url, None, false).await;
    assert_eq!((status, &body["active"]), (StatusCode::OK, &json!(false)));
    let (_, body, _) = client.call("GET", "/api/recorder", None, false).await;
    assert_eq!(body["active"], false);
    let (status, body, _) = client.call("GET", "/api/history?series=controller/9&from=0&to=10", None, false).await;
    assert_eq!((status, code(&body)), (StatusCode::NOT_FOUND, "unknown_datapoint"));
}
