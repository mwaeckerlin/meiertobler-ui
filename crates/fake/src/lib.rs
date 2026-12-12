//! A SmartGuard 2.0 for tests: the documented endpoints over https with a test CA created at
//! start, Basic Auth, stored writes, a log of the received requests and switchable faults.

use axum::Json;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, Method, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get, post};
use base64::Engine;
use catalogue::{Catalogue, DataType, FIXED_UNITS, HEAT_PUMP_INSTANCES, Unit, UnitKind};
use hyper_util::rt::{TokioExecutor, TokioIo};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::io::AsyncReadExt;
use tokio::net::TcpListener;

pub const SERIAL: u64 = 42424242;
pub const GLOBAL_DEVICE_ID: u64 = 4242;
pub const FIRMWARE: &str = "1.15.4";

#[derive(Clone, Debug)]
pub struct FakeConfig {
    pub username: String,
    pub password: String,
    pub tls_name: String,
    pub slow: Duration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FaultKind {
    Unauthorized,
    NotFound,
    NotAvailable,
    ServiceUnavailable,
    Refuse,
    Slow,
    /// Delay the read following an accepted write to the same datapoint.
    SlowReadback,
}

/// A fault applies to every request whose path contains `path` and whose method is `method`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Fault {
    pub kind: FaultKind,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub method: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Received {
    pub method: String,
    pub path: String,
    pub user: Option<String>,
    pub content_type: Option<String>,
    pub body: Option<String>,
    pub status: u16,
}

struct Inner {
    values: HashMap<(Unit, u32), Value>,
    forced: HashMap<(Unit, u32), Value>,
    /// Datapoints the device answers with this status instead of a value.
    refused: HashMap<(Unit, u32), u16>,
    configs: HashMap<Unit, Value>,
    requests: Vec<Received>,
    faults: Vec<Fault>,
    drops: u32,
    /// Only connections whose request path contains this are dropped; all when `None`.
    drop_path: Option<String>,
    /// Method and path of every device request when it arrives, before any slow answer.
    arrivals: Vec<(String, String)>,
}

pub struct FakeState {
    inner: Mutex<Inner>,
    config: FakeConfig,
    started: Instant,
    pub ca_pem: String,
    pub leaf_sha256: String,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn initial_value(dp: &catalogue::Datapoint) -> Value {
    match dp.data_type {
        DataType::Boolean => Value::Bool(false),
        _ if dp.labels.is_some() => {
            let first = dp.options().first().map(|(k, _)| *k).unwrap_or(0);
            if dp.data_type == DataType::Decimal { json!(first as f64) } else { json!(first) }
        }
        DataType::Integer => json!(0),
        DataType::Decimal => match (dp.min, dp.max) {
            (Some(min), Some(max)) => json!(((min + max) / 2.0 * 2.0).round() / 2.0),
            _ => json!(20.0),
        },
    }
}

fn all_units() -> Vec<Unit> {
    let catalogue = Catalogue::embedded();
    let mut units = vec![Unit::Controller];
    units.extend(FIXED_UNITS);
    for subsystem in catalogue.heat_pump_subsystems() {
        units.extend(HEAT_PUMP_INSTANCES.map(|i| Unit::sub(subsystem, i)));
    }
    units
}

fn initial() -> Inner {
    let catalogue = Catalogue::embedded();
    let mut values = HashMap::new();
    let mut configs = HashMap::new();
    for unit in all_units() {
        for dp in catalogue.datapoints_of(unit) {
            values.insert((unit, dp.id), initial_value(dp));
        }
        configs.insert(unit, json!({ "label": "", "enabled": false }));
    }
    for (unit, label, enabled) in [
        (Unit::Controller, "SmartGuard 2.0", true),
        (Unit::sub(1, 1), "50 FBH Haus", true),
        (Unit::sub(1, 2), "60 Radiatoren", true),
        (Unit::sub(1, 3), "70", false),
        (Unit::sub(2, 1), "Heizpuffer", true),
        (Unit::sub(3, 1), "Warmwasser", true),
        (Unit::sub(4, 1), "Kühlpuffer", false),
        (Unit::sub(5, 1), "Zirkulation", true),
        (Unit::sub(1007, 1), "Panasonic", true),
    ] {
        configs.insert(unit, json!({ "label": label, "enabled": enabled }));
    }
    // values measured on the real device, firmware 1.15.4
    values.insert((Unit::Controller, 1101), json!(1007));
    values.insert((Unit::sub(1007, 1), 1114), json!(2));
    values.insert((Unit::sub(1007, 1), 1168), json!(0));
    let mut forced = HashMap::new();
    forced.insert((Unit::Controller, 2053), json!(false));
    forced.insert((Unit::sub(1, 2), 1002), json!(-273.15));
    // the measured device refuses 1106 with 416
    let mut refused = HashMap::new();
    refused.insert((Unit::Controller, 1106), 416);
    Inner { values, forced, refused, configs, requests: Vec::new(), faults: Vec::new(), drops: 0, drop_path: None, arrivals: Vec::new() }
}

fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

/// Seconds of the fake's run for one operating hour and for one cycle of the compressor counters. The default
/// runs them fast, one hour per minute, so the tests see them move; `FAKE_COUNTER_RATE=real` runs one hour per
/// hour and 2 cycles per hour, which a seeded history of the review stack continues without a jump.
fn counter_rate() -> (u64, u64) {
    if std::env::var("FAKE_COUNTER_RATE").as_deref() == Ok("real") { (3600, 1800) } else { (60, 30) }
}

impl FakeState {
    /// Values of sensors and counters change with time, so the graphs have something to draw.
    fn simulated(&self, unit: Unit, id: u32) -> Option<Value> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs_f64();
        let phase = std::f64::consts::TAU * now / 86400.0;
        let outdoor = 4.0 + 6.0 * phase.sin();
        let elapsed = self.started.elapsed().as_secs();
        let decimal = |v: f64| Some(json!(round1(v)));
        match (unit.kind(), unit, id) {
            (UnitKind::Controller, _, 1115) => decimal(outdoor),
            (UnitKind::Circuit, Unit::Sub { instance, .. }, 1001) => decimal(38.0 - 0.8 * outdoor + instance as f64),
            (UnitKind::Circuit, Unit::Sub { instance, .. }, 1002) => decimal(32.0 - 0.6 * outdoor + instance as f64),
            (UnitKind::HeatingBuffer, _, 1001) => decimal(40.0 + 3.0 * (3.0 * phase).sin()),
            (UnitKind::HotWater, _, 1001) => decimal(48.0 + 4.0 * (2.0 * phase).sin()),
            (UnitKind::CoolingBuffer, _, 1001) => decimal(18.0 + (2.0 * phase).cos()),
            (UnitKind::HeatPump, _, 1001) => decimal(outdoor + 1.0),
            (UnitKind::HeatPump, _, 1008) => decimal(30.0 + 2.0 * phase.sin()),
            (UnitKind::HeatPump, _, 1009) => decimal(35.0 + 2.0 * phase.sin()),
            (UnitKind::HeatPump, _, 1021) => decimal(47.0 + 4.0 * (2.0 * phase).sin()),
            (UnitKind::HeatPump, _, 1049) => Some(json!((11.0 + 2.0 * phase.sin()).round() as i64)),
            (UnitKind::HeatPump, _, 1050) => Some(json!((30.0 + 4.0 * phase.sin()).round() as i64)),
            (UnitKind::HeatPump, _, 1033) => Some(json!(1254 + elapsed / counter_rate().0)),
            (UnitKind::HeatPump, _, 1038) => Some(json!(5237 + elapsed / counter_rate().1)),
            _ => None,
        }
    }

    fn read(&self, unit: Unit, id: u32) -> Option<Value> {
        let inner = self.inner.lock().expect("fake lock");
        if let Some(value) = inner.forced.get(&(unit, id)) {
            return Some(value.clone());
        }
        let stored = inner.values.get(&(unit, id))?.clone();
        drop(inner);
        Some(self.simulated(unit, id).unwrap_or(stored))
    }

    /// Whether the connection of a request for `path` is to be dropped; counts the drop.
    fn take_drop(&self, path: &str) -> bool {
        let mut inner = self.inner.lock().expect("fake lock");
        let matches = inner.drop_path.as_deref().is_none_or(|p| path.contains(p));
        if inner.drops > 0 && matches {
            inner.drops -= 1;
            true
        } else {
            false
        }
    }

    fn fault(&self, method: &Method, path: &str) -> Option<FaultKind> {
        let inner = self.inner.lock().expect("fake lock");
        inner
            .faults
            .iter()
            .filter(|f| {
                f.path.as_deref().is_none_or(|p| path.contains(p))
                    && f.method.as_deref().is_none_or(|m| m.eq_ignore_ascii_case(method.as_str()))
            })
            .find_map(|f| match f.kind {
                FaultKind::SlowReadback => {
                    let previous = inner.requests.iter().rev().find(|r| r.path == path);
                    (method == Method::GET && previous.is_some_and(|r| r.method == "POST" && (200..300).contains(&r.status)))
                        .then_some(FaultKind::Slow)
                }
                other => Some(other),
            })
    }

    fn log(&self, received: Received) {
        self.inner.lock().expect("fake lock").requests.push(received);
    }
}

fn empty(status: StatusCode) -> Response {
    status.into_response()
}

fn user_of(headers: &HeaderMap) -> Option<(String, String)> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let encoded = value.strip_prefix("Basic ")?;
    let decoded = base64::engine::general_purpose::STANDARD.decode(encoded.trim()).ok()?;
    let text = String::from_utf8(decoded).ok()?;
    let (user, password) = text.split_once(':')?;
    Some((user.to_owned(), password.to_owned()))
}

/// JSON types the device uses where the document's examples or the measured device show them,
/// independent of the catalogue: page 8 writes 5004 as a number and 2052 as `true`.
const DEVICE_TYPES: [(Unit, u32, DataType); 2] =
    [(Unit::Controller, 2052, DataType::Boolean), (Unit::sub(1, 1), 5004, DataType::Integer)];

/// Whether the device takes a written value: the JSON type of the examples, else of the table,
/// and for numbers the range and options of the table.
fn device_accepts(unit: Unit, dp: &catalogue::Datapoint, value: &Value) -> bool {
    let circuit = |u: Unit| match u {
        Unit::Sub { subsystem: 1, .. } => Unit::sub(1, 1),
        other => other,
    };
    let expected = DEVICE_TYPES
        .iter()
        .find(|(u, id, _)| *u == circuit(unit) && *id == dp.id)
        .map(|(_, _, t)| *t)
        .unwrap_or(dp.data_type);
    let number = match expected {
        DataType::Boolean => return value.is_boolean(),
        DataType::Integer => match value.as_i64() {
            Some(i) => i as f64,
            None => return false,
        },
        DataType::Decimal => match value.as_f64() {
            Some(f) if !value.is_boolean() => f,
            _ => return false,
        },
    };
    let in_range = dp.min.is_none_or(|min| number >= min) && dp.max.is_none_or(|max| number <= max);
    let known = dp.labels.is_none() || dp.label(number as i64).is_some();
    in_range && known
}

/// The answer of the device, without auth and faults.
fn answer(state: &FakeState, method: &Method, path: &str, body: &[u8]) -> Response {
    let catalogue = Catalogue::embedded();
    let segments: Vec<&str> = path.trim_matches('/').split('/').collect();
    let get = *method == Method::GET;
    let post = *method == Method::POST;
    match segments.as_slice() {
        ["api", "v1", "system", "device", "identity"] if get => {
            Json(json!({ "deviceType": 1001, "globalDeviceId": GLOBAL_DEVICE_ID, "serialNumber": SERIAL })).into_response()
        }
        ["api", "v1", "system", "device", "versions"] if get => {
            Json(json!({ "hardware": "1.5.0", "firmware": FIRMWARE, "parameters": "1.0.0" })).into_response()
        }
        ["api", "v1", "1001", serial, rest @ ..] if *serial == SERIAL.to_string() => {
            let (unit, tail) = match rest {
                [s, i, tail @ ..] if s.parse::<u32>().is_ok() && i.parse::<u32>().is_ok() => {
                    (Unit::sub(s.parse().unwrap_or_default(), i.parse().unwrap_or_default()), tail)
                }
                tail => (Unit::Controller, tail),
            };
            let known = unit == Unit::Controller || catalogue.knows(unit);
            match tail {
                _ if !known => empty(StatusCode::NOT_FOUND),
                ["config"] if get => {
                    let config = state.inner.lock().expect("fake lock").configs.get(&unit).cloned();
                    config.map_or_else(|| empty(StatusCode::NOT_FOUND), |c| Json(c).into_response())
                }
                ["datapoints"] => empty(StatusCode::NOT_IMPLEMENTED),
                ["datapoints", id] => {
                    let Ok(id) = id.parse::<u32>() else { return empty(StatusCode::NOT_FOUND) };
                    // the controller path scheme of the Home Assistant integration (100000 + id)
                    if unit == Unit::Controller && id > 100000 {
                        return empty(StatusCode::FORBIDDEN);
                    }
                    let Some(dp) = catalogue.find(unit, id) else { return empty(StatusCode::NOT_FOUND) };
                    if get {
                        let refused = state.inner.lock().expect("fake lock").refused.get(&(unit, id)).copied();
                        if let Some(status) = refused.and_then(|s| StatusCode::from_u16(s).ok()) {
                            return empty(status);
                        }
                        return match state.read(unit, id) {
                            Some(value) => Json(json!({ "value": value })).into_response(),
                            None => empty(StatusCode::NOT_FOUND),
                        };
                    }
                    if !post {
                        return empty(StatusCode::METHOD_NOT_ALLOWED);
                    }
                    let Some(value) = serde_json::from_slice::<Value>(body).ok().and_then(|b| b.get("value").cloned()) else {
                        return empty(StatusCode::BAD_REQUEST);
                    };
                    if !dp.writable() || !device_accepts(unit, dp, &value) {
                        return empty(StatusCode::BAD_REQUEST);
                    }
                    state.inner.lock().expect("fake lock").values.insert((unit, id), value);
                    empty(StatusCode::OK)
                }
                _ => empty(StatusCode::NOT_FOUND),
            }
        }
        _ => empty(StatusCode::NOT_FOUND),
    }
}

async fn device(State(state): State<Arc<FakeState>>, method: Method, uri: Uri, headers: HeaderMap, body: Bytes) -> Response {
    let path = uri.path().to_owned();
    let user = user_of(&headers);
    let fault = state.fault(&method, &path);
    let authorized =
        user.as_ref().is_some_and(|(u, p)| *u == state.config.username && *p == state.config.password);
    // a request counts as arrived before a slow answer, so a test can act while it waits
    state.inner.lock().expect("fake lock").arrivals.push((method.to_string(), path.clone()));
    if fault == Some(FaultKind::Slow) {
        tokio::time::sleep(state.config.slow).await;
    }
    let response = if fault == Some(FaultKind::Unauthorized) || !authorized {
        (StatusCode::UNAUTHORIZED, [(header::WWW_AUTHENTICATE, "Basic realm=\"SmartGuard\"")]).into_response()
    } else if fault == Some(FaultKind::NotFound) {
        empty(StatusCode::NOT_FOUND)
    } else if fault == Some(FaultKind::NotAvailable) {
        empty(StatusCode::RANGE_NOT_SATISFIABLE)
    } else if fault == Some(FaultKind::ServiceUnavailable) {
        empty(StatusCode::SERVICE_UNAVAILABLE)
    } else if fault == Some(FaultKind::Refuse) && method == Method::POST {
        (StatusCode::BAD_REQUEST, Json(json!({ "error": "value refused" }))).into_response()
    } else {
        answer(&state, &method, &path, &body)
    };
    state.log(Received {
        method: method.to_string(),
        path,
        user: user.map(|(u, _)| u),
        content_type: headers.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).map(str::to_owned),
        body: (!body.is_empty()).then(|| String::from_utf8_lossy(&body).into_owned()),
        status: response.status().as_u16(),
    });
    response
}

#[derive(Deserialize)]
struct Forced {
    unit: String,
    id: u32,
    value: Value,
}

#[derive(Deserialize)]
struct Refused {
    unit: String,
    id: u32,
    /// The status the device answers a read with; none lets the datapoint answer again.
    #[serde(default)]
    status: Option<u16>,
}

#[derive(Deserialize)]
struct Drops {
    count: u32,
    #[serde(default)]
    path: Option<String>,
}

async fn control_trust(State(state): State<Arc<FakeState>>) -> Json<Value> {
    Json(json!({ "ca_pem": state.ca_pem, "leaf_sha256": state.leaf_sha256 }))
}

async fn control_requests(State(state): State<Arc<FakeState>>, method: Method) -> Response {
    let mut inner = state.inner.lock().expect("fake lock");
    if method == Method::DELETE {
        inner.requests.clear();
        return empty(StatusCode::NO_CONTENT);
    }
    Json(inner.requests.clone()).into_response()
}

async fn control_faults(State(state): State<Arc<FakeState>>, method: Method, body: Bytes) -> Response {
    let mut inner = state.inner.lock().expect("fake lock");
    if method == Method::DELETE {
        inner.faults.clear();
        return empty(StatusCode::NO_CONTENT);
    }
    if method != Method::POST {
        return Json(inner.faults.clone()).into_response();
    }
    match serde_json::from_slice::<Fault>(&body) {
        Ok(fault) => {
            inner.faults.push(fault);
            empty(StatusCode::NO_CONTENT)
        }
        Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}

async fn control_drop(State(state): State<Arc<FakeState>>, Json(drops): Json<Drops>) -> StatusCode {
    let mut inner = state.inner.lock().expect("fake lock");
    inner.drops = drops.count;
    inner.drop_path = drops.path;
    StatusCode::NO_CONTENT
}

async fn control_value(State(state): State<Arc<FakeState>>, Json(forced): Json<Forced>) -> Response {
    let Some(unit) = Unit::parse(&forced.unit) else { return (StatusCode::BAD_REQUEST, "unknown unit").into_response() };
    state.inner.lock().expect("fake lock").forced.insert((unit, forced.id), forced.value);
    empty(StatusCode::NO_CONTENT)
}

async fn control_status(State(state): State<Arc<FakeState>>, Json(refused): Json<Refused>) -> Response {
    let Some(unit) = Unit::parse(&refused.unit) else { return (StatusCode::BAD_REQUEST, "unknown unit").into_response() };
    let mut inner = state.inner.lock().expect("fake lock");
    match refused.status {
        Some(status) => inner.refused.insert((unit, refused.id), status),
        None => inner.refused.remove(&(unit, refused.id)),
    };
    empty(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct UnitConfig {
    unit: String,
    config: Value,
}

/// The configuration of a part, such as another heat pump model enabled after `1101` names it.
async fn control_config(State(state): State<Arc<FakeState>>, Json(change): Json<UnitConfig>) -> Response {
    let Some(unit) = Unit::parse(&change.unit) else { return (StatusCode::BAD_REQUEST, "unknown unit").into_response() };
    state.inner.lock().expect("fake lock").configs.insert(unit, change.config);
    empty(StatusCode::NO_CONTENT)
}

/// A setting changed on the panel of the device: the stored value, which a later write replaces.
async fn control_panel(State(state): State<Arc<FakeState>>, Json(change): Json<Forced>) -> Response {
    let Some(unit) = Unit::parse(&change.unit) else { return (StatusCode::BAD_REQUEST, "unknown unit").into_response() };
    state.inner.lock().expect("fake lock").values.insert((unit, change.id), change.value);
    empty(StatusCode::NO_CONTENT)
}

async fn control_value_read(State(state): State<Arc<FakeState>>, axum::extract::Path((unit, id)): axum::extract::Path<(String, u32)>) -> Response {
    let unit = Unit::parse(&unit.replace('-', "/"));
    match unit.and_then(|u| state.read(u, id)) {
        Some(value) => Json(json!({ "value": value })).into_response(),
        None => empty(StatusCode::NOT_FOUND),
    }
}

async fn control_reset(State(state): State<Arc<FakeState>>) -> StatusCode {
    *state.inner.lock().expect("fake lock") = initial();
    StatusCode::NO_CONTENT
}

pub fn control_router(state: Arc<FakeState>) -> axum::Router {
    axum::Router::new()
        .route("/_fake/health", get(|| async { "ok" }))
        .route("/_fake/trust", get(control_trust))
        .route("/_fake/requests", any(control_requests))
        .route("/_fake/faults", any(control_faults))
        .route("/_fake/drop", post(control_drop))
        .route("/_fake/values", post(control_value))
        .route("/_fake/panel", post(control_panel))
        .route("/_fake/status", post(control_status))
        .route("/_fake/config", post(control_config))
        .route("/_fake/values/{unit}/{id}", get(control_value_read))
        .route("/_fake/reset", post(control_reset))
        .with_state(state)
}

pub fn device_router(state: Arc<FakeState>) -> axum::Router {
    axum::Router::new().fallback(device).with_state(state)
}

/// The test CA and the device certificate signed by it, named like the real device.
fn certificates(tls_name: &str) -> Result<(String, Vec<u8>, Vec<u8>), String> {
    use rcgen::{BasicConstraints, CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa, KeyPair, KeyUsagePurpose};
    let error = |e: rcgen::Error| format!("test certificate: {e}");
    let mut ca_params = CertificateParams::new(Vec::<String>::new()).map_err(error)?;
    ca_params.distinguished_name.push(DnType::CountryName, "CH");
    ca_params.distinguished_name.push(DnType::OrganizationName, "MeierTobler");
    ca_params.distinguished_name.push(DnType::CommonName, "IssuingCADevices");
    ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    ca_params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign, KeyUsagePurpose::DigitalSignature];
    let ca_key = KeyPair::generate().map_err(error)?;
    let ca = ca_params.self_signed(&ca_key).map_err(error)?;
    let mut leaf_params = CertificateParams::new(Vec::<String>::new()).map_err(error)?;
    leaf_params.distinguished_name.push(DnType::CountryName, "CH");
    leaf_params.distinguished_name.push(DnType::OrganizationName, "MeierTobler");
    leaf_params.distinguished_name.push(DnType::CommonName, tls_name);
    leaf_params.is_ca = IsCa::ExplicitNoCa;
    leaf_params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    leaf_params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    let leaf_key = KeyPair::generate().map_err(error)?;
    let leaf = leaf_params.signed_by(&leaf_key, &ca, &ca_key).map_err(error)?;
    Ok((ca.pem(), leaf.der().to_vec(), leaf_key.serialize_der()))
}

/// A stream that first hands out the bytes already read from it.
struct Prefixed<S> {
    prefix: Vec<u8>,
    position: usize,
    inner: S,
}

impl<S: tokio::io::AsyncRead + Unpin> tokio::io::AsyncRead for Prefixed<S> {
    fn poll_read(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        let this = self.get_mut();
        if this.position < this.prefix.len() {
            let n = buf.remaining().min(this.prefix.len() - this.position);
            buf.put_slice(&this.prefix[this.position..this.position + n]);
            this.position += n;
            return std::task::Poll::Ready(Ok(()));
        }
        std::pin::Pin::new(&mut this.inner).poll_read(cx, buf)
    }
}

impl<S: tokio::io::AsyncWrite + Unpin> tokio::io::AsyncWrite for Prefixed<S> {
    fn poll_write(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &[u8],
    ) -> std::task::Poll<std::io::Result<usize>> {
        std::pin::Pin::new(&mut self.get_mut().inner).poll_write(cx, buf)
    }

    fn poll_flush(self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<std::io::Result<()>> {
        std::pin::Pin::new(&mut self.get_mut().inner).poll_flush(cx)
    }

    fn poll_shutdown(self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<std::io::Result<()>> {
        std::pin::Pin::new(&mut self.get_mut().inner).poll_shutdown(cx)
    }
}

pub struct Fake {
    pub state: Arc<FakeState>,
    pub device_address: SocketAddr,
    pub control_address: SocketAddr,
}

/// Serves the device on `device` (https) and the control interface on `control` (http).
pub async fn start(config: FakeConfig, device: TcpListener, control: TcpListener) -> Result<Fake, String> {
    let (ca_pem, leaf_der, key_der) = certificates(&config.tls_name)?;
    let leaf_sha256 = hex(&Sha256::digest(&leaf_der));
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let server = rustls::ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|e| format!("TLS 1.3: {e}"))?
        .with_no_client_auth()
        .with_single_cert(
            vec![rustls::pki_types::CertificateDer::from(leaf_der)],
            rustls::pki_types::PrivateKeyDer::Pkcs8(key_der.into()),
        )
        .map_err(|e| format!("device certificate: {e}"))?;
    let state = Arc::new(FakeState { inner: Mutex::new(initial()), config, started: Instant::now(), ca_pem, leaf_sha256 });
    let device_address = device.local_addr().map_err(|e| e.to_string())?;
    let control_address = control.local_addr().map_err(|e| e.to_string())?;
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(server));
    let router = device_router(state.clone());
    let accepting = state.clone();
    tokio::spawn(async move {
        loop {
            let Ok((tcp, _)) = device.accept().await else { continue };
            let acceptor = acceptor.clone();
            let router = router.clone();
            let state = accepting.clone();
            tokio::spawn(async move {
                let Ok(mut tls) = acceptor.accept(tcp).await else { return };
                // read the request line first, so a drop can apply to one path only
                let mut head = Vec::new();
                let mut buffer = [0u8; 4096];
                while !head.windows(2).any(|w| w == b"\r\n") && head.len() < 16384 {
                    match tls.read(&mut buffer).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => head.extend_from_slice(&buffer[..n]),
                    }
                }
                let line = String::from_utf8_lossy(&head);
                let path = line.split_whitespace().nth(1).unwrap_or_default().to_owned();
                if state.take_drop(&path) {
                    // close the connection without an answer
                    return;
                }
                let service = hyper_util::service::TowerToHyperService::new(router);
                let _ = hyper_util::server::conn::auto::Builder::new(TokioExecutor::new())
                    .serve_connection(TokioIo::new(Prefixed { prefix: head, position: 0, inner: tls }), service)
                    .await;
            });
        }
    });
    let control_app = control_router(state.clone());
    tokio::spawn(async move {
        let _ = axum::serve(control, control_app).await;
    });
    Ok(Fake { state, device_address, control_address })
}

/// Starts on free ports of 127.0.0.1, for tests in the same process.
pub async fn start_local(config: FakeConfig) -> Result<Fake, String> {
    let device = TcpListener::bind("127.0.0.1:0").await.map_err(|e| e.to_string())?;
    let control = TcpListener::bind("127.0.0.1:0").await.map_err(|e| e.to_string())?;
    start(config, device, control).await
}

impl Fake {
    /// Serves the same device state over plain http on a free port of 127.0.0.1.
    pub async fn serve_plain(&self) -> Result<SocketAddr, String> {
        let listener = TcpListener::bind("127.0.0.1:0").await.map_err(|e| e.to_string())?;
        let address = listener.local_addr().map_err(|e| e.to_string())?;
        let router = device_router(self.state.clone());
        tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });
        Ok(address)
    }

    pub fn requests(&self) -> Vec<Received> {
        self.state.inner.lock().expect("fake lock").requests.clone()
    }

    pub fn clear_requests(&self) {
        let mut inner = self.state.inner.lock().expect("fake lock");
        inner.requests.clear();
        inner.arrivals.clear();
    }

    /// Method and path of every device request in the order of arrival, also of those still waiting
    /// for a slow answer.
    pub fn arrivals(&self) -> Vec<(String, String)> {
        self.state.inner.lock().expect("fake lock").arrivals.clone()
    }

    pub fn add_fault(&self, fault: Fault) {
        self.state.inner.lock().expect("fake lock").faults.push(fault);
    }

    pub fn clear_faults(&self) {
        self.state.inner.lock().expect("fake lock").faults.clear();
    }

    pub fn drop_connections(&self, count: u32, path: Option<&str>) {
        let mut inner = self.state.inner.lock().expect("fake lock");
        inner.drops = count;
        inner.drop_path = path.map(str::to_owned);
    }

    pub fn force(&self, unit: Unit, id: u32, value: Value) {
        self.state.inner.lock().expect("fake lock").forced.insert((unit, id), value);
    }

    /// Changes a setting as the panel of the device does; a later write replaces it.
    pub fn panel(&self, unit: Unit, id: u32, value: Value) {
        self.state.inner.lock().expect("fake lock").values.insert((unit, id), value);
    }

    pub fn value(&self, unit: Unit, id: u32) -> Option<Value> {
        self.state.read(unit, id)
    }

    pub fn set_config(&self, unit: Unit, config: Value) {
        self.state.inner.lock().expect("fake lock").configs.insert(unit, config);
    }
}
