//! The state every page shares: language, session, units, and the calls to the backend.

use catalogue::{Reading, Unit, UnitKind};
use gloo_net::http::{Request, RequestBuilder};
use i18n::Lang;
use leptos::prelude::*;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

/// Longest wait for one backend call; the backend queues every device request behind the others.
const CALL_TIMEOUT_MS: u32 = 120_000;
const LANGUAGE_KEY: &str = "meiertobler-ui.language";

thread_local! {
    static BASE: String = base_from_document();
    static MODE: ArcRwSignal<Option<String>> = ArcRwSignal::new(None);
    static LANG: ArcRwSignal<Lang> = ArcRwSignal::new(initial_lang());
    static SESSION: ArcRwSignal<Option<SessionInfo>> = ArcRwSignal::new(None);
    static LOGIN_REASON: ArcRwSignal<Option<String>> = ArcRwSignal::new(None);
    static UNITS: ArcRwSignal<Option<Result<Discovery, Failure>>> = ArcRwSignal::new(None);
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

fn storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok().flatten()
}

fn initial_lang() -> Lang {
    storage().and_then(|s| s.get_item(LANGUAGE_KEY).ok().flatten()).and_then(|c| Lang::parse(&c)).unwrap_or(Lang::De)
}

pub fn lang() -> Lang {
    LANG.with(|l| l.get())
}

pub fn lang_untracked() -> Lang {
    LANG.with(|l| l.get_untracked())
}

pub fn set_lang(lang: Lang) {
    if let Some(s) = storage() {
        let _ = s.set_item(LANGUAGE_KEY, lang.code());
    }
    if let Some(root) = web_sys::window().and_then(|w| w.document()).and_then(|d| d.document_element()) {
        let _ = root.set_attribute("lang", lang.code());
    }
    LANG.with(|l| l.set(lang));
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
}

pub fn session() -> Option<SessionInfo> {
    SESSION.with(|s| s.get())
}

pub fn set_session(info: Option<SessionInfo>) {
    if info.is_none() {
        UNITS.with(|u| u.set(None));
    }
    SESSION.with(|s| s.set(info));
}

pub fn login_reason() -> Option<String> {
    LOGIN_REASON.with(|s| s.get())
}

pub fn set_login_reason(code: Option<String>) {
    LOGIN_REASON.with(|s| s.set(code));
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

async fn finish<T: DeserializeOwned>(request: Result<gloo_net::http::Request, gloo_net::Error>) -> Result<T, Failure> {
    let online = web_sys::window().map(|w| w.navigator().on_line()).unwrap_or(true);
    if !online {
        return Err(Failure::Offline);
    }
    let request = request.map_err(|e| Failure::Unreachable(e.to_string()))?;
    let response = request.send().await.map_err(|e| Failure::Unreachable(e.to_string()))?;
    let status = response.status();
    let text = response.text().await.map_err(|e| Failure::Unreachable(e.to_string()))?;
    if (200..300).contains(&status) {
        let text = if text.is_empty() { "null".to_owned() } else { text };
        return serde_json::from_str(&text).map_err(|e| Failure::Unreachable(format!("{e}: {text}")));
    }
    let body: ErrorBody = serde_json::from_str(&text).unwrap_or(ErrorBody {
        code: "service_unreachable".into(),
        message: format!("HTTP {status}: {}", text.chars().take(200).collect::<String>()),
        params: Value::Null,
    });
    if SESSION_ENDED.contains(&body.code.as_str()) && session().is_some() {
        set_login_reason(Some(body.code.clone()));
        set_session(None);
    }
    Err(Failure::Api { status, body })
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
    let first = finish(with_timeout(Request::get(&url(path))).build()).await;
    match first {
        Err(failure) if lost_in_network(&failure) => {
            gloo_timers::future::TimeoutFuture::new(RETRY_AFTER_MS).await;
            finish(with_timeout(Request::get(&url(path))).build()).await
        }
        other => other,
    }
}

pub async fn post<T: DeserializeOwned>(path: &str, body: &Value) -> Result<T, Failure> {
    let csrf = session().map(|s| s.csrf).unwrap_or_default();
    finish(with_timeout(Request::post(&url(path))).header("x-csrf-token", &csrf).json(body)).await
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

/// Reads the configuration of every unit once per session; `force` reads it again.
pub fn load_units(force: bool) {
    let loaded = UNITS.with(|u| u.get_untracked().is_some());
    if loaded && !force {
        return;
    }
    if force {
        UNITS.with(|u| u.set(None));
    }
    leptos::task::spawn_local(async move {
        let result = get::<Discovery>("/api/units").await;
        if session().is_some() {
            UNITS.with(|u| u.set(Some(result)));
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

pub async fn read(unit: Unit, id: u32) -> Result<DatapointAnswer, Failure> {
    get(&format!("{}/datapoints/{id}", unit_path(unit))).await
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct WriteAnswer {
    pub written: Value,
    pub reading: Option<Reading>,
    pub readback_error: Option<ErrorBody>,
    pub confirmed: bool,
    #[serde(default)]
    pub change_log_failed: bool,
}

/// One entry of the change log: `origin` is `tool` with the user, or `outside` with the time
/// span from `after` to `at`.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Change {
    pub unit: String,
    pub datapoint: u32,
    #[serde(default)]
    pub setting: Option<String>,
    pub after: Option<f64>,
    pub at: f64,
    pub old: Option<Value>,
    pub new: Value,
    pub origin: String,
    pub username: Option<String>,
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
}

pub async fn write(unit: Unit, id: u32, value: Value) -> Result<WriteAnswer, Failure> {
    post(&format!("{}/datapoints/{id}", unit_path(unit)), &serde_json::json!({ "value": value })).await
}
