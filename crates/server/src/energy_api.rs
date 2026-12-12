//! The HTTP interface of the energy costs: the settings with their templates, and the report.

use crate::app::{AppState, inactive_reason, session, session_with_csrf};
use crate::energy::{self, Consumer, EnergySettings, FeeAllocation, Invalid, Step, zurich};
use crate::error::ApiError;
use crate::recorder::unix_now;
use catalogue::graphs::Series;
use catalogue::{Unit, UnitKind};
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::Ordering;

type Shared = Arc<AppState>;

pub fn routes() -> Router<Shared> {
    Router::new().route("/settings", get(settings).post(change_settings)).route("/report", get(report))
}

fn recalculating(state: &AppState) -> bool {
    state.store.as_ref().is_some_and(|s| s.energy.recalculating.load(Ordering::Relaxed) > 0)
}

/// The settings as the page shows them, with the templates, whether this user may change them, the
/// consumers a fixed share of the fees may name: the circuits the report lists, the consumers other than the heating and
/// cooling whose circuit is unknown, and every consumer a stored fixed share names, so no stored
/// share is hidden.
async fn view(state: &AppState, may_configure: bool) -> Result<Value, ApiError> {
    let settings = state.store.as_ref().map(|s| s.energy_settings()).unwrap_or_default();
    let internal = |e: crate::recorder::StoreError| ApiError::internal(e.to_string());
    let installed = installed_energy_units(state);
    let circuits = match &state.store {
        Some(store) => store.report_circuits(&installed).await.map_err(internal)?,
        None => installed,
    };
    let named: Vec<&str> = match &settings.fee_allocation {
        FeeAllocation::Fixed { shares } => shares.iter().filter(|(_, share)| **share > 0.0).map(|(name, _)| name.as_str()).collect(),
        _ => Vec::new(),
    };
    let consumers: Vec<&str> = Consumer::ALL
        .into_iter()
        .filter(|c| match c {
            Consumer::PumpTotal => false,
            _ if named.contains(&c.code()) => true,
            Consumer::Pool | Consumer::Heating | Consumer::Cooling | Consumer::Other => false,
            _ => c.circuit().is_none_or(|unit| circuits.contains(&unit)),
        })
        .map(Consumer::code)
        .collect();
    Ok(json!({
        "enabled": state.store.is_some(),
        "reason": state.store.is_none().then(|| inactive_reason(state)),
        "may_configure": may_configure,
        "version": version(&settings),
        "settings": settings,
        "defaults": EnergySettings::default(),
        "templates": catalogue::tariffs::sheets(),
        "template_data": catalogue::tariffs::DATA_VERSION,
        "consumers": consumers,
        "recalculating": recalculating(state),
    }))
}

async fn settings(State(state): State<Shared>, headers: HeaderMap) -> Result<Json<Value>, ApiError> {
    let active = session(&state, &headers)?;
    Ok(Json(view(&state, active.may_configure).await?))
}

/// Circuit and hot-water units from the recorder's last confirmed discovery.
fn installed_energy_units(state: &AppState) -> Vec<Unit> {
    let status = state.recorder_status.lock().expect("status lock");
    let mut units: Vec<Unit> = status.series.iter().filter_map(|key| Series::parse(key))
        .map(|series| series.unit).filter(|unit| matches!(unit.kind(), UnitKind::Circuit | UnitKind::HotWater)).collect();
    units.sort_unstable();
    units.dedup();
    units
}

/// A refused value as a code with its place and bounds, which the frontend turns into a sentence.
pub(crate) fn refusal(error: &Invalid) -> ApiError {
    let params = json!({ "field": error.field, "value": error.value, "min": error.min, "max": error.max });
    ApiError::new(StatusCode::BAD_REQUEST, error.reason.code(), error.to_string(), params)
}

pub(crate) fn no_database() -> ApiError {
    ApiError::new(StatusCode::FORBIDDEN, "energy_no_database", "the energy settings are kept in the database, and none is set up", json!({}))
}

/// The settings of a request, checked, or every refused value.
pub(crate) fn checked(body: Value) -> Result<EnergySettings, Vec<ApiError>> {
    let parsed: EnergySettings = serde_json::from_value(body).map_err(|e| {
        vec![ApiError::new(StatusCode::BAD_REQUEST, "energy_invalid_document", format!("the energy settings cannot be read: {e}"), json!({ "detail": e.to_string() }))]
    })?;
    energy::validate_all(parsed).map_err(|refused| refused.iter().map(refusal).collect())
}

/// The state of the stored settings a form was loaded with: a save from an older state is refused,
/// so it never replaces what another user stored meanwhile.
pub(crate) fn version(settings: &EnergySettings) -> String {
    use sha2::Digest;
    crate::trust::hex(&sha2::Sha256::digest(serde_json::to_string(settings).unwrap_or_default().as_bytes()))
}

/// Computes the stored energy again after a save that changed the assignment; the heater powers
/// apply at the report; the temperature rise decides the stored buckets.
pub(crate) fn after_change(state: &Shared, old: &EnergySettings, new: &EnergySettings) {
    let (a, b) = (&old.assignment, &new.assignment);
    if a.hot_water_rise == b.hot_water_rise {
        return;
    }
    let Some(store) = &state.store else { return };
    store.energy.recalculating.fetch_add(1, Ordering::Relaxed);
    let worker = state.clone();
    tokio::spawn(async move {
        if let Some(store) = &worker.store {
            if let Err(error) = store.recalculate_energy(worker.operating().timing(), unix_now()).await {
                tracing::error!(%error, "the stored energy cannot be computed again with the new assignment");
            }
            store.energy.recalculating.fetch_sub(1, Ordering::Relaxed);
        }
    });
}

/// Saves the whole energy settings as a save of the settings page of its own: checked, stored and
/// logged in one entry, as `settings_api` does.
async fn change_settings(State(state): State<Shared>, headers: HeaderMap, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let active = session_with_csrf(&state, &headers)?;
    let request = crate::settings_api::SaveRequest { energy: Some(body), ..Default::default() };
    crate::settings_api::save(&state, &active, request).await.map_err(crate::settings_api::Refused::single)?;
    Ok(Json(view(&state, active.may_configure).await?))
}

#[derive(Deserialize)]
struct ReportQuery {
    simulation: Option<String>,
    circuit: Option<String>,
    pool_target: Option<f64>,
    heat_target: Option<f64>,
    cool_target: Option<f64>,
    heat_limit: Option<f64>,
    cool_limit: Option<f64>,
    #[serde(default)]
    from: String,
    #[serde(default)]
    to: String,
    #[serde(default)]
    step: Option<String>,
    /// UTC seconds for an exact interval. With only `until`, report the preceding 24 hours.
    #[serde(default)]
    since: Option<String>,
    #[serde(default)]
    until: Option<String>,
}

impl ReportQuery {
    fn simulation(&self, defaults: catalogue::projection::CircuitInputs) -> Result<Vec<(Consumer, catalogue::projection::CircuitInputs)>, ApiError> {
        use catalogue::projection::CircuitInputs;
        let mut inputs: std::collections::BTreeMap<String, CircuitInputs> = match &self.simulation {
            Some(value) => serde_json::from_str(value).map_err(|_| bad_range("invalid simulation".into(), ""))?,
            None => Default::default(),
        };
        if let Some(code) = &self.circuit {
            let input = CircuitInputs { pool_target: self.pool_target, heat_target: self.heat_target, cool_target: self.cool_target,
                heat_limit: self.heat_limit.unwrap_or(defaults.heat_limit), cool_limit: self.cool_limit.unwrap_or(defaults.cool_limit),
                ..defaults };
            if inputs.insert(code.clone(), input).is_some() { return Err(bad_range("duplicate circuit".into(), code)); }
        } else if [self.pool_target, self.heat_target, self.cool_target, self.heat_limit, self.cool_limit].iter().any(Option::is_some) {
            return Err(bad_range("a simulation needs a circuit".into(), ""));
        }
        inputs.into_iter().map(|(code, input)| {
            let consumer = Consumer::parse(&code).filter(|c| c.circuit().is_some() || *c == Consumer::HotWater).ok_or_else(|| bad_range("invalid consumer".into(), &code))?;
            if consumer == Consumer::HotWater {
                if let (Some(target), Some(cold)) = (input.hot_water_target, input.cold_water)
                    && (10.0..=85.0).contains(&target) && (0.0..target).contains(&cold) {
                    return Ok((consumer, input));
                }
                return Err(bad_range("invalid hot water simulation temperatures".into(), &code));
            }
            if input.pool_target.is_some_and(|v| !(3.0..=40.0).contains(&v))
                || ![input.heat_target, input.cool_target].into_iter().flatten().all(|v| (5.0..=30.0).contains(&v))
                || ![input.heat_shift, input.cool_shift].into_iter().flatten().all(|v| (-5.0..=5.0).contains(&v))
                || ![input.heat_limit, input.cool_limit].into_iter().all(|v| (-50.0..=60.0).contains(&v)) || input.heat_limit >= input.cool_limit {
                return Err(bad_range("invalid simulation temperatures".into(), &code));
            }
            Ok((consumer, input))
        }).collect()
    }
}

/// The length of the report that `until` ends: 24 hours.
const WINDOW: i64 = 86_400;

/// A report ending further after now is refused: its projection walks every quarter hour after now.
fn too_far_ahead(end: i64, now: i64) -> Option<ApiError> {
    let last = now + energy::MAX_FORECAST_DAYS * zurich::DAY;
    (end > last).then(|| {
        let max = zurich::format_date(zurich::local_day(last));
        ApiError::new(StatusCode::BAD_REQUEST, "energy_too_far_ahead", format!("a report projects at most up to {max}"), json!({ "max": max }))
    })
}

/// The step that fits a range: hours for up to two days, days up to a quarter, months up to three
/// years, years beyond.
fn automatic_step(from: i64, to: i64) -> Step {
    let days = to - from + 1;
    if days <= 2 {
        Step::Hour
    } else if days <= 92 {
        Step::Day
    } else if days <= 1100 {
        Step::Month
    } else {
        Step::Year
    }
}

fn bad_range(message: String, value: &str) -> ApiError {
    ApiError::new(StatusCode::BAD_REQUEST, "energy_bad_range", message, json!({ "value": value }))
}

/// Energy and costs of the local days `from` to `to`, both included, per hour, day, month or year;
/// alternatively, of the exact interval `[since, until)`.
async fn report(State(state): State<Shared>, headers: HeaderMap, Query(query): Query<ReportQuery>) -> Result<Json<Value>, ApiError> {
    let active = session(&state, &headers)?;
    let now = unix_now();
    let seconds = |text: &str| text.trim().parse::<i64>().ok().filter(|t| *t >= 0).ok_or_else(|| bad_range(format!("invalid Unix timestamp {text}"), text));
    let interval = match (&query.since, &query.until) {
        (None, None) => None,
        (Some(since), None) => return Err(bad_range("missing end of interval".into(), since)),
        (since, Some(text)) => {
            let end = seconds(text)?;
            let start = since.as_deref().map(seconds).transpose()?.unwrap_or(end - WINDOW);
            if start < 0 || start >= end { return Err(bad_range("invalid start or end of interval".into(), text)); }
            if let Some(refused) = too_far_ahead(end, now) { return Err(refused); }
            Some(start..end)
        }
    };
    let date = |text: &str| zurich::parse_date(text).ok_or_else(|| bad_range(format!("{text} is no date YYYY-MM-DD"), text));
    let (from, to) = match &interval {
        Some(window) => (zurich::local_day(window.start), zurich::local_day(window.end - 1)),
        None => (date(&query.from)?, date(&query.to)?),
    };
    if from > to {
        return Err(bad_range(format!("the range starts {} after it ends {}", query.from, query.to), &query.from));
    }
    let step = match query.step.as_deref().filter(|s| !s.is_empty()) {
        None if query.until.is_some() && query.since.is_none() => Step::Hour,
        None => automatic_step(from, to),
        Some(code) => Step::parse(code).ok_or_else(|| {
            ApiError::new(StatusCode::BAD_REQUEST, "energy_bad_step", format!("{code} is none of hour, day, month and year"), json!({ "value": code }))
        })?,
    };
    if energy::row_count(from, to, step) > energy::MAX_REPORT_ROWS {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "energy_too_many_rows",
            format!("the report would have more than {} rows; choose a longer step", energy::MAX_REPORT_ROWS),
            json!({ "max": energy::MAX_REPORT_ROWS }),
        ));
    }
    if interval.is_none() && let Some(refused) = too_far_ahead(zurich::midnight(to + 1), now) {
        return Err(refused);
    }
    let today = zurich::format_date(zurich::local_day(now));
    let Some(store) = &state.store else {
        return Ok(Json(json!({ "active": false, "reason": inactive_reason(&state), "today": today })));
    };
    let timing = state.operating().timing();
    let installed = installed_energy_units(&state);
    let simulation = query.simulation(store.energy_settings().assignment.forecast_inputs())?;
    let report = match interval {
        Some(window) => store.energy_window_scenario(window, step, now, timing, &installed, simulation, Some(&active.identity)).await,
        None => store.energy_report_scenario(from, to, step, now, timing, &installed, simulation, Some(&active.identity)).await,
    }.map_err(|e| ApiError::internal(e.to_string()))?;
    Ok(Json(json!({ "active": true, "report": report, "recalculating": recalculating(&state), "today": today })))
}
