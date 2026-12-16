//! The state every page shares: language, session, units, and the calls to the backend.

mod read_cache;
use catalogue::{Reading, Unit, UnitKind};
use gloo_net::http::{Request, RequestBuilder};
use i18n::Lang;
use leptos::prelude::*;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// Longest wait for one backend call; the backend queues every device request behind the others.
const CALL_TIMEOUT_MS: u32 = 120_000;
/// Where this browser remembers the language of the interface.
pub const LANGUAGE_KEY: &str = "meiertobler-ui.language";

thread_local! {
    static BASE: String = base_from_document();
    static MODE: ArcRwSignal<Option<String>> = ArcRwSignal::new(None);
    static SESSION: ArcRwSignal<Option<SessionInfo>> = ArcRwSignal::new(None);
    static LOGIN_REASON: ArcRwSignal<Option<String>> = ArcRwSignal::new(None);
    static UNITS: ArcRwSignal<Option<Result<Discovery, Failure>>> = ArcRwSignal::new(None);
    static UNITS_LOADING: ArcRwSignal<bool> = ArcRwSignal::new(false);
}

/// The path the service answers below, from the `<base>` the server writes into the page.
fn base_from_document() -> String {
    web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.base_uri().ok().flatten())
        .and_then(|uri| web_sys::Url::new(&uri).ok())
        .map(|u| u.pathname())
        .filter(|p| p.starts_with('/') && p.ends_with('/'))
        .unwrap_or_else(|| "/".into())
}

/// `/meiertobler/` below a base path, `/` without one.
pub fn base() -> String {
    BASE.with(String::clone)
}

/// An address of this service: `url("api/units")` is `/meiertobler/api/units` below a base path.
pub fn url(path: &str) -> String {
    format!("{}{}", base(), path.trim_start_matches('/'))
}

/// `oidc` or `device`, once the service answered.
pub fn auth_mode() -> Option<String> {
    MODE.with(|m| m.get())
}

pub fn set_auth_mode(mode: String) {
    MODE.with(|m| m.set(Some(mode)));
}

/// The languages of the interface, each named in its own language, for ui-kit.
pub fn languages() -> Vec<ui_kit::text::Language> {
    Lang::ALL
        .into_iter()
        .map(|l| ui_kit::text::Language {
            code: l.code(),
            locale: l.locale(),
            name: match l {
                Lang::De => "Deutsch",
                Lang::Fr => "Français",
                Lang::It => "Italiano",
                Lang::En => "English",
            },
        })
        .collect()
}

/// The dictionary lookup ui-kit uses for its own texts and every page of this interface.
pub fn translate(code: &str, key: &str, args: &[(&str, String)]) -> String {
    i18n::format(Lang::parse(code).unwrap_or(Lang::De), key, args)
}

/// The language of the interface; ui-kit keeps the choice (`LANGUAGE_KEY`).
pub fn lang() -> Lang {
    Lang::parse(&ui_kit::text::language()).unwrap_or(Lang::De)
}

pub fn t(key: &str) -> String {
    i18n::text(lang(), key)
}

pub fn tf(key: &str, args: &[(&str, String)]) -> String {
    i18n::format(lang(), key, args)
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct SessionInfo {
    pub csrf: String,
    pub username: String,
    #[serde(default)]
    pub cache_scope: Option<String>,
}

pub fn session() -> Option<SessionInfo> {
    SESSION.with(|s| s.get())
}

thread_local! {
    /// Counts the sessions of this page: every sign-in, sign-out and change of the server session
    /// (its CSRF token) starts a new one, also where the user name stays the same.
    static GENERATION: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// The session the page works for now; a task takes it before it waits for an answer.
pub fn generation() -> u64 {
    GENERATION.with(|g| g.get())
}

/// Whether the session a task started in is still the session of the page. An answer of an earlier
/// session changes nothing.
pub fn is_current(generation: u64) -> bool {
    self::generation() == generation
}

pub fn set_session(info: Option<SessionInfo>) {
    let changed = SESSION.with(|s| s.with_untracked(|now| now != &info));
    let connect = changed.then(|| info.as_ref().map(|info| info.csrf.clone())).flatten();
    if changed {
        crate::live::stop();
        GENERATION.with(|g| g.set(g.get() + 1));
        UNITS.with(|u| u.set(None));
        UNITS_LOADING.with(|loading| loading.set(false));
        KNOWN.with(|k| k.borrow_mut().clear());
        VALID.with(|k| k.borrow_mut().clear());
        UNSUPPORTED.with(|u| u.borrow_mut().clear());
        FAILED.with(|f| f.set(Default::default()));
        CONNECTION.with(|c| c.set(Connection::default()));
        REACHABILITY.with(|c| c.set(Reachability::default()));
        PROBING.with(|p| p.set(false));
        ui_kit::view::forget();
    }
    if changed || info.is_none() {
        read_cache::switch(info.as_ref().and_then(|s| s.cache_scope.as_deref()));
    }
    SESSION.with(|s| s.set(info));
    if let Some(token) = connect { crate::live::connect(token); }
}

pub fn login_reason() -> Option<String> {
    LOGIN_REASON.with(|s| s.get())
}

pub fn set_login_reason(code: Option<String>) {
    LOGIN_REASON.with(|s| s.set(code.filter(|reason| reason != "no_session")));
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct ErrorBody {
    pub code: String,
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub params: Value,
}

/// Why a backend call failed, from the user's side.
#[derive(Clone, Debug, PartialEq)]
pub enum Failure {
    Offline,
    Unreachable(String),
    Api { status: u16, body: ErrorBody },
}

impl Failure {
    pub fn is_connection_loss(&self) -> bool {
        self.offline_target().is_some()
    }

    fn invalidates_cache(&self) -> bool {
        matches!(self, Self::Api { status: 401 | 403 | 404 | 410 | 416, .. }) ||
            matches!(self, Self::Api { body, .. } if matches!(body.code.as_str(),
                "tls_trust" | "device_forbidden" | "device_not_available" | "device_not_found" | "device_not_implemented" | "invalid_response"))
    }

    fn offline_target(&self) -> Option<OfflineTarget> {
        match self {
            Self::Offline | Self::Unreachable(_) => Some(OfflineTarget::Backend),
            Self::Api { body, .. } if matches!(body.code.as_str(), "device_unreachable" | "device_timeout") => Some(OfflineTarget::Device),
            Self::Api { status: 502..=504, body } if body.code == "service_unreachable" => Some(OfflineTarget::Backend),
            _ => None,
        }
    }
    pub fn code(&self) -> String {
        match self {
            Failure::Offline => "offline".into(),
            Failure::Unreachable(_) => "service_unreachable".into(),
            Failure::Api { body, .. } => body.code.clone(),
        }
    }

    pub fn detail(&self) -> String {
        match self {
            Failure::Offline => String::new(),
            Failure::Unreachable(detail) => detail.clone(),
            Failure::Api { status, body } => format!("HTTP {status} {}: {}", body.code, body.message),
        }
    }

    pub fn params(&self) -> Value {
        match self {
            Failure::Api { body, .. } => body.params.clone(),
            _ => Value::Null,
        }
    }
}

impl From<ErrorBody> for Failure {
    fn from(body: ErrorBody) -> Failure {
        Failure::Api { status: 0, body }
    }
}

/// Codes after which the session is gone and the login page shows again with the reason.
const SESSION_ENDED: [&str; 3] = ["no_session", "session_expired", "device_login_refused"];

fn with_timeout(request: RequestBuilder) -> RequestBuilder {
    let signal = web_sys::AbortSignal::timeout_with_u32(CALL_TIMEOUT_MS);
    request.abort_signal(Some(&signal))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OfflineTarget {
    Backend,
    Device,
}

#[derive(Clone, Copy, Default, PartialEq)]
struct Reachability {
    backend_offline: bool,
    device_offline: bool,
}

thread_local! {
    static REACHABILITY: ArcRwSignal<Reachability> = ArcRwSignal::new(Reachability::default());
    static PROBING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static REQUEST_ORDER: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static LAST_BACKEND_CHECK: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static LAST_DEVICE_CHECK: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

pub fn offline_target() -> Option<OfflineTarget> {
    REACHABILITY.with(|r| r.with(|r| if r.backend_offline { Some(OfflineTarget::Backend) } else if r.device_offline { Some(OfflineTarget::Device) } else { None }))
}

fn next_request() -> u64 {
    REQUEST_ORDER.with(|counter| { let next = counter.get() + 1; counter.set(next); next })
}

fn reachability(target: OfflineTarget, offline: bool, order: u64) {
    let last = match target { OfflineTarget::Backend => &LAST_BACKEND_CHECK, OfflineTarget::Device => &LAST_DEVICE_CHECK };
    if !last.with(|last| { if order < last.get() { false } else { last.set(order); true } }) { return; }
    REACHABILITY.with(|r| {
        let mut next = r.get_untracked();
        match target {
            OfflineTarget::Backend => next.backend_offline = offline,
            OfflineTarget::Device => next.device_offline = offline,
        }
        if next != r.get_untracked() { r.set(next); }
    });
}

pub fn cached_path_at(path: &str) -> Option<f64> { read_cache::cached_at(path) }
pub fn last_path_at(path: &str) -> Option<f64> { read_cache::last_at(path) }
pub fn cached_at(unit: Unit, id: u32) -> Option<f64> { cached_path_at(&format!("{}/datapoints/{id}", unit_path(unit))) }

struct Wire {
    body: String,
    observed_at: f64,
    cached: Option<Failure>,
    device_live: bool,
}

fn connection_failure(error: gloo_net::Error) -> Failure {
    if web_sys::window().is_some_and(|w| !w.navigator().on_line()) { Failure::Offline } else { Failure::Unreachable(error.to_string()) }
}

fn device_failure(code: &str) -> Failure {
    Failure::Api { status: 503, body: ErrorBody { code: code.into(), message: String::new(), params: Value::Null } }
}

fn invalid_body(detail: String) -> Failure {
    Failure::Api { status: 200, body: ErrorBody { code: "invalid_response".into(), message: detail, params: Value::Null } }
}

async fn receive(request: Result<gloo_net::http::Request, gloo_net::Error>, started: u64) -> Result<Wire, Failure> {
    // navigator.onLine is a hint about the network adapter; localhost can still answer.
    let response = request.map_err(connection_failure)?.send().await.map_err(connection_failure)?;
    let status = response.status();
    let text = response.text().await.map_err(connection_failure)?;
    if (200..300).contains(&status) {
        let headers = response.headers();
        let source = headers.get("x-smartguard-source");
        let cache = source.as_deref() == Some("cache");
        let observed = headers.get("x-smartguard-observed-at").and_then(|at| at.parse::<f64>().ok()).filter(|at| at.is_finite() && *at > 0.0);
        if cache && observed.is_none() {
            return Err(invalid_body("cached reading without observation time".into()));
        }
        let error = headers.get("x-smartguard-error");
        let cached = cache.then(|| {
            let mut failure = device_failure(error.as_deref().unwrap_or("device_unreachable"));
            if let Failure::Api { body, .. } = &mut failure
                && let Some(seconds) = headers.get("x-smartguard-timeout-seconds").and_then(|s| s.parse::<f64>().ok()).filter(|s| s.is_finite()) {
                body.params = serde_json::json!({ "seconds": seconds });
            }
            failure
        });
        return Ok(Wire {
            body: if text.is_empty() { "null".into() } else { text },
            observed_at: observed.unwrap_or_else(|| js_sys::Date::now() / 1000.0),
            cached,
            device_live: source.as_deref() == Some("live"),
        });
    }
    let body: ErrorBody = serde_json::from_str(&text).unwrap_or(ErrorBody {
        code: "service_unreachable".into(),
        message: format!("HTTP {status}: {}", text.chars().take(200).collect::<String>()),
        params: Value::Null,
    });
    if is_current(started) && matches!(body.code.as_str(), "tls_trust" | "device_forbidden") {
        read_cache::switch(None);
        KNOWN.with(|k| k.borrow_mut().clear());
        VALID.with(|k| k.borrow_mut().clear());
    }
    // only an answer of the session of the page ends it; a late answer of an earlier one does not
    if SESSION_ENDED.contains(&body.code.as_str()) && is_current(started) && session().is_some()
        && !ui_kit::oidc::logout_pending() {
        let resume_oidc = status == 401 && auth_mode().as_deref() == Some("oidc")
            && matches!(body.code.as_str(), "no_session" | "session_expired");
        set_login_reason((!resume_oidc).then(|| body.code.clone()));
        set_session(None);
        if resume_oidc && !crate::auth::browser().start() {
            set_login_reason(Some("oidc_session".into()));
        }
    }
    Err(Failure::Api { status, body })
}

const IDENTITY: &str = "/api/device/identity";

fn observe(path: &str, answer: &Result<Wire, Failure>, started: u64, order: u64) {
    if !is_current(started) || SESSION.with(|s| s.with_untracked(Option::is_none)) { return; }
    let failure = match answer { Err(f) => Some(f), Ok(wire) => wire.cached.as_ref() };
    let offline = failure.and_then(Failure::offline_target);
    reachability(OfflineTarget::Backend, offline == Some(OfflineTarget::Backend), order);
    if let Ok(wire) = answer && wire.device_live {
        reachability(OfflineTarget::Device, false, order);
    }
    if path == IDENTITY && offline == Some(OfflineTarget::Device) {
        reachability(OfflineTarget::Device, true, order);
    }
}

/// Only a failed identity check confirms that the device is down. A single slow or refused
/// datapoint can fail while other addresses on the same device are still usable.
fn verify_connection(started: u64) {
    if !is_current(started) || SESSION.with(|s| s.with_untracked(Option::is_none)) || PROBING.with(|p| p.replace(true)) { return; }
    leptos::task::spawn_local(async move {
        loop {
            if REACHABILITY.with(|r| r.get_untracked().backend_offline) {
                let order = next_request();
                let confirmed = receive(with_timeout(Request::get(&url("/api/session"))).build(), started).await;
                if !is_current(started) { return; }
                observe("/api/session", &confirmed, started, order);
                match confirmed {
                    Ok(reply) => match serde_json::from_str::<SessionInfo>(&reply.body) {
                        Ok(info) if SESSION.with(|s| s.with_untracked(|old| old.as_ref() != Some(&info))) => {
                            set_session(Some(info));
                            load_units(false);
                            return;
                        }
                        Ok(_) => (),
                        Err(_) => { set_session(None); return; }
                    },
                    Err(error) if error.is_connection_loss() => {
                        gloo_timers::future::TimeoutFuture::new(5_000).await;
                        if !is_current(started) { return; }
                        continue;
                    }
                    Err(_) => { set_session(None); return; }
                }
            }
            let order = next_request();
            let result = receive(with_timeout(Request::get(&url(IDENTITY))).build(), started).await;
            if !is_current(started) { return; }
            observe(IDENTITY, &result, started, order);
            if result.as_ref().is_ok_and(|wire| wire.cached.is_none()) {
                reachability(OfflineTarget::Device, false, order);
                if read_cache::cached_at("/api/units").is_some() || UNITS.with(|u| u.with_untracked(|answer|
                    matches!(answer, Some(Err(failure)) if failure.is_connection_loss()))) {
                    load_units(true);
                }
            }
            if !result.as_ref().map_or_else(Failure::is_connection_loss, |wire| wire.cached.is_some()) { break; }
            gloo_timers::future::TimeoutFuture::new(5_000).await;
            if !is_current(started) { return; }
        }
        PROBING.with(|p| p.set(false));
    });
}

/// Network events trigger a real probe: the local HTTP service may work even when the
/// browser reports that its network adapter is offline.
pub fn check_connection() { verify_connection(generation()); }

fn track(path: &str, result: &Result<Wire, Failure>, started: u64, order: u64) {
    observe(path, result, started, order);
    if result.as_ref().map_or_else(Failure::is_connection_loss, |wire| wire.cached.is_some()) {
        verify_connection(started);
    }
}

async fn finish<T: DeserializeOwned>(request: Result<gloo_net::http::Request, gloo_net::Error>, started: u64) -> Result<T, Failure> {
    let order = next_request();
    let result = receive(request, started).await;
    track("", &result, started, order);
    serde_json::from_str(&result?.body).map_err(|e| invalid_body(e.to_string()))
}

/// How long a read lost in the network waits before it is sent once more.
const RETRY_AFTER_MS: u32 = 1_000;

/// Whether a failure happened in the network before an answer: the browser drops the requests
/// in flight when its network changes. A timeout is no such failure; it already waited.
fn lost_in_network(failure: &Failure) -> bool {
    match failure {
        Failure::Unreachable(detail) => {
            let detail = detail.to_ascii_lowercase();
            !detail.contains("timeout") && !detail.contains("abort")
        }
        _ => false,
    }
}

/// Reads `path` of this service, for example `/api/units`, below the base path. A read lost in
/// the network is sent once more after a second; it changes nothing on the device.
pub async fn get<T: DeserializeOwned>(path: &str) -> Result<T, Failure> {
    get_observed(path, path).await.map(|(value, _, _)| value)
}

async fn get_observed<T: DeserializeOwned>(path: &str, request_path: &str) -> Result<(T, f64, Option<Failure>), Failure> {
    let started = generation();
    let request = || receive(with_timeout(Request::get(&url(request_path))).build(), started);
    let mut order = next_request();
    let mut result = request().await;
    if result.as_ref().err().is_some_and(lost_in_network) {
        gloo_timers::future::TimeoutFuture::new(RETRY_AFTER_MS).await;
        if is_current(started) {
            order = next_request();
            result = request().await;
        }
    }
    if !is_current(started) {
        return Err(result.err().unwrap_or_else(|| Failure::Api {
            status: 401, body: ErrorBody { code: "session_expired".into(), message: String::new(), params: Value::Null }
        }));
    }
    track(path, &result, started, order);
    let eligible = is_current(started) && SESSION.with(|s| s.with_untracked(Option::is_some)) && read_cache::cacheable(path);
    let (entry, failure) = match result {
        Ok(wire) => (read_cache::Entry { body: wire.body, observed_at: wire.observed_at }, wire.cached),
        Err(failure) if eligible && failure.is_connection_loss() => {
            let Some(entry) = read_cache::get(path) else { return Err(failure) };
            let value = serde_json::from_str(&entry.body).map_err(|e| {
                read_cache::forget(path);
                invalid_body(e.to_string())
            })?;
            read_cache::served(path, Some(entry.observed_at));
            return Ok((value, entry.observed_at, Some(failure)));
        }
        Err(failure) => {
            if eligible {
                if failure.invalidates_cache() { read_cache::forget(path); } else { read_cache::served(path, None); }
            }
            return Err(failure);
        }
    };
    let entry = if eligible && failure.is_some() && read_cache::last_at(path).is_some_and(|at| at > entry.observed_at) {
        read_cache::get(path).unwrap_or(entry)
    } else { entry };
    let value = serde_json::from_str(&entry.body).map_err(|e| {
        if eligible { read_cache::forget(path); }
        invalid_body(e.to_string())
    })?;
    let at = entry.observed_at;
    if eligible {
        read_cache::served(path, failure.as_ref().map(|_| at));
        read_cache::store(path, entry);
    }
    Ok((value, at, failure))
}

pub async fn post<T: DeserializeOwned>(path: &str, body: &Value) -> Result<T, Failure> {
    let started = generation();
    let csrf = session().map(|s| s.csrf).unwrap_or_default();
    finish(with_timeout(Request::post(&url(path))).header("x-csrf-token", &csrf).json(body), started).await
}

/// Posts `fields` as one urlencoded form body to `path`, as a native form would send them; the
/// request carries the session cookie, and the token of the session is a field of the body.
pub async fn post_form<T: DeserializeOwned>(path: &str, fields: &[(String, String)]) -> Result<T, Failure> {
    let started = generation();
    let body = fields.iter().map(|(key, value)| format!("{}={}", js_sys::encode_uri_component(key), js_sys::encode_uri_component(value))).collect::<Vec<_>>().join("&");
    finish(Request::post(&url(path)).header("content-type", "application/x-www-form-urlencoded").body(body), started).await
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct UnitConfig {
    pub label: Option<String>,
    pub enabled: bool,
    #[serde(default)]
    pub raw: Value,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct UnitState {
    pub key: String,
    pub kind: UnitKind,
    pub config: Option<UnitConfig>,
    pub error: Option<ErrorBody>,
}

impl UnitState {
    pub fn unit(&self) -> Option<Unit> {
        Unit::parse(&self.key)
    }

    pub fn enabled(&self) -> bool {
        self.config.as_ref().is_some_and(|c| c.enabled)
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Discovery {
    pub serial: u64,
    pub heat_pump: Option<u32>,
    pub heat_pump_reading: Option<Reading>,
    pub heat_pump_error: Option<ErrorBody>,
    pub units: Vec<UnitState>,
}

impl Discovery {
    pub fn enabled(&self) -> Vec<Unit> {
        self.units.iter().filter(|u| u.enabled()).filter_map(UnitState::unit).collect()
    }
}

pub fn units() -> Option<Result<Discovery, Failure>> {
    UNITS.with(|u| u.get())
}

pub(crate) fn track_units() {
    UNITS.with(|u| u.track());
}

/// The name configured on the controller for this unit, without copying the discovery response.
pub fn configured_unit_label(unit: Unit) -> Option<String> {
    UNITS.with(|discovery| discovery.with(|answer| {
        let units = &answer.as_ref()?.as_ref().ok()?.units;
        let config = units.iter().find(|item| item.unit() == Some(unit))?.config.as_ref()?;
        let name = config.label.as_deref()?.trim();
        (!name.is_empty()).then(|| name.to_owned())
    }))
}

/// A unit page may reread its device configuration between two installation scans.
pub fn update_unit_config(unit: Unit, config: &UnitConfig) {
    UNITS.with(|discovery| {
        discovery.maybe_update(|answer| {
            let Some(Ok(installed)) = answer else { return false };
            let Some(entry) = installed.units.iter_mut().find(|item| item.unit() == Some(unit)) else { return false };
            if entry.config.as_ref() == Some(config) && entry.error.is_none() { return false; }
            entry.config = Some(config.clone());
            entry.error = None;
            true
        });
    });
}

/// Refreshes the existing discovery in place. A new session starts without the old discovery.
pub fn load_units(force: bool) {
    if UNITS_LOADING.with(|loading| loading.get_untracked()) || (!force && UNITS.with(|u| u.with_untracked(Option::is_some))) {
        return;
    }
    UNITS_LOADING.with(|loading| loading.set(true));
    let started = generation();
    leptos::task::spawn_local(async move {
        let result = get::<Discovery>("/api/units").await;
        if is_current(started) && session().is_some() {
            UNITS_LOADING.with(|loading| loading.set(false));
            UNITS.with(|u| u.maybe_update(|previous| {
                if previous.as_ref() == Some(&result) { return false; }
                *previous = Some(result);
                true
            }));
        }
    });
}

/// The backend path of a unit.
pub fn unit_path(unit: Unit) -> String {
    format!("/api/units/{}", unit.key())
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct DatapointAnswer {
    pub reading: Reading,
    #[serde(default)]
    pub raw: Value,
}

thread_local! {
    /// The last answer of every datapoint read in this session and the time of that read.
    static KNOWN: std::cell::RefCell<std::collections::HashMap<String, (DatapointAnswer, f64)>> = Default::default();
    /// The last actual value, retained when a later reading is missing or invalid.
    static VALID: std::cell::RefCell<std::collections::HashMap<String, (DatapointAnswer, f64)>> = Default::default();
}

fn known_key(unit: Unit, id: u32) -> String {
    format!("{}/{id}", unit.key())
}

/// The last value read from a datapoint in this session, with the time of the read in seconds.
pub fn last_known(unit: Unit, id: u32) -> Option<(DatapointAnswer, f64)> {
    KNOWN.with(|k| k.borrow().get(&known_key(unit, id)).cloned())
}

pub(crate) fn last_valid(unit: Unit, id: u32) -> Option<(DatapointAnswer, f64)> {
    VALID.with(|k| k.borrow().get(&known_key(unit, id)).cloned())
}

fn remember_valid(key: &str, answer: &DatapointAnswer, at: f64) {
    if matches!(answer.reading, Reading::Value { .. }) {
        VALID.with(|known| {
            let mut known = known.borrow_mut();
            if known.get(key).is_none_or(|(_, previous)| *previous < at) {
                known.insert(key.to_owned(), (answer.clone(), at));
            }
        });
    }
}

/// A recorder observation updates the same in-memory reading cache, without extending the
/// per-user connection status or replacing a newer direct reading or write confirmation.
pub(crate) fn remember_round(at: i64, readings: &BTreeMap<String, Reading>, unavailable: &BTreeSet<String>) {
    let at = at as f64;
    KNOWN.with(|known| {
        let mut known = known.borrow_mut();
        for (key, reading) in readings {
            if !remember_available(key, at) { continue; }
            if known.get(key).is_none_or(|(_, previous)| *previous < at) {
                let answer = DatapointAnswer { reading: reading.clone(), raw: Value::Null };
                remember_valid(key, &answer, at);
                known.insert(key.clone(), (answer, at));
            }
        }
    });
    for key in unavailable {
        remember_unavailable(key, at);
    }
    // A confirmed device answer supersedes a failed HTTP read of the same point.
    FAILED.with(|failed| {
        let recovered = |key: &String, (_, failed_at): &(Failure, f64)| {
            *failed_at < at && (readings.contains_key(key) || unavailable.contains(key))
        };
        if failed.with_untracked(|points| points.iter().any(|(key, failure)| recovered(key, failure))) {
            failed.update(|points| points.retain(|key, failure| !recovered(key, failure)));
        }
    });
}

/// Keeps what the device answered last for a datapoint, with the time of that answer.
fn remember(unit: Unit, id: u32, answer: DatapointAnswer, at: f64, live: bool) {
    let key = known_key(unit, id);
    if !remember_available(&key, at) { return; }
    remember_valid(&key, &answer, at);
    KNOWN.with(|known| {
        let mut known = known.borrow_mut();
        if known.get(&key).is_none_or(|(_, previous)| *previous <= at) {
            known.insert(key, (answer, at));
        }
    });
    if !live { return; }
    CONNECTION.with(|c| c.update(|c| {
        c.answers += 1;
        c.last_answer = Some(at);
        c.failure = None;
    }));
}

/// What this session knows of the way to the SmartGuard: the number of answers so far, the time
/// of the last one, and the failure of the last read that did not reach the device.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Connection {
    pub answers: u64,
    pub last_answer: Option<f64>,
    pub failure: Option<(Failure, f64)>,
}

thread_local! {
    static CONNECTION: ArcRwSignal<Connection> = ArcRwSignal::new(Connection::default());
}

/// The state of the way to the SmartGuard; a view that reads it follows every answer.
pub fn connection() -> Connection {
    CONNECTION.with(|c| c.get())
}

thread_local! {
    /// The datapoints this installation does not offer (status 416) as far as read in this session.
    static UNSUPPORTED: std::cell::RefCell<std::collections::HashMap<String, f64>> = Default::default();
}

/// Whether a read of this session found that the installation does not offer the datapoint.
pub fn unsupported(unit: Unit, id: u32) -> bool {
    UNSUPPORTED.with(|u| u.borrow().contains_key(&known_key(unit, id)))
}

fn remember_available(key: &str, at: f64) -> bool {
    UNSUPPORTED.with(|points| {
        let mut points = points.borrow_mut();
        if points.get(key).is_some_and(|previous| *previous >= at) { return false; }
        points.remove(key);
        true
    })
}

fn remember_unavailable(key: &str, at: f64) {
    KNOWN.with(|known| {
        let mut known = known.borrow_mut();
        if known.get(key).is_some_and(|(_, previous)| *previous >= at) { return; }
        let stored = UNSUPPORTED.with(|points| {
            let mut points = points.borrow_mut();
            if points.get(key).is_some_and(|previous| *previous >= at) { return false; }
            points.insert(key.to_owned(), at);
            true
        });
        if stored {
            known.remove(key);
            VALID.with(|valid| valid.borrow_mut().remove(key));
        }
    });
}

thread_local! {
    /// The datapoints whose latest read in this session failed, with that failure and its time.
    /// Only the next answer of the same datapoint removes an entry.
    static FAILED: ArcRwSignal<std::collections::HashMap<String, (Failure, f64)>> = ArcRwSignal::new(Default::default());
}

/// The failure of the latest read of a datapoint, where that read failed; a view that asks follows
/// every change.
pub fn read_failure(unit: Unit, id: u32) -> Option<(Failure, f64)> {
    FAILED.with(|f| f.with(|f| f.get(&known_key(unit, id)).cloned()))
}

pub async fn read(unit: Unit, id: u32) -> Result<DatapointAnswer, Failure> {
    read_datapoint(unit, id, true).await
}

pub(crate) async fn refresh_reading(unit: Unit, id: u32) -> Result<DatapointAnswer, Failure> {
    read_datapoint(unit, id, false).await
}

async fn read_datapoint(unit: Unit, id: u32, renew: bool) -> Result<DatapointAnswer, Failure> {
    let started = generation();
    let path = format!("{}/datapoints/{id}", unit_path(unit));
    let request_path = if renew { path.clone() } else { format!("{path}?renew=false") };
    let result = get_observed::<DatapointAnswer>(&path, &request_path).await;
    if !is_current(started) {
        return result.map(|(answer, _, _)| answer);
    }
    let key = known_key(unit, id);
    match &result {
        Ok((answer, at, failure)) => {
            remember(unit, id, answer.clone(), *at, failure.is_none());
            FAILED.with(|f| {
                if let Some(failure) = failure {
                    let now = js_sys::Date::now() / 1000.0;
                    f.update(|f| { f.insert(key.clone(), (failure.clone(), now)); });
                } else if f.with_untracked(|f| f.contains_key(&key)) {
                    f.update(|f| {
                        f.remove(&key);
                    });
                }
            });
        }
        // a datapoint the installation does not offer is no failed read: it has no value to miss
        Err(failure) if failure.code() == "device_not_available" => {
            remember_unavailable(&key, js_sys::Date::now() / 1000.0);
            FAILED.with(|f| {
                if f.with_untracked(|f| f.contains_key(&key)) {
                    f.update(|f| {
                        f.remove(&key);
                    });
                }
            });
        }
        Err(failure) => {
            if failure.invalidates_cache() {
                KNOWN.with(|k| k.borrow_mut().remove(&key));
                VALID.with(|k| k.borrow_mut().remove(&key));
            }
            let now = js_sys::Date::now() / 1000.0;
            if !crate::format::is_refused(failure) {
                let failure = failure.clone();
                CONNECTION.with(|c| c.update(|c| c.failure = Some((failure, now))));
            }
            let failure = failure.clone();
            FAILED.with(|f| f.update(|f| {
                f.insert(key, (failure, now));
            }));
        }
    }
    result.map(|(answer, _, _)| answer)
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct WriteAnswer {
    pub written: Value,
    pub reading: Option<Reading>,
    pub readback_error: Option<ErrorBody>,
    pub confirmed: bool,
    #[serde(default)]
    pub change_log_failed: bool,
    #[serde(default)]
    pub change_log_unavailable: bool,
}

/// One entry of the change log: `origin` is `tool` with the user, or `outside` with the time
/// span from `after` to `at`.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Change {
    pub unit: String,
    pub datapoint: u32,
    pub after: Option<f64>,
    pub at: f64,
    pub old: Option<Value>,
    pub new: Value,
    pub origin: String,
    pub username: Option<String>,
    /// `device` for the heat pump, `local` for a setting of this service.
    #[serde(default)]
    pub scope: String,
    /// The user of a change through this interface, `<external>` for a change seen by the recorder.
    #[serde(default)]
    pub actor: String,
    /// `device` or `oidc`: how the user signed in, where it is recorded.
    #[serde(default)]
    pub sign_in: Option<String>,
    /// The subject of the identity provider, for an OpenID Connect sign-in.
    #[serde(default)]
    pub subject: Option<String>,
    /// `confirmed`, `differs` or `readback_failed` for a write through this interface.
    #[serde(default)]
    pub outcome: Option<String>,
    /// The value sent, where the read-back did not confirm it.
    #[serde(default)]
    pub requested: Option<Value>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct ChangeKey {
    pub unit: String,
    pub datapoint: u32,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct ChangesAnswer {
    pub active: bool,
    #[serde(default)]
    pub reason: Option<String>,
    pub entries: Vec<Change>,
    #[serde(default)]
    pub total: i64,
    #[serde(default)]
    pub page: i64,
    #[serde(default)]
    pub page_size: i64,
    #[serde(default)]
    pub keys: Vec<ChangeKey>,
    /// `tool` and `outside`, as far as the log holds entries of them.
    #[serde(default)]
    pub origins: Vec<String>,
}

/// Writes a value. The read-back of the device, also one that differs from the value sent, is the
/// newest answer of the datapoint; the value sent is never kept where no read-back arrived.
pub async fn write(unit: Unit, id: u32, value: Value) -> Result<WriteAnswer, Failure> {
    match offline_target() {
        Some(OfflineTarget::Backend) => return Err(Failure::Offline),
        Some(OfflineTarget::Device) => return Err(device_failure("device_unreachable")),
        None => (),
    }
    let started = generation();
    let result = post::<WriteAnswer>(&format!("{}/datapoints/{id}", unit_path(unit)), &serde_json::json!({ "value": value })).await;
    if !is_current(started) {
        return result;
    }
    if let Ok(answer) = &result {
        if let Some(reading) = &answer.reading {
            let at = js_sys::Date::now() / 1000.0;
            let known = DatapointAnswer { reading: reading.clone(), raw: Value::Null };
            let path = format!("{}/datapoints/{id}", unit_path(unit));
            read_cache::served(&path, None);
            read_cache::store(&path, read_cache::Entry { body: serde_json::json!({"reading": reading, "raw": null}).to_string(), observed_at: at });
            remember(unit, id, known, at, true);
        }
    }
    result
}
