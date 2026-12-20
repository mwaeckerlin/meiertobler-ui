//! The status of the installation for the header of every page: the faults the SmartGuard reports,
//! the way to the SmartGuard, the recording, and the commands of the electricity grid. The status
//! follows server observations and requests its cached values when an input needs a refresh.

use crate::format::{age_text, date_time, datapoint_label, failure_text, is_refused, now_seconds, number, option_label, time_of_day, unit_name};
use crate::operating::RecorderLogin;
use crate::state::{Discovery, Failure, connection, generation, get, is_current, last_known, read_failure, refresh_reading, session, t, tf, units, unsupported, url};
use catalogue::graphs::{self, Series};
use catalogue::{Catalogue, Reading, Unit, UnitKind};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::Deserialize;
use std::cell::Cell;
use std::collections::BTreeMap;
use ui_kit::header::{NavLink, Status, StatusGroup, StatusRow, device_error_link};
use ui_kit::icons::Icon;

/// The utility lock and the Smart Grid signal the controller reports.
pub const LOCK: u32 = 2053;
pub const GRID: u32 = 2703;
/// The Smart Grid values that ask nothing of the heat pump: «Kein Signal» and «Normalbetrieb».
const GRID_AT_REST: [i64; 2] = [0, 1];
/// How long a value counts as fresh where the recorder interval is unknown.
const DEFAULT_INTERVAL: f64 = 60.0;

#[derive(Clone, Debug, Deserialize, PartialEq)]
struct RecorderStatus {
    last_round: Option<f64>,
    last_error: Option<serde_json::Value>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
struct RecorderInfo {
    active: bool,
    interval_seconds: f64,
    login: RecorderLogin,
    status: RecorderStatus,
    #[serde(default)]
    network_operator: Option<catalogue::network_operator::OperatorContext>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
struct HistoryPoint {
    t: f64,
    v: Option<f64>,
    /// The lowest value of an average of 15 minutes; none for a single reading.
    #[serde(default)]
    min: Option<f64>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
struct HistoryAnswer {
    /// `raw` for single readings, `aggregate` for averages of 15 minutes.
    #[serde(default)]
    resolution: Option<String>,
    series: BTreeMap<String, Vec<HistoryPoint>>,
}

/// What the recorded history says about the start of a running lock.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Lookup {
    /// The start, from a change from «Deaktiviert» to «Aktiviert» between two single readings, or
    /// the first value where every value of the seven days reported the lock.
    Found(Since),
    /// The newest value shows no lock yet: the recorder has not stored the change, so the next
    /// round looks again.
    NotYet,
    /// No single readings prove the change, such as averages only: no time is named for it.
    Unknown,
}

/// Where the start of a running lock comes from: a change from «Deaktiviert» to «Aktiviert» that
/// was seen, or the first reading that already reported it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Since {
    Change(f64),
    FirstSeen(f64),
}

thread_local! {
    static RECORDER: ArcRwSignal<Option<Result<RecorderInfo, Failure>>> = ArcRwSignal::new(None);
    static RECORDER_REQUEST: Cell<u64> = const { Cell::new(0) };
    static LOCK_SINCE: ArcRwSignal<Option<Since>> = ArcRwSignal::new(None);
    static TICK: ArcRwSignal<u64> = ArcRwSignal::new(0);
}

/// The datapoints the status needs.
fn status_series(discovery: &Discovery) -> Vec<Series> {
    let mut series: Vec<Series> = graphs::CONTROLLER_FAULTS.iter().map(|id| Series::new(Unit::Controller, *id)).collect();
    series.extend(discovery.enabled().into_iter().filter(|u| u.kind() == UnitKind::HeatPump).map(|u| Series::new(u, graphs::ALARM)));
    series.extend([Series::new(Unit::Controller, LOCK), Series::new(Unit::Controller, GRID)]);
    series
}

/// The interval of the reads of the status: the recorder's, else a minute.
pub(crate) fn interval() -> f64 {
    RECORDER.with(|r| r.with_untracked(|r| r.as_ref().and_then(|r| r.as_ref().ok()).map(|r| r.interval_seconds.max(1.0)))).unwrap_or(DEFAULT_INTERVAL)
}

pub(crate) fn round_number() -> u64 {
    TICK.with(|tick| tick.get())
}

pub(crate) fn network_operator() -> Option<catalogue::network_operator::OperatorContext> {
    RECORDER.with(|recorder| recorder.with(|value| value.as_ref().and_then(|value| value.as_ref().ok()).and_then(|info| info.network_operator.clone())))
}

pub(crate) fn operator_notice() -> Option<String> {
    network_operator().map(|operator| tf("operator.selected_tariff", &[("utility", operator.utility), ("notice", t(&operator.notice))]))
}

/// Refreshes metadata once after a saved tariff change, without starting another polling loop.
pub(crate) async fn refresh() {
    refresh_recorder("/api/recorder").await;
}

async fn refresh_recorder(path: &str) {
    let started = generation();
    let request = RECORDER_REQUEST.with(|serial| { let next = serial.get().wrapping_add(1); serial.set(next); next });
    let info = get::<RecorderInfo>(path).await;
    if is_current(started) && session().is_some() && RECORDER_REQUEST.with(|serial| serial.get() == request) {
        RECORDER.with(|recorder| recorder.set(Some(info)));
    }
}

/// How far back the start of a lock is looked up: seven days (F27), in averages of 15 minutes.
const LOCK_LOOKBACK: i64 = 7 * 86400;
/// The longest span the service answers with single readings rather than averages of 15 minutes.
const RAW_SPAN: i64 = 2 * 86400;
/// The length of an average of the service.
const BUCKET: i64 = 900;

/// The recorded values of the lock from `from` to `to`, each with its time and whether it shows no
/// lock (a single reading below 0.5, or an average whose lowest value is below 0.5), and whether
/// the service answered single readings.
async fn lock_points(key: &str, from: i64, to: i64) -> Option<(bool, Vec<(f64, bool)>)> {
    let answer = get::<HistoryAnswer>(&format!("/api/history?series={key}&from={from}&to={to}&renew=false")).await.ok()?;
    let raw = answer.resolution.as_deref() == Some("raw");
    Some((raw, answer.series.get(key)?.iter().filter_map(|p| p.v.map(|v| (p.t, p.min.unwrap_or(v) < 0.5))).collect()))
}

/// The start of the lock in the recorded history of seven days. The averages of the seven days name
/// the last quarter hour that held a value without the lock, the newest one included, or the first
/// quarter hour recorded where every value showed the lock; the single readings around it, within
/// the two days the service answers with them, name the reading. A time comes only from single
/// readings: the change from no lock to the lock, or the first reading that showed the lock. The
/// time of an average, the middle of its quarter hour, is never named.
async fn lock_start() -> Lookup {
    let now = now_seconds();
    let key = Series::new(Unit::Controller, LOCK).key();
    let to = now as i64 + 1;
    let Some((_, coarse)) = lock_points(&key, to - LOCK_LOOKBACK, to).await else { return Lookup::NotYet };
    let last_off = coarse.iter().rposition(|p| p.1);
    // nothing recorded yet: the next round looks again
    let Some(&(around, _)) = last_off.map_or(coarse.first(), |i| coarse.get(i)) else { return Lookup::NotYet };
    // the service names the middle of an average: from one bucket before it, the single readings
    // cover the whole quarter hour and the one before
    let from = around as i64 - BUCKET;
    let Some((raw, fine)) = lock_points(&key, from, (from + RAW_SPAN).min(to)).await else { return Lookup::NotYet };
    if !raw {
        return Lookup::Unknown;
    }
    match (fine.iter().rposition(|p| p.1), last_off) {
        (Some(j), _) => fine.get(j + 1).map_or(Lookup::NotYet, |p| Lookup::Found(Since::Change(p.0))),
        // every value of the seven days showed the lock: the first single reading of it
        (None, None) => fine.first().map_or(Lookup::Unknown, |p| Lookup::Found(Since::FirstSeen(p.0))),
        (None, Some(_)) => Lookup::Unknown,
    }
}

/// Starts the reads of the status for the session of the page; they end with that session, so a
/// sign-out and a new sign-in leave one loop running, and an answer of the earlier session
/// changes nothing.
pub fn start() {
    let started = generation();
    RECORDER.with(|r| r.set(crate::state::cached::<RecorderInfo>("/api/recorder").map(Ok)));
    LOCK_SINCE.with(|l| l.set(None));
    spawn_local(async move {
        let mut lock_was_active = false;
        // the recorder had not stored the start of the lock yet: the next round looks it up again
        let mut lookup_again = false;
        let live = move || is_current(started) && session().is_some();
        loop {
            if !live() {
                return;
            }
            if units().is_none() || !crate::live::is_fresh(2.0 * interval()) {
                crate::state::load_units(true);
            }
            refresh_recorder("/api/recorder?renew=false").await;
            if !live() {
                return;
            }
            if let Some(Ok(discovery)) = units() {
                let fresh = interval();
                for s in status_series(&discovery) {
                    if Catalogue::embedded().find(s.unit, s.id).is_none() {
                        continue;
                    }
                    let recent = last_known(s.unit, s.id).is_some_and(|(_, at)| {
                        now_seconds() - at < fresh && crate::state::cached_at(s.unit, s.id).is_none()
                    });
                    if !recent && live() {
                        let _ = refresh_reading(s.unit, s.id).await;
                    }
                }
            }
            if !live() {
                return;
            }
            let active = last_known(Unit::Controller, LOCK)
                .and_then(|(answer, _)| answer.reading.number())
                .map(|value| value >= 0.5);
            if active == Some(true) && (!lock_was_active || lookup_again) {
                let recorded = RECORDER.with(|r| r.with_untracked(|r| matches!(r, Some(Ok(info)) if info.active)));
                let lookup = if recorded { lock_start().await } else { Lookup::Unknown };
                if !live() {
                    return;
                }
                // only a change the recorder has not stored yet is looked up again
                lookup_again = lookup == Lookup::NotYet;
                let found = match lookup {
                    Lookup::Found(since) => Some(since),
                    Lookup::NotYet | Lookup::Unknown => None,
                };
                // a repeated lookup keeps the time first seen until the recorder names the start
                let first_seen = LOCK_SINCE.with(|l| l.get_untracked()).filter(|_| lock_was_active);
                let since = found.or(first_seen).or(Some(Since::FirstSeen(last_known(Unit::Controller, LOCK).map_or(now_seconds(), |(_, at)| at))));
                LOCK_SINCE.with(|l| l.set(since));
            } else if active == Some(false) {
                lookup_again = false;
                LOCK_SINCE.with(|l| l.set(None));
            }
            // A missing reading leaves the last observed lock state in effect.
            lock_was_active = active.unwrap_or(lock_was_active);
            TICK.with(|t| t.update(|n| *n += 1));
            let wait = if units().is_none() { ui_kit::request::RETRY_AFTER_MS } else { (interval() * 1000.0) as u32 };
            gloo_timers::future::TimeoutFuture::new(wait).await;
        }
    });
}

/// The current reading of a datapoint: the reads of the session, followed by every new answer.
fn reading(unit: Unit, id: u32) -> Option<Reading> {
    let _ = crate::live::round();
    connection();
    last_known(unit, id).map(|(a, _)| a.reading)
}

pub(crate) fn inactive_datapoint(unit: Unit, id: u32) -> bool {
    let value = reading(unit, id);
    uninstalled_datapoint(unit, id, value.as_ref())
        || value.and_then(|reading| reading.number()).is_some_and(|number| inactive_indicator(unit, id, number))
}

pub(crate) fn uninstalled_datapoint(unit: Unit, id: u32, reading: Option<&Reading>) -> bool {
    if unsupported(unit, id) { return true; }
    let known = || last_known(unit, id).map(|(answer, _)| answer.reading);
    let cached = (reading.is_none() || matches!(reading, Some(Reading::Missing { raw }) if raw.is_null())).then(known).flatten();
    cached.as_ref().or(reading).is_some_and(|reading| reading.unconnected_sensor()
        || unit.kind() == UnitKind::Circuit && id == 5804 && reading.number() == Some(0.0))
}

pub(crate) async fn read_inactive_datapoints() -> Result<BTreeMap<String, i64>, Failure> {
    get("/api/units/inactive").await
}

/// A newer device reading takes precedence over the recorded inventory.
pub(crate) fn confirmed_inactive(unit: Unit, id: u32, recorded_at: Option<i64>) -> bool {
    inactive_datapoint(unit, id)
        || recorded_at.is_some_and(|at| last_known(unit, id).is_none_or(|(_, read_at)| read_at < at as f64))
}

/// These codes record a missing sensor or a signal at rest.
pub(crate) fn inactive_indicator(unit: Unit, id: u32, value: f64) -> bool {
    value == 0.0 && ((unit == Unit::Controller && matches!(id, LOCK | GRID))
        || (unit.kind() == UnitKind::Circuit && id == 5804))
}

/// The text of the lock: the device's value and the plain line.
pub fn lock_line() -> (String, &'static str, Option<String>) {
    let dp = Catalogue::embedded().find(Unit::Controller, LOCK);
    let value = reading(Unit::Controller, LOCK).and_then(|r| r.number());
    let shown = match (dp, value) {
        (Some(dp), Some(v)) => option_label(dp, v as i64),
        _ => t("value.loading"),
    };
    let since = LOCK_SINCE.with(|l| l.get());
    match value {
        Some(v) if v >= 0.5 => {
            let plain = match since {
                Some(Since::Change(at)) => tf("grid.lock_since", &[("time", time_of_day(at))]),
                Some(Since::FirstSeen(at)) => tf("grid.lock_seen", &[("time", date_time(at))]),
                None => t("grid.lock_active"),
            };
            (shown, "info", Some(plain))
        }
        Some(_) => (shown, "ok", Some(t("grid.lock_none"))),
        None => (shown, "loading", None),
    }
}

/// The text of the Smart Grid signal and whether it asks something of the heat pump.
pub fn grid_line() -> (String, &'static str, bool) {
    let dp = Catalogue::embedded().find(Unit::Controller, GRID);
    match (dp, reading(Unit::Controller, GRID).and_then(|r| r.number())) {
        (Some(dp), Some(v)) => {
            let commanding = !GRID_AT_REST.contains(&(v as i64));
            (option_label(dp, v as i64), if commanding { "info" } else { "ok" }, commanding)
        }
        _ => (t("value.loading"), "loading", false),
    }
}

/// The faults: the names of the active ones, whether every fault datapoint answered, and the
/// failure of a read that did not.
fn faults(discovery: &Discovery) -> (Vec<String>, bool, Option<Failure>) {
    let _ = crate::live::round();
    let catalogue = Catalogue::embedded();
    let mut active = Vec::new();
    let mut known = true;
    let mut failure = None;
    let mut check = |unit: Unit, id: u32, name: String| {
        if catalogue.find(unit, id).is_none() {
            return;
        }
        // an input the installation does not offer reports no fault
        if unsupported(unit, id) {
            return;
        }
        // the latest read of this input decides: after a failed read the input counts as unread
        // until it answers again, whatever other datapoints answer meanwhile
        if let Some((f, _)) = read_failure(unit, id) {
            known = false;
            failure.get_or_insert(f);
            return;
        }
        let confirmed = last_known(unit, id).filter(|_| crate::state::cached_at(unit, id).is_none());
        match confirmed {
            Some((answer, _)) => match answer.reading.number() {
                Some(0.0) => {}
                Some(n) if id == graphs::ALARM => active.push(format!("{name}: {}", tf("alarm.number", &[("number", number(n, 0))]))),
                Some(1.0) => active.push(name),
                Some(_) => {}
                None => known = false,
            },
            None => known = false,
        }
        if let Some((f, _)) = connection().failure.filter(|(f, _)| !is_refused(f)) {
            failure.get_or_insert(f);
        }
    };
    for id in graphs::CONTROLLER_FAULTS {
        check(Unit::Controller, id, catalogue.find(Unit::Controller, id).map(|dp| datapoint_label(Unit::Controller, dp)).unwrap_or_default());
    }
    for u in discovery.enabled().into_iter().filter(|u| u.kind() == UnitKind::HeatPump) {
        check(u, graphs::ALARM, unit_name(u));
    }
    (active, known, failure)
}

/// Whether a fault is active, for the banner of the overview.
pub fn active_faults() -> Vec<String> {
    if crate::state::offline_target().is_some() {
        return Vec::new();
    }
    match units() {
        Some(Ok(discovery)) => faults(&discovery).0,
        _ => Vec::new(),
    }
}

/// The status of the header.
pub fn status() -> Status {
    let _ = round_number();
    let offline = crate::state::offline_target().map(|target| match target {
        crate::state::OfflineTarget::Device => ("warning", "status.device_offline", "status.device_cache"),
        crate::state::OfflineTarget::Backend => ("error", "status.backend_offline", "status.browser_cache"),
    });
    let Some(Ok(discovery)) = units() else {
        if let Some((state, label, detail)) = offline {
            return Status { state, text: t(label), groups: vec![StatusGroup { title: t(label), rows: vec![StatusRow { state, text: t(detail) }] }], ..Status::default() };
        }
        return Status { state: "loading", text: t("status.reading"), ..Status::default() };
    };
    let (active, known, failure) = faults(&discovery);
    let link = Connection::now();
    let (fault_state, fault_text) = if !active.is_empty() {
        ("error", tf("alarm.active", &[("list", active.join("; "))]))
    } else if let (false, Some(f)) = (known, &failure) {
        ("warning", tf("status.faults_failed", &[("reason", failure_text(f))]))
    } else if !known {
        ("loading", t("alarm.reading"))
    } else {
        ("ok", t("alarm.clear"))
    };
    let recorder = RECORDER.with(|r| r.get());
    let recording = match &recorder {
        None => StatusRow { state: "loading", text: t("value.loading") },
        Some(Err(f)) => StatusRow { state: "warning", text: failure_text(f) },
        Some(Ok(info)) if !info.active => StatusRow { state: "info", text: t("system.recorder_inactive") },
        Some(Ok(info)) if info.login.state != "recording" => StatusRow { state: "warning", text: crate::operating::login_text(&info.login) },
        Some(Ok(info)) => match &info.status.last_error {
            Some(e) => {
                let detail = e.get("message").or_else(|| e.get("error").and_then(|d| d.get("kind"))).map(|v| v.to_string()).unwrap_or_default();
                StatusRow { state: "warning", text: tf("system.recorder_error", &[("detail", detail.trim_matches('"').to_owned())]) }
            }
            None => StatusRow {
                state: "ok",
                text: tf(
                    "status.recording",
                    &[
                        ("seconds", number(info.interval_seconds, 0)),
                        ("time", info.status.last_round.map(date_time).unwrap_or_else(|| t("system.recorder_never"))),
                    ],
                ),
            },
        },
    };
    let (lock_value, lock_state, lock_plain) = lock_line();
    let (grid_value, grid_state, commanding) = grid_line();
    let name = |id: u32| Catalogue::embedded().find(Unit::Controller, id).map(|dp| datapoint_label(Unit::Controller, dp)).unwrap_or_default();
    let grid_text = format!("{} · {grid_value}", name(GRID));
    let mut grid_rows = Vec::new();
    if !inactive_datapoint(Unit::Controller, LOCK) {
        grid_rows.push(StatusRow { state: lock_state, text: format!("{} · {lock_value}{}", name(LOCK), lock_plain.clone().map(|p| format!(" · {p}")).unwrap_or_default()) });
    }
    if !inactive_datapoint(Unit::Controller, GRID) {
        grid_rows.push(StatusRow { state: grid_state, text: grid_text.clone() });
    }
    if let Some(notice) = operator_notice() {
        grid_rows.push(StatusRow { state: "info", text: notice });
    }
    let mut commands = Vec::new();
    if lock_state == "info" {
        commands.push(StatusRow { state: "info", text: lock_plain.clone().unwrap_or_default() });
    }
    if commanding {
        commands.push(StatusRow { state: "info", text: grid_text });
    }
    let (state, text) = match (offline, fault_state) {
        (Some((state, label, _)), _) => (state, t(label)),
        (_, "error") => ("error", tf("status.faults", &[("count", active.len().to_string())])),
        (_, "warning") => ("warning", t("status.faults_unread")),
        (_, "loading") => ("loading", t("status.reading")),
        _ => ("ok", t("status.ok")),
    };
    let link = offline.map_or(link, |(state, _, detail)| Connection { state, text: t(detail) });
    let mut links = vec![device_error_link(url)];
    if let Some(operator) = network_operator() {
        links.extend(operator.sources.into_iter().map(|source| NavLink { label: t(&source.label), href: source.href, icon: Icon::ExternalLink }));
    }
    let mut groups = vec![
            StatusGroup { title: t("alarm.title"), rows: vec![StatusRow { state: fault_state, text: fault_text }] },
            StatusGroup { title: t("operating.group_device"), rows: vec![StatusRow { state: link.state, text: link.text }] },
            StatusGroup { title: t("system.recorder"), rows: vec![recording] },
    ];
    if !grid_rows.is_empty() {
        groups.push(StatusGroup { title: t("overview.grid"), rows: grid_rows });
    }
    Status {
        state,
        text,
        groups,
        commands,
        links,
    }
}

/// The way to the SmartGuard as the panel names it.
struct Connection {
    state: &'static str,
    text: String,
}

impl Connection {
    fn now() -> Connection {
        let c = connection();
        let now = now_seconds();
        let last_answer = c.last_answer.into_iter().chain(crate::live::round().map(|at| at as f64)).reduce(f64::max);
        match (last_answer, &c.failure) {
            (_, Some((failure, at))) if last_answer.is_none_or(|last| *at > last) => Connection {
                state: "error",
                text: tf(
                    "status.connection_failed",
                    &[
                        ("reason", failure_text(failure)),
                        ("time", date_time(*at)),
                        ("last", last_answer.map(date_time).unwrap_or_else(|| t("system.recorder_never"))),
                    ],
                ),
            },
            (Some(last), _) => Connection { state: "ok", text: tf("status.last_answer", &[("age", age_text(now - last)), ("time", date_time(last))]) },
            (None, _) => Connection { state: "loading", text: t("status.reading") },
        }
    }
}
