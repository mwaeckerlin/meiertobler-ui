//! The HTTP interface of the browser: login, the proxy toward the SmartGuard, the history and
//! the embedded frontend. The browser never talks to the device.

use crate::device::{Credentials, Device, DeviceError};
use crate::error::ApiError;
use crate::oidc::Oidc;
use crate::operating::Operating;
use crate::recorder::{RecorderStatus, Store, WriteOutcome, unix_now};
use std::collections::BTreeMap;
use crate::session::{Active, Lookup, RateLimit, Sessions};
use crate::settings::Settings;
use axum::extract::{ConnectInfo, FromRequestParts, Path, Query, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use catalogue::graphs::Series;
use catalogue::{Catalogue, FIXED_UNITS, HEAT_PUMP_IDENTIFICATION, HEAT_PUMP_INSTANCES, Reading, Unit, interpret, validate};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::Digest;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

pub const IDENTITY_PATH: &str = "/api/v1/system/device/identity";
pub const VERSIONS_PATH: &str = "/api/v1/system/device/versions";
pub const SESSION_COOKIE: &str = "sid";
pub const FLOW_COOKIE: &str = "oidc_flow";
pub const CSRF_HEADER: &str = "x-csrf-token";

pub struct AppState {
    pub settings: Settings,
    pub device: Device,
    pub sessions: Sessions,
    pub rate: RateLimit,
    pub store: Option<Store>,
    pub recorder_status: Mutex<RecorderStatus>,
    /// Sign-in through OpenID Connect; without it the user logs in with the SmartGuard login.
    pub oidc: Option<Oidc>,
    /// The SmartGuard login of the service, from SMARTGUARD_USERNAME_FILE and SMARTGUARD_PASSWORD_FILE.
    pub device_login: Option<Credentials>,
    /// The operating settings in effect: the dialog, then the variables, then the defaults.
    operating: Mutex<Operating>,
    /// The values of the settings dialog, as stored in the database.
    dialog: Mutex<BTreeMap<String, String>>,
    /// Wakes the recorder when the dialog changes a setting.
    pub operating_changed: tokio::sync::Notify,
}

type Shared = Arc<AppState>;

impl AppState {
    pub fn new(settings: Settings, device: Device, store: Option<Store>) -> AppState {
        let operating = settings.operating;
        device.set_timing(operating.device_timeout, operating.min_gap);
        AppState {
            sessions: Sessions::new(operating.session_idle, operating.session_max_age),
            rate: RateLimit::new(settings.login_limit, settings.login_window),
            settings,
            device,
            store,
            recorder_status: Mutex::new(RecorderStatus::default()),
            oidc: None,
            device_login: None,
            operating: Mutex::new(operating),
            dialog: Mutex::new(BTreeMap::new()),
            operating_changed: tokio::sync::Notify::new(),
        }
    }

    /// Whether the settings dialog applies: switched on and a database to keep its values.
    pub fn dialog_enabled(&self) -> bool {
        self.settings.settings_dialog && self.store.is_some()
    }

    pub fn operating(&self) -> Operating {
        *self.operating.lock().expect("operating lock")
    }

    pub fn dialog_values(&self) -> BTreeMap<String, String> {
        self.dialog.lock().expect("dialog lock").clone()
    }

    /// Puts the values of the dialog into effect: the device timing, the session timeouts and,
    /// through `operating_changed`, the recorder. With the dialog off, only the variables apply.
    pub fn apply_dialog(&self, dialog: BTreeMap<String, String>) -> Result<Operating, crate::settings::SettingsError> {
        let dialog = if self.dialog_enabled() { dialog } else { BTreeMap::new() };
        let operating = crate::operating::resolve(&self.settings.variables, &dialog)?;
        self.device.set_timing(operating.device_timeout, operating.min_gap);
        self.sessions.set_timeouts(operating.session_idle, operating.session_max_age);
        *self.operating.lock().expect("operating lock") = operating;
        *self.dialog.lock().expect("dialog lock") = dialog;
        self.operating_changed.notify_waiters();
        Ok(operating)
    }

    fn cookie(&self, name: &str, value: &str, same_site: &str, max_age: Option<u64>) -> HeaderValue {
        let secure = if self.settings.cookie_secure { "; Secure" } else { "" };
        let age = max_age.map(|a| format!("; Max-Age={a}")).unwrap_or_default();
        HeaderValue::from_str(&format!("{name}={value}; Path={}; HttpOnly{secure}; SameSite={same_site}{age}", self.settings.base_path))
            .expect("cookie is ASCII")
    }
}

/// The serial number from the identity answer; it is never configured.
pub fn serial_of(identity: &Value) -> Result<u64, DeviceError> {
    identity.get("serialNumber").and_then(Value::as_u64).ok_or_else(|| DeviceError::InvalidResponse {
        detail: format!("the identity answer has no serialNumber: {identity}"),
    })
}

#[derive(Clone, Debug, Serialize)]
pub struct UnitConfig {
    pub label: Option<String>,
    pub enabled: bool,
    pub raw: Value,
}

pub fn parse_config(raw: Value) -> UnitConfig {
    UnitConfig {
        label: raw.get("label").and_then(Value::as_str).map(str::to_owned),
        enabled: raw.get("enabled").and_then(Value::as_bool) == Some(true),
        raw,
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct ErrorBody {
    pub code: &'static str,
    pub message: String,
    pub params: Value,
}

impl From<ApiError> for ErrorBody {
    fn from(e: ApiError) -> ErrorBody {
        ErrorBody { code: e.code, message: e.message, params: e.params }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct UnitState {
    pub key: String,
    pub kind: catalogue::UnitKind,
    pub config: Option<UnitConfig>,
    pub error: Option<ErrorBody>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Discovery {
    pub serial: u64,
    pub heat_pump: Option<u32>,
    pub heat_pump_reading: Option<Reading>,
    pub heat_pump_error: Option<ErrorBody>,
    pub units: Vec<UnitState>,
}

impl Discovery {
    pub fn enabled(&self) -> Vec<Unit> {
        self.units
            .iter()
            .filter(|u| u.config.as_ref().is_some_and(|c| c.enabled))
            .filter_map(|u| Unit::parse(&u.key))
            .collect()
    }
}

/// Reads the configuration of the controller, every fixed unit and the heat pump instances that
/// datapoint 1101 names. A 401 stops the discovery; every other failure is the state of its unit.
async fn unit_state(state: &AppState, credentials: &Credentials, serial: u64, unit: Unit) -> Result<UnitState, DeviceError> {
    let (config, error) = match state.device.get(credentials, &unit.config_path(serial)).await {
        Ok(raw) => (Some(parse_config(raw)), None),
        Err(DeviceError::Unauthorized) => return Err(DeviceError::Unauthorized),
        Err(e) => (None, Some(ErrorBody::from(ApiError::device(e)))),
    };
    Ok(UnitState { key: unit.key(), kind: unit.kind(), config, error })
}

pub async fn discover(state: &AppState, credentials: &Credentials, serial: u64) -> Result<Discovery, DeviceError> {
    let catalogue = Catalogue::embedded();
    let mut units = vec![unit_state(state, credentials, serial, Unit::Controller).await?];
    for unit in FIXED_UNITS {
        units.push(unit_state(state, credentials, serial, unit).await?);
    }
    let identification = catalogue.find(Unit::Controller, HEAT_PUMP_IDENTIFICATION).expect("1101 is in the catalogue");
    let (heat_pump, heat_pump_reading, heat_pump_error) =
        match state.device.get_value(credentials, &Unit::Controller.datapoint_path(serial, HEAT_PUMP_IDENTIFICATION)).await {
            Ok(raw) => {
                let reading = interpret(identification, &raw);
                let subsystem = reading
                    .number()
                    .map(|n| n as u32)
                    .filter(|s| catalogue.heat_pump_subsystems().contains(s));
                (subsystem, Some(reading), None)
            }
            Err(DeviceError::Unauthorized) => return Err(DeviceError::Unauthorized),
            Err(e) => (None, None, Some(ErrorBody::from(ApiError::device(e)))),
        };
    if let Some(subsystem) = heat_pump {
        for instance in HEAT_PUMP_INSTANCES {
            units.push(unit_state(state, credentials, serial, Unit::sub(subsystem, instance)).await?);
        }
    }
    Ok(Discovery { serial, heat_pump, heat_pump_reading, heat_pump_error, units })
}

/// Discovery with the identity read first, for the recorder, which has no session.
pub async fn discover_units(state: &AppState, credentials: &Credentials) -> Result<Discovery, DeviceError> {
    let identity = state.device.get(credentials, IDENTITY_PATH).await?;
    discover(state, credentials, serial_of(&identity)?).await
}

/// The address the login rate limit counts by.
pub struct ClientAddress(pub String);

/// The client address a chain of trusted proxies wrote: each appends the address it saw, so
/// the entry `trusted` places from the right is the first one no client can forge.
pub fn forwarded_client(header: &str, trusted: usize) -> Option<String> {
    let entries: Vec<&str> = header.split(',').map(str::trim).filter(|e| !e.is_empty()).collect();
    let index = entries.len().checked_sub(trusted.max(1))?;
    Some(entries[index].to_owned())
}

impl FromRequestParts<Shared> for ClientAddress {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &Shared) -> Result<Self, Self::Rejection> {
        if let Some(name) = &state.settings.client_address_header {
            let values = parts.headers.get_all(name.as_str()).iter().filter_map(|v| v.to_str().ok()).collect::<Vec<_>>().join(",");
            if let Some(address) = forwarded_client(&values, state.settings.trusted_proxies) {
                return Ok(ClientAddress(address));
            }
        }
        let peer = parts.extensions.get::<ConnectInfo<SocketAddr>>().map(|c| c.0.ip().to_string());
        Ok(ClientAddress(peer.unwrap_or_else(|| "unknown".into())))
    }
}

fn cookie_value(headers: &HeaderMap, name: &str) -> Option<String> {
    headers.get_all(header::COOKIE).iter().filter_map(|v| v.to_str().ok()).flat_map(|v| v.split(';')).find_map(|pair| {
        let (key, value) = pair.trim().split_once('=')?;
        (key == name).then(|| value.to_owned())
    })
}

fn session(state: &AppState, headers: &HeaderMap) -> Result<Active, ApiError> {
    let id = cookie_value(headers, SESSION_COOKIE).ok_or_else(ApiError::no_session)?;
    state.sessions.touch(&id).map_err(|lookup| match lookup {
        Lookup::Unknown => ApiError::no_session(),
        Lookup::Expired => ApiError::session_expired(),
        Lookup::Refused => ApiError::device(DeviceError::Unauthorized),
    })
}

fn session_with_csrf(state: &AppState, headers: &HeaderMap) -> Result<Active, ApiError> {
    let active = session(state, headers)?;
    let sent = headers.get(CSRF_HEADER).and_then(|v| v.to_str().ok()).unwrap_or_default();
    if !constant_time_equal(sent.as_bytes(), active.csrf.as_bytes()) {
        return Err(ApiError::csrf());
    }
    Ok(active)
}

fn constant_time_equal(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// A device error inside a session; a 401 ends the session, because its login no longer works.
fn in_session(state: &AppState, active: &Active, error: DeviceError) -> ApiError {
    if error == DeviceError::Unauthorized {
        state.sessions.refuse(&active.id);
    }
    ApiError::device(error)
}

#[derive(Deserialize)]
pub struct Login {
    username: String,
    password: String,
}

async fn auth_mode(State(state): State<Shared>) -> Json<Value> {
    Json(json!({ "mode": if state.oidc.is_some() { "oidc" } else { "device" } }))
}

async fn login(State(state): State<Shared>, client: ClientAddress, Json(login): Json<Login>) -> Result<Response, ApiError> {
    if state.oidc.is_some() {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "login_disabled",
            "this service signs in through OpenID Connect only",
            json!({}),
        ));
    }
    if let Err(seconds) = state.rate.attempt(&client.0) {
        tracing::warn!(client = %client.0, "login rate limit reached");
        return Err(ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "rate_limited",
            format!("too many login attempts from this address; next attempt in {seconds}s"),
            json!({ "seconds": seconds }),
        ));
    }
    if login.username.is_empty() || login.password.is_empty() || login.username.len() > 256 || login.password.len() > 256 {
        return Err(ApiError::bad_request("username and password are required, at most 256 characters each"));
    }
    let credentials = Credentials { username: login.username, password: login.password };
    let identity = state.device.get(&credentials, IDENTITY_PATH).await.map_err(ApiError::login)?;
    let serial = serial_of(&identity).map_err(ApiError::device)?;
    let user = credentials.username.clone();
    let active = state.sessions.create(credentials, serial, user, None, true);
    tracing::info!(client = %client.0, "login");
    let body = Json(json!({ "csrf": active.csrf, "username": active.user, "identity": identity, "may_configure": active.may_configure }));
    Ok(([(header::SET_COOKIE, state.cookie(SESSION_COOKIE, &active.id, "Strict", None))], body).into_response())
}

async fn logout(State(state): State<Shared>, headers: HeaderMap) -> Result<Response, ApiError> {
    let active = session_with_csrf(&state, &headers)?;
    state.sessions.remove(&active.id);
    let logout_url = match &state.oidc {
        Some(oidc) => oidc.logout_url(active.id_token.as_deref()).await,
        None => None,
    };
    let cookie = state.cookie(SESSION_COOKIE, "", "Strict", Some(0));
    Ok(([(header::SET_COOKIE, cookie)], Json(json!({ "logout_url": logout_url }))).into_response())
}

async fn session_info(State(state): State<Shared>, headers: HeaderMap) -> Result<Json<Value>, ApiError> {
    let active = session(&state, &headers)?;
    Ok(Json(json!({ "csrf": active.csrf, "username": active.user, "serial": active.serial, "may_configure": active.may_configure })))
}

/// A page that sends the browser on to `target`; a new navigation from the own site carries the
/// `SameSite=Strict` session cookie, which the redirect chain from the provider would not.
fn continue_to(target: &str, cookies: Vec<HeaderValue>) -> Response {
    let body = format!(
        "<!doctype html><meta charset=\"utf-8\"><meta http-equiv=\"refresh\" content=\"0;url={target}\"><title>SmartGuard</title><a href=\"{target}\">SmartGuard</a>"
    );
    let mut response = ([(header::CONTENT_TYPE, HeaderValue::from_static("text/html; charset=utf-8"))], body).into_response();
    for cookie in cookies {
        response.headers_mut().append(header::SET_COOKIE, cookie);
    }
    response
}

fn login_error(state: &AppState, code: &str) -> Response {
    let target = format!("{}?login_error={code}", state.settings.base_path);
    continue_to(&target, vec![state.cookie(FLOW_COOKIE, "", "Lax", Some(0))])
}

async fn oidc_start(State(state): State<Shared>) -> Response {
    let Some(oidc) = &state.oidc else { return api_not_found().await.into_response() };
    match oidc.start().await {
        Ok((url, flow)) => {
            let cookie = state.cookie(FLOW_COOKIE, &flow, "Lax", Some(600));
            (StatusCode::SEE_OTHER, [(header::LOCATION, HeaderValue::from_str(&url).expect("URL is ASCII")), (header::SET_COOKIE, cookie)])
                .into_response()
        }
        Err(error) => {
            tracing::warn!(?error, "OpenID Connect sign-in cannot start");
            login_error(&state, error.code())
        }
    }
}

async fn oidc_callback(
    State(state): State<Shared>,
    Query(query): Query<std::collections::HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    let Some(oidc) = &state.oidc else { return api_not_found().await.into_response() };
    let flow = cookie_value(&headers, FLOW_COOKIE);
    let identity = match oidc.finish(&query, flow.as_deref()).await {
        Ok(identity) => identity,
        Err(error) => {
            tracing::warn!(?error, "OpenID Connect sign-in refused");
            return login_error(&state, error.code());
        }
    };
    let credentials = state.device_login.clone().expect("OpenID Connect requires the SmartGuard login of the service");
    let serial = match state.device.get(&credentials, IDENTITY_PATH).await.and_then(|identity| serial_of(&identity)) {
        Ok(serial) => serial,
        Err(error) => return login_error(&state, ApiError::device(error).code),
    };
    let active = state.sessions.create(credentials, serial, identity.name.clone(), Some(identity.id_token), identity.may_configure);
    tracing::info!(user = %identity.name, "OpenID Connect sign-in");
    continue_to(
        &state.settings.base_path,
        vec![state.cookie(SESSION_COOKIE, &active.id, "Strict", None), state.cookie(FLOW_COOKIE, "", "Lax", Some(0))],
    )
}

async fn device_document(state: &Shared, headers: &HeaderMap, path: &str) -> Result<Json<Value>, ApiError> {
    let active = session(state, headers)?;
    state.device.get(&active.credentials, path).await.map(Json).map_err(|e| in_session(state, &active, e))
}

async fn identity(State(state): State<Shared>, headers: HeaderMap) -> Result<Json<Value>, ApiError> {
    device_document(&state, &headers, IDENTITY_PATH).await
}

async fn versions(State(state): State<Shared>, headers: HeaderMap) -> Result<Json<Value>, ApiError> {
    device_document(&state, &headers, VERSIONS_PATH).await
}

async fn units(State(state): State<Shared>, headers: HeaderMap) -> Result<Json<Discovery>, ApiError> {
    let active = session(&state, &headers)?;
    discover(&state, &active.credentials, active.serial).await.map(Json).map_err(|e| in_session(&state, &active, e))
}

fn known_unit(unit: Unit) -> Result<Unit, ApiError> {
    if unit == Unit::Controller || Catalogue::embedded().knows(unit) {
        Ok(unit)
    } else {
        Err(ApiError::unknown_unit(&unit.key()))
    }
}

async fn config_of(state: Shared, headers: HeaderMap, unit: Unit) -> Result<Json<UnitConfig>, ApiError> {
    let unit = known_unit(unit)?;
    let active = session(&state, &headers)?;
    let raw = state.device.get(&active.credentials, &unit.config_path(active.serial)).await.map_err(|e| in_session(&state, &active, e))?;
    Ok(Json(parse_config(raw)))
}

async fn controller_config(State(state): State<Shared>, headers: HeaderMap) -> Result<Json<UnitConfig>, ApiError> {
    config_of(state, headers, Unit::Controller).await
}

async fn unit_config(
    State(state): State<Shared>,
    Path((subsystem, instance)): Path<(u32, u32)>,
    headers: HeaderMap,
) -> Result<Json<UnitConfig>, ApiError> {
    config_of(state, headers, Unit::sub(subsystem, instance)).await
}

#[derive(Serialize)]
struct DatapointAnswer {
    unit: String,
    id: u32,
    reading: Reading,
    raw: Value,
}

async fn read_datapoint(state: Shared, headers: HeaderMap, unit: Unit, id: u32) -> Result<Json<DatapointAnswer>, ApiError> {
    let dp = Catalogue::embedded().find(unit, id).ok_or_else(|| ApiError::unknown_datapoint(&unit.key(), id))?;
    let active = session(&state, &headers)?;
    let raw = state
        .device
        .get_value(&active.credentials, &unit.datapoint_path(active.serial, id))
        .await
        .map_err(|e| in_session(&state, &active, e))?;
    Ok(Json(DatapointAnswer { unit: unit.key(), id, reading: interpret(dp, &raw), raw }))
}

#[derive(Deserialize)]
pub struct Write {
    value: Value,
}

#[derive(Serialize)]
struct WriteAnswer {
    unit: String,
    id: u32,
    written: Value,
    reading: Option<Reading>,
    readback_error: Option<ErrorBody>,
    confirmed: bool,
    /// The write is saved, but missing from the change log; the cause is in the log of the server.
    change_log_failed: bool,
}

fn same_value(written: &Value, reading: &Reading) -> bool {
    match (written, reading) {
        (Value::Bool(w), Reading::Value { value, .. }) => value.as_bool() == Some(*w),
        (w, r) => match (w.as_f64(), r.number()) {
            (Some(w), Some(r)) => (w - r).abs() < 1e-6,
            _ => false,
        },
    }
}

async fn write_datapoint(state: Shared, headers: HeaderMap, unit: Unit, id: u32, body: Write) -> Result<Json<WriteAnswer>, ApiError> {
    let dp = Catalogue::embedded().find(unit, id).ok_or_else(|| ApiError::unknown_datapoint(&unit.key(), id))?;
    let active = session_with_csrf(&state, &headers)?;
    let value = validate(dp, &body.value).map_err(ApiError::validation)?;
    let path = unit.datapoint_path(active.serial, id);
    // the recorder reads no setting between this write and its entry in the change log
    let _guard = match &state.store {
        Some(store) => Some(store.settings_lock.lock().await),
        None => None,
    };
    let mut change_log_failed = false;
    if let Some(store) = &state.store {
        // the value before the write comes from the device: a change made elsewhere since the last
        // settings round enters the log first, so this write names the value it really replaces
        match state.device.get_value(&active.credentials, &path).await {
            Ok(raw) => {
                if let Reading::Value { value: before, .. } = interpret(dp, &raw) {
                    if let Err(error) = store.observe_setting(unix_now(), &unit.key(), id, &before).await {
                        tracing::error!(%error, unit = %unit.key(), id, "the change log misses the value before a write");
                        change_log_failed = true;
                    }
                }
            }
            Err(DeviceError::Unauthorized) => return Err(in_session(&state, &active, DeviceError::Unauthorized)),
            Err(error) => tracing::warn!(?error, unit = %unit.key(), id, "the value before a write cannot be read"),
        }
    }
    state.device.post_value(&active.credentials, &path, &value).await.map_err(|e| {
        if e == DeviceError::Unauthorized {
            in_session(&state, &active, e)
        } else {
            ApiError::write(e)
        }
    })?;
    tracing::info!(unit = %unit.key(), id, %value, "datapoint written");
    let (reading, readback_error) = match state.device.get_value(&active.credentials, &path).await {
        Ok(raw) => (Some(interpret(dp, &raw)), None),
        Err(e) => (None, Some(ErrorBody::from(in_session(&state, &active, e)))),
    };
    let confirmed = reading.as_ref().is_some_and(|r| same_value(&value, r));
    if let Some(store) = &state.store {
        // every write enters the log with its user: confirmed, with the other value the device
        // reports, or with the value sent when the read-back failed
        let (logged, outcome) = match (&reading, confirmed) {
            (Some(Reading::Value { value: read, .. }), true) => (read.clone(), WriteOutcome::Confirmed),
            (Some(Reading::Value { value: read, .. }), false) => (read.clone(), WriteOutcome::Differs),
            _ => (value.clone(), WriteOutcome::ReadbackFailed),
        };
        if let Err(error) = store.record_write(unix_now(), &unit.key(), id, &logged, &value, &active.user, outcome).await {
            tracing::error!(%error, unit = %unit.key(), id, "the change log misses a write");
            change_log_failed = true;
        }
    }
    Ok(Json(WriteAnswer { unit: unit.key(), id, written: value, reading, readback_error, confirmed, change_log_failed }))
}

async fn controller_read(State(state): State<Shared>, Path(id): Path<u32>, headers: HeaderMap) -> Result<Json<DatapointAnswer>, ApiError> {
    read_datapoint(state, headers, Unit::Controller, id).await
}

async fn unit_read(
    State(state): State<Shared>,
    Path((subsystem, instance, id)): Path<(u32, u32, u32)>,
    headers: HeaderMap,
) -> Result<Json<DatapointAnswer>, ApiError> {
    read_datapoint(state, headers, Unit::sub(subsystem, instance), id).await
}

async fn controller_write(
    State(state): State<Shared>,
    Path(id): Path<u32>,
    headers: HeaderMap,
    Json(body): Json<Write>,
) -> Result<Json<WriteAnswer>, ApiError> {
    write_datapoint(state, headers, Unit::Controller, id, body).await
}

async fn unit_write(
    State(state): State<Shared>,
    Path((subsystem, instance, id)): Path<(u32, u32, u32)>,
    headers: HeaderMap,
    Json(body): Json<Write>,
) -> Result<Json<WriteAnswer>, ApiError> {
    write_datapoint(state, headers, Unit::sub(subsystem, instance), id, body).await
}

async fn recorder(State(state): State<Shared>, headers: HeaderMap) -> Result<Json<Value>, ApiError> {
    session(&state, &headers)?;
    let status = state.recorder_status.lock().expect("status lock").clone();
    let s = state.operating();
    Ok(Json(json!({
        "active": state.store.is_some(),
        "interval_seconds": s.recorder_interval.as_secs_f64(),
        "raw_retention_seconds": s.raw_retention.map(|r| r.as_secs()),
        "aggregate_retention_seconds": s.aggregate_retention.map(|r| r.as_secs()),
        "settings_interval_seconds": s.settings_interval.as_secs(),
        "changes_retention_seconds": s.changes_retention.map(|r| r.as_secs()),
        "status": status,
    })))
}

#[derive(Deserialize)]
struct HistoryQuery {
    series: String,
    from: i64,
    to: i64,
}

async fn history(State(state): State<Shared>, headers: HeaderMap, Query(query): Query<HistoryQuery>) -> Result<Json<Value>, ApiError> {
    session(&state, &headers)?;
    let now = unix_now();
    if query.from > query.to || query.from < 0 || query.to > now.saturating_add(86400) {
        return Err(ApiError::bad_request("from and to must be seconds since 1970, from not after to, to not after tomorrow"));
    }
    let keys: Vec<String> = query.series.split(',').filter(|k| !k.is_empty()).map(str::to_owned).collect();
    if keys.is_empty() || keys.len() > 200 {
        return Err(ApiError::bad_request("name between 1 and 200 series"));
    }
    for key in &keys {
        let series = Series::parse(key).ok_or_else(|| ApiError::bad_request(format!("{key} is no series")))?;
        if Catalogue::embedded().find(series.unit, series.id).is_none() {
            return Err(ApiError::unknown_datapoint(&series.unit.key(), series.id));
        }
    }
    let Some(store) = &state.store else {
        return Ok(Json(json!({ "active": false, "resolution": "raw", "series": {} })));
    };
    let history = store
        .history(&keys, query.from, query.to, now, state.operating().raw_retention, state.operating().history_max_points)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;
    Ok(Json(json!({ "active": true, "resolution": history.resolution, "series": history.series })))
}

#[derive(Deserialize)]
struct ChangesQuery {
    unit: Option<String>,
    datapoint: Option<u32>,
    #[serde(default)]
    page: i64,
}

/// Why nothing is recorded: no database, or no SmartGuard login of the service for the recorder.
fn inactive_reason(state: &AppState) -> &'static str {
    let database = state.settings.database_url.is_some() || state.settings.database_url_file.is_some();
    if database { "no_recorder_login" } else { "no_database" }
}

fn change_filter(query: &ChangesQuery) -> Result<Option<String>, ApiError> {
    match query.unit.as_deref().filter(|u| !u.is_empty()) {
        None => Ok(None),
        Some(crate::recorder::SERVICE_UNIT) => Ok(Some(crate::recorder::SERVICE_UNIT.to_owned())),
        Some(key) => {
            let unit = Unit::parse(key).ok_or_else(|| ApiError::bad_request(format!("{key} is no part")))?;
            Ok(Some(known_unit(unit)?.key()))
        }
    }
}

/// The change log, newest first, one page at a time, with the parts and datapoints it holds.
async fn changes(State(state): State<Shared>, headers: HeaderMap, Query(query): Query<ChangesQuery>) -> Result<Json<Value>, ApiError> {
    session(&state, &headers)?;
    let unit = change_filter(&query)?;
    let Some(store) = &state.store else {
        return Ok(Json(json!({ "active": false, "reason": inactive_reason(&state), "entries": [], "total": 0, "page": 0, "page_size": crate::recorder::CHANGES_PAGE, "keys": [] })));
    };
    let internal = |e: crate::recorder::StoreError| ApiError::internal(e.to_string());
    let (entries, total) = store.changes(unit.as_deref(), query.datapoint, query.page).await.map_err(internal)?;
    let keys = store.change_keys().await.map_err(internal)?;
    Ok(Json(json!({
        "active": true,
        "entries": entries,
        "total": total,
        "page": query.page.max(0),
        "page_size": crate::recorder::CHANGES_PAGE,
        "keys": keys,
        "settings_interval_seconds": state.operating().settings_interval.as_secs(),
    })))
}

/// The newest change of every datapoint of one part, for its page.
async fn latest_changes(State(state): State<Shared>, headers: HeaderMap, Query(query): Query<ChangesQuery>) -> Result<Json<Value>, ApiError> {
    session(&state, &headers)?;
    let unit = change_filter(&query)?.ok_or_else(|| ApiError::bad_request("name the part with unit"))?;
    let Some(store) = &state.store else {
        return Ok(Json(json!({ "active": false, "reason": inactive_reason(&state), "entries": [] })));
    };
    let entries = store.latest_changes(&unit).await.map_err(|e| ApiError::internal(e.to_string()))?;
    Ok(Json(json!({ "active": true, "entries": entries })))
}

/// The operating settings as the dialog shows them: the value in effect and its source per field.
fn operating_view(state: &AppState, active: &Active) -> Value {
    let reason = if !state.settings.settings_dialog {
        Some("dialog_off")
    } else if state.store.is_none() {
        Some(inactive_reason(state))
    } else {
        None
    };
    let dialog = state.dialog_values();
    let fields: Vec<Value> = crate::operating::FIELDS
        .iter()
        .map(|field| {
            let (value, source) = crate::operating::effective(field, &state.settings.variables, &dialog);
            json!({
                "name": field.name,
                "kind": field.kind,
                "default": field.default,
                "variable": state.settings.variables.get(field.name),
                "dialog": dialog.get(field.name),
                "value": value,
                "source": source,
            })
        })
        .collect();
    json!({ "enabled": reason.is_none(), "reason": reason, "may_configure": active.may_configure, "fields": fields })
}

async fn operating(State(state): State<Shared>, headers: HeaderMap) -> Result<Json<Value>, ApiError> {
    let active = session(&state, &headers)?;
    Ok(Json(operating_view(&state, &active)))
}

#[derive(Deserialize)]
struct OperatingChange {
    name: String,
    /// The new value; `null` lets the variable apply again.
    value: Option<String>,
}

/// A refused value of the dialog as a code with the setting, the value and its bounds, which the
/// frontend turns into the sentence of the user's language.
fn setting_refusal(error: &crate::operating::OperatingError) -> ApiError {
    use crate::operating::Refusal;
    let params = json!({ "setting": error.setting, "value": error.value, "min": error.min, "max": error.max });
    let message = error.to_string();
    match error.refusal {
        Refusal::NotDuration => ApiError::new(StatusCode::BAD_REQUEST, "setting_not_duration", message, params),
        Refusal::NotNumber => ApiError::new(StatusCode::BAD_REQUEST, "setting_not_number", message, params),
        Refusal::BelowMinimum => ApiError::new(StatusCode::BAD_REQUEST, "setting_below_minimum", message, params),
        Refusal::AboveMaximum => ApiError::new(StatusCode::BAD_REQUEST, "setting_above_maximum", message, params),
        Refusal::MaxAgeBelowIdle => ApiError::new(StatusCode::BAD_REQUEST, "setting_max_age_below_idle", message, params),
        Refusal::IdleAboveMaxAge => ApiError::new(StatusCode::BAD_REQUEST, "setting_idle_above_max_age", message, params),
    }
}

/// Stores one value of the settings dialog, or removes it, and puts it into effect at once.
async fn change_operating(State(state): State<Shared>, headers: HeaderMap, Json(change): Json<OperatingChange>) -> Result<Json<Value>, ApiError> {
    let active = session_with_csrf(&state, &headers)?;
    let forbidden = |code: &'static str, message: &str| ApiError::new(StatusCode::FORBIDDEN, code, message, json!({}));
    if !state.settings.settings_dialog {
        return Err(forbidden("settings_dialog_off", "SETTINGS_DIALOG is off, so only the variables apply"));
    }
    let Some(store) = &state.store else {
        return Err(forbidden("settings_no_database", "the settings dialog keeps its values in the database, and none is set up"));
    };
    if !active.may_configure {
        return Err(forbidden("settings_forbidden", "only members of OIDC_ADMIN_GROUP may change the settings"));
    }
    let field = crate::operating::field(&change.name).ok_or_else(|| {
        ApiError::new(StatusCode::BAD_REQUEST, "unknown_setting", format!("{} is no setting of the dialog", change.name), json!({ "name": change.name }))
    })?;
    let value = change.value.as_deref().map(str::trim).map(str::to_owned);
    if let Some(text) = &value {
        crate::operating::parse(field, text).map_err(|e| setting_refusal(&e))?;
    }
    let _guard = store.settings_lock.lock().await;
    let mut dialog = state.dialog_values();
    let old = crate::operating::effective(field, &state.settings.variables, &dialog).0.to_owned();
    match &value {
        Some(text) => dialog.insert(field.name.to_owned(), text.clone()),
        None => dialog.remove(field.name),
    };
    let new = crate::operating::effective(field, &state.settings.variables, &dialog).0.to_owned();
    crate::operating::resolve(&state.settings.variables, &dialog).map_err(|e| setting_refusal(&e.for_changed(field.name)))?;
    store
        .set_dialog_value(unix_now(), field.name, value.as_deref(), &old, &new, &active.user)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;
    state.apply_dialog(dialog).map_err(|e| ApiError::internal(e.0))?;
    tracing::info!(setting = field.name, %new, user = %active.user, "operating setting changed");
    Ok(Json(operating_view(&state, &active)))
}

async fn health() -> &'static str {
    "ok"
}

async fn api_not_found() -> ApiError {
    ApiError::new(StatusCode::NOT_FOUND, "not_found", "no such address", json!({}))
}

#[derive(rust_embed::RustEmbed)]
#[folder = "web/"]
struct Web;

/// The placeholder in index.html that becomes the base path.
const BASE_PLACEHOLDER: &str = "<base href=\"/\">";

async fn asset(State(state): State<Shared>, uri: axum::http::Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    let (name, file) = match Web::get(path).filter(|_| !path.is_empty() && path != "index.html") {
        Some(file) => (path.to_owned(), file),
        None if !path.contains('.') || path == "index.html" => ("index.html".to_owned(), Web::get("index.html").expect("index.html is embedded")),
        None => return (StatusCode::NOT_FOUND, "not found").into_response(),
    };
    let mime = mime_guess::from_path(&name).first_or_octet_stream();
    let data: Vec<u8> = if name == "index.html" {
        String::from_utf8_lossy(&file.data)
            .replace(BASE_PLACEHOLDER, &format!("<base href=\"{}\">", state.settings.base_path))
            .into_bytes()
    } else {
        file.data.into_owned()
    };
    let etag = format!("\"{}\"", crate::trust::hex(&sha2::Sha256::digest(&data)));
    (
        [
            (header::CONTENT_TYPE, HeaderValue::from_str(mime.as_ref()).expect("mime is ASCII")),
            (header::CACHE_CONTROL, HeaderValue::from_static("no-cache")),
            (header::ETAG, HeaderValue::from_str(&etag).expect("etag is ASCII")),
        ],
        data,
    )
        .into_response()
}

async fn security_headers(request: axum::extract::Request, next: axum::middleware::Next) -> Response {
    let api = request.uri().path().contains("/api/");
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(
            "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self'; img-src 'self' data:; \
             connect-src 'self'; frame-ancestors 'none'; base-uri 'self'; form-action 'self'; object-src 'none'",
        ),
    );
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    headers.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    if api {
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    response
}

pub fn router(state: Shared) -> Router {
    let api = Router::new()
        .route("/login", axum::routing::post(login))
        .route("/logout", axum::routing::post(logout))
        .route("/session", get(session_info))
        .route("/device/identity", get(identity))
        .route("/device/versions", get(versions))
        .route("/units", get(units))
        .route("/units/controller/config", get(controller_config))
        .route("/units/{subsystem}/{instance}/config", get(unit_config))
        .route("/units/controller/datapoints/{id}", get(controller_read).post(controller_write))
        .route("/units/{subsystem}/{instance}/datapoints/{id}", get(unit_read).post(unit_write))
        .route("/recorder", get(recorder))
        .route("/history", get(history))
        .route("/changes", get(changes))
        .route("/changes/latest", get(latest_changes))
        .route("/operating", get(operating).post(change_operating))
        .route("/auth", get(auth_mode))
        .fallback(api_not_found);
    let app = Router::new()
        .route("/healthz", get(health))
        .route("/auth/login", get(oidc_start))
        .route("/auth/callback", get(oidc_callback))
        .nest("/api", api)
        .fallback(asset);
    let base = state.settings.base_path.trim_end_matches('/').to_owned();
    let routed = if base.is_empty() {
        app
    } else {
        // nest() leaves out the prefix with its trailing slash, where the browser lands after a sign-in
        Router::new()
            .route("/healthz", get(health))
            .route(&format!("{base}/"), get(asset))
            .nest(&base, app)
            .fallback(api_not_found)
    };
    routed.layer(axum::middleware::from_fn(security_headers)).with_state(state)
}
