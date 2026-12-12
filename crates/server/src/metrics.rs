//! The Prometheus metrics: the listener on `METRICS_PORT` serves `/metrics` behind a bearer token,
//! from the snapshot of the last recorder round, in the text exposition format. A scrape sends no
//! request to the SmartGuard.

use crate::app::{AppState, constant_time_equal};
use crate::device::DeviceError;
use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use catalogue::graphs::{self, Counter, Series, counter_parts, counter_value};
use catalogue::{Catalogue, Reading, Unit, UnitKind};
use sha2::Digest;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;
use std::sync::{Arc, Mutex};

/// The content type of the text exposition format; Prometheus 3 refuses a target without it.
pub const CONTENT_TYPE: &str = "text/plain; version=0.0.4; charset=utf-8";

/// Where `METRICS_TOKEN_FILE` points when it is not set: the Docker secret of the deployment.
pub const DEFAULT_TOKEN_FILE: &str = "/run/secrets/meiertobler_ui_metrics_token";

/// Heat pump monitoring inputs: operating mode, heating and cooling setpoint,
/// and effective hot water setpoint. The complete recorder inventory already includes them.
pub const HEAT_PUMP_MODE: u32 = 1024;
pub const HEATING_SETPOINT: u32 = 1026;
pub const COOLING_SETPOINT: u32 = 1028;
pub const EFFECTIVE_HOT_WATER_SETPOINT: u32 = 1137;

/// The value of 1154 «Statusmeldung WP» while the heat pump defrosts.
const DEFROST: f64 = 10.0;

/// The causes of a failed device read, in the order of their `reason` label.
pub const POLL_REASONS: [&str; 6] = ["unreachable", "timeout", "tls", "unauthorized", "http", "invalid_response"];

/// The sources of a failed recorder round, in the order of their `source` label.
pub const RECORDER_SOURCES: [&str; 2] = ["device", "database"];

/// The series of a round with metrics on: the recorded series, the controller fault inputs and the
/// heat pump setpoint datapoints the model has.
pub fn monitored_series(catalogue: &Catalogue, enabled: &[Unit]) -> Vec<Series> {
    let mut series = graphs::recorded_series(catalogue, enabled);
    series.extend(graphs::CONTROLLER_FAULTS.iter().map(|id| Series::new(Unit::Controller, *id)));
    for unit in enabled.iter().filter(|u| u.kind() == UnitKind::HeatPump) {
        for id in [HEAT_PUMP_MODE, HEATING_SETPOINT, COOLING_SETPOINT, EFFECTIVE_HOT_WATER_SETPOINT] {
            series.push(Series::new(*unit, id));
        }
    }
    let mut seen = BTreeSet::new();
    series.retain(|s| catalogue.find(s.unit, s.id).is_some() && seen.insert(*s));
    series
}

/// What one read of a datapoint gave.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Observation {
    Value(f64),
    /// The sensor is explicitly reported as unconnected (−273.15 °C).
    Unconnected,
    /// The device sent `null` without identifying an unconnected sensor.
    Missing,
    /// The SmartGuard reported that this datapoint is unavailable on this installation.
    Unavailable,
    /// The read failed, was refused, or its answer is no value of the datapoint.
    Failed,
}

impl Observation {
    pub fn of(reading: &Reading) -> Observation {
        match reading {
            reading if reading.unconnected_sensor() => Observation::Unconnected,
            Reading::Missing { .. } => Observation::Missing,
            reading => reading.number().map_or(Observation::Failed, Observation::Value),
        }
    }

    pub fn value(self) -> Option<f64> {
        match self {
            Observation::Value(v) => Some(v),
            _ => None,
        }
    }
}

/// The device state the last round left.
#[derive(Clone, Debug, PartialEq)]
pub enum DeviceView {
    /// Every series of the round with what its read gave.
    Read(BTreeMap<Series, Observation>),
    /// The round ended with this failure; `reachable` is false for no connection, a timeout or a certificate failure.
    Failed { reachable: bool },
}

/// What the metrics render: the last round and the counters since the start.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    /// None before the first round and while the recorder has no login.
    pub device: Option<DeviceView>,
    /// The time of the last round whose device reads succeeded.
    pub last_poll: Option<i64>,
    /// The time of the last round the database accepted.
    pub last_write: Option<i64>,
    /// Failed device reads, by the index of `POLL_REASONS`.
    pub poll_errors: [u64; 6],
    /// Failed recorder rounds, by the index of `RECORDER_SOURCES`.
    pub recorder_errors: [u64; 2],
    /// Defrosts seen per heat pump with 1154; the state of the last read of 1154.
    pub defrosts: BTreeMap<Unit, u64>,
    pub defrosting: BTreeMap<Unit, bool>,
}

/// The index in `POLL_REASONS` of a failure; status 416 means the installation does not offer the
/// datapoint and counts as no failure.
pub fn poll_reason(error: &DeviceError) -> Option<usize> {
    match error {
        DeviceError::Unreachable { .. } | DeviceError::OfflineWrite => Some(0),
        DeviceError::Timeout { .. } => Some(1),
        DeviceError::Trust { .. } => Some(2),
        DeviceError::Unauthorized => Some(3),
        DeviceError::Forbidden | DeviceError::NotFound | DeviceError::NotImplemented | DeviceError::Rejected { .. } | DeviceError::Status { .. } => Some(4),
        DeviceError::InvalidResponse { .. } => Some(5),
        DeviceError::NotAvailable => None,
    }
}

/// Whether the SmartGuard answered at all: every failure but no connection, a timeout and a certificate failure.
pub fn answered(error: &DeviceError) -> bool {
    !matches!(error, DeviceError::Unreachable { .. } | DeviceError::OfflineWrite | DeviceError::Timeout { .. } | DeviceError::Trust { .. })
}

/// The snapshot the recorder fills and `/metrics` reads.
#[derive(Default)]
pub struct Monitor {
    inner: Mutex<Snapshot>,
}

impl Monitor {
    pub fn snapshot(&self) -> Snapshot {
        self.inner.lock().expect("monitor lock").clone()
    }

    fn count_poll_error(snapshot: &mut Snapshot, error: &DeviceError) {
        if let Some(index) = poll_reason(error) {
            snapshot.poll_errors[index] += 1;
        }
    }

    /// One datapoint of a round could not be read; the round goes on.
    pub fn read_failed(&self, error: &DeviceError) {
        Monitor::count_poll_error(&mut self.inner.lock().expect("monitor lock"), error);
    }

    /// A round or a discovery ended with this failure: no reading of it stands.
    pub fn round_failed(&self, error: &DeviceError) {
        let mut snapshot = self.inner.lock().expect("monitor lock");
        Monitor::count_poll_error(&mut snapshot, error);
        snapshot.recorder_errors[0] += 1;
        snapshot.device = Some(DeviceView::Failed { reachable: answered(error) });
    }

    /// A datapoint answered with a value that cannot stand for it; the round goes on.
    pub fn invalid_answer(&self) {
        self.inner.lock().expect("monitor lock").poll_errors[5] += 1;
    }

    /// The device reads of a round at `t` ended; a heat pump whose 1154 turned to defrosting counts a
    /// defrost, and a heat pump without 1154 in the round, after a rediscovery, has no counter.
    pub fn round_read(&self, t: i64, readings: BTreeMap<Series, Observation>) {
        let mut guard = self.inner.lock().expect("monitor lock");
        let snapshot = &mut *guard;
        let with_status: BTreeSet<Unit> =
            readings.keys().filter(|s| s.id == graphs::HEAT_PUMP_STATUS && s.unit.kind() == UnitKind::HeatPump).map(|s| s.unit).collect();
        snapshot.defrosts.retain(|unit, _| with_status.contains(unit));
        snapshot.defrosting.retain(|unit, _| with_status.contains(unit));
        for (series, observation) in &readings {
            if !with_status.contains(&series.unit) || series.id != graphs::HEAT_PUMP_STATUS {
                continue;
            }
            let count = snapshot.defrosts.entry(series.unit).or_insert(0);
            if let Observation::Value(status) = observation {
                let defrosting = *status == DEFROST;
                if defrosting && snapshot.defrosting.get(&series.unit) == Some(&false) {
                    *count += 1;
                }
                snapshot.defrosting.insert(series.unit, defrosting);
            }
        }
        snapshot.last_poll = Some(t);
        snapshot.device = Some(DeviceView::Read(readings));
    }

    /// The database stored the round of `t`.
    pub fn written(&self, t: i64) {
        self.inner.lock().expect("monitor lock").last_write = Some(t);
    }

    /// The database refused the readings of a round.
    pub fn write_failed(&self) {
        self.inner.lock().expect("monitor lock").recorder_errors[1] += 1;
    }

    /// The recorder lost its login: no device state stands until the next round.
    pub fn forget_device(&self) {
        self.inner.lock().expect("monitor lock").device = None;
    }
}

/// The SHA-256 of the bearer token; the token itself is not kept.
#[derive(Clone, PartialEq)]
pub struct MetricsToken([u8; 32]);

impl std::fmt::Debug for MetricsToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("MetricsToken(<redacted>)")
    }
}

impl MetricsToken {
    pub fn of(token: &str) -> MetricsToken {
        let mut digest = [0u8; 32];
        digest.copy_from_slice(&sha2::Sha256::digest(token.as_bytes()));
        MetricsToken(digest)
    }

    /// Compares the digests in constant time, so the answer time says nothing about the token.
    pub fn matches(&self, presented: &str) -> bool {
        constant_time_equal(&sha2::Sha256::digest(presented.as_bytes()), &self.0)
    }
}

/// Reads the token of `METRICS_TOKEN_FILE`; the error names the file and never its content.
pub fn read_token(path: &Path) -> Result<MetricsToken, String> {
    let token = crate::recorder::read_secret(path).map_err(|e| format!("METRICS_PORT is set, so /metrics needs its bearer token from METRICS_TOKEN_FILE: {e}"))?;
    if !token.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(format!(
            "METRICS_TOKEN_FILE: the token in {} holds a space or a character outside printable ASCII, which an Authorization header cannot carry",
            path.display()
        ));
    }
    Ok(MetricsToken::of(&token))
}

/// The token of an `Authorization: Bearer <token>` header.
pub fn bearer(headers: &HeaderMap) -> Option<&str> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, token) = value.trim().split_once(' ')?;
    scheme.eq_ignore_ascii_case("bearer").then(|| token.trim()).filter(|t| !t.is_empty())
}

/// The router of the metrics port: `/metrics` at its root, 404 for every other path.
pub fn router(state: Arc<AppState>) -> Router {
    Router::new().route("/metrics", get(scrape)).fallback(not_found).with_state(state)
}

fn text(status: StatusCode, body: &'static str) -> Response {
    (status, [(header::CONTENT_TYPE, HeaderValue::from_static("text/plain; charset=utf-8")), (header::CACHE_CONTROL, HeaderValue::from_static("no-store"))], body).into_response()
}

async fn not_found() -> Response {
    text(StatusCode::NOT_FOUND, "the metrics port serves /metrics only\n")
}

async fn scrape(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    let Some(expected) = &state.metrics_token else { return not_found().await };
    if !bearer(&headers).is_some_and(|presented| expected.matches(presented)) {
        tracing::debug!("a request for /metrics without the bearer token of METRICS_TOKEN_FILE was refused");
        let mut response = text(StatusCode::UNAUTHORIZED, "/metrics needs the bearer token of METRICS_TOKEN_FILE\n");
        response.headers_mut().insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer realm=\"meiertobler-ui metrics\""));
        return response;
    }
    let body = exposition(&state.monitor.snapshot(), state.recorder_credentials().is_some(), state.operating().recorder_interval.as_secs_f64());
    (StatusCode::OK, [(header::CONTENT_TYPE, HeaderValue::from_static(CONTENT_TYPE)), (header::CACHE_CONTROL, HeaderValue::from_static("no-store"))], body).into_response()
}

type Labels = Vec<(&'static str, String)>;

struct Family {
    name: &'static str,
    kind: &'static str,
    help: &'static str,
    samples: Vec<(Labels, f64)>,
}

impl Family {
    fn new(name: &'static str, kind: &'static str, help: &'static str) -> Family {
        Family { name, kind, help, samples: Vec::new() }
    }

    fn add(&mut self, labels: Labels, value: f64) {
        self.samples.push((labels, value));
    }

    fn add_some(&mut self, labels: Labels, value: Option<f64>) {
        if let Some(value) = value {
            self.add(labels, value);
        }
    }

    /// One sample per state, 1 for the current one; nothing for a value outside the list.
    fn add_states(&mut self, labels: Labels, label: &'static str, states: &[(i64, &'static str)], value: Option<f64>) {
        let Some(value) = value else { return };
        if value.fract() != 0.0 || !states.iter().any(|(v, _)| *v as f64 == value) {
            return;
        }
        let mut names: Vec<&str> = Vec::new();
        for (_, name) in states {
            if names.contains(name) {
                continue;
            }
            names.push(*name);
            let on = states.iter().any(|(v, n)| n == name && *v as f64 == value);
            let mut with = labels.clone();
            with.push((label, (*name).to_owned()));
            self.add(with, if on { 1.0 } else { 0.0 });
        }
    }
}

/// A label value with backslash, double quote and line feed escaped.
pub fn escape(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n")
}

fn number(value: f64) -> String {
    if value.fract() == 0.0 && value.abs() < 1e15 { format!("{}", value as i64) } else { format!("{value}") }
}

fn write_families(families: &[Family]) -> String {
    let mut out = String::new();
    for family in families.iter().filter(|f| !f.samples.is_empty()) {
        let _ = writeln!(out, "# HELP {} {}", family.name, family.help);
        let _ = writeln!(out, "# TYPE {} {}", family.name, family.kind);
        for (labels, value) in &family.samples {
            out.push_str(family.name);
            if !labels.is_empty() {
                let inner: Vec<String> = labels.iter().map(|(k, v)| format!("{k}=\"{}\"", escape(v))).collect();
                let _ = write!(out, "{{{}}}", inner.join(","));
            }
            let _ = writeln!(out, " {}", number(*value));
        }
    }
    out
}

/// `50`, `60` and `70` for the circuits 1/1 to 1/3, `heat_pump_<n>` for a heat pump instance.
fn circuit_label(unit: Unit) -> Option<String> {
    match (unit.kind(), unit) {
        (UnitKind::Circuit, _) => unit.circuit_number().map(|n| n.to_string()),
        (UnitKind::HeatPump, Unit::Sub { instance, .. }) => Some(format!("heat_pump_{instance}")),
        _ => None,
    }
}

fn instance(unit: Unit) -> String {
    match unit {
        Unit::Sub { instance, .. } => instance.to_string(),
        Unit::Controller => String::new(),
    }
}

/// The heat pump's own setpoint: heating 1026 or cooling 1028 as its operating mode 1024 says per
/// model; model 1007 has no 1024 and one setpoint 1026; no setpoint while the mode is off.
pub fn heat_pump_setpoint(unit: Unit, value: impl Fn(Unit, u32) -> Option<f64>) -> Option<f64> {
    let Unit::Sub { subsystem, .. } = unit else { return None };
    let id = if subsystem == 1007 {
        HEATING_SETPOINT
    } else {
        let mode = value(unit, HEAT_PUMP_MODE)?;
        if mode.fract() != 0.0 {
            return None;
        }
        match (subsystem, mode as i64) {
            (1002 | 1003 | 1009, 1) | (1004 | 1008, 1..=4) | (1005, 1) => HEATING_SETPOINT,
            (1002 | 1003 | 1009, 2) | (1004 | 1008, 5) | (1005, 4) => COOLING_SETPOINT,
            _ => return None,
        }
    };
    value(unit, id)
}

const CIRCUIT_MODES: [(i64, &str); 3] = [(0, "standby"), (1, "heating"), (2, "cooling")];
const HEAT_PUMP_STATES: [(i64, &str); 10] =
    [(0, "off"), (1, "off"), (2, "heating"), (3, "pool"), (4, "hot_water"), (5, "cooling"), (10, "defrost"), (11, "flow_monitoring"), (24, "delay"), (30, "lock")];
const SMART_GRID_STATES: [(i64, &str); 5] = [(0, "none"), (1, "normal"), (2, "push"), (3, "eco"), (4, "forced")];
const CONTROLLER_MODES: [(i64, &str); 3] = [(0, "auto"), (1, "manual"), (2, "emergency")];
const FLOW_LIMITS: [(u32, &str); 4] = [(5222, "design"), (5223, "min_normal"), (5224, "max"), (5225, "min_reduced")];
const ROOM_SETPOINTS: [(u32, &str); 2] = [(5201, "heating"), (5202, "cooling")];
const OUTDOOR: Series = Series::new(Unit::Controller, graphs::OUTDOOR);
const HOT_WATER_TANK: Unit = Unit::sub(3, 1);
const EVU_LOCK: u32 = 2053;
const SMART_GRID: u32 = 2703;
const CONTROLLER_MODE: u32 = 1106;

/// The text exposition of a snapshot. Device values stand only while the recorder has a login.
pub fn exposition(snapshot: &Snapshot, login_usable: bool, recorder_interval: f64) -> String {
    let mut families = vec![];
    let mut build = Family::new("meiertobler_ui_build_info", "gauge", "The version of meiertobler-ui; the value is always 1.");
    build.add(vec![("version", env!("CARGO_PKG_VERSION").to_owned())], 1.0);
    families.push(build);
    let device = snapshot.device.as_ref().filter(|_| login_usable);
    let mut reachable = Family::new("meiertobler_device_reachable", "gauge", "1 when the SmartGuard answered the last recorder round, 0 after no connection, a timeout or a certificate failure.");
    reachable.add_some(vec![], device.map(|d| if matches!(d, DeviceView::Failed { reachable: false }) { 0.0 } else { 1.0 }));
    families.push(reachable);
    let mut poll = Family::new("meiertobler_last_successful_poll_timestamp_seconds", "gauge", "Unix time of the last recorder round whose device reads succeeded.");
    poll.add_some(vec![], snapshot.last_poll.map(|t| t as f64));
    families.push(poll);
    let mut poll_errors = Family::new(
        "meiertobler_poll_errors_total",
        "counter",
        "Failed device reads of the recorder's sampling rounds and discoveries by cause; status 416 counts as none, the settings rounds are not counted.",
    );
    for (reason, count) in POLL_REASONS.iter().zip(snapshot.poll_errors) {
        poll_errors.add(vec![("reason", (*reason).to_owned())], count as f64);
    }
    families.push(poll_errors);
    let mut write = Family::new("meiertobler_recorder_last_write_timestamp_seconds", "gauge", "Unix time of the last recorder round the database accepted.");
    write.add_some(vec![], snapshot.last_write.map(|t| t as f64));
    families.push(write);
    let mut interval = Family::new("meiertobler_recorder_interval_seconds", "gauge", "The recorder interval in effect.");
    interval.add(vec![], recorder_interval);
    families.push(interval);
    let mut login = Family::new("meiertobler_recorder_login_usable", "gauge", "1 while the recorder has a SmartGuard login it can read with.");
    login.add(vec![], if login_usable { 1.0 } else { 0.0 });
    families.push(login);
    let mut recorder_errors = Family::new("meiertobler_recorder_errors_total", "counter", "Failed recorder rounds by source.");
    for (source, count) in RECORDER_SOURCES.iter().zip(snapshot.recorder_errors) {
        recorder_errors.add(vec![("source", (*source).to_owned())], count as f64);
    }
    families.push(recorder_errors);
    match device {
        Some(DeviceView::Read(readings)) => families.extend(device_families(readings)),
        Some(DeviceView::Failed { .. }) => {
            let mut known = Family::new("meiertobler_device_errors_known", "gauge", ERRORS_KNOWN_HELP);
            known.add(vec![], 0.0);
            families.push(known);
        }
        None => {}
    }
    let mut defrosts = Family::new("meiertobler_defrosts_total", "counter", "Defrosts of the heat pump seen between two recorder rounds since the start of the service.");
    for (unit, count) in &snapshot.defrosts {
        defrosts.add(vec![("heat_pump", instance(*unit))], *count as f64);
    }
    families.push(defrosts);
    write_families(&families)
}

const ERRORS_KNOWN_HELP: &str = "1 when every fault input and heat pump alarm of the installation answered in the last recorder round.";

/// The existing monitoring inputs have missing-sensor flags. Recording additional catalogue
/// points preserves their complete snapshots without adding Prometheus label combinations.
fn has_missing_flag(catalogue: &Catalogue, series: Series) -> bool {
    let Series { unit, id } = series;
    match unit.kind() {
        UnitKind::Controller => id == graphs::OUTDOOR || graphs::CONTROLLER_STATES.contains(&id) || graphs::CONTROLLER_FAULTS.contains(&id),
        UnitKind::Circuit => [graphs::FLOW, graphs::RETURN, graphs::POOL_SENSOR].contains(&id)
            || graphs::CIRCUIT_STATES.contains(&id) || graphs::CIRCUIT_SETPOINTS.contains(&id) || graphs::CIRCUIT_LIMITS.contains(&id),
        UnitKind::HeatingBuffer => [graphs::TANK_TEMPERATURE, graphs::HEATER_BUFFER.1].contains(&id),
        UnitKind::HotWater => [graphs::TANK_TEMPERATURE, graphs::HEATER_HOT_WATER.1].contains(&id),
        UnitKind::CoolingBuffer => id == graphs::TANK_TEMPERATURE,
        UnitKind::Circulation => false,
        UnitKind::HeatPump => [graphs::CONDENSER_IN, graphs::CONDENSER_OUT, graphs::HEAT_PUMP_HOT_WATER, graphs::HOT_WATER_SETPOINT,
            graphs::POWER_ELECTRICAL, graphs::POWER_HEATING, graphs::ALARM, graphs::HEAT_PUMP_STATUS,
            HEAT_PUMP_MODE, HEATING_SETPOINT, COOLING_SETPOINT, EFFECTIVE_HOT_WATER_SETPOINT].contains(&id)
            || [Counter::CompressorHours, Counter::CompressorCycles].into_iter().any(|counter| counter_parts(catalogue, unit, counter).iter().any(|(part, _)| *part == id)),
    }
}

fn device_families(readings: &BTreeMap<Series, Observation>) -> Vec<Family> {
    let catalogue = Catalogue::embedded();
    let value = |unit: Unit, id: u32| readings.get(&Series::new(unit, id)).and_then(|o| o.value());
    let units: BTreeSet<Unit> = readings.keys().map(|s| s.unit).collect();
    let circuits: Vec<Unit> = units.iter().copied().filter(|u| u.kind() == UnitKind::Circuit).collect();
    let pumps: Vec<Unit> = units.iter().copied().filter(|u| u.kind() == UnitKind::HeatPump).collect();
    let label = |unit: Unit| circuit_label(unit).unwrap_or_default();

    let mut outdoor = Family::new("meiertobler_outdoor_celsius", "gauge", "Outdoor temperature (controller 1115).");
    outdoor.add_some(vec![], value(OUTDOOR.unit, OUTDOOR.id));
    let mut flow = Family::new("meiertobler_flow_celsius", "gauge", "Flow temperature of a circuit (1001) or condenser outlet of a heat pump (1009).");
    let mut return_ = Family::new("meiertobler_return_celsius", "gauge", "Return temperature of a circuit (1002) or condenser inlet of a heat pump (1008).");
    let mut room = Family::new("meiertobler_room_setpoint_celsius", "gauge", "Room temperature setpoint of a circuit for heating (5201) and cooling (5202).");
    let mut limits = Family::new("meiertobler_flow_limit_celsius", "gauge", "Flow temperature limits of a circuit (5222 to 5225).");
    let mut modes = Family::new("meiertobler_circuit_mode", "gauge", "Current state of a circuit (5003), one sample per state.");
    for unit in &circuits {
        flow.add_some(vec![("circuit", label(*unit))], value(*unit, graphs::FLOW));
        return_.add_some(vec![("circuit", label(*unit))], value(*unit, graphs::RETURN));
        for (id, mode) in ROOM_SETPOINTS {
            room.add_some(vec![("circuit", label(*unit)), ("mode", mode.to_owned())], value(*unit, id));
        }
        for (id, limit) in FLOW_LIMITS {
            limits.add_some(vec![("circuit", label(*unit)), ("limit", limit.to_owned())], value(*unit, id));
        }
        modes.add_states(vec![("circuit", label(*unit))], "mode", &CIRCUIT_MODES, value(*unit, graphs::CIRCUIT_STATE));
    }
    let mut actual = Family::new("meiertobler_actual_celsius", "gauge", "Actual temperature of hot water, heating buffer, cooling buffer and heat pump condenser outlet.");
    let mut setpoint = Family::new("meiertobler_setpoint_celsius", "gauge", "Setpoint of hot water (1137 or 1131) and of a heat pump (1026 or 1028 by its operating mode).");
    let first_pump = pumps.first().copied();
    let hot_water = if units.contains(&HOT_WATER_TANK) {
        value(HOT_WATER_TANK, graphs::TANK_TEMPERATURE)
    } else {
        first_pump.and_then(|p| value(p, graphs::HEAT_PUMP_HOT_WATER))
    };
    actual.add_some(vec![("circuit", "hot_water".into())], hot_water);
    actual.add_some(vec![("circuit", "heating_buffer".into())], value(Unit::sub(2, 1), graphs::TANK_TEMPERATURE));
    actual.add_some(vec![("circuit", "cooling_buffer".into())], value(Unit::sub(4, 1), graphs::TANK_TEMPERATURE));
    if let Some(pump) = first_pump {
        let id = if matches!(pump, Unit::Sub { subsystem: 1009, .. }) { EFFECTIVE_HOT_WATER_SETPOINT } else { graphs::HOT_WATER_SETPOINT };
        setpoint.add_some(vec![("circuit", "hot_water".into())], value(pump, id));
    }

    let mut status = Family::new("meiertobler_heat_pump_status", "gauge", "Status of a heat pump (1154, models 1004 and 1008), one sample per status.");
    let mut defrost = Family::new("meiertobler_defrost_active", "gauge", "1 while a heat pump defrosts (1154 = 10, models 1004 and 1008).");
    let mut alarm_code = Family::new("meiertobler_heat_pump_alarm_code", "gauge", "Alarm number of a heat pump (1168); 0 is no alarm.");
    let mut starts = Family::new("meiertobler_compressor_starts_total", "counter", "Compressor starts of a heat pump (1038, or 1039 + 1040 × 10000).");
    let mut running = Family::new("meiertobler_compressor_running_seconds_total", "counter", "Compressor running time of a heat pump, in steps of one hour.");
    let mut electrical = Family::new("meiertobler_electrical_power_watts", "gauge", "Electrical power of a heat pump (1049), in steps of 1000W.");
    let mut heating = Family::new("meiertobler_heating_power_watts", "gauge", "Heating power of a heat pump (1050), in steps of 1000W.");
    let mut errors = Family::new("meiertobler_device_error", "gauge", "1 while a fault input of the controller (1004 to 1006) or the alarm of a heat pump (1168) is active.");
    for id in graphs::CONTROLLER_FAULTS {
        if value(Unit::Controller, id).is_some_and(|v| v != 0.0) {
            let text = catalogue.find(Unit::Controller, id).map(|dp| dp.name.clone()).unwrap_or_default();
            errors.add(vec![("source", "controller".into()), ("code", id.to_string()), ("text", text)], 1.0);
        }
    }
    let mut known = graphs::CONTROLLER_FAULTS.iter().all(|id| value(Unit::Controller, *id).is_some());
    for pump in &pumps {
        let n = instance(*pump);
        let circuit = vec![("circuit", label(*pump))];
        flow.add_some(circuit.clone(), value(*pump, graphs::CONDENSER_OUT));
        return_.add_some(circuit.clone(), value(*pump, graphs::CONDENSER_IN));
        actual.add_some(circuit.clone(), value(*pump, graphs::CONDENSER_OUT));
        setpoint.add_some(circuit, heat_pump_setpoint(*pump, value));
        let heat_pump = vec![("heat_pump", n.clone())];
        let state = value(*pump, graphs::HEAT_PUMP_STATUS);
        status.add_states(heat_pump.clone(), "status", &HEAT_PUMP_STATES, state);
        defrost.add_some(heat_pump.clone(), state.map(|s| if s == DEFROST { 1.0 } else { 0.0 }));
        let alarm = value(*pump, graphs::ALARM);
        alarm_code.add_some(heat_pump.clone(), alarm);
        if let Some(code) = alarm.filter(|a| *a != 0.0) {
            errors.add(vec![("source", format!("heat_pump_{n}")), ("code", number(code)), ("text", "Alarm".into())], 1.0);
        }
        if catalogue.find(*pump, graphs::ALARM).is_some() && alarm.is_none() {
            known = false;
        }
        let counter = |c: Counter| counter_value(&counter_parts(catalogue, *pump, c), |id| value(*pump, id));
        starts.add_some(heat_pump.clone(), counter(Counter::CompressorCycles));
        running.add_some(heat_pump.clone(), counter(Counter::CompressorHours).map(|h| h * 3600.0));
        electrical.add_some(heat_pump.clone(), value(*pump, graphs::POWER_ELECTRICAL).map(|kw| kw * 1000.0));
        heating.add_some(heat_pump, value(*pump, graphs::POWER_HEATING).map(|kw| kw * 1000.0));
    }
    let mut errors_known = Family::new("meiertobler_device_errors_known", "gauge", ERRORS_KNOWN_HELP);
    errors_known.add(vec![], if known { 1.0 } else { 0.0 });

    let mut evu = Family::new("meiertobler_evu_lock", "gauge", "1 while the utility lock is active (2053).");
    evu.add_some(vec![], value(Unit::Controller, EVU_LOCK));
    let mut grid = Family::new("meiertobler_smart_grid_state", "gauge", "Smart Grid status (2703), one sample per state.");
    grid.add_states(vec![], "state", &SMART_GRID_STATES, value(Unit::Controller, SMART_GRID));
    let mut controller = Family::new("meiertobler_controller_mode", "gauge", "Operating mode of the SmartGuard (1106), one sample per mode.");
    controller.add_states(vec![], "mode", &CONTROLLER_MODES, value(Unit::Controller, CONTROLLER_MODE));

    let mut missing = Family::new("meiertobler_reading_missing", "gauge", "1 when a monitored datapoint read −273.15 or null in the last round, 0 when it read a value.");
    for (series, observation) in readings.iter().filter(|(series, _)| has_missing_flag(catalogue, **series)) {
        let flag = match observation {
            Observation::Value(_) => 0.0,
            Observation::Missing | Observation::Unconnected => 1.0,
            Observation::Unavailable | Observation::Failed => continue,
        };
        missing.add(vec![("unit", series.unit.key()), ("datapoint", series.id.to_string())], flag);
    }
    vec![
        outdoor, flow, return_, actual, setpoint, room, limits, modes, status, defrost, evu, grid, controller, errors, alarm_code, errors_known, missing, starts,
        running, electrical, heating,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(entries: &[(Unit, u32, Observation)]) -> Snapshot {
        Snapshot {
            device: Some(DeviceView::Read(entries.iter().map(|(u, id, o)| (Series::new(*u, *id), *o)).collect())),
            last_poll: Some(1000),
            last_write: Some(1000),
            ..Snapshot::default()
        }
    }

    fn lines(text: &str) -> Vec<&str> {
        text.lines().collect()
    }

    use Observation::{Failed, Missing, Value};

    #[test]
    fn exposition() {
        let snapshot = read(&[
            (Unit::Controller, 1115, Value(4.5)),
            (Unit::sub(1, 1), 1001, Value(35.0)),
            (Unit::sub(1, 2), 1001, Value(36.25)),
            (Unit::sub(1, 2), 1002, Missing),
            (Unit::sub(1, 1), 1002, Failed),
        ]);
        let text = super::exposition(&snapshot, true, 60.0);
        let mut seen = BTreeSet::new();
        let mut current: Option<String> = None;
        for line in lines(&text) {
            if let Some(rest) = line.strip_prefix("# HELP ") {
                let name = rest.split(' ').next().unwrap().to_owned();
                assert!(seen.insert(name.clone()), "{name} has a second HELP line:\n{text}");
                current = Some(name);
            } else if let Some(rest) = line.strip_prefix("# TYPE ") {
                let (name, kind) = rest.split_once(' ').unwrap();
                assert_eq!(Some(name), current.as_deref(), "TYPE follows HELP of its family");
                assert!(kind == "gauge" || kind == "counter", "{line}");
                assert_eq!(kind == "counter", name.ends_with("_total"), "{line}");
            } else {
                let name = line.split(['{', ' ']).next().unwrap();
                assert_eq!(Some(name), current.as_deref(), "every sample stands below the HELP and TYPE of its family: {line}");
            }
        }
        assert!(text.contains("meiertobler_flow_celsius{circuit=\"50\"} 35\n"), "{text}");
        assert!(text.contains("meiertobler_flow_celsius{circuit=\"60\"} 36.25\n"), "{text}");
        assert!(!text.contains("meiertobler_return_celsius"), "a missing or failed reading has no sample:\n{text}");
        assert!(text.contains("meiertobler_reading_missing{unit=\"1/2\",datapoint=\"1002\"} 1\n"), "{text}");
        assert!(text.contains("meiertobler_reading_missing{unit=\"1/1\",datapoint=\"1001\"} 0\n"), "{text}");
        assert!(!text.contains("meiertobler_reading_missing{unit=\"1/1\",datapoint=\"1002\"}"), "a failed read is neither missing nor present:\n{text}");
        assert!(text.contains("meiertobler_poll_errors_total{reason=\"invalid_response\"} 0\n"), "every reason stands from the start:\n{text}");
        assert!(text.contains(&format!("meiertobler_ui_build_info{{version=\"{}\"}} 1\n", env!("CARGO_PKG_VERSION"))));
        assert!(text.ends_with('\n'));
        assert_eq!(escape("a\\b\"c\nd"), "a\\\\b\\\"c\\nd");
    }

    #[test]
    fn mapping() {
        let pump = Unit::sub(1009, 2);
        let snapshot = read(&[
            (Unit::sub(1, 3), 1001, Value(30.0)),
            (Unit::sub(1, 3), 5003, Value(1.0)),
            (Unit::Controller, 2053, Value(1.0)),
            (Unit::Controller, 2703, Value(2.0)),
            (Unit::Controller, 1004, Value(0.0)),
            (Unit::Controller, 1005, Value(1.0)),
            (Unit::Controller, 1006, Value(0.0)),
            (pump, 1039, Value(254.0)),
            (pump, 1040, Value(3.0)),
            (pump, 1034, Value(12.0)),
            (pump, 1036, Value(1.0)),
            (pump, 1049, Value(3.0)),
            (pump, 1168, Value(17.0)),
            (pump, 1024, Value(2.0)),
            (pump, 1026, Value(35.0)),
            (pump, 1028, Value(18.0)),
            (pump, 1137, Value(52.0)),
            (pump, 1131, Value(50.0)),
        ]);
        let text = super::exposition(&snapshot, true, 60.0);
        for expected in [
            "meiertobler_flow_celsius{circuit=\"70\"} 30",
            "meiertobler_circuit_mode{circuit=\"70\",mode=\"standby\"} 0",
            "meiertobler_circuit_mode{circuit=\"70\",mode=\"heating\"} 1",
            "meiertobler_circuit_mode{circuit=\"70\",mode=\"cooling\"} 0",
            "meiertobler_evu_lock 1",
            "meiertobler_smart_grid_state{state=\"push\"} 1",
            "meiertobler_smart_grid_state{state=\"none\"} 0",
            "meiertobler_compressor_starts_total{heat_pump=\"2\"} 30254",
            "meiertobler_compressor_running_seconds_total{heat_pump=\"2\"} 3643200",
            "meiertobler_electrical_power_watts{heat_pump=\"2\"} 3000",
            "meiertobler_device_error{source=\"heat_pump_2\",code=\"17\",text=\"Alarm\"} 1",
            "meiertobler_device_error{source=\"controller\",code=\"1005\",text=\"Sammelstörung Prio 1 (Eingang)\"} 1",
            "meiertobler_heat_pump_alarm_code{heat_pump=\"2\"} 17",
            "meiertobler_setpoint_celsius{circuit=\"heat_pump_2\"} 18",
            "meiertobler_setpoint_celsius{circuit=\"hot_water\"} 52",
            "meiertobler_device_errors_known 1",
        ] {
            assert!(lines(&text).contains(&expected), "{expected} is missing:\n{text}");
        }
        assert!(!text.contains("code=\"1004\"") && !text.contains("code=\"1006\""), "an inactive fault input has no sample:\n{text}");
        // 1168 = 0 is no alarm; a heat pump alarm that was not read makes the faults unknown
        let quiet = read(&[(pump, 1168, Value(0.0)), (Unit::Controller, 1004, Value(0.0)), (Unit::Controller, 1005, Value(0.0)), (Unit::Controller, 1006, Value(0.0))]);
        let text = super::exposition(&quiet, true, 60.0);
        assert!(!text.contains("meiertobler_device_error{"), "{text}");
        assert!(lines(&text).contains(&"meiertobler_device_errors_known 1"), "{text}");
        let unread = read(&[(pump, 1168, Failed), (Unit::Controller, 1004, Value(0.0)), (Unit::Controller, 1005, Value(0.0)), (Unit::Controller, 1006, Value(0.0))]);
        assert!(lines(&super::exposition(&unread, true, 60.0)).contains(&"meiertobler_device_errors_known 0"));
    }

    #[test]
    fn the_heat_pump_setpoint_follows_the_operating_mode_of_its_model() {
        let values = |mode: Option<f64>| move |_: Unit, id: u32| match id {
            HEAT_PUMP_MODE => mode,
            HEATING_SETPOINT => Some(35.0),
            COOLING_SETPOINT => Some(18.0),
            _ => None,
        };
        let cases: [(u32, Option<f64>, Option<f64>); 14] = [
            (1007, None, Some(35.0)),
            (1002, Some(1.0), Some(35.0)),
            (1002, Some(2.0), Some(18.0)),
            (1002, Some(0.0), None),
            (1003, Some(2.0), Some(18.0)),
            (1009, Some(1.0), Some(35.0)),
            (1009, Some(0.0), None),
            (1004, Some(3.0), Some(35.0)),
            (1004, Some(5.0), Some(18.0)),
            (1004, Some(0.0), None),
            (1008, Some(4.0), Some(35.0)),
            (1005, Some(1.0), Some(35.0)),
            (1005, Some(4.0), Some(18.0)),
            (1005, None, None),
        ];
        for (model, mode, expected) in cases {
            assert_eq!(heat_pump_setpoint(Unit::sub(model, 1), values(mode)), expected, "model {model}, mode {mode:?}");
        }
    }

    #[test]
    fn without_a_login_or_after_a_lost_connection_only_the_service_values_stand() {
        let snapshot = read(&[(Unit::Controller, 1115, Value(4.5))]);
        let text = super::exposition(&snapshot, false, 60.0);
        assert!(!text.contains("meiertobler_device_reachable") && !text.contains("meiertobler_outdoor_celsius"), "{text}");
        assert!(lines(&text).contains(&"meiertobler_recorder_login_usable 0"), "{text}");
        let lost = Snapshot { device: Some(DeviceView::Failed { reachable: false }), ..Snapshot::default() };
        let text = super::exposition(&lost, true, 60.0);
        assert!(lines(&text).contains(&"meiertobler_device_reachable 0") && lines(&text).contains(&"meiertobler_device_errors_known 0"), "{text}");
        assert!(!text.contains("meiertobler_reading_missing") && !text.contains("meiertobler_outdoor_celsius"), "{text}");
        let refused = Snapshot { device: Some(DeviceView::Failed { reachable: true }), ..Snapshot::default() };
        assert!(lines(&super::exposition(&refused, true, 60.0)).contains(&"meiertobler_device_reachable 1"));
    }

    #[test]
    fn rounds_count_failures_and_defrosts() {
        let monitor = Monitor::default();
        let pump = Unit::sub(1004, 1);
        let status = |v: f64| BTreeMap::from([(Series::new(pump, graphs::HEAT_PUMP_STATUS), Value(v))]);
        monitor.round_read(10, status(2.0));
        monitor.round_read(20, status(10.0));
        monitor.round_read(30, status(10.0));
        monitor.round_read(40, status(2.0));
        monitor.round_read(50, status(10.0));
        assert_eq!(monitor.snapshot().defrosts.get(&pump), Some(&2), "two transitions into defrosting");
        monitor.read_failed(&DeviceError::NotAvailable);
        monitor.read_failed(&DeviceError::NotFound);
        monitor.round_failed(&DeviceError::Timeout { seconds: 3.0 });
        monitor.write_failed();
        let snapshot = monitor.snapshot();
        assert_eq!(snapshot.poll_errors, [0, 1, 0, 0, 1, 0], "416 is no failure");
        assert_eq!(snapshot.recorder_errors, [1, 1]);
        assert_eq!(snapshot.device, Some(DeviceView::Failed { reachable: false }));
        assert_eq!(snapshot.last_poll, Some(50));
        let text = super::exposition(&snapshot, true, 3.0);
        assert!(lines(&text).contains(&"meiertobler_defrosts_total{heat_pump=\"1\"} 2"), "{text}");
        assert!(lines(&text).contains(&"meiertobler_recorder_interval_seconds 3"), "{text}");
        monitor.forget_device();
        assert_eq!(monitor.snapshot().device, None);
        monitor.invalid_answer();
        assert_eq!(monitor.snapshot().poll_errors[5], 1, "an answer that cannot stand for its datapoint counts invalid_response");
        // after a rediscovery to model 1007, which has no 1154, the counter of the former heat pump is gone
        monitor.round_read(60, BTreeMap::from([(Series::new(Unit::sub(1007, 1), graphs::CONDENSER_OUT), Value(35.0))]));
        let text = super::exposition(&monitor.snapshot(), true, 3.0);
        assert!(!text.contains("meiertobler_defrosts_total"), "{text}");
    }

    #[test]
    fn cardinality() {
        // the largest installation: three circuits, every tank, nine heat pumps of model 1004
        let catalogue = Catalogue::embedded();
        let mut enabled = vec![Unit::sub(1, 1), Unit::sub(1, 2), Unit::sub(1, 3), Unit::sub(2, 1), Unit::sub(3, 1), Unit::sub(4, 1), Unit::sub(5, 1)];
        enabled.extend((1..=9).map(|i| Unit::sub(1004, i)));
        let readings: BTreeMap<Series, Observation> = monitored_series(catalogue, &enabled).into_iter().map(|s| (s, Value(1.0))).collect();
        let mut snapshot = Snapshot { device: Some(DeviceView::Read(readings)), last_poll: Some(1), last_write: Some(1), ..Snapshot::default() };
        snapshot.defrosts = (1..=9).map(|i| (Unit::sub(1004, i), 0)).collect();
        let text = super::exposition(&snapshot, true, 60.0);
        let samples = lines(&text).iter().filter(|l| !l.starts_with('#')).count();
        assert!(samples < 500, "{samples} series");
        assert!(samples > 300, "the largest installation renders every family: {samples} series");
        for line in lines(&text).iter().filter(|l| !l.starts_with('#')) {
            assert!(line.starts_with("meiertobler_"), "{line}");
        }
    }

    #[test]
    fn catalogue_recording_preserves_the_existing_missing_flags_and_every_snapshot_observation() {
        let catalogue = Catalogue::embedded();
        for (model, pump_ids) in [
            (1004, vec![1008, 1009, 1021, 1024, 1026, 1028, 1033, 1049, 1050, 1131, 1154, 1168]),
            (1007, vec![1008, 1009, 1021, 1026, 1033, 1038, 1049, 1050, 1131, 1168]),
        ] {
            let pump = Unit::sub(model, 1);
            let enabled = [Unit::sub(1, 1), Unit::sub(1, 2), Unit::sub(1, 3), Unit::sub(2, 1), Unit::sub(3, 1), Unit::sub(4, 1), Unit::sub(5, 1), pump];
            let expected_recording: BTreeSet<Series> = std::iter::once(Unit::Controller).chain(enabled)
                .flat_map(|unit| catalogue.datapoints_of(unit).map(move |point| Series::new(unit, point.id))).collect();
            let readings: BTreeMap<Series, Observation> = monitored_series(catalogue, &enabled).into_iter().map(|series| (series, Value(1.0))).collect();
            assert_eq!(readings.keys().copied().collect::<BTreeSet<_>>(), expected_recording, "the complete readable catalogue is still captured");
            let mut expected = BTreeSet::new();
            let mut add = |unit, ids: &[u32]| expected.extend(ids.iter().map(|id| Series::new(unit, *id)));
            add(Unit::Controller, &[1004, 1005, 1006, 1106, 1115, 2053, 2703]);
            for instance in 1..=3 { add(Unit::sub(1, instance), &[1001, 1002, 5003, 5004, 5009, 5201, 5202, 5222, 5223, 5224, 5225, 5804]); }
            add(Unit::sub(2, 1), &[1001, 3191]);
            add(Unit::sub(3, 1), &[1001, 4191]);
            add(Unit::sub(4, 1), &[1001]);
            add(pump, &pump_ids);
            let monitor = Monitor::default();
            monitor.round_read(10, readings.clone());
            assert_eq!(monitor.snapshot().device, Some(DeviceView::Read(readings.clone())), "the monitoring/export snapshot retains every recorded observation");
            let text = super::exposition(&monitor.snapshot(), true, 60.0);
            let flags: BTreeSet<String> = text.lines().filter(|line| line.starts_with("meiertobler_reading_missing{")).map(str::to_owned).collect();
            let expected_flags = |expected: &BTreeSet<Series>, missing: Option<Series>| expected.iter().map(|series| format!("meiertobler_reading_missing{{unit=\"{}\",datapoint=\"{}\"}} {}", series.unit.key(), series.id, u8::from(missing == Some(*series)))).collect::<BTreeSet<_>>();
            assert_eq!(flags, expected_flags(&expected, None), "the complete original monitoring point inventory keeps its flags");
            let flow = Series::new(Unit::sub(1, 1), graphs::FLOW);
            let return_ = Series::new(Unit::sub(1, 1), graphs::RETURN);
            let mut changed = readings;
            changed.insert(flow, Missing);
            changed.insert(return_, Failed);
            if model == 1007 { changed.insert(Series::new(pump, graphs::HEAT_PUMP_MODE), Value(73.0)); }
            monitor.round_read(20, changed.clone());
            assert_eq!(monitor.snapshot().device, Some(DeviceView::Read(changed)), "raw numeric codes, missing and failed observations stay unchanged");
            expected.remove(&return_);
            let flags: BTreeSet<String> = super::exposition(&monitor.snapshot(), true, 60.0).lines().filter(|line| line.starts_with("meiertobler_reading_missing{")).map(str::to_owned).collect();
            assert_eq!(flags, expected_flags(&expected, Some(flow)), "missing sensors read 1 and failed reads have no flag");
        }
    }

    #[test]
    fn the_bearer_token_is_compared_by_its_digest() {
        let token = MetricsToken::of("s3cret-Token");
        assert!(token.matches("s3cret-Token"));
        assert!(!token.matches("s3cret-Token "));
        assert!(!token.matches("s3cret-token"));
        assert!(!token.matches(""));
        assert!(!format!("{token:?}").contains("s3cret"));
        let mut headers = HeaderMap::new();
        headers.insert(header::AUTHORIZATION, HeaderValue::from_static("Bearer s3cret-Token"));
        assert_eq!(bearer(&headers), Some("s3cret-Token"));
        headers.insert(header::AUTHORIZATION, HeaderValue::from_static("bearer s3cret-Token"));
        assert_eq!(bearer(&headers), Some("s3cret-Token"));
        headers.insert(header::AUTHORIZATION, HeaderValue::from_static("Basic czNjcmV0"));
        assert_eq!(bearer(&headers), None);
        headers.insert(header::AUTHORIZATION, HeaderValue::from_static("Bearer "));
        assert_eq!(bearer(&headers), None);
    }

    #[test]
    fn the_token_file_is_checked_without_printing_its_content() {
        let directory = std::env::temp_dir().join(format!("meiertobler-ui-metrics-{}", crate::session::random_token()));
        std::fs::create_dir_all(&directory).unwrap();
        let file = directory.join("token");
        let missing = read_token(&file).unwrap_err();
        assert!(missing.contains("METRICS_TOKEN_FILE") && missing.contains(&file.display().to_string()), "{missing}");
        std::fs::write(&file, "\n").unwrap();
        assert!(read_token(&file).unwrap_err().contains("is empty"));
        std::fs::write(&file, "MARKER-7391 with space\n").unwrap();
        let spaced = read_token(&file).unwrap_err();
        assert!(spaced.contains("METRICS_TOKEN_FILE") && !spaced.contains("MARKER-7391"), "{spaced}");
        std::fs::write(&file, "MARKER-7391\n").unwrap();
        assert!(read_token(&file).unwrap().matches("MARKER-7391"));
        std::fs::remove_dir_all(&directory).unwrap();
    }
}
