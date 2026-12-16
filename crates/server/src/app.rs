//! The HTTP interface of the browser: login, the proxy toward the SmartGuard, the history and
//! the embedded frontend. The browser never talks to the device.

use crate::device::{Credentials, Device, DeviceError, Observed};
use crate::error::ApiError;
use crate::oidc::Oidc;
use crate::operating::Operating;
use crate::recorder::{Actor, RecorderStatus, Store, WriteOutcome, unix_now};
use std::collections::BTreeMap;
use crate::session::{Active, Lookup, RateLimit, Sessions};
use crate::settings::Settings;
use crate::vault::Vault;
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

/// Where the SmartGuard login of the recorder comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoginSource {
    /// The Docker secrets `SMARTGUARD_USERNAME_FILE` and `SMARTGUARD_PASSWORD_FILE`.
    Secrets,
    /// The login of a user who signed in, kept in the database.
    Stored,
}

/// The login the recorder reads the SmartGuard with; `refused` once the SmartGuard rejected it.
#[derive(Clone, Debug)]
pub struct RecorderLogin {
    pub credentials: Credentials,
    pub source: LoginSource,
    pub refused: bool,
}

pub struct AppState {
    pub settings: Settings,
    pub device: Device,
    pub sessions: Sessions,
    pub rate: RateLimit,
    pub store: Option<Store>,
    pub recorder_status: Mutex<RecorderStatus>,
    pub(crate) live: crate::live::Updates,
    /// Sign-in through OpenID Connect; without it the user logs in with the SmartGuard login.
    pub oidc: Option<Oidc>,
    /// The SmartGuard login of the service, from SMARTGUARD_USERNAME_FILE and SMARTGUARD_PASSWORD_FILE.
    pub device_login: Option<Credentials>,
    /// The login of the recorder; without one nothing is recorded until a user signs in.
    recorder_login: Mutex<Option<RecorderLogin>>,
    /// Encrypts the stored recorder login; `None` where the data directory holds no key.
    pub vault: Option<Vault>,
    /// Why no vault exists although a login could be stored: the code of its `VaultError`.
    pub vault_problem: Option<&'static str>,
    /// Whether the last sign-in could not be stored in the database.
    login_not_stored: Mutex<bool>,
    /// Wakes the recorder when its login changes.
    pub recorder_wake: tokio::sync::Notify,
    /// One takeover or removal of the stored login at a time.
    login_change: tokio::sync::Mutex<()>,
    /// The operating settings in effect: the dialog, then the variables, then the defaults.
    operating: Mutex<Operating>,
    /// The values of the settings dialog, as stored in the database.
    dialog: Mutex<BTreeMap<String, String>>,
    /// Wakes the recorder when the dialog changes a setting.
    pub operating_changed: tokio::sync::Notify,
    /// The datapoints whose last read failed, by part and number, for the page «Fehler».
    problems: Mutex<BTreeMap<(String, u32), Value>>,
    /// The last recorder round and the failure counters, for `/metrics`.
    pub monitor: crate::metrics::Monitor,
    /// The bearer token of `/metrics`, from `METRICS_TOKEN_FILE`; set whenever `METRICS_PORT` is.
    pub metrics_token: Option<crate::metrics::MetricsToken>,
    /// The places for exports that run at once; a running export holds one.
    pub export_slots: Arc<tokio::sync::Semaphore>,
    pub(crate) export_jobs: crate::export::jobs::Jobs,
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
            live: crate::live::Updates::new(None),
            oidc: None,
            device_login: None,
            recorder_login: Mutex::new(None),
            vault: None,
            vault_problem: None,
            login_not_stored: Mutex::new(false),
            recorder_wake: tokio::sync::Notify::new(),
            login_change: tokio::sync::Mutex::new(()),
            operating: Mutex::new(operating),
            dialog: Mutex::new(BTreeMap::new()),
            operating_changed: tokio::sync::Notify::new(),
            problems: Mutex::new(BTreeMap::new()),
            monitor: crate::metrics::Monitor::default(),
            metrics_token: None,
            export_slots: Arc::new(tokio::sync::Semaphore::new(crate::export::MAX_RUNNING)),
            export_jobs: Default::default(),
        }
    }

    /// Notes that a datapoint could not be read, or forgets the note after a successful read.
    fn note_read(&self, unit: Unit, id: u32, failure: Option<&ApiError>) {
        let mut problems = self.problems.lock().expect("problems lock");
        match failure {
            Some(error) if error.code != "device_login_refused" => {
                problems.insert(
                    (unit.key(), id),
                    json!({ "unit": unit.key(), "id": id, "code": error.code, "params": error.params, "at": unix_now() }),
                );
            }
            Some(_) => {}
            None => {
                problems.remove(&(unit.key(), id));
            }
        }
    }

    /// The login the recorder reads with now: none without a login, and none while the SmartGuard
    /// refuses the stored one.
    pub fn recorder_credentials(&self) -> Option<Credentials> {
        let login = self.recorder_login.lock().expect("login lock");
        login.as_ref().filter(|l| !l.refused).map(|l| l.credentials.clone())
    }

    /// Takes the login from the Docker secrets; no sign-in replaces it and none is stored.
    pub fn set_secrets_login(&self, credentials: Credentials) {
        *self.recorder_login.lock().expect("login lock") =
            Some(RecorderLogin { credentials, source: LoginSource::Secrets, refused: false });
    }

    /// Loads the stored login of the recorder at the start, where no variable sets one.
    pub async fn load_stored_login(&self) -> Result<(), crate::recorder::StoreError> {
        let (Some(store), Some(vault)) = (&self.store, &self.vault) else { return Ok(()) };
        if self.recorder_login.lock().expect("login lock").is_some() {
            return Ok(());
        }
        let Some((username, sealed)) = store.recorder_login().await? else { return Ok(()) };
        match vault.unseal(&username, &sealed) {
            Ok(password) => {
                tracing::info!(%username, "the recorder uses the login stored in the database");
                *self.recorder_login.lock().expect("login lock") =
                    Some(RecorderLogin { credentials: Credentials { username, password }, source: LoginSource::Stored, refused: false });
            }
            Err(reason) => tracing::warn!(%username, %reason, "the stored login of the recorder cannot be used; the next sign-in replaces it"),
        }
        Ok(())
    }

    /// Notes that the SmartGuard refused the stored login, so the recorder pauses until a user
    /// signs in. A login of the variables keeps being tried.
    pub fn note_recorder_refusal(&self, credentials: &Credentials, error: &DeviceError) {
        if *error != DeviceError::Unauthorized {
            return;
        }
        let mut login = self.recorder_login.lock().expect("login lock");
        if let Some(l) = login.as_mut() {
            let same = l.credentials.username == credentials.username && l.credentials.password == credentials.password;
            if same && l.source == LoginSource::Stored && !l.refused {
                l.refused = true;
                tracing::warn!(user = %l.credentials.username, "the SmartGuard refused the stored login of the recorder; the recording pauses until the next sign-in");
            }
        }
    }

    /// The first successful sign-in becomes the login of the recorder, stored encrypted in the
    /// database; so does a sign-in after the SmartGuard refused the stored login. Where a login
    /// works already, the sign-in changes nothing.
    pub async fn adopt_recorder_login(&self, credentials: &Credentials) {
        let (Some(store), Some(vault)) = (&self.store, &self.vault) else { return };
        let _one_at_a_time = self.login_change.lock().await;
        let previous = {
            let login = self.recorder_login.lock().expect("login lock");
            match login.as_ref() {
                Some(l) if !(l.refused && l.source == LoginSource::Stored) => return,
                Some(l) => Some(l.credentials.username.clone()),
                None => None,
            }
        };
        let sealed = vault.seal(&credentials.username, &credentials.password);
        if let Err(error) =
            store.set_recorder_login(unix_now(), previous.as_deref(), Some((credentials.username.as_str(), sealed.as_str())), &Actor::device(&credentials.username)).await
        {
            tracing::error!(%error, "the login of the recorder cannot be stored");
            *self.login_not_stored.lock().expect("login lock") = true;
            return;
        }
        *self.login_not_stored.lock().expect("login lock") = false;
        *self.recorder_login.lock().expect("login lock") =
            Some(RecorderLogin { credentials: credentials.clone(), source: LoginSource::Stored, refused: false });
        self.recorder_status.lock().expect("status lock").last_error = None;
        self.recorder_wake.notify_one();
        tracing::info!(user = %credentials.username, "the recorder takes over the login of the user who signed in");
    }

    /// Removes the stored login; the recording stops until the next sign-in. A login of the
    /// variables stays.
    pub async fn clear_recorder_login(&self, by: &Actor) -> Result<(), crate::recorder::StoreError> {
        let Some(store) = &self.store else { return Ok(()) };
        let _one_at_a_time = self.login_change.lock().await;
        let previous = {
            let login = self.recorder_login.lock().expect("login lock");
            match login.as_ref() {
                Some(l) if l.source == LoginSource::Stored => Some(l.credentials.username.clone()),
                Some(_) => return Ok(()),
                None => None,
            }
        };
        store.set_recorder_login(unix_now(), previous.as_deref(), None, by).await?;
        *self.recorder_login.lock().expect("login lock") = None;
        *self.login_not_stored.lock().expect("login lock") = false;
        self.recorder_status.lock().expect("status lock").last_error = None;
        self.recorder_wake.notify_one();
        tracing::info!(by = %by.name, "the stored login of the recorder is removed");
        Ok(())
    }

    /// The state of the recorder's login for the browser: `recording`, `paused` after a refusal
    /// of the SmartGuard, `waiting` for the next sign-in, or `unavailable` with a `reason` where
    /// a sign-in cannot be stored: the key storage (`directory_missing`, `not_writable`,
    /// `key_invalid`, `key_unreadable`) or the database (`login_not_stored`). The password never
    /// leaves.
    pub fn recorder_login_view(&self) -> Value {
        let login = self.recorder_login.lock().expect("login lock");
        let unavailable = |reason: &str| json!({ "state": "unavailable", "reason": reason, "user": null, "source": null });
        if *self.login_not_stored.lock().expect("login lock") {
            return unavailable("login_not_stored");
        }
        match login.as_ref() {
            None => match self.vault_problem {
                Some(reason) => unavailable(reason),
                None => json!({ "state": "waiting", "user": null, "source": null }),
            },
            Some(l) => json!({
                "state": if l.refused { "paused" } else { "recording" },
                "user": l.credentials.username,
                "source": match l.source { LoginSource::Secrets => "secrets", LoginSource::Stored => "stored" },
            }),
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
    fn cacheable(&self) -> bool {
        self.units.iter().filter_map(|unit| unit.error.as_ref()).chain(self.heat_pump_error.as_ref())
            .all(|error| matches!(error.code, "device_not_found" | "device_not_available" | "device_not_implemented"))
    }

    pub fn enabled(&self) -> Vec<Unit> {
        self.units
            .iter()
            .filter(|u| u.config.as_ref().is_some_and(|c| c.enabled))
            .filter_map(|u| Unit::parse(&u.key))
            .collect()
    }
}

/// The recorder reports individual unit errors. Exports and browser reads also stop on connection failures.
#[derive(Clone, Copy)]
enum DiscoveryUse {
    Recorder,
    Export,
    Display,
}

impl DiscoveryUse {
    fn aborts(self, error: &DeviceError) -> bool {
        match self {
            Self::Recorder => *error == DeviceError::Unauthorized,
            Self::Export => error.stops_capture(),
            Self::Display => error.stops_capture() || matches!(error, DeviceError::Forbidden | DeviceError::InvalidResponse { .. }),
        }
    }
}

async fn unit_state(state: &AppState, credentials: &Credentials, serial: u64, unit: Unit, usage: DiscoveryUse) -> Result<UnitState, DeviceError> {
    let capture_label = !matches!(usage, DiscoveryUse::Export);
    let (config, error) = match read_config(state, credentials, serial, unit, false, capture_label).await {
        Ok(observation) => (Some(parse_config(observation.value)), None),
        Err(e) if usage.aborts(&e) => return Err(e),
        Err(e) => (None, Some(ErrorBody::from(ApiError::device(e)))),
    };
    Ok(UnitState { key: unit.key(), kind: unit.kind(), config, error })
}

pub async fn discover(state: &AppState, credentials: &Credentials, serial: u64) -> Result<Discovery, DeviceError> {
    let generation = state.device.discovery_generation().await;
    let discovery = discover_with(state, credentials, serial, DiscoveryUse::Recorder).await?;
    if discovery.cacheable() {
        state.device.remember_discovery(credentials, serial, generation, Observed { value: json!(&discovery), at: unix_now(), failure: None }).await;
    }
    Ok(discovery)
}

pub(crate) async fn discover_for_export(state: &AppState, credentials: &Credentials, serial: u64) -> Result<Discovery, DeviceError> {
    discover_with(state, credentials, serial, DiscoveryUse::Export).await
}

async fn discover_with(state: &AppState, credentials: &Credentials, serial: u64, usage: DiscoveryUse) -> Result<Discovery, DeviceError> {
    let catalogue = Catalogue::embedded();
    let mut units = vec![unit_state(state, credentials, serial, Unit::Controller, usage).await?];
    for unit in FIXED_UNITS {
        units.push(unit_state(state, credentials, serial, unit, usage).await?);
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
            Err(e) if usage.aborts(&e) => return Err(e),
            Err(e) => (None, None, Some(ErrorBody::from(ApiError::device(e)))),
        };
    if let Some(subsystem) = heat_pump {
        for instance in HEAT_PUMP_INSTANCES {
            units.push(unit_state(state, credentials, serial, Unit::sub(subsystem, instance), usage).await?);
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

pub(crate) fn session(state: &AppState, headers: &HeaderMap) -> Result<Active, ApiError> {
    session_activity(state, headers, |_| true)
}

pub(crate) fn session_activity(state: &AppState, headers: &HeaderMap, activity: impl FnOnce(&str) -> bool) -> Result<Active, ApiError> {
    let id = cookie_value(headers, SESSION_COOKIE).ok_or_else(ApiError::no_session)?;
    let active = state.sessions.lookup(&id, activity(&id)).map_err(|lookup| match lookup {
        Lookup::Unknown => ApiError::no_session(),
        Lookup::Expired => ApiError::session_expired(),
        Lookup::Refused => ApiError::device(DeviceError::Unauthorized),
    })?;
    check_installation(state, &active)?;
    Ok(active)
}

#[derive(Deserialize)]
struct ReadQuery {
    renew: Option<bool>,
}

impl ReadQuery {
    fn authorize(&self, state: &AppState, headers: &HeaderMap) -> Result<Active, ApiError> {
        session_activity(state, headers, |_| self.renew != Some(false))
    }
}

fn check_installation(state: &AppState, active: &Active) -> Result<(), ApiError> {
    if state.device.serial().is_some_and(|serial| serial != active.serial) {
        state.sessions.remove(&active.id);
        return Err(ApiError::no_session());
    }
    Ok(())
}

pub(crate) fn session_with_csrf(state: &AppState, headers: &HeaderMap) -> Result<Active, ApiError> {
    let active = session(state, headers)?;
    let sent = headers.get(CSRF_HEADER).and_then(|v| v.to_str().ok()).unwrap_or_default();
    if !constant_time_equal(sent.as_bytes(), active.csrf.as_bytes()) {
        return Err(ApiError::csrf());
    }
    Ok(active)
}

pub(crate) use live_server::constant_time_equal;

/// A device error inside a session; a 401 ends the session, because its login no longer works.
pub(crate) fn in_session(state: &AppState, active: &Active, error: DeviceError) -> ApiError {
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
    state.adopt_recorder_login(&credentials).await;
    let active = state.sessions.create(credentials, serial, user, None, true);
    tracing::info!(client = %client.0, "login");
    let body = Json(json!({ "csrf": active.csrf, "username": active.user, "serial": active.serial, "identity": identity, "may_configure": active.may_configure, "cache_scope": cache_scope(&active) }));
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
    Ok(Json(json!({ "csrf": active.csrf, "username": active.user, "serial": active.serial, "may_configure": active.may_configure, "cache_scope": cache_scope(&active) })))
}

fn cache_scope(active: &Active) -> String {
    let mut hash = sha2::Sha256::new();
    hash.update(b"smartguard-ui-session-cache-v1\0");
    hash.update(active.id.as_bytes());
    hash.update(active.serial.to_be_bytes());
    hash.update(active.user.as_bytes());
    crate::trust::hex(&hash.finalize())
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
    let active = state.sessions.create_for(credentials, serial, identity.name.clone(), Some(identity.subject.clone()), Some(identity.id_token), identity.may_configure);
    tracing::info!(user = %identity.name, "OpenID Connect sign-in");
    let target = format!("{}?oidc_complete=1", state.settings.base_path);
    continue_to(
        &target,
        vec![state.cookie(SESSION_COOKIE, &active.id, "Strict", None), state.cookie(FLOW_COOKIE, "", "Lax", Some(0))],
    )
}

type DeviceReply<T> = (HeaderMap, Json<T>);

fn device_reply<T>(observation: &Observed, body: T) -> DeviceReply<T> {
    let mut headers = HeaderMap::new();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert("x-smartguard-observed-at", HeaderValue::from(observation.at));
    headers.insert("x-smartguard-source", HeaderValue::from_static(if observation.failure.is_some() { "cache" } else { "live" }));
    if let Some(error) = &observation.failure {
        if let Some(code) = error.transport_code() {
            headers.insert("x-smartguard-error", HeaderValue::from_static(code));
        }
        if let DeviceError::Timeout { seconds } = error {
            headers.insert("x-smartguard-timeout-seconds", HeaderValue::from_str(&seconds.to_string()).expect("numeric timeout"));
        }
    }
    (headers, Json(body))
}

async fn device_document(state: &Shared, headers: &HeaderMap, path: &str) -> Result<DeviceReply<Value>, ApiError> {
    let active = session(state, headers)?;
    let observation = state.device.read(&active.credentials, path, true).await.map_err(|e| in_session(state, &active, e))?;
    check_installation(state, &active)?;
    Ok(device_reply(&observation, observation.value.clone()))
}

async fn identity(State(state): State<Shared>, headers: HeaderMap) -> Result<DeviceReply<Value>, ApiError> {
    device_document(&state, &headers, IDENTITY_PATH).await
}

async fn versions(State(state): State<Shared>, headers: HeaderMap) -> Result<DeviceReply<Value>, ApiError> {
    device_document(&state, &headers, VERSIONS_PATH).await
}

async fn units(State(state): State<Shared>, headers: HeaderMap) -> Result<DeviceReply<Value>, ApiError> {
    let active = session(&state, &headers)?;
    let generation = state.device.discovery_generation().await;
    let observation = match discover_with(&state, &active.credentials, active.serial, DiscoveryUse::Display).await {
        Ok(discovery) => {
            check_installation(&state, &active)?;
            let observation = Observed { value: json!(&discovery), at: unix_now(), failure: None };
            if discovery.cacheable() {
                state.device.remember_discovery(&active.credentials, active.serial, generation, observation.clone()).await;
            }
            observation
        }
        Err(error) => {
            if error.transport_failure() {
                if let Some(observation) = state.device.last_discovery(&active.credentials, active.serial, &error).await {
                    return Ok(device_reply(&observation, observation.value.clone()));
                }
            }
            return Err(in_session(&state, &active, error));
        }
    };
    Ok(device_reply(&observation, observation.value.clone()))
}

fn known_unit(unit: Unit) -> Result<Unit, ApiError> {
    if unit == Unit::Controller || Catalogue::embedded().knows(unit) {
        Ok(unit)
    } else {
        Err(ApiError::unknown_unit(&unit.key()))
    }
}

async fn config_of(state: Shared, headers: HeaderMap, unit: Unit) -> Result<DeviceReply<UnitConfig>, ApiError> {
    let unit = known_unit(unit)?;
    let active = session(&state, &headers)?;
    let observation = read_config(&state, &active.credentials, active.serial, unit, true, true).await
        .map_err(|e| in_session(&state, &active, e))?;
    check_installation(&state, &active)?;
    Ok(device_reply(&observation, parse_config(observation.value.clone())))
}

async fn read_config(
    state: &AppState, credentials: &Credentials, serial: u64, unit: Unit, allow_cache: bool, capture_label: bool,
) -> Result<Observed, DeviceError> {
    let path = unit.config_path(serial);
    state.device.read_and_observe(credentials, &path, allow_cache, |raw| {
        if capture_label && unit.kind() == catalogue::UnitKind::Circuit
            && state.device.serial() == Some(serial) && let Some(store) = &state.store {
            let config = parse_config(raw.clone());
            store.note_energy_label(unit, config.label.as_deref());
        }
    }).await
}

async fn controller_config(State(state): State<Shared>, headers: HeaderMap) -> Result<DeviceReply<UnitConfig>, ApiError> {
    config_of(state, headers, Unit::Controller).await
}

async fn unit_config(
    State(state): State<Shared>,
    Path((subsystem, instance)): Path<(u32, u32)>,
    headers: HeaderMap,
) -> Result<DeviceReply<UnitConfig>, ApiError> {
    config_of(state, headers, Unit::sub(subsystem, instance)).await
}

#[derive(Serialize)]
struct DatapointAnswer {
    unit: String,
    id: u32,
    reading: Reading,
    raw: Value,
}

async fn read_datapoint(state: Shared, headers: HeaderMap, query: ReadQuery, unit: Unit, id: u32) -> Result<DeviceReply<DatapointAnswer>, ApiError> {
    let dp = Catalogue::embedded().find(unit, id).ok_or_else(|| ApiError::unknown_datapoint(&unit.key(), id))?;
    let active = query.authorize(&state, &headers)?;
    let observation = match state.device.read(&active.credentials, &unit.datapoint_path(active.serial, id), true).await {
        Ok(observation) => observation,
        Err(e) => {
            let error = in_session(&state, &active, e);
            state.note_read(unit, id, Some(&error));
            return Err(error);
        }
    };
    let failure = observation.failure.clone().map(ApiError::device);
    state.note_read(unit, id, failure.as_ref());
    let raw = observation.value["value"].clone();
    Ok(device_reply(&observation, DatapointAnswer { unit: unit.key(), id, reading: interpret(dp, &raw), raw }))
}

/// The inactive datapoints known from the recording round and subsequent interactive reads.
async fn inactive_datapoints(State(state): State<Shared>, headers: HeaderMap, Query(query): Query<ReadQuery>) -> Result<Json<BTreeMap<String, i64>>, ApiError> {
    query.authorize(&state, &headers)?;
    use crate::metrics::{DeviceView, Observation};
    let snapshot = state.monitor.snapshot();
    let mut inactive = BTreeMap::new();
    let observed = match &snapshot.device { Some(DeviceView::Read(series)) => Some(series), _ => None };
    if let Some(series) = observed {
        for (key, value) in series {
            if matches!(value, Observation::Unconnected | Observation::Unavailable)
                || matches!(value, Observation::Value(number) if *number == 0.0 && (
                    (key.unit == Unit::Controller && matches!(key.id, 2053 | 2703))
                    || (key.unit.kind() == catalogue::UnitKind::Circuit && key.id == 5804))) {
                inactive.insert(key.key(), snapshot.last_poll.unwrap_or_default());
            }
        }
    }
    for ((unit, id), problem) in state.problems.lock().expect("problems lock").iter() {
        if problem["code"] != "device_not_available" { continue }
        let at = problem["at"].as_i64().unwrap_or_default();
        let key = format!("{unit}/{id}");
        let newer_round = snapshot.last_poll.is_some_and(|poll| poll > at)
            && Series::parse(&key).is_some_and(|series| observed.is_some_and(|items| items.contains_key(&series)));
        if !newer_round { inactive.insert(key, at); }
    }
    Ok(Json(inactive))
}

/// The datapoints the device did not answer at their last read, with the reason.
async fn problems(State(state): State<Shared>, headers: HeaderMap, Query(query): Query<ReadQuery>) -> Result<Json<Value>, ApiError> {
    query.authorize(&state, &headers)?;
    let list: Vec<Value> = state.problems.lock().expect("problems lock").values().cloned().collect();
    Ok(Json(json!({ "problems": list })))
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
    /// The database failed to record either the preceding observation or the write.
    change_log_failed: bool,
    /// The service has no database in which to record this write.
    change_log_unavailable: bool,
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
    if state.device.offline().await {
        return Err(ApiError::write(DeviceError::OfflineWrite));
    }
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
            Err(error) if error.transport_failure() => return Err(ApiError::device(error)),
            Err(error @ (DeviceError::Unauthorized | DeviceError::Forbidden | DeviceError::Trust { .. })) => return Err(in_session(&state, &active, error)),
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
        if let Err(error) = store.record_write(unix_now(), &unit.key(), id, &logged, &value, &Actor::of(&active), outcome).await {
            tracing::error!(%error, unit = %unit.key(), id, "the change log misses a write");
            change_log_failed = true;
        }
    }
    Ok(Json(WriteAnswer {
        unit: unit.key(),
        id,
        written: value,
        reading,
        readback_error,
        confirmed,
        change_log_failed,
        change_log_unavailable: state.store.is_none(),
    }))
}

async fn controller_read(State(state): State<Shared>, Path(id): Path<u32>, headers: HeaderMap, Query(query): Query<ReadQuery>) -> Result<DeviceReply<DatapointAnswer>, ApiError> {
    read_datapoint(state, headers, query, Unit::Controller, id).await
}

async fn unit_read(
    State(state): State<Shared>,
    Path((subsystem, instance, id)): Path<(u32, u32, u32)>,
    headers: HeaderMap,
    Query(query): Query<ReadQuery>,
) -> Result<DeviceReply<DatapointAnswer>, ApiError> {
    read_datapoint(state, headers, query, Unit::sub(subsystem, instance), id).await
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

async fn recorder(State(state): State<Shared>, headers: HeaderMap, Query(query): Query<ReadQuery>) -> Result<Json<Value>, ApiError> {
    query.authorize(&state, &headers)?;
    let status = state.recorder_status.lock().expect("status lock").clone();
    let s = state.operating();
    let network_operator = state.store.as_ref().and_then(|store| {
        catalogue::network_operator::current(&store.energy_settings(), catalogue::energy::zurich::local_day(unix_now()))
    });
    Ok(Json(json!({
        "active": state.store.is_some(),
        "interval_seconds": s.recorder_interval.as_secs_f64(),
        "raw_retention_seconds": s.raw_retention.map(|r| r.as_secs()),
        "aggregate_retention_seconds": s.aggregate_retention.map(|r| r.as_secs()),
        "settings_interval_seconds": s.settings_interval.as_secs(),
        "changes_retention_seconds": s.changes_retention.map(|r| r.as_secs()),
        "login": state.recorder_login_view(),
        "status": status,
        "network_operator": network_operator,
    })))
}

/// Removes the stored login of the recorder; the recording stops until the next sign-in.
async fn clear_recorder_login(State(state): State<Shared>, headers: HeaderMap) -> Result<Json<Value>, ApiError> {
    let active = session_with_csrf(&state, &headers)?;
    if !active.may_configure {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "settings_forbidden",
            "only members of OIDC_ADMIN_GROUP may change the settings",
            json!({}),
        ));
    }
    state.clear_recorder_login(&Actor::of(&active)).await.map_err(|e| ApiError::internal(e.to_string()))?;
    recorder(State(state), headers, Query(ReadQuery { renew: None })).await
}

#[derive(Deserialize)]
struct HistoryQuery {
    series: String,
    from: i64,
    to: i64,
    #[serde(default)]
    whole_intervals: bool,
    state_cursor: Option<i64>,
    renew: Option<bool>,
}

async fn history(State(state): State<Shared>, headers: HeaderMap, Query(query): Query<HistoryQuery>) -> Result<Json<Value>, ApiError> {
    ReadQuery { renew: query.renew }.authorize(&state, &headers)?;
    let now = unix_now();
    if query.from > query.to || query.from < 0 || query.to > now.saturating_add(86400) {
        return Err(ApiError::bad_request("from and to must be seconds since 1970, from not after to, to not after tomorrow"));
    }
    let distinct: std::collections::BTreeSet<_> = query.series.split(',').filter(|k| !k.is_empty()).collect();
    let keys: Vec<String> = distinct.into_iter().map(str::to_owned).collect();
    if keys.is_empty() || keys.len() > 200 {
        return Err(ApiError::bad_request("name between 1 and 200 series"));
    }
    for key in &keys {
        let series = Series::parse(key).ok_or_else(|| ApiError::bad_request(format!("{key} is no series")))?;
        if Catalogue::embedded().find(series.unit, series.id).is_none() {
            return Err(ApiError::unknown_datapoint(&series.unit.key(), series.id));
        }
    }
    if let Some(cursor) = query.state_cursor {
        let single_circuit = keys.len() == 1 && Series::parse(&keys[0]).is_some_and(|series|
            series.unit.kind() == catalogue::UnitKind::Circuit && series.id == catalogue::graphs::CIRCUIT_STATE && series.key() == keys[0]);
        if !query.whole_intervals || !single_circuit || !(query.from..query.to).contains(&cursor) {
            return Err(ApiError::bad_request("state_cursor requires one circuit's operating states and a timestamp inside the selected interval"));
        }
    }
    let Some(store) = &state.store else {
        let mut answer = json!({ "active": false, "resolution": "raw", "explicit_gaps": true, "series": {} });
        if query.whole_intervals { answer["incomplete"] = json!(keys); }
        return Ok(Json(answer));
    };
    let operating = state.operating();
    let timing = operating.timing();
    let (history, next) = if let Some(cursor) = query.state_cursor {
        store.circuit_history_page(&keys[0], cursor, query.to, now, operating.history_max_points, &timing).await
    } else {
        store.history_in_window(&keys, query.from, query.to, now, operating.raw_retention, operating.history_max_points, &timing, query.whole_intervals)
            .await.map(|history| (history, None))
    }.map_err(|e| ApiError::internal(e.to_string()))?;
    let mut answer = json!({ "active": true, "resolution": history.resolution, "explicit_gaps": true, "series": history.series });
    if query.whole_intervals {
        answer["incomplete"] = json!(history.incomplete);
    }
    if let Some(timestamp) = next {
        answer["next"] = json!(timestamp);
    }
    Ok(Json(answer))
}

#[derive(Deserialize)]
struct ChangesQuery {
    unit: Option<String>,
    datapoint: Option<u32>,
    /// `device` for the heat pump, `local` for the settings of this service.
    scope: Option<String>,
    /// `tool` for this interface, `outside` for a change the recorder saw.
    origin: Option<String>,
    #[serde(default)]
    page: i64,
}

/// Why nothing is stored: no database is set up.
pub(crate) fn inactive_reason(_state: &AppState) -> &'static str {
    "no_database"
}

fn change_filter(query: &ChangesQuery) -> Result<Option<String>, ApiError> {
    use crate::recorder::{ENERGY_UNIT, SERVICE_UNIT, SETTINGS_UNIT};
    match query.unit.as_deref().filter(|u| !u.is_empty()) {
        None => Ok(None),
        Some(local @ (SERVICE_UNIT | ENERGY_UNIT | SETTINGS_UNIT)) => Ok(Some(local.to_owned())),
        Some(key) => {
            let unit = Unit::parse(key).ok_or_else(|| ApiError::bad_request(format!("{key} is no part")))?;
            Ok(Some(known_unit(unit)?.key()))
        }
    }
}

/// The filters of a page of the change log; an unknown scope or origin is refused.
fn change_filters(query: &ChangesQuery) -> Result<crate::recorder::ChangeFilter, ApiError> {
    use crate::recorder::{Origin, Scope};
    let given = |text: &Option<String>| text.clone().filter(|t| !t.is_empty());
    let scope = given(&query.scope)
        .map(|s| Scope::parse(&s).ok_or_else(|| ApiError::bad_request(format!("{s} is none of the scopes device and local"))))
        .transpose()?;
    let origin = given(&query.origin)
        .map(|o| Origin::parse(&o).ok_or_else(|| ApiError::bad_request(format!("{o} is none of the origins tool and outside"))))
        .transpose()?;
    Ok(crate::recorder::ChangeFilter { unit: change_filter(query)?, datapoint: query.datapoint, scope, origin })
}

/// The entries of the change log as this session may read them: the overview of a user is his own,
/// as `/api/view` keeps it, so another user reads only that it changed. Every answer with entries
/// passes here.
fn visible_to(active: &Active, mut entries: Vec<crate::recorder::Change>) -> Vec<crate::recorder::Change> {
    for entry in entries.iter_mut().filter(|e| e.identity.as_deref() != Some(active.identity.as_str())) {
        crate::recorder::hide_layouts(entry.items.iter_mut().flatten());
    }
    entries
}

/// The change log, newest first, one page at a time, with the parts, datapoints and origins it holds.
async fn changes(State(state): State<Shared>, headers: HeaderMap, Query(query): Query<ChangesQuery>) -> Result<Json<Value>, ApiError> {
    let active = session(&state, &headers)?;
    let filter = change_filters(&query)?;
    let local_units = crate::recorder::Scope::LOCAL_UNITS;
    let Some(store) = &state.store else {
        return Ok(Json(json!({ "active": false, "reason": inactive_reason(&state), "entries": [], "total": 0, "page": 0, "page_size": crate::recorder::CHANGES_PAGE, "keys": [], "origins": [], "local_units": local_units })));
    };
    let internal = |e: crate::recorder::StoreError| ApiError::internal(e.to_string());
    let (entries, total) = store.changes(&filter, query.page).await.map_err(internal)?;
    let entries = visible_to(&active, entries);
    let (keys, origins) = store.change_metadata(filter.scope).await.map_err(internal)?;
    Ok(Json(json!({
        "active": true,
        "entries": entries,
        "total": total,
        "page": query.page.max(0),
        "page_size": crate::recorder::CHANGES_PAGE,
        "keys": keys,
        "origins": origins,
        "local_units": local_units,
        "settings_interval_seconds": state.operating().settings_interval.as_secs(),
    })))
}

/// The newest change of every datapoint of one part, for its page.
async fn latest_changes(State(state): State<Shared>, headers: HeaderMap, Query(query): Query<ChangesQuery>) -> Result<Json<Value>, ApiError> {
    let active = session(&state, &headers)?;
    let unit = change_filter(&query)?.ok_or_else(|| ApiError::bad_request("name the part with unit"))?;
    let Some(store) = &state.store else {
        return Ok(Json(json!({ "active": false, "reason": inactive_reason(&state), "entries": [] })));
    };
    let entries = store.latest_changes(&unit).await.map_err(|e| ApiError::internal(e.to_string()))?;
    Ok(Json(json!({ "active": true, "entries": visible_to(&active, entries) })))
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

/// The changes of the settings dialog alone: several, or one as before the page saved together.
#[derive(Deserialize)]
#[serde(untagged)]
enum OperatingChange {
    Several {
        values: BTreeMap<String, Option<String>>,
    },
    One {
        name: String,
        /// The new value; `null` lets the variable apply again.
        value: Option<String>,
    },
}

/// Saves values of the settings dialog as one save of the settings page and puts them into effect
/// at once; `settings_api` checks, stores and logs them.
async fn change_operating(State(state): State<Shared>, headers: HeaderMap, Json(change): Json<OperatingChange>) -> Result<Json<Value>, ApiError> {
    let active = session_with_csrf(&state, &headers)?;
    let operating = match change {
        OperatingChange::Several { values } => values,
        OperatingChange::One { name, value } => BTreeMap::from([(name, value)]),
    };
    let request = crate::settings_api::SaveRequest { operating, ..Default::default() };
    crate::settings_api::save(&state, &active, request).await.map_err(crate::settings_api::Refused::single)?;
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
        let labels = i18n::Lang::ALL.map(|lang| (lang.code(), json!({
            "loading": i18n::text(lang, "app.starting"),
            "failed": i18n::text(lang, "app.start_failed"),
            "retry": i18n::text(lang, "ui.view.retry"),
        })));
        let labels = std::collections::BTreeMap::from(labels);
        String::from_utf8_lossy(&file.data)
            .replace(BASE_PLACEHOLDER, &format!("<base href=\"{}\">", state.settings.base_path))
            .replace("__STARTUP_LANGUAGES__", &json!(labels).to_string().replace('<', "\\u003c"))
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

async fn security_headers(State(state): State<Shared>, request: axum::extract::Request, next: axum::middleware::Next) -> Response {
    let api = request.uri().path().contains("/api/");
    let sockets = if api { String::new() } else {
        live_server::socket_sources(request.uri(), request.headers(), state.settings.public_url.as_deref(), &state.settings.base_path)
    };
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    let policy = format!("default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self'; img-src 'self' data:; \
             connect-src 'self'{sockets}; frame-ancestors 'none'; base-uri 'self'; form-action 'self'; object-src 'none'");
    headers.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_str(&policy).expect("validated CSP sources"));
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
        .route("/units/inactive", get(inactive_datapoints))
        .route("/units/controller/config", get(controller_config))
        .route("/units/{subsystem}/{instance}/config", get(unit_config))
        .route("/units/controller/datapoints/{id}", get(controller_read).post(controller_write))
        .route("/units/{subsystem}/{instance}/datapoints/{id}", get(unit_read).post(unit_write))
        .route("/recorder", get(recorder))
        .route("/live", axum::routing::any(crate::live::connect))
        .route("/recorder/login/clear", axum::routing::post(clear_recorder_login))
        .route("/problems", get(problems))
        .route("/history", get(history))
        .route("/export", get(crate::export::download).post(crate::export::download_post).layer(axum::extract::DefaultBodyLimit::disable()))
        .route("/export/check", get(crate::export::check).post(crate::export::check_post).layer(axum::extract::DefaultBodyLimit::disable()))
        .route("/export/jobs", get(crate::export::jobs::status).post(crate::export::jobs::start).layer(axum::extract::DefaultBodyLimit::disable()))
        .route("/export/jobs/{id}/file", get(crate::export::jobs::file))
        .route("/changes", get(changes))
        .route("/changes/latest", get(latest_changes))
        .route("/operating", get(operating).post(change_operating))
        .route("/settings", axum::routing::post(crate::settings_api::change))
        .nest("/energy", crate::energy_api::routes())
        .route("/view", get(crate::view_api::view).post(crate::view_api::change_view))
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
    routed.layer(axum::middleware::from_fn_with_state(state.clone(), security_headers)).with_state(state)
}
