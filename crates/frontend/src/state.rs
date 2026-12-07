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
/// Where this browser remembers the language of the interface.
pub const LANGUAGE_KEY: &str = "meiertobler-ui.language";

thread_local! {
    static BASE: String = base_from_document();
    static MODE: ArcRwSignal<Option<String>> = ArcRwSignal::new(None);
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
    let changed = SESSION.with(|s| s.with_untracked(|now| now.as_ref().map(|n| n.csrf.clone()) != info.as_ref().map(|i| i.csrf.clone())));
    if changed {
        GENERATION.with(|g| g.set(g.get() + 1));
        UNITS.with(|u| u.set(None));
        KNOWN.with(|k| k.borrow_mut().clear());
        UNSUPPORTED.with(|u| u.borrow_mut().clear());
        FAILED.with(|f| f.set(Default::default()));
        CONNECTION.with(|c| c.set(Connection::default()));
        ui_kit::view::forget();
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

async fn finish<T: DeserializeOwned>(request: Result<gloo_net::http::Request, gloo_net::Error>, started: u64) -> Result<T, Failure> {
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
    // only an answer of the session of the page ends it; a late answer of an earlier one does not
    if SESSION_ENDED.contains(&body.code.as_str()) && session().is_some() && is_current(started) {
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
    let started = generation();
    let first = finish(with_timeout(Request::get(&url(path))).build(), started).await;
    match first {
        Err(failure) if lost_in_network(&failure) => {
            gloo_timers::future::TimeoutFuture::new(RETRY_AFTER_MS).await;
            finish(with_timeout(Request::get(&url(path))).build(), started).await
        }
        other => other,
    }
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

/// Reads the configuration of every unit once per session; `force` reads it again.
pub fn load_units(force: bool) {
    let loaded = UNITS.with(|u| u.get_untracked().is_some());
    if loaded && !force {
        return;
    }
    if force {
        UNITS.with(|u| u.set(None));
    }
    let started = generation();
    leptos::task::spawn_local(async move {
        let result = get::<Discovery>("/api/units").await;
        if is_current(started) && session().is_some() {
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

thread_local! {
    /// The last answer of every datapoint read in this session and the time of that read.
    static KNOWN: std::cell::RefCell<std::collections::HashMap<String, (DatapointAnswer, f64)>> = Default::default();
}

fn known_key(unit: Unit, id: u32) -> String {
    format!("{}/{id}", unit.key())
}

/// The last value read from a datapoint in this session, with the time of the read in seconds.
pub fn last_known(unit: Unit, id: u32) -> Option<(DatapointAnswer, f64)> {
    KNOWN.with(|k| k.borrow().get(&known_key(unit, id)).cloned())
}

/// Keeps what the device answered last for a datapoint, with the time of that answer.
fn remember(unit: Unit, id: u32, answer: DatapointAnswer) {
    let now = js_sys::Date::now() / 1000.0;
    KNOWN.with(|k| k.borrow_mut().insert(known_key(unit, id), (answer, now)));
    CONNECTION.with(|c| c.update(|c| {
        c.answers += 1;
        c.last_answer = Some(now);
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
    static UNSUPPORTED: std::cell::RefCell<std::collections::HashSet<String>> = Default::default();
}

/// Whether a read of this session found that the installation does not offer the datapoint.
pub fn unsupported(unit: Unit, id: u32) -> bool {
    UNSUPPORTED.with(|u| u.borrow().contains(&known_key(unit, id)))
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
    let started = generation();
    let result = get::<DatapointAnswer>(&format!("{}/datapoints/{id}", unit_path(unit))).await;
    if !is_current(started) {
        return result;
    }
    let key = known_key(unit, id);
    match &result {
        Ok(answer) => {
            remember(unit, id, answer.clone());
            UNSUPPORTED.with(|u| u.borrow_mut().remove(&key));
            FAILED.with(|f| {
                if f.with_untracked(|f| f.contains_key(&key)) {
                    f.update(|f| {
                        f.remove(&key);
                    });
                }
            });
        }
        // a datapoint the installation does not offer is no failed read: it has no value to miss
        Err(failure) if failure.code() == "device_not_available" => {
            UNSUPPORTED.with(|u| u.borrow_mut().insert(key.clone()));
            FAILED.with(|f| {
                if f.with_untracked(|f| f.contains_key(&key)) {
                    f.update(|f| {
                        f.remove(&key);
                    });
                }
            });
        }
        Err(failure) => {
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
    result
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
    #[serde(default)]
    pub setting: Option<String>,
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
    /// Every setting one save of the settings page changed.
    #[serde(default)]
    pub items: Option<Vec<ChangeItem>>,
}

/// One changed setting of a save: its part (`service`, `energy` or `view`), its name and its old
/// and new value; for a password only that it changed.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct ChangeItem {
    pub part: String,
    pub setting: String,
    #[serde(default)]
    pub old: Option<Value>,
    #[serde(default)]
    pub new: Option<Value>,
    #[serde(default)]
    pub secret: bool,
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
    /// The parts that hold the settings of this service; every other part is the heat pump.
    #[serde(default)]
    pub local_units: Vec<String>,
}

/// Writes a value. The read-back of the device, also one that differs from the value sent, is the
/// newest answer of the datapoint; the value sent is never kept where no read-back arrived.
pub async fn write(unit: Unit, id: u32, value: Value) -> Result<WriteAnswer, Failure> {
    let started = generation();
    let result = post::<WriteAnswer>(&format!("{}/datapoints/{id}", unit_path(unit)), &serde_json::json!({ "value": value })).await;
    if !is_current(started) {
        return result;
    }
    if let Ok(answer) = &result {
        if let Some(reading) = &answer.reading {
            remember(unit, id, DatapointAnswer { reading: reading.clone(), raw: Value::Null });
        }
    }
    result
}
