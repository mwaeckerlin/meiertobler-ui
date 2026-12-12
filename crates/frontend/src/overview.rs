//! The overview: the answers to the daily questions first (is everything in order, is it warm
//! enough, what does it cost, what can I do), then the charts of the recorded history or, without a
//! recorder, of the values sampled since the page opened. Every card comes from the catalogue of
//! this page; ui-kit arranges them by the default of the level and the changes of the user.

use crate::energy::consumer_label;
use crate::energy_summary::ReportReadings;
use crate::format::{datapoint_label, day_label, local_day, now_seconds, number, option_label, unit_name, with_unit};
use crate::state::{Discovery, Failure, get, read, t, tf, units};
use crate::widgets::{ErrorBox, ReadingDiagnostic};
use catalogue::energy::{Consumer, Report, zurich};
use catalogue::graphs::{self, Counter, DerivedSeries, ReportSeries, Series, counter_parts, counter_value, recorded_series};
use catalogue::{Catalogue, Reading, Unit, UnitKind, shift};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use ui_kit::board::{Board, Card, EditableLabel, Row, SeriesOption};
use ui_kit::charts::{BarChart, Line, LineChart, ReferenceLine, Scatter, ScatterSeries, Segment, Stack, StackedBarChart, Timeline, TimelineRow, Together, pair, unchanged_with_source};
use ui_kit::icons::{Icon, icon};
use ui_kit::multi_chart::{Band, MultiUnitChart};
use ui_kit::pie_chart::{PieChart, PieSlice};
use ui_kit::text::abbreviated;
use ui_kit::view::{CardDisplay, Level, Size, layout, level};
use wasm_bindgen::JsCast;

/// Hold the native button at its document coordinates while live readings reflow the grid.
/// The card stays in its grid cell, so scrolling and dragging the pointer away work normally.
struct PressedChart {
    slot: web_sys::HtmlElement,
    control: web_sys::Element,
    document_point: (f64, f64),
    shift: (f64, f64),
    frame: Option<AnimationFrameRequestHandle>,
}

impl PressedChart {
    fn position(control: &web_sys::Element) -> (f64, f64) {
        let rect = control.get_bounding_client_rect();
        if let Ok(Some(main)) = control.closest(".app-main") {
            return (rect.left() + f64::from(main.scroll_left()), rect.top() + f64::from(main.scroll_top()));
        }
        (rect.left() + window().scroll_x().unwrap_or_default(), rect.top() + window().scroll_y().unwrap_or_default())
    }

    fn track(pin: StoredValue<Option<Self>, LocalStorage>) {
        let frame = request_animation_frame_with_handle(move || {
            let tracking = pin.try_update_value(|pin| {
                let Some(press) = pin else { return false };
                if !press.control.is_connected() { return false; }
                let (x, y) = Self::position(&press.control);
                let (dx, dy) = (press.document_point.0 - x, press.document_point.1 - y);
                if dx.abs() > 0.01 || dy.abs() > 0.01 {
                    press.shift = (press.shift.0 + dx, press.shift.1 + dy);
                    let _ = press.slot.style().set_property("--chart-press-shift", &format!("{}px {}px", press.shift.0, press.shift.1));
                }
                true
            });
            if tracking == Some(true) { Self::track(pin); }
        });
        if let Ok(frame) = frame {
            pin.try_update_value(|pin| { if let Some(press) = pin { press.frame = Some(frame); } });
        }
    }

    fn release(self) {
        if let Some(frame) = self.frame { frame.cancel(); }
        let _ = self.slot.remove_attribute("data-chart-press");
        let _ = self.slot.style().remove_property("--chart-press-shift");
    }
}

const CHART_CONTROL: &str = ".slot[data-plot] > .card-heading > [data-chart-menu], .slot[data-plot] :is(.chart, .chart-options) :is(button, label, input, summary)";

#[derive(Clone, Debug, Deserialize, PartialEq)]
struct RecorderInfo {
    active: bool,
    interval_seconds: f64,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
struct HistoryPoint {
    t: f64,
    v: Option<f64>,
    #[serde(default)]
    min: Option<f64>,
    #[serde(default)]
    max: Option<f64>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
struct HistoryAnswer {
    resolution: String,
    #[serde(default)]
    explicit_gaps: bool,
    series: BTreeMap<String, Vec<HistoryPoint>>,
}

async fn read_history(series: &[String], from: i64, to: i64, whole_intervals: bool) -> Result<HistoryAnswer, Failure> {
    let mut history = HistoryAnswer { resolution: String::from("raw"), explicit_gaps: true, series: BTreeMap::new() };
    for batch in series.chunks(200) {
        let boundary = if whole_intervals { "&whole_intervals=true" } else { "" };
        let url = format!("/api/history?series={}&from={from}&to={to}{boundary}", batch.join(","));
        let answer = get::<HistoryAnswer>(&url).await?;
        history.explicit_gaps &= answer.explicit_gaps;
        history.resolution = answer.resolution;
        history.series.extend(answer.series);
    }
    Ok(history)
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
struct ReportAnswer {
    active: bool,
    #[serde(default)]
    report: Option<Report>,
}

type Points = BTreeMap<String, Vec<(f64, f64)>>;
type Bounds = BTreeMap<String, (f64, f64)>;
type Latest = BTreeMap<String, Result<Reading, Failure>>;


fn is_quantity(series: Series) -> bool {
    dp_of(series.unit, series.id).is_some_and(|dp| dp.labels.is_none()
        && dp.data_type != catalogue::DataType::Boolean && !(series.unit.kind() == UnitKind::HeatPump && series.id == graphs::ALARM))
}

/// Recorded measurements and meter readings, including unitless compressor cycles.
fn measurement_extrema(series: Series) -> bool {
    let Some(point) = dp_of(series.unit, series.id) else { return false };
    if point.writable() || !is_quantity(series) { return false; }
    match series.unit.kind() {
        UnitKind::Controller => series.id == graphs::OUTDOOR,
        UnitKind::Circuit => matches!(series.id, graphs::FLOW | graphs::RETURN),
        UnitKind::HeatingBuffer | UnitKind::CoolingBuffer | UnitKind::HotWater =>
            matches!(series.id, graphs::TANK_TEMPERATURE | 3192 | 4192),
        UnitKind::HeatPump => matches!(series.id, 1001 | 1002 | graphs::CONDENSER_IN | graphs::CONDENSER_OUT |
            1018 | graphs::HEAT_PUMP_HOT_WATER | 1033..=1040 | graphs::POWER_ELECTRICAL | graphs::POWER_HEATING | 1174 | 1177),
        UnitKind::Circulation => false,
    }
}

fn extrema(values: impl Iterator<Item = (f64, f64)>) -> Option<(f64, f64)> {
    values.filter(|(lo, hi)| lo.is_finite() && hi.is_finite())
        .reduce(|(lo, hi), (next_lo, next_hi)| (lo.min(next_lo), hi.max(next_hi)))
}

#[derive(Clone, Copy, PartialEq)]
enum PumpFigure { Cop, Counter(Counter) }

impl PumpFigure {
    fn from_source(source: DerivedSeries) -> Option<Self> {
        match source {
            DerivedSeries::EffectiveHeatingTarget(_) => None,
            DerivedSeries::Cop(_) => Some(Self::Cop),
            DerivedSeries::Meter(_, counter) => Some(Self::Counter(counter)),
        }
    }

    fn format(self, value: f64) -> String {
        match self {
            Self::Cop => format!("{} ×", number(value, 1)),
            Self::Counter(Counter::CompressorHours) => with_unit(value, Some("h")),
            Self::Counter(Counter::CompressorCycles) => number(value, 0),
        }
    }

    fn parts(self, pump: Unit) -> Vec<(u32, f64)> {
        match self {
            Self::Cop => vec![(graphs::POWER_HEATING, 1.0), (graphs::POWER_ELECTRICAL, 1.0)],
            Self::Counter(counter) => counter_parts(Catalogue::embedded(), pump, counter),
        }
    }

    fn value(self, parts: &[(u32, f64)], read: impl Fn(u32) -> Option<f64>) -> Option<f64> {
        match self {
            Self::Cop => {
                let input = read(graphs::POWER_ELECTRICAL)?;
                if input <= 0.0 { return None; }
                Some(read(graphs::POWER_HEATING)? / input)
            }
            Self::Counter(_) => counter_value(parts, read),
        }
    }
}

/// The extrema of a ratio or split counter use only readings from the same sample.
/// Extremes of its separate inputs may have occurred at different times.
fn pump_extrema(bounds: &mut Bounds, samples: &Points) {
    let pumps: BTreeSet<_> = samples.keys().filter_map(|key| Series::parse(key))
        .map(|s| s.unit).filter(|unit| unit.kind() == UnitKind::HeatPump).collect();
    for pump in pumps {
        for (name, metric) in [("cop", PumpFigure::Cop), ("hours", PumpFigure::Counter(Counter::CompressorHours)), ("cycles", PumpFigure::Counter(Counter::CompressorCycles))] {
            let parts = metric.parts(pump);
            let inputs: BTreeMap<_, _> = parts.iter().filter_map(|(id, _)| samples.get(&key(pump, *id)).map(|values| (*id, values))).collect();
            let Some(first) = parts.first().and_then(|(id, _)| inputs.get(id)) else { continue };
            if inputs.len() != parts.len() { continue; }
            let combined = first.iter().filter_map(|(time, _)| metric.value(&parts, |id| {
                let values = inputs.get(&id)?;
                let index = values.binary_search_by(|p| p.0.total_cmp(time)).ok()?;
                Some(values[index].1)
            }));
            if let Some(range) = extrema(combined.map(|v| (v, v))) {
                bounds.insert(format!("chart:{name}:{}", pump.key()), range);
            }
        }
    }
}

fn recorded_extrema(answer: &HistoryAnswer, from: f64, to: f64) -> Bounds {
    let mut bounds: Bounds = answer.series.iter().filter_map(|(key, points)| {
        let samples = points.iter().filter(|p| p.t >= from && p.t < to)
            .filter_map(|p| Some((p.min.or(p.v)?, p.max.or(p.v)?)));
        extrema(samples).map(|bounds| (key.clone(), bounds))
    }).collect();
    if answer.resolution == "raw" {
        let samples = answer.series.iter().filter(|(key, values)| Series::parse(key).is_some_and(|s| s.unit.kind() == UnitKind::HeatPump)
                && !values.iter().any(|p| p.min.is_some() || p.max.is_some()))
            .map(|(key, values)| (key.clone(), values.iter().filter(|p| p.t >= from && p.t < to)
                .filter_map(|p| p.v.map(|v| (p.t, v))).collect())).collect();
        pump_extrema(&mut bounds, &samples);
    }
    // A single counter's stored min/max survive aggregation. A ratio or a split
    // counter needs simultaneous samples which a rollup no longer contains.
    for key in answer.series.keys() {
        let Some(series) = Series::parse(key) else { continue };
        if series.unit.kind() != UnitKind::HeatPump { continue; }
        for (name, counter) in [("hours", Counter::CompressorHours), ("cycles", Counter::CompressorCycles)] {
            let parts = counter_parts(Catalogue::embedded(), series.unit, counter);
            if let [(id, factor)] = parts.as_slice() && *id == series.id
                && let Some((lo, hi)) = bounds.get(key).copied() {
                bounds.insert(format!("chart:{name}:{}", series.unit.key()), (lo * factor, hi * factor));
            }
        }
    }
    bounds
}
use crate::period::Span;

/// Half-open history bounds. Date selections follow Zurich civil days, while
/// rolling presets end immediately after the selected or current second.
fn history_interval(span: Span, custom: (i64, i64), past: Option<i64>, now: i64) -> (i64, i64) {
    let Some(days) = span.days() else {
        return (zurich::midnight(custom.0), zurich::midnight(custom.1 + 1));
    };
    let cutoff = past.unwrap_or(now);
    let end = cutoff + 1;
    let last = zurich::local_day(cutoff);
    let start = if past.is_some() && end == zurich::midnight(last + 1) {
        zurich::midnight(last + 1 - days)
    } else {
        end - days * zurich::DAY
    };
    (start, end)
}

fn key(unit: Unit, id: u32) -> String {
    Series::new(unit, id).key()
}

fn dp_of(unit: Unit, id: u32) -> Option<&'static catalogue::Datapoint> {
    Catalogue::embedded().find(unit, id)
}

fn label_of(unit: Unit, id: u32) -> String {
    dp_of(unit, id).map(|dp| datapoint_label(unit, dp)).unwrap_or_default()
}

fn circuit_card_points(unit: Unit, level: Level) -> &'static [u32] {
    const STATUS: u32 = graphs::CIRCUIT_STATUS[0];
    const ROOM_TARGET: u32 = graphs::CIRCUIT_SETPOINTS[0];
    let pool = crate::circuit_preferences::is_pool(unit);
    if pool && crate::circuit_preferences::pool_control(unit) == catalogue::circuit_label::PoolControl::External {
        return &[graphs::FLOW, 5803, 5801, STATUS];
    }
    match (pool, level) {
        (true, Level::Beginner) => &[graphs::FLOW, 5801, STATUS],
        (true, Level::Standard) => &[graphs::FLOW, 5803, 5801, STATUS],
        (true, Level::Expert) => &[graphs::FLOW, 5803, 5801, STATUS, 5804],
        (false, Level::Expert) => &[graphs::FLOW, ROOM_TARGET, shift::HEATING, STATUS, graphs::CIRCUIT_STATUS[1]],
        (false, _) => &[graphs::FLOW, ROOM_TARGET, STATUS],
    }
}

/// The datapoints of the cards of the current values, in their order; the heat pump alarm feeds
/// the status of the header and the fault banner.
fn card_series(discovery: &Discovery) -> Vec<Series> {
    let enabled = discovery.enabled();
    let mut series = vec![Series::new(Unit::Controller, graphs::OUTDOOR)];
    for u in enabled.iter().filter(|u| u.kind() == UnitKind::Circuit) {
        let readings = circuit_card_points(*u, level());
        series.extend(readings.iter().map(|id| Series::new(*u, *id)));
        if readings.contains(&graphs::CIRCUIT_SETPOINTS[0]) && !readings.contains(&shift::HEATING) {
            series.push(Series::new(*u, shift::HEATING));
        }
    }
    if enabled.contains(&Unit::sub(3, 1)) {
        series.push(Series::new(Unit::sub(3, 1), graphs::TANK_TEMPERATURE));
    }
    for u in enabled.iter().filter(|u| u.kind() == UnitKind::HeatPump) {
        series.extend([graphs::POWER_ELECTRICAL, graphs::POWER_HEATING, graphs::ALARM, graphs::HOT_WATER_SETPOINT, graphs::HEAT_PUMP_HOT_WATER].map(|id| Series::new(*u, id)));
    }
    series.extend(graphs::CONTROLLER_STATES.iter().map(|id| Series::new(Unit::Controller, *id)));
    series.retain(|s| dp_of(s.unit, s.id).is_some());
    series.dedup();
    series
}

/// Extra live reads come from the displayed value cards, including their personal selection.
fn added_series(discovery: &Discovery) -> Vec<Series> {
    let saved = layout();
    let mut series = BTreeSet::new();
    let parts = value_parts(discovery);
    // A chart switched to numbers needs live reads for its original selection as well.
    let native = if saved.display.iter().any(|(key, mode)| key.starts_with("chart:") && *mode != CardDisplay::History) {
        chart_cards(&Data::empty(discovery.clone(), None), ChartPurpose::Template)
            .into_iter().map(|card| (card.key, card.series)).collect()
    } else { BTreeMap::new() };
    for card in defaults(discovery, level()).iter().chain(&saved.added).chain(saved.custom.keys()) {
        if saved.card_display(card) == CardDisplay::History || saved.hidden.contains(card) { continue; }
        let keys = saved.chart_series.get(card).or_else(|| saved.custom.get(card)).or_else(|| native.get(card));
        for reading in keys.into_iter().flatten().map(String::as_str).chain(card.strip_prefix("value:")).flat_map(source_parts) {
            if parts.contains(&reading.unit) && dp_of(reading.unit, reading.id).is_some() { series.insert(reading); }
        }
    }
    series.into_iter().collect()
}

fn daily_differences(values: &[(f64, f64)]) -> Vec<(String, f64)> {
    let mut last_per_day: BTreeMap<String, (f64, f64)> = BTreeMap::new();
    for (t, v) in values {
        let day = local_day(*t);
        let entry = last_per_day.entry(day).or_insert((*v, *v));
        entry.1 = *v;
    }
    let mut out = Vec::new();
    let mut previous: Option<f64> = None;
    for (day, (first, last)) in last_per_day {
        let base = previous.unwrap_or(first);
        out.push((day_label(&day), (last - base).max(0.0)));
        previous = Some(last);
    }
    out
}

fn counter_history(points: &Points, gaps: &Gaps, unit: Unit, counter: Counter, explicit: bool) -> (Vec<(f64, f64)>, Vec<f64>) {
    let parts = counter_parts(Catalogue::embedded(), unit, counter);
    let registers: BTreeMap<_, _> = parts.iter().map(|(id, _)| {
        let k = key(unit, *id);
        (*id, (points.get(&k).map(Vec::as_slice).unwrap_or_default(), gaps.get(&k).map(Vec::as_slice).unwrap_or_default()))
    }).collect();
    let mut times: Vec<_> = registers.values().flat_map(|(samples, _)| samples.iter().map(|p| p.0)).collect();
    times.sort_by(f64::total_cmp);
    times.dedup();
    let mut breaks: Vec<_> = registers.values().flat_map(|(_, gaps)| gaps.iter().copied()).collect();
    let mut values = Vec::new();
    for time in times {
        let value = counter_value(&parts, |id| {
            let (samples, gaps) = registers.get(&id)?;
            observed_at(samples, gaps, explicit, time)
        });
        if let Some(value) = value { values.push((time, value)); } else { breaks.push(time); }
    }
    breaks.sort_by(f64::total_cmp);
    breaks.dedup();
    (values, breaks)
}

/// The segments of a state: each reading holds until the next reading, or until a recorded gap
/// (`gaps`) comes first. The last reading holds until `end` only where `end` lies within three
/// typical steps of it; otherwise it holds for one typical step, so no state is drawn through
/// time without readings. A single reading, without a step, holds until `end`, so it stays in
/// the drawing and the table.
fn state_periods<'a>(points: &'a [(f64, f64)], gaps: &'a [f64], end: f64) -> impl Iterator<Item = (f64, f64, i64)> + 'a {
    let step = {
        let mut steps: Vec<f64> = points.windows(2).map(|w| w[1].0 - w[0].0).filter(|d| *d > 0.0).collect();
        steps.sort_by(|a, b| a.total_cmp(b));
        steps.get(steps.len() / 2).copied()
    };
    points.iter().enumerate().filter_map(move |(i, (t, v))| {
        let next = match points.get(i + 1) {
            Some(p) => p.0,
            None => match step {
                Some(step) if end - t > 3.0 * step => t + step,
                Some(_) | None => end,
            },
        };
        let gap = gaps.iter().copied().filter(|g| g > t && *g < next).fold(f64::INFINITY, f64::min);
        let to = next.min(gap);
        (to > *t).then_some((*t, to, *v as i64))
    })
}

fn segments(points: &[(f64, f64)], gaps: &[f64], end: f64, label: impl Fn(i64) -> String) -> Vec<Segment> {
    let mut out: Vec<Segment> = Vec::new();
    for (from, to, value) in state_periods(points, gaps, end) {
        let label = label(value);
        match out.last_mut() {
            Some(last) if last.label == label && (from - last.to).abs() < 1e-6 => last.to = to,
            _ => out.push(Segment { from, to, label }),
        }
    }
    out
}

fn state_label(dp: &catalogue::Datapoint, v: i64) -> String {
    if dp.id == graphs::ALARM {
        if v == 0 { t("alarm.none") } else { tf("alarm.number", &[("number", v.to_string())]) }
    } else if dp.labels.is_none() && (v == 0 || v == 1) {
        crate::format::boolean_text(dp, v == 1)
    } else {
        option_label(dp, v)
    }
}

fn state_row(points: &Points, gaps: &Gaps, unit: Unit, id: u32, end: f64, prefix: Option<String>) -> Option<TimelineRow> {
    let dp = dp_of(unit, id)?;
    let values = points.get(&key(unit, id))?;
    if values.iter().all(|(_, value)| crate::status::inactive_indicator(unit, id, *value)) { return None; }
    let gaps: &[f64] = gaps.get(&key(unit, id)).map(Vec::as_slice).unwrap_or_default();
    let name = datapoint_label(unit, dp);
    let k = key(unit, id);
    let label = crate::labels::label(&k, prefix.map(|p| format!("{p} · {name}")).unwrap_or(name));
    Some(TimelineRow { label, label_key: Some(k),
        segments: segments(values, gaps, end, |value| state_label(dp, value)) })
}

fn reading_of(latest: &Latest, unit: Unit, id: u32) -> Option<f64> {
    latest.get(&key(unit, id)).and_then(|r| r.as_ref().ok()).and_then(Reading::number)
}

fn derived_name(source: DerivedSeries) -> String {
    let key = match source {
        DerivedSeries::EffectiveHeatingTarget(_) => "dp:Raumtemperatur SOLL Heizen",
        DerivedSeries::Cop(_) => "short.cop",
        DerivedSeries::Meter(_, Counter::CompressorHours) => "dp:Betriebsstunden Verdichter",
        DerivedSeries::Meter(_, Counter::CompressorCycles) => "dp:Schaltzyklen Verdichter",
    };
    crate::labels::label(&source.key(), t(key))
}

fn derived_unit(source: DerivedSeries) -> &'static str {
    match source {
        DerivedSeries::EffectiveHeatingTarget(_) => "°C", DerivedSeries::Cop(_) => "×",
        DerivedSeries::Meter(_, Counter::CompressorHours) => "h", DerivedSeries::Meter(_, Counter::CompressorCycles) => "",
    }
}

fn derived_number(source: DerivedSeries, latest: &Latest) -> Option<f64> {
    let unit = source.unit();
    let read = |id| reading_of(latest, unit, id);
    if let Some(metric) = PumpFigure::from_source(source) {
        return metric.value(&metric.parts(unit), read);
    }
    let target = read(graphs::CIRCUIT_SETPOINTS[0])?;
    match read(shift::HEATING) {
        Some(offset) => Some(target + offset),
        None if value_text(latest, unit, shift::HEATING).is_none() => Some(target),
        None => None,
    }
}

fn derived_reading(source: DerivedSeries, latest: &Latest) -> Option<(String, &'static str, Option<String>)> {
    if let DerivedSeries::EffectiveHeatingTarget(unit) = source { return effective_heating_target(latest, unit); }
    let metric = PumpFigure::from_source(source)?;
    let parts = metric.parts(source.unit());
    let number = metric.value(&parts, |id| reading_of(latest, source.unit(), id))?;
    let status: Vec<_> = parts.iter().filter_map(|(id, _)| value_text(latest, source.unit(), *id)).collect();
    let state = worst(&status.iter().map(|s| s.1).collect::<Vec<_>>());
    let note = status.into_iter().find_map(|(_, s, note)| (s == state).then_some(note).flatten());
    Some((metric.format(number), state, note))
}

fn source_parts(key: &str) -> impl Iterator<Item = Series> {
    Series::parse(key).into_iter().chain(DerivedSeries::parse(key).into_iter().flat_map(DerivedSeries::parts))
}

fn effective_heating_target(latest: &Latest, unit: Unit) -> Option<(String, &'static str, Option<String>)> {
    let id = graphs::CIRCUIT_SETPOINTS[0];
    let target = value_text(latest, unit, id)?;
    let Some(base) = reading_of(latest, unit, id) else { return Some(target) };
    let Some(correction) = value_text(latest, unit, shift::HEATING) else { return Some(target) };
    let Some(offset) = reading_of(latest, unit, shift::HEATING) else { return Some(correction) };
    let dp = dp_of(unit, id)?;
    Some((crate::format::value_text(dp, &serde_json::json!(base + offset)),
        worst(&[target.1, correction.1]), target.2.or(correction.2)))
}

/// The text of a current value for a card, and its state; `None` where the device refuses the
/// datapoint, which then has no row (the page «Fehler» lists it).
fn value_text(latest: &Latest, unit: Unit, id: u32) -> Option<(String, &'static str, Option<String>)> {
    let raw = latest.get(&key(unit, id)).and_then(|r| r.as_ref().ok());
    if crate::status::uninstalled_datapoint(unit, id, raw) || crate::status::inactive_datapoint(unit, id) { return None; }
    let dp = dp_of(unit, id)?;
    match latest.get(&key(unit, id)) {
        None => Some((t("value.loading"), "loading", None)),
        Some(Err(failure)) if failure.code() == "device_not_available" => None,
        Some(Err(failure)) => Some((String::new(), "error", Some(crate::format::failure_text(failure)))),
        Some(Ok(reading)) => {
            let (text, note, state) = crate::format::tile_text(dp, reading);
            // the shift reads with its sign, as on the page «Raumtemperatur»
            if matches!(reading, Reading::Missing { .. } | Reading::Invalid { .. }) {
                let previous = crate::state::last_valid(unit, id);
                let previous_text = previous.as_ref().map(|(value, _)| crate::format::tile_text(dp, &value.reading).0).unwrap_or_default();
                let problem = note.map(|reason| match previous {
                    Some((_, at)) => format!("{reason} {}", tf("value.last_read", &[("time", crate::format::date_time(at))])),
                    None => reason,
                });
                return Some((previous_text, state, problem));
            }
            let text = reading.number().filter(|_| id == shift::HEATING).map_or(text, |v| crate::format::signed_text(dp, v));
            let offline = crate::state::offline_target().is_some();
            let observed = crate::state::cached_at(unit, id).or_else(|| offline.then(|| crate::state::last_known(unit, id)).flatten().map(|(_, at)| at));
            if let Some(at) = observed {
                let last_read = tf("value.last_read", &[("time", crate::format::date_time(at))]);
                if !offline && let Some((error, _)) = crate::state::read_failure(unit, id) {
                    return Some((text, "error", Some(format!("{last_read} · {}", crate::format::failure_text(&error)))));
                }
                return Some((text, "stale", Some(last_read)));
            }
            Some((text, state, note))
        }
    }
}

/// The worst state of a card's values.
fn worst(states: &[&'static str]) -> &'static str {
    ["error", "warning", "stale", "unavailable", "loading"].into_iter().find(|s| states.contains(s)).unwrap_or("ok")
}

/// What a card with one figure shows now: its value, its state and its context line.
type FigureBody = Arc<dyn Fn() -> (String, &'static str, Option<String>) + Send + Sync>;
type DailyRanges = Option<RwSignal<Bounds>>;

#[derive(Clone, PartialEq)]
enum ReadingSource {
    Datapoint(Series),
    Derived(DerivedSeries),
    Report(String),
}

impl ReadingSource {
    fn label_key(&self) -> Option<String> {
        match self {
            Self::Datapoint(series) => Some(series.key()),
            Self::Derived(series) => Some(series.key()),
            Self::Report(key) => Some(key.clone()),
        }
    }

    fn key(&self) -> String {
        match self {
            Self::Datapoint(series) => series.key(),
            Self::Derived(series) => series.key(),
            Self::Report(key) => key.clone(),
        }
    }

    fn bounds(&self, ranges: DailyRanges) -> Option<(String, String)> {
        let range_key = match self {
            Self::Derived(source) => {
                let key = source.key();
                let (unit, metric) = key.rsplit_once('/')?;
                format!("chart:{metric}:{unit}")
            }
            _ => self.key(),
        };
        let (low, high) = ranges?.with(|bounds| bounds.get(&range_key).copied())?;
        match self {
            Self::Datapoint(series) if measurement_extrema(*series) => {
                let unit = dp_of(series.unit, series.id)?.unit.as_deref();
                Some((with_unit(low, unit), with_unit(high, unit)))
            }
            Self::Derived(source) => PumpFigure::from_source(*source).map(|metric| (metric.format(low), metric.format(high))),
            Self::Datapoint(_) | Self::Report(_) => None,
        }
    }
}

struct ReadingFigure {
    label: String,
    read: FigureBody,
    source: Option<ReadingSource>,
}

type ReadingRow = (ReadingSource, String, String, Option<String>, &'static str);
type RowsBody = Arc<dyn Fn() -> (Vec<ReadingRow>, &'static str) + Send + Sync>;

fn extrema_view(source: Option<ReadingSource>, ranges: DailyRanges, compact: bool) -> impl IntoView {
    move || {
        let source = source.as_ref()?;
        let (low, high) = source.bounds(ranges)?;
        let extremes = view! {
            <div class="temperature-range" data-extrema-for=source.key()>
                <dl aria-label=t("ui.editor.daily_extrema")>
                    <div><dt aria-label=compact.then(|| t("overview.maximum"))><span aria-hidden="true">"↑"</span>
                        {(!compact).then(|| t("overview.maximum"))}</dt><dd>{high}</dd></div>
                    <div><dt aria-label=compact.then(|| t("overview.minimum"))><span aria-hidden="true">"↓"</span>
                        {(!compact).then(|| t("overview.minimum"))}</dt><dd>{low}</dd></div>
                </dl>
            </div>
        };
        Some(if compact {
            view! { <dd class="metric-extrema">{extremes}</dd> }.into_any()
        } else {
            extremes.into_any()
        })
    }
}


/// Keep a number and its unit together.
fn metric_value(value: &str) -> AnyView {
    if value == t("value.loading") {
        return view! { <span role="img" aria-label=value.to_owned()>"…"</span> }.into_any();
    }
    if !value.trim_start_matches(['+', '-', '−']).starts_with(|c: char| c.is_ascii_digit()) {
        return value.to_owned().into_any();
    }
    let unit_at = value.find(|c: char| c.is_alphabetic() || matches!(c, '°' | '%' | '×'));
    let reading = match unit_at {
        Some(at) if at > 0 => view! {
            <span class="metric-number">{value[..at].trim_end().to_owned()}</span>
            <span class="metric-unit">" "{value[at..].to_owned()}</span>
        }.into_any(),
        _ => view! { <span class="metric-number">{value.to_owned()}</span> }.into_any(),
    };
    view! { <span class="metric-quantity">{reading}</span> }.into_any()
}

fn reading_label(key: Option<String>, name: String) -> AnyView {
    match key {
        Some(key) => view! { <EditableLabel value=Signal::derive(move || name.clone()) label_key=key /> }.into_any(),
        None => abbreviated(&name).into_any(),
    }
}

fn reading_note(state: &'static str, note: Option<String>) -> Option<AnyView> {
    note.map(|message| match state {
        "warning" | "error" | "unavailable" | "stale" => {
            let level = if state == "error" { "error" } else { "warning" };
            view! { <ReadingDiagnostic state=level message=message /> }.into_any()
        }
        _ => view! { <small>{abbreviated(&message)}</small> }.into_any(),
    })
}

type ValueTableRow = (Option<String>, String, String, Option<String>, &'static str);
type SumReading = Memo<Option<String>>;

fn value_table(rows: impl Fn() -> Vec<ValueTableRow> + Send + Sync + 'static, sum: Option<SumReading>) -> AnyView {
    let rows = StoredValue::new(rows);
    ui_kit::charts::value_card_table(move || {
        let values = Memo::new(move |_| rows.with_value(|read| read()));
        view! {
        <table class="reading-table">
            <thead><tr><th scope="col">{t("table.label")}</th><th scope="col">{t("table.value")}</th></tr></thead>
            <tbody><For each=move || values.get() key=|(key, name, ..)| key.as_ref().unwrap_or(name).clone()
                children=move |(key, name, ..)| {
                    let id = key.clone().unwrap_or_else(|| name.clone());
                    let value = move || values.with(|rows| rows.iter().find(|(key, name, ..)| key.as_ref().unwrap_or(name) == &id)
                        .map(|(_, _, value, note, state)| (metric_value(value), reading_note(state, note.clone()))));
                    view! { <tr><th scope="row">{reading_label(key, name)}</th><td>{value}</td></tr> }
                } /></tbody>
            {move || sum.and_then(|amount| amount.get()).map(|amount| view! {
                <tfoot><tr><th scope="row">{t("energy.total")}</th><td>{metric_value(&amount)}</td></tr></tfoot>
            })}
        </table>
        }.into_any()
    })
}

fn reading_card(kind: &'static str, figure: Option<ReadingFigure>, rows: Option<RowsBody>, ranges: DailyRanges, sum: Option<(SumReading, bool)>, show_feature_label: bool) -> AnyView {
    let main = figure.map(|ReadingFigure { label, read, source }| (label, Memo::new(move |_| read()), source));
    let rows = rows.map(|read| Memo::new(move |_| read()));
    let main_value = main.as_ref().map(|(_, value, _)| *value);
    let feature = main.as_ref().map(|(name, value, source)| {
        let value = *value;
        let key = source.as_ref().and_then(ReadingSource::label_key);
        let name = name.clone();
        let source = source.clone();
        view! {
            <Show when=move || value.with(|(_, state, _)| *state != "absent")>
            <div class="reading-feature" data-series=key.clone()>
                <div class="reading-primary">
                    <p class="value" aria-label=name.clone()>{move || metric_value(&value.get().0)}</p>
                    {show_feature_label.then(|| view!{ <span class="feature-caption">{reading_label(key.clone(), name.clone())}</span> })}
                </div>
                {extrema_view(source.clone(), ranges, false)}
                {move || value.with(|(_, state, note)| reading_note(state, note.clone()))}
            </div>
            </Show>
        }
    });
    let row_view = rows.map(|rows| view! {
        <dl class="reading-rows" hidden=move || rows.with(|(values, _)| values.is_empty())>
            <For each=move || rows.with(|(entries, _)| entries.iter().map(|row| row.0.clone()).collect::<Vec<_>>())
                key=ReadingSource::key children=move |source| {
                let key = source.key();
                let row_key = key.clone();
                let row = Memo::new(move |_| rows.with(|(all, _)| all.iter().find(|r| r.0.key() == row_key)
                    .map(|r| (r.1.clone(), r.2.clone(), r.3.clone(), r.4)).unwrap_or_default()));
                let label = Signal::derive(move || row.with(|r| r.0.clone()));
                view! {
                    <div class="metric-pair" data-series=key>
                        <dt>{match source.label_key() {
                            Some(key) => view! { <EditableLabel value=label label_key=key /> }.into_any(),
                            None => (move || label.with(|s| abbreviated(s))).into_any(),
                        }}</dt>
                        <dd class="metric-value">{move || row.with(|r| metric_value(&r.1))}
                            {move || row.with(|r| reading_note(r.3, r.2.clone()))}</dd>
                        {extrema_view(Some(source), ranges, true)}
                    </div>
                }
            } />
        </dl>
    });
    let table = value_table(move || {
        let mut table = Vec::new();
        if let Some((label, body, source)) = &main
            && body.with(|(_, state, _)| *state != "absent") {
            let (value, state, note) = body.get();
            table.push((source.as_ref().and_then(ReadingSource::label_key), label.clone(), value, note, state));
            if let Some((low, high)) = source.as_ref().and_then(|source| source.bounds(ranges)) {
                table.push((None, t("overview.minimum"), low, None, "ok"));
                table.push((None, t("overview.maximum"), high, None, "ok"));
            }
        }
        if let Some(rows) = rows {
            table.extend(rows.get().0.into_iter().map(|(source, label, value, note, state)| (source.label_key(), label, value, note, state)));
        }
        table
    }, sum.map(|(amount, _)| amount));
    view! {
        <div class=format!("card reading-card {kind}")
            data-state=move || {
                let row_state = rows.map_or("ok", |rows| rows.with(|(_, state)| *state));
                main_value.map_or(row_state, |value| value.with(|(_, state, _)| if *state == "absent" { row_state } else { *state }))
            }>
            {feature}
            {move || sum.filter(|(_, large)| *large).and_then(|(amount, _)| amount.get()).map(|amount| view! {
                <div class="reading-feature" data-card-sum="large">
                    <div class="reading-primary">
                        <p class="value" aria-label=t("energy.total")>{metric_value(&amount)}</p>
                        {show_feature_label.then(|| view! { <span class="feature-caption">{t("energy.total")}</span> })}
                    </div>
                </div>
            })}
            {row_view}
            {move || sum.filter(|(_, large)| !*large).and_then(|(amount, _)| amount.get()).map(|amount| view! {
                <dl class="reading-sum" data-card-sum="footer"><dt>{t("energy.total")}</dt><dd>{metric_value(&amount)}</dd></dl>
            })}
            {table}
        </div>
    }.into_any()
}

fn measured_figure(label: String, series: Series, read: FigureBody, ranges: DailyRanges, show_feature_label: bool) -> AnyView {
    reading_card("figure", Some(ReadingFigure { label, read, source: Some(ReadingSource::Datapoint(series)) }), None, ranges, None, show_feature_label)
}

fn report_name(source: ReportSeries<'_>) -> String {
    crate::labels::label(&source.key(), match source.consumer {
        "total" => t("energy.system_consumption"),
        "fees" => t("energy.fees_unallocated"),
        "tariff_high" => t("energy.tariff_high"),
        "tariff_low" => t("energy.tariff_low"),
        "tariff_flat" => t("energy.tariff_flat"),
        code => consumer_label(code),
    })
}

fn report_unit(money: bool) -> &'static str { if money { "CHF" } else { "kWh" } }

fn report_amount(value: f64, money: bool) -> String {
    if money { with_unit(value, Some("CHF")) } else { format!("{} kWh", number(value, 1)) }
}

fn selected_values(keys: &[String], latest: RwSignal<Latest>, report: Memo<ReportReadings>, ranges: DailyRanges,
    feature: bool, sum_enabled: bool, sum_feature: bool, show_feature_label: bool) -> ViewFn {
    let sum_keys = sum_enabled.then(|| keys.to_vec());
    let mut sources = keys.iter().filter_map(|key| {
        if let Some(series) = Series::parse(key) { Some(ReadingSource::Datapoint(series)) }
        else if let Some(derived) = DerivedSeries::parse(key) { Some(ReadingSource::Derived(derived)) }
        else { ReportSeries::parse(key).map(|_| ReadingSource::Report(key.clone())) }
    }).collect::<Vec<_>>();
    let mixed = sources.windows(2).any(|s| match (&s[0], &s[1]) {
        (ReadingSource::Datapoint(a), ReadingSource::Datapoint(b)) => a.unit != b.unit,
        (ReadingSource::Report(_), ReadingSource::Report(_)) => false,
        _ => true,
    });
    let label = move |source: &ReadingSource| match source {
        ReadingSource::Datapoint(s) if mixed => crate::labels::label(&s.key(), format!("{} · {}", unit_name(s.unit), label_of(s.unit, s.id))),
        ReadingSource::Datapoint(s) => label_of(s.unit, s.id),
        ReadingSource::Derived(s) => derived_name(*s),
        ReadingSource::Report(key) => ReportSeries::parse(key).map(report_name).unwrap_or_default(),
    };
    let read = move |source: &ReadingSource, values: &Latest, report: &ReportReadings| match source {
        ReadingSource::Report(key) => ReportSeries::parse(key).and_then(|s| report.totals.get(key)
            .map(|v| (report_amount(*v, s.money), if report.partial.contains(key) { "warning" } else { "ok" }, None))),
        ReadingSource::Datapoint(s) => value_text(values, s.unit, s.id),
        ReadingSource::Derived(s) => derived_reading(*s, values),
    };
    let first = (feature && !sum_feature && !sources.is_empty()).then(|| sources.remove(0));
    let body: RowsBody = Arc::new(move || latest.with(|values| report.with(|r| {
        let mut rows = Vec::new();
        let mut states = Vec::new();
        for source in &sources {
            if let Some((value, state, note)) = read(source, values, r) {
                rows.push((source.clone(), label(source), value, note, state));
                states.push(state);
            }
        }
        (rows, worst(&states))
    })));
    ViewFn::from(move || {
        let figure = first.as_ref().map(|source| {
            let reading = source.clone();
            let value: FigureBody = Arc::new(move || latest.with(|values| report.with(|r|
                read(&reading, values, r).unwrap_or_else(|| (String::new(), "absent", None)))));
            ReadingFigure { label: label(source), read: value, source: Some(source.clone()) }
        });
        let sum = sum_keys.clone().map(|keys| {
            let amount = Memo::new(move |_| latest.with(|values| report.with(|report| {
                let selection = numeric_selection(&keys, report, values)?;
                selection.sum.map(|value| with_unit(value, Some(&selection.unit)))
            })));
            (amount, sum_feature)
        });
        reading_card(if figure.is_some() || sum_feature { "figure" } else { "readings" }, figure, Some(body.clone()), ranges, sum, show_feature_label)
    })
}

/// The energy and costs of the selected overview period.
#[derive(Clone, Debug, PartialEq)]
struct PeriodCost {
    /// The time the estimate runs until.
    at: f64,
    tariffs: bool,
    readings: ReportReadings,
    incomplete: bool,
    unrated: bool,
    assumed_from: Option<String>,
}

impl PeriodCost {
    fn needs_tariff(&self) -> bool {
        !self.tariffs || self.assumed_from.is_some()
    }
}

fn period_cost(report: &Report, start: i64, end: i64, now: f64) -> PeriodCost {
    let selected = || report.rows.iter().filter(|r| r.end > start && r.start < end);
    let unrated = selected().any(|r| r.consumers.iter().any(|(key,v)| v.hours.is_some_and(|h| h > 0.0)
        && report.heater_hours_without_power.contains_key(key)));
    let incomplete = unrated || report.tariffs && selected().any(|r| r.partial || r.untariffed_kwh > 0.0
        || r.projected_seconds > 0 && r.projected_untariffed_kwh > 0.0);
    let assumed_from = selected().any(|r| r.assumed).then(|| report.assumed_from.clone()).flatten();
    PeriodCost { at: now, tariffs: report.tariffs, readings: ReportReadings::from_report(report, start, end), incomplete, unrated, assumed_from }
}

/// The energy or the cost per day of a report as the stacks of the page «Energiekosten»: each
/// consumer's recorded amount, the fixed fees no consumer carries, and the projection of each on top.
fn per_day(report: &Report, money: bool) -> (Vec<String>, Vec<Stack>) {
    let (cost, energy) = crate::energy::report_stacks(report);
    let mut stacks = if money { cost } else { energy };
    if report.step != catalogue::energy::Step::Hour {
        return (report.rows.iter().map(|r| day_label(&r.label)).collect(), stacks);
    }
    let mut days = Vec::new();
    let mut index = Vec::new();
    for row in &report.rows {
        let day = zurich::local_day(row.start);
        if days.last() != Some(&day) { days.push(day); }
        index.push(days.len() - 1);
    }
    for stack in &mut stacks {
        let mut values = vec![None; days.len()];
        for (&i, amount) in index.iter().zip(&stack.values) {
            if let Some(amount) = amount { *values[i].get_or_insert(0.0) += amount; }
        }
        stack.values = values;
    }
    (days.iter().map(|&day| day_label(&zurich::format_date(day))).collect(), stacks)
}

fn energy_history(report: Option<&Report>, money: bool, title: String, order: &[String]) -> ViewFn {
    let (labels, mut stacks) = report.map(|r| per_day(r, money)).unwrap_or_default();
    stacks.sort_by_key(|stack| (stack.projected, stack.label_key.as_ref().and_then(|key| order.iter().position(|selected| selected == key))));
    let (unit, decimals) = if money { ("energy.unit_chf", 2) } else { ("energy.unit_kwh", 1) };
    let empty = report.map_or_else(|| t("energy.no_data"), crate::energy::report_chart_empty);
    ViewFn::from(move || view! { <StackedBarChart title=title.clone() unit=t(unit) labels=labels.clone() stacks=stacks.clone() decimals=decimals empty=empty.clone() total=t("energy.total") /> }.into_any())
}

#[derive(Default)]
struct NumericSelection {
    unit: String,
    slices: Vec<PieSlice>,
    first: Option<(String, f64)>,
    sum: Option<f64>,
}

/// Read the selected numeric sources in order and add their available values.
fn numeric_selection(keys: &[String], report: &ReportReadings, latest: &Latest) -> Option<NumericSelection> {
    let first = keys.first()?;
    let (_, unit) = source_axis(first)?;
    let mut values = NumericSelection { unit, ..Default::default() };
    for (index, key) in keys.iter().enumerate() {
        let (label, part_unit) = source_axis(key)?;
        if part_unit != values.unit { return None; }
        let (id, amount) = if let Some(source) = ReportSeries::parse(key) {
            let Some(&value) = report.totals.get(key) else { continue; };
            (source.consumer.to_owned(), value)
        } else if let Some(derived) = DerivedSeries::parse(key) {
            let Some(value) = derived_number(derived, latest) else { continue; };
            (key.clone(), value)
        } else {
            let series = Series::parse(key)?;
            if !is_quantity(series) { return None; }
            let Some(value) = reading_of(latest, series.unit, series.id) else { continue; };
            (key.clone(), value)
        };
        if !amount.is_finite() { continue; }
        if index == 0 { values.first = Some((label.clone(), amount)); }
        *values.sum.get_or_insert(0.0) += amount;
        values.slices.push(PieSlice { id, label, label_key: Some(key.clone()), slot: 1 + index % 11, amount });
    }
    Some(values)
}

/// The short name of a series at the end of its line.
fn short_of(unit: Unit, id: u32) -> String {
    let translation = match (unit.kind(), id) {
        (UnitKind::Controller, graphs::OUTDOOR) => "short.outdoor",
        (UnitKind::HeatPump, graphs::CONDENSER_IN) => "short.condenser_in",
        (UnitKind::HeatPump, graphs::CONDENSER_OUT) => "short.condenser_out",
        (UnitKind::HeatPump, graphs::HEAT_PUMP_HOT_WATER) => "short.heat_pump_hot_water",
        (UnitKind::HeatPump, graphs::HOT_WATER_SETPOINT) => "short.hot_water_setpoint",
        (UnitKind::HeatPump, graphs::POWER_ELECTRICAL) => "short.electrical",
        (UnitKind::HeatPump, graphs::POWER_HEATING) => "short.heating_power",
        (UnitKind::Circuit, graphs::FLOW) => "short.flow",
        (UnitKind::Circuit, graphs::RETURN) => "short.return",
        (UnitKind::Circuit, 5201) => "short.room_heating",
        (UnitKind::Circuit, 5202) => "short.room_cooling",
        (UnitKind::Circuit, 5222) => "short.design",
        (UnitKind::Circuit, 5223) => "short.minimum_normal",
        (UnitKind::Circuit, 5224) => "short.maximum",
        (UnitKind::Circuit, 5225) => "short.minimum_reduced",
        (UnitKind::HotWater, graphs::TANK_TEMPERATURE) => "short.tank_b40",
        (UnitKind::HeatingBuffer, graphs::TANK_TEMPERATURE) => "short.buffer_b30",
        (UnitKind::CoolingBuffer, graphs::TANK_TEMPERATURE) => "short.buffer_b36",
        _ => return label_of(unit, id),
    };
    crate::labels::label(&key(unit, id), t(translation))
}

/// The times without a value of each series in the recording, by series key.
type Gaps = BTreeMap<String, Vec<f64>>;

/// Everything the charts are drawn from.
#[derive(Clone, PartialEq)]
struct Data {
    discovery: Discovery,
    points: Points,
    bounds: Bounds,
    /// The readings the recording holds without a value; they break every «unchanged».
    gaps: Gaps,
    explicit_gaps: bool,
    from: f64,
    to: f64,
    report: Option<Report>,
    report_keys: [Vec<String>; 2],
}

impl Data {
    fn empty(discovery: Discovery, report: Option<Report>) -> Self {
        Self { discovery, points: Points::new(), bounds: Bounds::new(), gaps: Gaps::new(), explicit_gaps: false, from: 0.0, to: 1.0, report,
            report_keys: [false, true].map(|money| ReportReadings::default().keys(money)) }
    }

    fn line(&self, unit: Unit, id: u32, prefix: &str, slot: usize) -> Line {
        let k = key(unit, id);
        Line {
            key: k.clone(),
            label: crate::labels::label(&k, format!("{prefix}{}", label_of(unit, id))),
            short: crate::labels::label(&k, format!("{prefix}{}", short_of(unit, id))),
            slot,
            points: self.points.get(&k).cloned().unwrap_or_default(),
            confirmed_empty: self.points.get(&k).is_some_and(Vec::is_empty) || crate::status::inactive_datapoint(unit, id),
            bounds: self.bounds.get(&k).copied(),
            default_off: false,
            gaps: self.gaps.get(&k).cloned().unwrap_or_default(),
            explicit_gaps: self.explicit_gaps,
        }
    }

    fn has_values(&self, key: &str) -> bool {
        if DerivedSeries::parse(key).is_some() || ReportSeries::parse(key).is_some() {
            return self.points.get(key).is_some_and(|points| !points.is_empty());
        }
        Series::parse(key).is_none_or(|series| {
            self.points.get(key).is_some_and(|points| points.iter().any(|(_, value)| {
                !crate::status::inactive_indicator(series.unit, series.id, *value)
            }))
        })
    }

    fn with_derived(mut self, latest: &Latest) -> Self {
        for source in self.discovery.enabled().into_iter().flat_map(DerivedSeries::of_unit) {
            let key = source.key();
            let line = |unit, id| self.line(unit, id, "", 1);
            let (points, gaps) = match source {
                DerivedSeries::EffectiveHeatingTarget(unit) => {
                    // An uninstalled optional correction may be omitted. A missing historic sample
                    // on a working register must keep its gap, including while a read is pending.
                    let unsupported = value_text(latest, unit, shift::HEATING).is_none();
                    effective_history(&line(unit, graphs::CIRCUIT_SETPOINTS[0]), &line(unit, shift::HEATING), unsupported)
                }
                DerivedSeries::Cop(unit) => {
                    let ratio = cop_line(key.clone(), &line(unit, graphs::POWER_HEATING), &line(unit, graphs::POWER_ELECTRICAL));
                    (ratio.points, ratio.gaps)
                }
                DerivedSeries::Meter(unit, counter) => counter_history(&self.points, &self.gaps, unit, counter, self.explicit_gaps),
            };
            self.points.insert(key.clone(), points);
            if !gaps.is_empty() { self.gaps.insert(key, gaps); }
        }
        self
    }

    fn unchanged(&self, unit: Unit, id: u32) -> Option<f64> {
        let k = key(unit, id);
        let points = self.points.get(&k)?;
        let gaps: &[f64] = self.gaps.get(&k).map(Vec::as_slice).unwrap_or_default();
        unchanged_with_source(points, self.bounds.get(&k).copied(), gaps, self.from, self.to, self.explicit_gaps).then(|| points.last().map(|p| p.1)).flatten()
    }
}

/// The history API marks gaps. Beyond a sequence of observed values (or with an older
/// response without gap markers), values from separate registers must be contemporaneous.
fn observed_at(points: &[(f64, f64)], gaps: &[f64], explicit: bool, time: f64) -> Option<f64> {
    let end = points.partition_point(|p| p.0 <= time);
    let &(seen, value) = points.get(end.checked_sub(1)?)?;
    let next_gap = gaps.partition_point(|g| *g < seen);
    if gaps.get(next_gap).is_some_and(|g| *g <= time) { return None; }
    (time - seen <= 120. || explicit && end < points.len()).then_some(value)
}

/// Combine a setting and its correction at changes to either.
fn effective_history(target: &Line, offset: &Line, unsupported: bool) -> (Vec<(f64, f64)>, Vec<f64>) {
    if unsupported && offset.points.is_empty() && offset.gaps.is_empty() {
        return (target.points.clone(), target.gaps.clone());
    }
    let at = |line: &Line, time| observed_at(&line.points, &line.gaps, line.explicit_gaps, time);
    let mut times: Vec<_> = target.points.iter().chain(&offset.points).map(|p| p.0).collect();
    times.sort_unstable_by(f64::total_cmp);
    times.dedup();
    let mut gaps: Vec<_> = target.gaps.iter().chain(&offset.gaps).copied().collect();
    let mut points = Vec::new();
    for time in times {
        match at(target, time).zip(at(offset, time)) {
            Some((base, correction)) => points.push((time, base + correction)),
            None => gaps.push(time),
        }
    }
    gaps.sort_unstable_by(f64::total_cmp);
    gaps.dedup();
    (points, gaps)
}

/// The ratio is undefined when either power reading is missing or the heat pump draws no electricity.
fn cop_line(key: String, heating: &Line, electrical: &Line) -> Line {
    let name = crate::labels::label(&key, t("short.cop"));
    let mut line = Line::new(key, name.clone(), name, 3, Vec::new());
    line.explicit_gaps = heating.explicit_gaps && electrical.explicit_gaps;
    line.gaps.extend_from_slice(&heating.gaps);
    line.gaps.extend_from_slice(&electrical.gaps);
    line.gaps.extend(electrical.points.iter().filter(|(_, kw)| *kw <= 0.0).map(|p| p.0));
    line.gaps.sort_unstable_by(f64::total_cmp);
    let mut unpaired = Vec::new();
    for &(time, heat) in &heating.points {
        let right = electrical.points.partition_point(|p| p.0 < time);
        let before = right.checked_sub(1).and_then(|i| electrical.points.get(i));
        let nearest = before.into_iter().chain(electrical.points.get(right)).min_by(|a, b| (a.0 - time).abs().total_cmp(&(b.0 - time).abs()));
        if let Some(&(at, electrical_kw)) = nearest.filter(|(at, kw)| *kw > 0.0 && (time - at).abs() <= 120.0) {
            let next_gap = line.gaps.partition_point(|gap| *gap < time.min(at));
            if line.gaps.get(next_gap).is_none_or(|gap| *gap > time.max(at)) {
                line.points.push((time, heat / electrical_kw));
                continue;
            }
        }
        unpaired.push(time);
    }
    line.gaps.extend(unpaired);
    line.confirmed_empty = line.points.is_empty() && (heating.confirmed_empty || electrical.confirmed_empty
        || (!heating.points.is_empty() && !electrical.points.is_empty()));
    line.gaps.sort_unstable_by(f64::total_cmp);
    line.gaps.dedup();
    line
}

/// Keep the first failed reading after each valid run, including while the browser has no database history.
fn append_live((points, gaps): &mut (Points, Gaps), key: String, time: f64, value: Option<f64>) {
    let readings = points.entry(key.clone()).or_default();
    if let Some(v) = value {
        readings.push((time, v));
    } else if let Some(&(last, _)) = readings.last() {
        let breaks = gaps.entry(key).or_default();
        if breaks.last().is_none_or(|at| *at < last) { breaks.push(time); }
    }
}

#[cfg(test)]
mod power_tests {
    use super::*;

    #[test]
    fn extrema_apply_to_measured_values_and_counters_only() {
        for key in ["controller/1115", "1/1/1001", "2/1/1001", "3/1/1001", "1007/1/1049", "1007/1/1038"] {
            assert!(measurement_extrema(Series::parse(key).unwrap()), "{key}");
        }
        for key in ["controller/1106", "1/1/5201", "1/1/5224", "1/1/5252", "1/1/5804", "1007/1/1131", "1007/1/1154"] {
            assert!(!measurement_extrema(Series::parse(key).unwrap()), "{key}");
        }
    }

    #[test]
    fn selected_calendar_dates_include_the_whole_zurich_day_and_exclude_the_next_midnight() {
        for (date, duration) in [("2026-03-29", 23 * 3600), ("2026-10-25", 25 * 3600)] {
            let day = zurich::parse_date(date).unwrap();
            let start = zurich::midnight(day);
            let end = start + duration;
            assert_eq!(history_interval(Span::Range, (day, day), None, end + 900), (start, end));
            assert_eq!(history_interval(Span::Day, (0, 0), Some(end - 1), end + 900), (start, end));
            assert_eq!(history_interval(Span::Week, (0, 0), Some(end - 1), end + 900), (zurich::midnight(day - 6), end));
        }
        assert_eq!(history_interval(Span::Day, (0, 0), None, 1_000_000), (1_000_001 - zurich::DAY, 1_000_001));
    }

    #[test]
    fn f24_daily_circuit_totals_use_comparable_consumption_for_shared_energy() {
        use catalogue::energy::{QUARTER, EnergyRow, EnergySettings, report_window};
        use catalogue::projection::Context;

        let base = zurich::midnight(1000);
        let row = |offset, consumer, candidates, amount| EnergyRow { bucket: base + offset, consumer, candidates, amount, covered: QUARTER };
        let amounts = [
            row(0, Consumer::Circuit1, None, 4.),
            row(3600, Consumer::Heating, Some(3), 3.),
            row(7200, Consumer::Circuit2, None, 2.),
            row(7200 + QUARTER, Consumer::HotWater, None, 1.),
        ];
        let offsets = (0..3 * 3600).step_by(QUARTER as usize);
        let rows: Vec<_> = offsets.map(|offset| {
            amounts.iter().find(|r| r.bucket == base + offset).cloned()
                .unwrap_or_else(|| row(offset, Consumer::PumpTotal, None, 0.))
        }).collect();
        let context = Context { circuits: vec![Unit::sub(1, 1), Unit::sub(1, 2)], ..Default::default() };
        let end = base + 3 * 3600;
        let report = report_window(&rows, &EnergySettings::default(), base, end, end, &context);
        let day = ReportReadings::from_report(&report, base, end);
        assert_eq!(day.totals["report/kwh/total"], 10.);
        assert_eq!(day.totals["report/kwh/circuit_1_1"], 7.);
        assert_eq!(day.totals["report/kwh/circuit_1_2"], 2.);
        assert_eq!(day.totals["report/kwh/hot_water"], 1.);
    }

    #[test]
    fn effective_target_history_uses_the_settings_at_each_change_and_keeps_missing_offsets() {
        let line = |points| Line::new(String::new(), String::new(), String::new(), 1, points);
        let target = line(vec![(0., 20.), (60., 20.5), (150., 21.)]);
        let mut offset = line(vec![(0., -1.), (30., -2.5), (120., 0.)]);
        offset.gaps.push(45.);
        let (values, gaps) = effective_history(&target, &offset, false);
        assert_eq!(values, [(0., 19.), (30., 17.5), (120., 20.5), (150., 21.)]);
        assert_eq!(gaps, [45., 60.]);
        let absent = line(vec![]);
        assert_eq!(effective_history(&target, &absent, true).0, target.points);
        assert!(effective_history(&target, &absent, false).0.is_empty());
    }

    #[test]
    fn f30_cop_preserves_gaps_in_either_power_reading_and_when_the_unit_is_off() {
        let mut heat = Line::new(String::new(), String::new(), String::new(), 1, vec![(0.0, 6.0), (30.0, 6.0), (60.0, 8.0), (90.0, 9.0), (600.0, 8.0)]);
        let mut input = Line::new(String::new(), String::new(), String::new(), 2, vec![(0.0, 2.0), (40.0, 2.0), (60.0, 0.0), (90.0, 3.0)]);
        heat.explicit_gaps = true;
        input.explicit_gaps = true;
        heat.gaps.push(35.0);
        input.gaps.push(75.0);
        let ratio = cop_line("cop".into(), &heat, &input);
        assert_eq!(ratio.points, [(0.0, 3.0), (90.0, 3.0)]);
        assert_eq!(ratio.gaps, [30.0, 35.0, 60.0, 75.0, 600.0]);
        assert!(ratio.explicit_gaps);
    }

    #[test]
    fn availability_distinguishes_an_empty_series_from_an_unknown_one_and_accepts_zero() {
        let points = Points::from([("1/1/1002".into(), vec![]), ("1/2/1002".into(), vec![(5.0, 0.0)])]);
        assert!(missing_series(&points).contains("1/1/1002"));
        assert!(!missing_series(&points).contains("1/2/1002"));
        assert!(!missing_series(&points).contains("1/3/1002"));
    }

    #[test]
    fn daily_extrema_use_only_the_window_and_preserve_recorded_minima_and_maxima() {
        let point = |t, v, min, max| HistoryPoint { t, v, min, max };
        let day = zurich::DAY as f64;
        let hours = key(Unit::sub(1007, 1), 1033);
        let answer = HistoryAnswer { resolution: "hour".into(), explicit_gaps: true, series: BTreeMap::from([
            (hours.clone(), vec![
                point(0.0, Some(1.0), None, None),
                point(1.0, Some(10.0), Some(8.0), Some(12.0)),
                point(200.0, None, None, None),
                point(day, Some(14.0), None, None),
                point(day + 1.0, Some(99.0), None, None),
            ]),
        ]) };
        let bounds = recorded_extrema(&answer, 1.0, day + 1.0);
        assert_eq!(bounds[&hours], (8.0, 14.0));
        assert_eq!(bounds["chart:hours:1007/1"], (8.0, 14.0));
    }

    #[test]
    fn daily_cop_uses_paired_running_measurements_only() {
        let points = |pairs: &[(f64, f64)]| pairs.iter().map(|&(t, v)| HistoryPoint { t, v: Some(v), min: None, max: None }).collect();
        let pump = Unit::sub(1007, 1);
        let mut answer = HistoryAnswer { resolution: "raw".into(), explicit_gaps: true, series: BTreeMap::from([
            (key(pump, graphs::POWER_HEATING), points(&[(0., 100.), (10., 6.), (20., 10.), (30., 9.), (40., 99.)])),
            (key(pump, graphs::POWER_ELECTRICAL), points(&[(0., 1.), (10., 2.), (20., 5.), (30., 0.), (41., 1.)])),
        ]) };
        assert_eq!(recorded_extrema(&answer, 1., 100.)["chart:cop:1007/1"], (2., 3.));
        answer.resolution = "hour".into();
        assert!(!recorded_extrema(&answer, 1., 100.).contains_key("chart:cop:1007/1"));
    }

    #[test]
    fn f30_live_gaps_survive_without_a_history_database() {
        let mut samples = (Points::new(), Gaps::new());
        for (time, value) in [(0.0, None), (3.0, Some(20.0)), (6.0, None), (9.0, None), (12.0, Some(21.0)), (15.0, None)] {
            append_live(&mut samples, "flow".into(), time, value);
        }
        assert_eq!(samples.0["flow"], [(3.0, 20.0), (12.0, 21.0)]);
        assert_eq!(samples.1["flow"], [6.0, 15.0]);
    }
}

/// Match measurements on the same recorder time. An observed state may also match a measurement
/// anywhere in the corresponding state interval, up to the next state or recorded gap.
fn comparison_points(data: &Data, x_key: &str, y_key: &str) -> Vec<(f64, f64, f64)> {
    let (Some(xs), Some(ys)) = (data.points.get(x_key), data.points.get(y_key)) else { return Vec::new() };
    let x_number = Series::parse(x_key).is_none_or(is_quantity);
    let y_number = Series::parse(y_key).is_none_or(is_quantity);
    if x_number && y_number {
        let x_report = ReportSeries::parse(x_key).is_some();
        let y_report = ReportSeries::parse(y_key).is_some();
        if x_report && y_report {
            return xs.iter().filter_map(|&(at,x)| {
                let i = ys.binary_search_by(|p| p.0.total_cmp(&at)).ok()?;
                Some((at,x,ys[i].1))
            }).collect();
        }
        if x_report || y_report {
            let (intervals, readings, sensor) = if x_report { (xs,ys,y_key) } else { (ys,xs,x_key) };
            let gaps = data.gaps.get(sensor).map(Vec::as_slice).unwrap_or_default();
            return intervals.iter().filter_map(|&(at, amount)| {
                let i = readings.partition_point(|p| p.0 < at);
                let (_, value) = readings.get(i.saturating_sub(1)..(i + 1).min(readings.len()))?.iter()
                    .filter(|(t, _)| (*t - at).abs() <= 120.0 && !gaps.iter().any(|g| *g >= t.min(at) && *g <= t.max(at)))
                    .min_by(|a,b| (a.0 - at).abs().total_cmp(&(b.0 - at).abs()))?;
                Some(if x_report { (at, amount, *value) } else { (at, *value, amount) })
            }).collect();
        }
        return pair(xs, ys);
    }
    let periods = |key: &str, values: &[(f64, f64)]| {
        let gaps = data.gaps.get(key).map(Vec::as_slice).unwrap_or_default();
        state_periods(values, gaps, data.to).collect::<Vec<_>>()
    };
    let at_state = |at, values: &[(f64, f64)], periods: &[(f64, f64, i64)]| {
        let index = values.partition_point(|point| point.0 < at);
        if let Some((_, value)) = values.get(index).filter(|point| point.0 == at) { return Some(*value); }
        let index = periods.partition_point(|(from, _, _)| *from <= at).checked_sub(1)?;
        let (_, to, code) = periods[index];
        (at < to).then_some(code as f64)
    };
    match (x_number, y_number) {
        (true, false) => {
            let ys_periods = periods(y_key, ys);
            xs.iter().filter_map(|(at, value)| Some((*at, *value, at_state(*at, ys, &ys_periods)?))).collect()
        }
        (false, true) => {
            let xs_periods = periods(x_key, xs);
            ys.iter().filter_map(|(at, value)| Some((*at, at_state(*at, xs, &xs_periods)?, *value))).collect()
        }
        (false, false) => {
            let (xs_periods, ys_periods) = (periods(x_key, xs), periods(y_key, ys));
            let mut times: Vec<_> = xs.iter().chain(ys).map(|point| point.0).collect();
            times.sort_by(f64::total_cmp);
            times.dedup();
            times.into_iter().filter_map(|at| Some((at, at_state(at, xs, &xs_periods)?, at_state(at, ys, &ys_periods)?))).collect()
        }
        (true, true) => unreachable!(),
    }
}

fn comparison_categories(series: Series, dp: &catalogue::Datapoint, values: impl Iterator<Item = f64>) -> Vec<(f64, String)> {
    if is_quantity(series) { return Vec::new(); }
    let codes: BTreeSet<_> = values.map(|value| value as i64).collect();
    codes.into_iter().map(|code| (code as f64, state_label(dp, code))).collect()
}

fn source_axis(key: &str) -> Option<(String, String)> {
    if let Some(source) = DerivedSeries::parse(key) {
        return Some((derived_name(source), derived_unit(source).into()));
    }
    if let Some(source) = ReportSeries::parse(key) {
        let unit = report_unit(source.money);
        return Some((report_name(source), unit.into()));
    }
    let series = Series::parse(key)?;
    let dp = dp_of(series.unit, series.id)?;
    let name = datapoint_label(series.unit, dp);
    let label = if series.unit == Unit::Controller { name }
        else { format!("{} · {name}", unit_name(series.unit)) };
    Some((crate::labels::label(key, label), crate::format::unit_label(dp.unit.as_deref())))
}

fn axis_categories(key: &str, values: impl Iterator<Item = f64>) -> Vec<(f64, String)> {
    let Some(series) = Series::parse(key) else { return vec![] };
    dp_of(series.unit, series.id).map(|dp| comparison_categories(series, dp, values)).unwrap_or_default()
}

fn comparison_chart(data: &Data, x: &str, x_label: String, x_value_unit: String, keys: &[String], title: String, card: String) -> ViewFn {
    let series: Vec<_> = keys.iter().enumerate().filter_map(|(i, key)| {
        let (label, unit) = source_axis(key)?;
        let points = comparison_points(data, x, key);
        if points.is_empty() { return None; }
        let categories = axis_categories(key, points.iter().map(|point| point.2));
        Some(ScatterSeries { key: key.clone(), label, unit, slot: 1 + i % 11, points, categories })
    }).collect();
    let x_categories = axis_categories(x, series.iter().flat_map(|s| s.points.iter().map(|point| point.1)));
    let x_key = x.to_owned();
    ViewFn::from(move || view! {
        <Scatter title=title.clone() x_unit=x_label.clone() x_value_unit=x_value_unit.clone() x_label_key=x_key.clone()
            x_categories=x_categories.clone() series=series.clone() chart=card.clone() />
    }.into_any())
}

fn selected_chart(data: &Data, keys: &[String], x: Option<&str>, title: String, card: String) -> ViewFn {
    if let Some(x) = x && let Some((label, unit)) = source_axis(x) {
        return comparison_chart(data, x, label, unit, keys, title, card);
    }
    if !keys.is_empty() && keys.iter().all(|key| Series::parse(key).is_some_and(|s| !is_quantity(s)))
    {
        let rows: Vec<_> = keys.iter().filter_map(|key| Series::parse(key))
            .filter_map(|s| state_row(&data.points, &data.gaps, s.unit, s.id, data.to, Some(unit_name(s.unit)))).collect();
        let (from, to) = (data.from, data.to);
        return ViewFn::from(move || view! { <Timeline title=title.clone() rows=rows.clone() from=from to=to /> }.into_any());
    }
    let mut bands: Vec<Band> = Vec::new();
    let mut states = Vec::new();
    for (i, key) in keys.iter().enumerate() {
        let series = Series::parse(key);
        if let Some(series) = series && !is_quantity(series) {
            if let Some(row) = state_row(&data.points, &data.gaps, series.unit, series.id, data.to, Some(unit_name(series.unit))) {
                states.push((key.clone(), row));
            }
            continue;
        }
        let Some((label, unit)) = source_axis(key) else { continue };
        let band_key = if unit.is_empty() { key.clone() } else { unit.clone() };
        let mut line = if let Some(series) = series {
            data.line(series.unit, series.id, &format!("{} · ", unit_name(series.unit)), 1 + i % 11)
        } else {
            let points = data.points.get(key).cloned().unwrap_or_default();
            let mut line = Line::new(key.clone(), label.clone(), label, 1 + i % 11, points);
            line.gaps = data.gaps.get(key).cloned().unwrap_or_default();
            line.explicit_gaps = ReportSeries::parse(key).is_some() || data.explicit_gaps;
            line.confirmed_empty = line.points.is_empty();
            line
        };
        if line.confirmed_empty && line.points.is_empty() { continue; }
        line.short = line.label.clone();
        if let Some(band) = bands.iter_mut().find(|band| band.key == band_key) {
            band.lines.push(line);
        } else {
            bands.push(Band { key: band_key, unit, lines: vec![line] });
        }
    }
    let range = (data.from, data.to);
    ViewFn::from(move || view! { <MultiUnitChart title=title.clone() chart=card.clone() bands=bands.clone() states=states.clone() range=range /> }.into_any())
}

#[derive(Clone, Copy)]
enum ChartPurpose { Template, Drawing }

fn chart_cards(data: &Data, purpose: ChartPurpose) -> Vec<Card> {
    let beginner = level() == Level::Beginner;
    let enabled = data.discovery.enabled();
    let circuits: Vec<Unit> = enabled.iter().copied().filter(|u| u.kind() == UnitKind::Circuit).collect();
    let pumps: Vec<Unit> = enabled.iter().copied().filter(|u| u.kind() == UnitKind::HeatPump).collect();
    let prefix = |u: Unit| if pumps.len() > 1 { format!("{} · ", unit_name(u)) } else { String::new() };
    let mut cards: Vec<Card> = Vec::new();
    let layout = layout();
    let title_for = |key: &str, original: String| {
        let title = if matches!(purpose, ChartPurpose::Drawing) { layout.titles.get(key).cloned().unwrap_or(original) } else { original };
        crate::format::dashboard_title(title)
    };
    let detail = t("board.detail_chart");
    let mut chart = |card_key: String, row: &'static str, name: String, size: Size, (series, native): (Vec<String>, ViewFn)| {
        let x_series = (row == "curve").then(|| key(Unit::Controller, graphs::OUTDOOR));
        let x = layout.chart_x(&card_key, x_series.as_deref());
        let selected = layout.chart_series.get(&card_key).unwrap_or(&series);
        let view = if x == x_series && *selected == series { native } else {
            selected_chart(data, selected, x.as_deref(), name.clone(), card_key.clone())
        };
        cards.push(Card { key: card_key, row, name, detail: detail.clone(), size, series, x_series, symbol: None, view });
    };
    let range = (data.from, data.to);
    let line_chart = move |title: String, unit: String, mut lines: Vec<Line>, note: Option<String>, key: String, together: Vec<Together>, facts: Vec<(String, String)>| {
        // The first series on these charts is the measurement shown on the corresponding card.
        if beginner && (key == "chart:outdoor" || key == "chart:hot_water" || key.starts_with("chart:circuit:")) {
            for line in lines.iter_mut().skip(1) { line.default_off = true; }
        }
        let series = lines.iter().map(|line| line.key.clone()).collect();
        lines.retain(|line| !line.confirmed_empty || !line.points.is_empty());
        (series, ViewFn::from(move || {
            let (title, unit, lines, key, together, facts) = (title.clone(), unit.clone(), lines.clone(), key.clone(), together.clone(), facts.clone());
            match note.clone() {
                Some(note) => view! { <LineChart title=title unit=unit lines=lines note=note chart=key together=together facts=facts range=range /> }.into_any(),
                None => view! { <LineChart title=title unit=unit lines=lines chart=key together=together facts=facts range=range /> }.into_any(),
            }
        }))
    };
    let together_k = crate::userview::together_k();

    let mut outdoor = vec![data.line(Unit::Controller, graphs::OUTDOOR, "", 1)];
    for (i, u) in pumps.iter().enumerate() {
        outdoor.push(data.line(*u, graphs::CONDENSER_IN, &prefix(*u), 2 + 2 * i));
        outdoor.push(data.line(*u, graphs::CONDENSER_OUT, &prefix(*u), 3 + 2 * i));
    }
    let title = title_for("chart:outdoor", if beginner { short_of(Unit::Controller, graphs::OUTDOOR) } else { t("chart.outdoor_heat_pump") });
    chart("chart:outdoor".into(), "temperatures", title.clone(), Size::Medium, line_chart(title, "°C".into(), outdoor, None, "chart:outdoor".into(), Vec::new(), Vec::new()));

    for c in &circuits {
        let mut lines = vec![data.line(*c, graphs::FLOW, "", 1), data.line(*c, graphs::RETURN, "", 2)];
        if crate::circuit_preferences::is_pool(*c) {
            let external = crate::circuit_preferences::pool_control(*c) == catalogue::circuit_label::PoolControl::External;
            if !external { lines.push(data.line(*c, 5801, "", 3)); }
            lines.push(data.line(*c, 5803, "", 4));
            let key = format!("chart:circuit:{}", c.key());
            let title = title_for(&key, if beginner { unit_name(*c) } else { tf("circuit.pool_chart", &[("name", unit_name(*c))]) });
            chart(key.clone(), "temperatures", title.clone(), Size::Medium, line_chart(title, "°C".into(), lines, None, key, vec![], vec![]));
            continue;
        }
        // the room setpoints are room temperatures: drawn only on request, named below the drawing
        for (i, id) in graphs::CIRCUIT_SETPOINTS.iter().enumerate() {
            let mut line = data.line(*c, *id, "", 3 + i);
            line.default_off = true;
            lines.push(line);
        }
        for id in graphs::CIRCUIT_LIMITS {
            lines.push(data.line(*c, id, "", 0));
        }
        let rooms: Vec<String> = graphs::CIRCUIT_SETPOINTS
            .iter()
            .filter_map(|id| {
                let dp = dp_of(*c, *id)?;
                data.unchanged(*c, *id).map(|v| format!("{} {}", datapoint_label(*c, dp), with_unit(v, dp.unit.as_deref())))
            })
            .collect();
        let changed: Vec<String> = graphs::CIRCUIT_SETPOINTS
            .iter()
            .filter_map(|id| {
                let dp = dp_of(*c, *id)?;
                let points = data.points.get(&key(*c, *id))?;
                let at = points.windows(2).rposition(|w| (w[1].1 - w[0].1).abs() > 1e-9)?;
                let (before, after) = (points[at].1, points[at + 1]);
                Some(tf(
                    "overview.room_changed",
                    &[
                        ("name", datapoint_label(*c, dp)),
                        ("from", with_unit(before, dp.unit.as_deref())),
                        ("to", with_unit(after.1, dp.unit.as_deref())),
                        ("time", crate::format::date_time(after.0)),
                    ],
                ))
            })
            .collect();
        let mut facts = Vec::new();
        if !rooms.is_empty() {
            facts.push((t("overview.room_unchanged"), rooms.join(" · ")));
        }
        for text in changed {
            facts.push((t("overview.room"), text));
        }
        let card_key = format!("chart:circuit:{}", c.key());
        let title = title_for(&card_key, if beginner { unit_name(*c) } else { tf("chart.circuit", &[("name", unit_name(*c))]) });
        chart(card_key.clone(), "temperatures", title.clone(), Size::Medium, line_chart(title, "°C".into(), lines, None, card_key, Vec::new(), facts));
    }

    let mut hot_water = Vec::new();
    let mut together = Vec::new();
    if enabled.contains(&Unit::sub(3, 1)) {
        hot_water.push(data.line(Unit::sub(3, 1), graphs::TANK_TEMPERATURE, "", 2));
    }
    for (i, u) in pumps.iter().enumerate() {
        hot_water.push(data.line(*u, graphs::HEAT_PUMP_HOT_WATER, &prefix(*u), 1 + 2 * i));
        hot_water.push(data.line(*u, graphs::HOT_WATER_SETPOINT, &prefix(*u), 0));
        if enabled.contains(&Unit::sub(3, 1)) {
            together.push(Together { first: key(Unit::sub(3, 1), graphs::TANK_TEMPERATURE), second: key(*u, graphs::HEAT_PUMP_HOT_WATER), threshold: together_k });
        }
    }
    let tank = Unit::sub(3, 1);
    let title = title_for("chart:hot_water", if enabled.contains(&tank) { unit_name(tank) } else { t("chart.hot_water") });
    chart("chart:hot_water".into(), "temperatures", title.clone(), Size::Medium, line_chart(title, "°C".into(), hot_water, None, "chart:hot_water".into(), together, Vec::new()));

    let buffers: Vec<Line> = [(Unit::sub(2, 1), 1), (Unit::sub(4, 1), 2)].into_iter().filter(|(u, _)| enabled.contains(u)).map(|(u, slot)| data.line(u, graphs::TANK_TEMPERATURE, "", slot)).collect();
    if !buffers.is_empty() {
        let title = title_for("chart:buffers", t("chart.buffers"));
        chart("chart:buffers".into(), "temperatures", title.clone(), Size::Medium, line_chart(title, "°C".into(), buffers, None, "chart:buffers".into(), Vec::new(), Vec::new()));
    }

    for u in &pumps {
        let electrical = data.line(*u, graphs::POWER_ELECTRICAL, "", 1);
        let heating = data.line(*u, graphs::POWER_HEATING, "", 2);
        let cop = cop_line(format!("{}/cop", u.key()), &heating, &electrical);
        let power_key = format!("chart:power:{}", u.key());
        let title = title_for(&power_key, format!("{}{}", prefix(*u), t("chart.power")));
        chart(power_key.clone(), "power", title.clone(), Size::Medium, line_chart(title, t("unit.kw"), vec![electrical, heating], Some(t("chart.power_resolution")), power_key, Vec::new(), Vec::new()));
        let cop_key = format!("chart:cop:{}", u.key());
        let title = title_for(&cop_key, format!("{}{}", prefix(*u), crate::labels::label(&DerivedSeries::Cop(*u).key(), t("chart.cop"))));
        let (_, drawing) = line_chart(title.clone(), String::new(), vec![cop], Some(t("chart.cop_note")), cop_key.clone(), Vec::new(), Vec::new());
        chart(cop_key, "power", title, Size::Medium, (vec![DerivedSeries::Cop(*u).key()], drawing));
        for (counter, id, unit_label, colour) in [(Counter::CompressorHours, "hours", "unit.hours_short", 1),
            (Counter::CompressorCycles, "cycles", "chart.cycles_unit", 2)] {
            let source = DerivedSeries::Meter(*u, counter);
            if source.parts().is_empty() { continue; }
            let key = source.key();
            let label = derived_name(source);
            let bars = daily_differences(data.points.get(&key).map(Vec::as_slice).unwrap_or_default());
            let tile = format!("chart:{id}:{}", u.key());
            let title = title_for(&tile, format!("{}{label}", prefix(*u)));
            let shown = title.clone();
            chart(tile, "compressor", title, Size::Medium, (vec![key.clone()],
                ViewFn::from(move || view! { <BarChart title=shown.clone() unit=t(unit_label) bars=bars.clone() series=colour
                    label_source=(key.clone(), label.clone()) /> }.into_any())));
        }
    }

    let outdoor_points = data.points.get(&key(Unit::Controller, graphs::OUTDOOR)).cloned().unwrap_or_default();
    for c in &circuits {
        let flow = data.points.get(&key(*c, graphs::FLOW)).cloned().unwrap_or_default();
        let scatter = pair(&outdoor_points, &flow);
        let references: Vec<_> = [5223u32, 5224, 5225].into_iter().filter_map(|id| {
            let k = key(*c, id);
            let (_, value) = data.points.get(&k)?.last()?;
            Some(ReferenceLine { label: short_of(*c, id), value: *value, label_key: Some(k) })
        }).collect();
        let x_key = key(Unit::Controller, graphs::OUTDOOR);
        let y_key = key(*c, graphs::FLOW);
        let x_axis = crate::labels::label(&x_key, t("chart.outdoor_axis"));
        let y_axis = crate::labels::label(&y_key, t("chart.flow_axis"));
        let title = title_for(&format!("chart:curve:{}", c.key()), tf("chart.heating_curve", &[("name", unit_name(*c))]));
        let shown = title.clone();
        let card_key = format!("chart:curve:{}", c.key());
        let chart_key = card_key.clone();
        chart(
            card_key,
            "curve",
            title,
            Size::Medium,
            (vec![key(*c, graphs::FLOW)], ViewFn::from(move || {
                view! { <Scatter title=shown.clone() x_unit=x_axis.clone() y_unit=y_axis.clone()
                    x_label_key=x_key.clone() y_label_key=y_key.clone() points=scatter.clone() references=references.clone() unit="°C".to_owned() chart=chart_key.clone() /> }.into_any()
            })),
        );
    }

    if has_pool_and_building(&enabled) {
        let card = "chart:curve:comparison";
        let title = title_for(card, t("chart.compare_flow"));
        let series: Vec<_> = circuits.iter().map(|unit| key(*unit, graphs::FLOW)).collect();
        let x = key(Unit::Controller, graphs::OUTDOOR);
        let view = selected_chart(data, &series, Some(&x), title.clone(), card.into());
        chart(card.into(), "curve", title, Size::Medium, (series, view));
    }

    let mut states: Vec<Series> = graphs::CONTROLLER_STATES.iter().map(|&id| Series::new(Unit::Controller, id)).collect();
    for c in &circuits {
        states.extend(graphs::CIRCUIT_STATES.iter().map(|&id| Series::new(*c, id)));
    }
    for u in &pumps {
        states.push(Series::new(*u, graphs::ALARM));
    }
    states.retain(|s| dp_of(s.unit, s.id).is_some());
    let title = title_for("chart:timeline", t("chart.timeline"));
    let series: Vec<_> = states.iter().map(Series::key).collect();
    let drawing = selected_chart(data, &series, None, title.clone(), "chart:timeline".into());
    chart("chart:timeline".into(), "states", title, Size::Full, (series, drawing));

    // energy and cost per day from the report of the period
    for (money, card_key) in [(false, "chart:energy_day"), (true, "chart:cost_day")] {
        let pie = layout.card_display(card_key) == CardDisplay::Distribution;
        if data.report.is_some() || layout.chart_series.contains_key(card_key) || pie {
            let default = if pie && !money { t("energy.period_consumption") } else { crate::energy::report_chart_title(money, &t("energy.per_day")) };
            let title = title_for(card_key, default);
            let series = data.report_keys[usize::from(money)].clone();
            let drawing = energy_history(data.report.as_ref(), money, title.clone(), &series);
            chart(card_key.into(), "power", title, Size::Medium, (series, drawing));
        }
    }

    // the own charts of the user
    for (custom_key, series) in &layout.custom {
        let summary = series
            .iter()
            .filter_map(|k| match Series::parse(k) {
                Some(s) if s.unit != Unit::Controller => Some(format!("{} · {}", unit_name(s.unit), label_of(s.unit, s.id))),
                _ => source_axis(k).map(|(label, _)| label),
            })
            .collect::<Vec<_>>().join(", ");
        let title = title_for(custom_key, summary);
        let selected = layout.chart_series.get(custom_key).unwrap_or(series);
        let x = layout.chart_x(custom_key, None);
        let view = selected_chart(data, selected, x.as_deref(), title.clone(), custom_key.clone());
        cards.push(Card { key: custom_key.clone(), row: "custom", name: title, detail: detail.clone(), size: Size::Medium, series: series.clone(), x_series: None, symbol: None, view });
    }
    cards
}

/// The cards of the current values: outdoor, hot water, costs, heat pumps, circuits, grid, and
/// the value cards the user added. Each card draws its title once; its values follow the readings.
fn value_cards(discovery: &Discovery, latest: RwSignal<Latest>, bounds: RwSignal<Bounds>, cost: RwSignal<Option<Result<PeriodCost, String>>>,
    cost_title: String, cost_money: bool, report_keys: &[Vec<String>; 2], report: Memo<ReportReadings>) -> Vec<Card> {
    let enabled = discovery.enabled();
    let mut cards: Vec<Card> = Vec::new();
    let saved = untrack(layout);
    let ranges = |key: &str| saved.card_daily_extrema(key).then_some(bounds);
    let mut card = |key: String, row: &'static str, name: String, detail: String, size: Size, symbol, series: Vec<String>, native: ViewFn| {
        let keys = saved.chart_series.get(&key).unwrap_or(&series);
        let feature = saved.card_feature(&key, keys.len() == 1);
        let sum = saved.card_sum(&key);
        let view = if keys != &series || saved.feature_value.contains_key(&key) || sum {
            selected_values(keys, latest, report, ranges(&key), feature, sum, saved.card_sum_feature(&key), saved.card_feature_label(&key))
        } else { native };
        cards.push(Card { key, row, name, detail, size, series, x_series: None, symbol: Some(symbol), view });
    };
    let detail = t("board.detail_value");
    let outdoor_daily = ranges("outdoor");
    let outdoor_label = saved.card_feature_label("outdoor");

    card(
        "outdoor".into(),
        "now",
        short_of(Unit::Controller, graphs::OUTDOOR),
        detail.clone(),
        Size::Small,
        Icon::Temperature,
        vec![key(Unit::Controller, graphs::OUTDOOR)],
        ViewFn::from(move || {
            let body: FigureBody = Arc::new(move || {
                latest.with(|l| {
                    value_text(l, Unit::Controller, graphs::OUTDOOR).unwrap_or_else(|| (String::new(), "absent", None))
                })
            });
            measured_figure(short_of(Unit::Controller, graphs::OUTDOOR), Series::new(Unit::Controller, graphs::OUTDOOR), body, outdoor_daily, outdoor_label)
        }),
    );

    let tank = enabled.contains(&Unit::sub(3, 1));
    let pumps: Vec<Unit> = enabled.iter().copied().filter(|u| u.kind() == UnitKind::HeatPump).collect();
    if tank || !pumps.is_empty() {
        let pump = pumps.first().copied();
        let (unit, id) = if tank { (Unit::sub(3, 1), graphs::TANK_TEMPERATURE) } else { (pump.unwrap_or(Unit::Controller), graphs::HEAT_PUMP_HOT_WATER) };
        let daily = ranges("hot_water");
        let show_label = saved.card_feature_label("hot_water");
        card(
            "hot_water".into(),
            "now",
            crate::labels::label(&key(unit, id), t("chart.hot_water")),
            detail.clone(),
            Size::Small,
            Icon::Water,
            vec![key(unit, id)],
            ViewFn::from(move || {
                let body: FigureBody = Arc::new(move || {
                    latest.with(|l| value_text(l, unit, id).unwrap_or_else(|| (String::new(), "absent", None)))
                });
                measured_figure(crate::labels::label(&key(unit, id), t("chart.hot_water")), Series::new(unit, id), body, daily, show_label)
            }),
        );
    }

    for (key, title, metric) in [("cost", cost_title, cost_money), ("consumption", t("overview.consumption"), false)] {
        let is_cost = key == "cost";
        let show_label = saved.card_feature_label(key);
        let total_key = if metric { "report/chf/total" } else { "report/kwh/total" };
        card(key.into(), "now", title, detail.clone(), Size::Small, Icon::Energy, report_keys[usize::from(metric)].clone(),
            ViewFn::from(move || {
                let body: FigureBody = Arc::new(move || cost.with(|answer| match answer {
                    None => (t("value.loading"), "loading", None),
                    Some(Err(reason)) => ("—".into(), "info", Some(reason.clone())),
                    Some(Ok(c)) => {
                        let money = is_cost && c.tariffs;
                        let stale = crate::state::offline_target() == Some(crate::state::OfflineTarget::Backend);
                        let note = stale.then(|| tf("value.last_read", &[("time", crate::format::date_time(c.at))]));
                        let warning = c.unrated || is_cost && (c.needs_tariff() || c.incomplete);
                        let state = if stale { "stale" } else if warning { "warning" } else { "ok" };
                        let key = if money { "report/chf/total" } else { "report/kwh/total" };
                        c.readings.totals.get(key).map(|v| (report_amount(*v, money).replace(' ', "\u{a0}"), state, note))
                            .unwrap_or_else(|| (String::new(), "absent", None))
                    }
                }));
                let rows: RowsBody = Arc::new(move || cost.with(|answer| {
                    let Some(Ok(c)) = answer else { return (Vec::new(), "ok") };
                    let money = is_cost && c.tariffs;
                    let rows = c.readings.keys(money).into_iter().skip(1).filter_map(|key| {
                        let source = ReportSeries::parse(&key)?;
                        let amount = c.readings.totals.get(&key)?;
                        Some((ReadingSource::Report(key.clone()), report_name(source),
                            report_amount(*amount, money).replace(' ', "\u{a0}"), None, "ok"))
                    }).collect();
                    (rows, "ok")
                }));
                let figure = ReadingFigure { label: crate::labels::label(total_key, t("energy.system_consumption")), read: body,
                    source: Some(ReadingSource::Report(total_key.to_owned())) };
                reading_card("figure", Some(figure), Some(rows), None, None, show_label)
            }),
        );
    }

    for u in pumps.iter().copied() {
        let daily = ranges(&format!("pump:{}", u.key()));
        card(
            format!("pump:{}", u.key()),
            "now",
            unit_name(u),
            detail.clone(),
            Size::Small,
            Icon::Brand,
            vec![key(u, graphs::POWER_HEATING), key(u, graphs::POWER_ELECTRICAL), DerivedSeries::Cop(u).key()],
            ViewFn::from(move || {
                let body: RowsBody = Arc::new(move || {
                    latest.with(|l| {
                        let mut rows = Vec::new();
                        let mut states = Vec::new();
                        for id in [graphs::POWER_HEATING, graphs::POWER_ELECTRICAL] {
                            if let Some((value, state, note)) = value_text(l, u, id) {
                                rows.push((ReadingSource::Datapoint(Series::new(u, id)), short_of(u, id), value, note, state));
                                states.push(state);
                            }
                        }
                        let cop = DerivedSeries::Cop(u);
                        if let Some((value, state, note)) = derived_reading(cop, l) {
                            rows.push((ReadingSource::Derived(cop), derived_name(cop), value, note, state));
                            states.push(state);
                        }
                        (rows, worst(&states))
                    })
                });
                reading_card("pump", None, Some(body), daily, None, false)
            }),
        );
    }

    for u in enabled.iter().copied().filter(|u| u.kind() == UnitKind::Circuit) {
        let daily = ranges(&format!("circuit:{}", u.key()));
        card(
            format!("circuit:{}", u.key()),
            "rooms",
            unit_name(u),
            detail.clone(),
            Size::Medium,
            Icon::Circuit,
            circuit_card_points(u, level()).iter().map(|&id| if id == graphs::CIRCUIT_SETPOINTS[0] {
                DerivedSeries::EffectiveHeatingTarget(u).key()
            } else { key(u, id) }).collect(),
            ViewFn::from(move || {
                let body: RowsBody = Arc::new(move || {
                    latest.with(|l| {
                        let mut rows = Vec::new();
                        let mut states = Vec::new();
                        for &id in circuit_card_points(u, level()) {
                            if id == graphs::CIRCUIT_SETPOINTS[0] {
                                let target = DerivedSeries::EffectiveHeatingTarget(u);
                                if let Some((value, state, note)) = derived_reading(target, l) {
                                    rows.push((ReadingSource::Derived(target), derived_name(target), value, note, state));
                                    states.push(state);
                                }
                            } else if let Some((value, state, note)) = value_text(l, u, id) {
                                let label = match id {
                                    graphs::FLOW => t("chart.flow_axis"),
                                    5801 => t("overview.pool_target"),
                                    5803 => t("overview.flow_target"),
                                    _ if id == graphs::CIRCUIT_STATUS[0] => t("overview.circuit_status"),
                                    _ => label_of(u, id),
                                };
                                rows.push((ReadingSource::Datapoint(Series::new(u, id)), crate::labels::label(&key(u, id), label), value, note, state));
                                states.push(state);
                            }
                        }
                        (rows, worst(&states))
                    })
                });
                reading_card("circuit", None, Some(body), daily, None, false)
            }),
        );
    }

    let grid_daily = ranges("grid");
    card(
        "grid".into(),
        "rooms",
        t("overview.grid"),
        detail.clone(),
        Size::Medium,
        Icon::Energy,
        [crate::status::LOCK, crate::status::GRID, 1106].map(|id| key(Unit::Controller, id)).to_vec(),
        ViewFn::from(move || {
            let body: RowsBody = Arc::new(move || {
                latest.with(|l| {
                    let (lock_value, lock_state, lock_plain) = crate::status::lock_line();
                    let (grid_value, grid_state, _) = crate::status::grid_line();
                    let mut rows: Vec<_> = [(crate::status::LOCK, lock_value, lock_plain.filter(|_| lock_state != "ok"), lock_state),
                        (crate::status::GRID, grid_value, None, grid_state)].into_iter()
                        .filter(|(id, _, _, _)| !crate::status::inactive_datapoint(Unit::Controller, *id))
                        .map(|(id, value, note, state)| (ReadingSource::Datapoint(Series::new(Unit::Controller, id)), label_of(Unit::Controller, id), value, note, state))
                        .collect();
                    // the operating mode of the SmartGuard, where the device offers it
                    if let Some((value, state, note)) = value_text(l, Unit::Controller, 1106) {
                        rows.push((ReadingSource::Datapoint(Series::new(Unit::Controller, 1106)), label_of(Unit::Controller, 1106), value, note, state));
                    }
                    let state = if lock_state == "loading" || grid_state == "loading" { "loading" } else if lock_state == "info" || grid_state == "info" { "info" } else { "ok" };
                    (rows, state)
                })
            });
            reading_card("grid", None, Some(body), grid_daily, None, false)
        }),
    );

    // A value card for each readable datapoint of a part in use.
    for u in value_parts(discovery) {
        for dp in Catalogue::embedded().datapoints_of(u) {
            let (id, part) = (dp.id, unit_name(u));
            let series = Series::new(u, id);
            let daily = ranges(&format!("value:{}", series.key()));
            let show_label = saved.card_feature_label(&format!("value:{}", series.key()));
            card(
                format!("value:{}", series.key()),
                "now",
                datapoint_label(u, dp),
                part.clone(),
                Size::Small,
                Icon::Parts,
                vec![series.key()],
                ViewFn::from(move || {
                    let part = part.clone();
                    let body: FigureBody = Arc::new(move || {
                        latest.with(|l| {
                            let (value, state, note) = value_text(l, u, id).unwrap_or_else(|| (String::new(), "absent", None));
                            (value, state, Some(note.unwrap_or_else(|| part.clone())))
                        })
                    });
                    measured_figure(label_of(u, id), series, body, daily, show_label)
                }),
            );
        }
    }
    cards
}

fn has_pool_and_building(enabled: &[Unit]) -> bool {
    let mut circuits = enabled.iter().copied().filter(|unit| unit.kind() == UnitKind::Circuit);
    circuits.clone().any(crate::circuit_preferences::is_pool)
        && circuits.any(|unit| !crate::circuit_preferences::is_pool(unit))
}

/// The default of the level, in its order.
fn defaults(discovery: &Discovery, level: Level) -> Vec<String> {
    let enabled = discovery.enabled();
    let circuits: Vec<String> = enabled.iter().filter(|u| u.kind() == UnitKind::Circuit).map(Unit::key).collect();
    let pumps: Vec<String> = enabled.iter().filter(|u| u.kind() == UnitKind::HeatPump).map(Unit::key).collect();
    let water = enabled.contains(&Unit::sub(3, 1)) || !pumps.is_empty();
    let mut keys = vec!["outdoor".to_owned()];
    if level == Level::Beginner {
        keys.extend(circuits.iter().map(|c| format!("circuit:{c}")));
        if water { keys.push("hot_water".into()); }
        keys.push("chart:outdoor".into());
        keys.extend(circuits.iter().map(|c| format!("chart:circuit:{c}")));
        if water { keys.push("chart:hot_water".into()); }
        keys.push("cost".into());
        return keys;
    }
    if water {
        keys.push("hot_water".into());
    }
    keys.push("cost".into());
    keys.extend(pumps.iter().map(|p| format!("pump:{p}")));
    keys.extend(circuits.iter().map(|c| format!("circuit:{c}")));
    keys.push("grid".into());
    keys.push("chart:outdoor".into());
    keys.extend(circuits.iter().map(|c| format!("chart:circuit:{c}")));
    if water { keys.push("chart:hot_water".into()); }
    if enabled.contains(&Unit::sub(2, 1)) || enabled.contains(&Unit::sub(4, 1)) {
        keys.push("chart:buffers".into());
    }
    for p in &pumps {
        keys.extend([format!("chart:power:{p}"), format!("chart:cop:{p}")]);
    }
    for p in &pumps {
        keys.extend([format!("chart:hours:{p}"), format!("chart:cycles:{p}")]);
    }
    if has_pool_and_building(&enabled) {
        keys.push("chart:curve:comparison".into());
    } else {
        keys.extend(circuits.iter().filter(|c| Unit::parse(c).is_none_or(|u| !crate::circuit_preferences::pool_view(u))).map(|c| format!("chart:curve:{c}")));
    }
    keys.push("chart:timeline".into());
    keys
}

/// The rows of the board, in their order.
fn rows() -> Vec<Row> {
    [
        ("now", "overview.now"),
        ("temperatures", "overview.temperatures"),
        ("rooms", "overview.rooms"),
        ("power", "overview.power"),
        ("compressor", "overview.compressor"),
        ("curve", "overview.heating_curve"),
        ("states", "overview.states"),
        ("custom", "board.custom_row"),
    ]
    .into_iter()
    .map(|(id, title)| Row { id, title: t(title) })
    .collect()
}

fn value_parts(discovery: &Discovery) -> Vec<Unit> {
    std::iter::once(Unit::Controller)
        .chain(discovery.enabled().into_iter().filter(|u| *u != Unit::Controller)).collect()
}

/// An absent key has not been read. An empty entry is a completed read without a usable sample.
fn missing_series(points: &Points) -> BTreeSet<String> {
    points.iter().filter(|(_, values)| values.is_empty()).map(|(key, _)| key.clone()).collect()
}

fn series_options(
    series: impl IntoIterator<Item = Series>,
    missing: &BTreeSet<String>,
    latest: &Latest,
    inactive: &BTreeMap<String, i64>,
    history: Option<&Data>,
) -> Vec<SeriesOption> {
    series.into_iter()
        .filter_map(|s| {
            let dp = dp_of(s.unit, s.id)?;
            let unit = crate::format::unit_label(dp.unit.as_deref());
            let key = s.key();
            let inactive_now = crate::status::confirmed_inactive(s.unit, s.id, inactive.get(&key).copied());
            let current_value = match latest.get(&key).and_then(|answer| answer.as_ref().ok()) {
                Some(Reading::Value { value, .. }) if !inactive_now => Some(crate::format::value_text(dp, value)),
                _ => None,
            };
            Some(SeriesOption {
                inactive: inactive_now && !history.is_some_and(|data| data.has_values(&key)),
                no_reading: missing.contains(&key), key, name: datapoint_label(s.unit, dp),
                part: unit_name(s.unit), part_number: s.unit.circuit_number(),
                search_aliases: crate::format::unit_search_aliases(s.unit), unit, current_value, numeric: is_quantity(s), extrema: measurement_extrema(s),
            })
        })
        .collect()
}

fn report_options(report: &ReportReadings, discovery: &Discovery) -> Vec<SeriesOption> {
    let mut codes = vec!["total", "hot_water", "heater_buffer", "heater_hot_water", "tariff_high", "tariff_low", "tariff_flat"];
    codes.extend(discovery.enabled().into_iter().filter_map(Consumer::of_circuit).map(Consumer::code));
    let mut keys: BTreeSet<String> = report.totals.keys().cloned()
        .chain(report.intervals.iter().flat_map(|(_, row)| row.keys().cloned())).collect();
    for metric in ["chf", "kwh"] {
        keys.extend(codes.iter().map(|code| format!("report/{metric}/{code}")));
    }
    keys.insert("report/chf/fees".into());
    keys.into_iter().filter_map(|key| {
        let parsed = ReportSeries::parse(&key)?;
        let money = parsed.money;
        let name = report_name(parsed);
        let current_value = report.totals.get(&key).map(|v| report_amount(*v, money));
        let no_reading = current_value.is_none() && !report.intervals.iter().any(|(_, row)| row.contains_key(&key));
        let part = t(if money { "overview.cost_today" } else { "overview.energy_today" });
        Some(SeriesOption { key, name, part, part_number: None, unit: report_unit(money).into(), current_value,
            numeric: true, extrema: false, no_reading, inactive: false, search_aliases: String::new() })
    }).collect()
}

fn derived_options(discovery: &Discovery, latest: &Latest, history: Option<&Data>) -> Vec<SeriesOption> {
    discovery.enabled().into_iter().flat_map(DerivedSeries::of_unit)
        .filter(|source| { let parts = source.parts(); !parts.is_empty() && parts.iter().all(|part| dp_of(part.unit, part.id).is_some()) })
        .map(|source| {
            let unit = source.unit();
            let key = source.key();
            let current_value = derived_number(source, latest).map(|value| PumpFigure::from_source(source)
                .map_or_else(|| with_unit(value, Some("°C")), |metric| metric.format(value)));
            let no_reading = current_value.is_none() && history.map_or_else(
                || source.parts().iter().all(|part| latest.contains_key(&part.key())),
                |data| !data.has_values(&key),
            );
            SeriesOption { name: derived_name(source), part: unit_name(unit), part_number: unit.circuit_number(), key,
                search_aliases: crate::format::unit_search_aliases(unit), unit: derived_unit(source).into(), current_value,
                numeric: true, extrema: PumpFigure::from_source(source).is_some(), no_reading, inactive: false }
        }).collect()
}

/// The fault banner: only while the SmartGuard reports a fault.
#[component]
fn Alarm() -> impl IntoView {
    move || {
        let active = crate::status::active_faults();
        (!active.is_empty()).then(|| {
            view! {
                <section class="message alarm error" role="status" aria-live="polite" data-state="error">
                    <h2>{t("alarm.title")}</h2>
                    <p>{tf("alarm.active", &[("list", active.join("; "))])}</p>
                </section>
            }
        })
    }
}

#[component]
pub fn Overview() -> impl IntoView {
    let recorder = RwSignal::new(None::<Result<RecorderInfo, Failure>>);
    let live = RwSignal::new((Points::new(), Gaps::new()));
    let first_live_round = RwSignal::new(true);
    let latest = RwSignal::new(Latest::new());
    let inactive = RwSignal::new(BTreeMap::<String, i64>::new());
    let inventory_pending = StoredValue::new(false);
    let refresh_inactive = move || {
        if inventory_pending.try_get_value() != Some(false) { return; }
        inventory_pending.set_value(true);
        spawn_local(async move {
            if let Ok(snapshot) = crate::status::read_inactive_datapoints().await {
                let _ = inactive.try_set(snapshot);
            }
            let _ = inventory_pending.try_set_value(false);
        });
    };
    refresh_inactive();
    crate::pages::on_connection_restored(refresh_inactive);
    let daily = RwSignal::new(Bounds::new());
    let history = RwSignal::new(None::<Result<HistoryAnswer, Failure>>);
    let report = RwSignal::new(None::<Report>);
    #[derive(Clone, Copy, PartialEq)]
    enum ChartPress { Pointer(i32), Space, Released }
    let chart_press = StoredValue::new(None::<ChartPress>);
    let pending_report = StoredValue::new(None::<Report>);
    let cost = RwSignal::new(None::<Result<PeriodCost, String>>);
    let report_readings = Memo::new(move |_| cost.with(|r| r.as_ref().and_then(|v| v.as_ref().ok())
        .map(|v| v.readings.clone()).unwrap_or_default()));
    let report_keys = Memo::new(move |_| report_readings.with(|r| [false, true].map(|money| r.keys(money))));
    let range = RwSignal::new(zurich::DAY as f64);
    let selected_span = RwSignal::new(Span::Day);
    // The upper bound is frozen while browsing past intervals. Keep the initial
    // live boundary so stepping forward returns to live mode even minutes later.
    let past = RwSignal::new(None::<(i64, i64)>);
    let current_day = RwSignal::new(zurich::local_day(now_seconds() as i64));
    let today = current_day.get_untracked();
    let custom = RwSignal::new((today - 6, today));
    let adding = RwSignal::new(false);
    // Previously saved links to the editor now open the card picker.
    let hash = leptos_router::hooks::use_location().hash;
    Effect::new(move |_| {
        if matches!(hash.get().trim_start_matches('#'), "add" | "customize") {
            adding.set(true);
        }
    });
    let opened = now_seconds();
    let started = RwSignal::new(false);

    // The regular round includes saved selections. Read newly selected points immediately as well.
    let previews = RwSignal::new(Vec::<Series>::new());
    let preview = Callback::new(move |keys: Vec<String>| {
        let _ = previews.try_set(keys.iter().flat_map(|key| source_parts(key)).collect());
    });
    let extra_readings = Memo::new(move |_| {
        let mut extra = units().and_then(Result::ok).map(|d| added_series(&d)).unwrap_or_default();
        previews.with(|requested| extra.extend(requested.iter().copied()));
        extra.sort_unstable();
        extra.dedup();
        extra
    });
    Effect::new(move |previous: Option<Vec<Series>>| {
        let current = extra_readings.get();
        if let Some(previous) = previous.filter(|_| started.get_untracked()) {
            let interval = recorder.with_untracked(|r| r.as_ref().and_then(|r| r.as_ref().ok()).map_or(60.0, |info| info.interval_seconds));
            let new: Vec<_> = current.iter().copied().filter(|s| !previous.contains(s)
                && !(latest.with_untracked(|v| v.contains_key(&s.key())) && crate::state::last_known(s.unit, s.id)
                    .is_some_and(|(_, at)| now_seconds() - at < interval))).collect();
            if !new.is_empty() {
                spawn_local(async move {
                    for s in new {
                        if started.try_get_untracked() != Some(true) { return; }
                        if !extra_readings.with_untracked(|keys| keys.contains(&s)) { continue; }
                        let result = read(s.unit, s.id).await.map(|a| a.reading);
                        let _ = latest.try_update(|v| { v.insert(s.key(), result); });
                    }
                });
            }
        }
        current
    });

    let load_recorder = move || spawn_local(async move {
        let info = get::<RecorderInfo>("/api/recorder").await;
        let _ = recorder.try_set(Some(info));
    });
    load_recorder();
    crate::pages::on_connection_restored(load_recorder);

    // each request gets a number; an answer that is not the newest one is dropped
    let generation = RwSignal::new(0u64);
    let history_busy = RwSignal::new(false);
    let cost_busy = RwSignal::new(false);
    let extrema_request = StoredValue::new(0u64);
    let displayed_window = StoredValue::new(None::<(f64, f64)>);
    let selected_interval = move || history_interval(selected_span.get_untracked(), custom.get_untracked(),
        past.get_untracked().map(|(end, _)| end), now_seconds() as i64);
    let fetch_history = move |series: Vec<String>, (start, end): (i64, i64)| {
        let span = (end - start) as f64;
        let today = zurich::local_day(now_seconds() as i64);
        if current_day.get_untracked() != today { current_day.set(today); }
        let Some(id) = generation.try_get_untracked().map(|g| g + 1) else { return };
        let _ = generation.try_set(id);
        history_busy.set(true);
        spawn_local(async move {
            let answer = read_history(&series, start, end, false).await;
            if generation.try_get_untracked() == Some(id) {
                let _ = history_busy.try_set(false);
                if displayed_window.get_value().is_some_and(|(last_span, _)| last_span == span) && matches!(&answer, Err(error) if error.is_connection_loss()) &&
                    history.with_untracked(|last| matches!(last, Some(Ok(_)))) {
                    return;
                }
                ui_kit::charts::preserve_chart_focus();
                if answer.is_ok() { displayed_window.set_value(Some((span, end as f64))); }
                let _ = history.try_set(Some(answer));
            }
        });
    };

    // The card and charts use the same report for the selected period.
    let cost_generation = RwSignal::new(0u64);
    let fetch_costs = move |(start, end): (i64, i64)| {
        let Some(request) = cost_generation.try_get_untracked().map(|n| n + 1) else { return };
        cost_generation.set(request);
        cost_busy.set(true);
        spawn_local(async move {
            let now = now_seconds();
            let step = if end - start <= 25 * 3600 { "hour" } else { "day" };
            let path = format!("/api/energy/report?since={start}&until={end}&step={step}");
            let result = get::<ReportAnswer>(&path).await;
            if cost_generation.try_get_untracked() != Some(request) { return; }
            let _ = cost_busy.try_set(false);
            match result {
                Ok(ReportAnswer { active: true, report: Some(r) }) => {
                    let _ = cost.try_set(Some(Ok(period_cost(&r, start, end, now))));
                    if chart_press.try_get_value().flatten().is_some() {
                        let _ = pending_report.try_set_value(Some(r));
                    } else {
                        ui_kit::charts::preserve_chart_focus();
                        let _ = report.try_set(Some(r));
                    }
                }
                other => {
                    if crate::state::offline_target() == Some(crate::state::OfflineTarget::Backend)
                        && cost.try_with_untracked(|current| matches!(current, Some(Ok(_)))).unwrap_or(false) {
                        return;
                    }
                    let message = match other {
                        Err(failure) => crate::format::failure_text(&failure),
                        Ok(answer) if !answer.active => t("energy.inactive_no_database"),
                        Ok(_) => t("energy.no_data"),
                    };
                    let _ = cost.try_set(Some(Err(message)));
                }
            }
        });
    };

    let pushed_round = StoredValue::new(None::<i64>);
    let pushed_series = StoredValue::new(BTreeSet::<String>::new());
    let queued_round = RwSignal::new(None::<i64>);
    Effect::new(move |_| {
        let (Some(Ok(info)), Some((at, readings))) = (recorder.get(), crate::live::readings()) else { return };
        if !info.active || pushed_round.get_value().is_some_and(|previous| previous >= at) { return; }
        let first = pushed_round.get_value().is_none();
        pushed_round.set_value(Some(at));
        pushed_series.set_value(readings.keys().cloned().collect());
        latest.update(|current| current.extend(readings.into_iter().filter(|(key, _)| {
            Series::parse(key).is_none_or(|series| crate::state::last_known(series.unit, series.id)
                .is_none_or(|(_, timestamp)| timestamp <= at as f64))
        }).map(|(key, reading)| (key, Ok(reading)))));
        queued_round.set(Some(at));
        if !first { refresh_inactive(); }
    });
    // Keep one pending round while the previous chart and cost requests finish.
    Effect::new(move |_| {
        let (history_pending, costs_pending) = (history_busy.get(), cost_busy.get());
        let (Some(at), Some(Ok(discovery))) = (queued_round.get(), units()) else { return };
        if history_pending || costs_pending { return; }
        queued_round.set(None);
        let interval = selected_interval();
        if interval.1 <= at && generation.get_untracked() != 0 { return; }
        let keys = recorded_series(Catalogue::embedded(), &discovery.enabled()).iter().map(Series::key).collect();
        fetch_history(keys, interval);
        fetch_costs(interval);
    });

    Effect::new(move |_| {
        let (Some(Ok(discovery)), Some(Ok(info))) = (units(), recorder.get()) else { return };
        if started.get_untracked() {
            return;
        }
        started.set(true);
        let recorded = recorded_series(Catalogue::embedded(), &discovery.enabled());
        let keys: Vec<String> = recorded.iter().map(Series::key).collect();
        // with a recorder, the charts come from the history; only the cards are read live
        let charted: Vec<Series> = if info.active { Vec::new() } else { recorded };
        let interval = (info.interval_seconds.max(1.0) * 1000.0) as u32;
        let mut round_number = 0u32;
        spawn_local(async move {
            loop {
                if started.try_get_untracked() != Some(true) {
                    return;
                }
                let window = selected_interval();
                let streaming = || info.active && crate::live::is_fresh(2.0 * info.interval_seconds.max(1.0));
                if info.active && !streaming() && !history_busy.get_untracked() {
                    fetch_history(keys.clone(), window);
                    if round_number > 0 { refresh_inactive(); }
                }
                // With a stream, a new archived round refreshes the card and its charts together.
                if !streaming() && !cost_busy.get_untracked() && round_number % 15 == 0 {
                    fetch_costs(window);
                }
                round_number = round_number.wrapping_add(1);
                let mut series = charted.clone();
                for s in card_series(&discovery).into_iter().chain(graphs::CONTROLLER_FAULTS.iter().map(|id| Series::new(Unit::Controller, *id))).chain(extra_readings.get_untracked()) {
                    if !series.contains(&s) && dp_of(s.unit, s.id).is_some() {
                        series.push(s);
                    }
                }
                // every value of one round carries the time the round began, as the recorder stamps a round
                let round = now_seconds();
                for s in &series {
                    if started.try_get_untracked() != Some(true) {
                        return;
                    }
                    if streaming() && pushed_series.with_value(|keys| keys.contains(&s.key())) {
                        continue;
                    }
                    let previous_push = pushed_round.get_value();
                    let result = read(s.unit, s.id).await.map(|a| a.reading);
                    if !info.active && result.is_ok() && crate::state::cached_at(s.unit, s.id).is_none() {
                        let value = result.as_ref().ok().and_then(Reading::number);
                        ui_kit::charts::preserve_chart_focus();
                        let _ = live.try_update(|samples| append_live(samples, s.key(), round, value));
                    }
                    if pushed_round.try_get_value().flatten() == previous_push
                        || !pushed_series.try_with_value(|keys| keys.contains(&s.key())).unwrap_or(false) {
                        let _ = latest.try_update(|m| { m.insert(s.key(), result); });
                    }
                }
                if !info.active && round_number == 1 { let _ = first_live_round.try_set(false); }
                gloo_timers::future::TimeoutFuture::new(interval).await;
            }
        });
    });
    on_cleanup(move || {
        let _ = started.try_set(false);
        ui_kit::charts::forget_pointers();
    });

    let choose = move |span: f64, window: Option<(i64, i64)>| {
        if span != range.get_untracked() || window != past.get_untracked() {
            extrema_request.update_value(|id| *id = id.wrapping_add(1));
            daily.set(Bounds::new());
            pending_report.set_value(None);
            report.set(None);
            cost.set(None);
            displayed_window.set_value(None);
            history.set(None);
        }
        range.set(span);
        past.set(window);
        let interval = selected_interval();
        if matches!(recorder.get_untracked(), Some(Ok(info)) if info.active) && let Some(Ok(discovery)) = units() {
            let keys = recorded_series(Catalogue::embedded(), &discovery.enabled()).iter().map(Series::key).collect();
            fetch_history(keys, interval);
        }
        fetch_costs(interval);
    };

    let choose_custom = move |from: i64, to: i64| {
        custom.set((from, to));
        let end = zurich::midnight(to + 1);
        choose((end - zurich::midnight(from)) as f64, Some((end, now_seconds() as i64)));
    };

    // what the page still waits for (`Some(None)`) or failed on (`Some(Some(…))`): the parts, the
    // recorder and, with a recorder, the history; `None` when it can show its values
    let blocked = Memo::new(move |_| {
        match units() {
            None => return Some(None),
            Some(Err(failure)) => return Some(Some(failure)),
            Some(Ok(_)) => {}
        }
        match recorder.get() {
            None => Some(None),
            Some(Err(failure)) => Some(Some(failure)),
            Some(Ok(info)) if info.active => history.with(|h| match h {
                Some(Err(failure)) if failure.is_connection_loss() => None,
                Some(Err(failure)) => Some(Some(failure.clone())),
                _ => None,
            }),
            Some(Ok(_)) => None,
        }
    });

    // the points of the charts and where they come from
    let data = Memo::new(move |_| {
        let (Some(Ok(info)), Some(Ok(discovery))) = (recorder.get(), units()) else { return None };
        let now = now_seconds();
        if info.active {
            let answer = match history.get() {
                Some(Ok(answer)) => answer,
                Some(Err(failure)) if failure.is_connection_loss() => return Some((None, t("value.no_reading"))),
                _ => return Some((None, t("overview.history_loading"))),
            };
            let mut bounds = Bounds::new();
            let mut gaps = Gaps::new();
            let mut points: Points = answer
                .series
                .into_iter()
                .map(|(k, p)| {
                    for q in &p {
                        if let (Some(low), Some(high)) = (q.min, q.max) {
                            let entry = bounds.entry(k.clone()).or_insert((low, high));
                            entry.0 = entry.0.min(low);
                            entry.1 = entry.1.max(high);
                        }
                        // a reading without a value stays known as a gap
                        if q.v.is_none() {
                            gaps.entry(k.clone()).or_default().push(q.t);
                        }
                    }
                    (k, p.into_iter().filter_map(|q| q.v.map(|v| (q.t, v))).collect())
                })
                .collect();
            let source = if answer.resolution == "raw" { String::new() } else { t("overview.source_aggregate") };
            let (span, end) = displayed_window.get_value().unwrap_or((range.get(), now));
            report_readings.with(|r| {
                let keys: BTreeSet<_> = r.intervals.iter().flat_map(|(_, row)| row.keys()).collect();
                for key in keys {
                    for (at, row) in &r.intervals {
                        if let Some(value) = row.get(key) {
                            points.entry(key.clone()).or_default().push((*at as f64, *value));
                        } else {
                            gaps.entry(key.clone()).or_default().push(*at as f64);
                        }
                    }
                }
            });
            let data = Data { discovery, points, bounds, gaps, explicit_gaps: answer.explicit_gaps, from: end - span, to: end,
                report: report.get(), report_keys: report_keys.get() };
            Some((Some(latest.with_untracked(|values| data.with_derived(values))), source))
        } else {
            let from = opened.max(now - range.get());
            let (mut points, mut gaps) = live.get();
            for readings in points.values_mut() { readings.retain(|p| p.0 >= from); }
            for breaks in gaps.values_mut() { breaks.retain(|at| *at >= from); }
            let data = Data { discovery, points, bounds: Bounds::new(), gaps, explicit_gaps: false, from, to: now,
                report: None, report_keys: report_keys.get() };
            Some((Some(latest.with_untracked(|values| data.with_derived(values))), t("overview.source_live")))
        }
    });

    let has_report = Memo::new(move |_| report.with(Option::is_some));
    let show_energy_units = Memo::new(move |_| cost.with(|value| matches!(value, Some(Ok(c)) if !c.tariffs)));
    let report_tariffs = move || report.with(|current| current.as_ref().is_none_or(|report| report.tariffs));
    let charts_config = Memo::new(move |_| {
        let saved = layout();
        (saved.custom, saved.titles, saved.chart_series, saved.chart_x, saved.circuits, saved.unit_names, saved.display, saved.daily_extrema,
            (saved.feature_value, saved.feature_labels), saved.card_sums, saved.labels, level())
    });
    let templates = Memo::new_owning(move |_| {
        charts_config.track();
        let _ = ui_kit::text::language();
        let Some(Ok(discovery)) = units() else { return (Vec::new(), true) };
        let cost_in_kwh = if untrack(layout).card_display("cost") == CardDisplay::Distribution {
            !report_tariffs()
        } else {
            show_energy_units.get()
        };
        let cost_title = t(if cost_in_kwh { "overview.energy_today" } else { "overview.cost_today" });
        let mut skeleton = Data::empty(discovery.clone(), if has_report.get() { report.get_untracked() } else { None });
        skeleton.report_keys = report_keys.get();
        let mut cards = untrack(|| value_cards(&discovery, latest, daily, cost, cost_title, !cost_in_kwh,
            &skeleton.report_keys, report_readings));
        cards.extend(untrack(|| chart_cards(&skeleton, ChartPurpose::Template)));
        (cards, true)
    });
    let distribution_available = Callback::new(move |key: String| {
        let saved = layout();
        templates.with(|cards| cards.iter().find(|card| card.key == key).is_some_and(|card| {
            let keys = saved.chart_series.get(&key).unwrap_or(&card.series);
            let featured = saved.feature_value.get(&key).copied().unwrap_or(false);
            report_readings.with(|r| latest.with(|values| numeric_selection(keys, r, values)
                .is_none_or(|pie| !pie.slices.is_empty() || featured && pie.first.is_some() || saved.card_sum(&key) && pie.sum.is_some())))
        }))
    });
    // A chart control must stay mounted until the browser activates it on pointerup or Space keyup.
    // Keep collecting readings and paint them after the native click or cancellation.
    let pressed_details = StoredValue::new_local(None::<web_sys::Element>);
    let pinned_slot = StoredValue::new_local(None::<PressedChart>);
    let release_slot = move || {
        if let Some(Some(press)) = pinned_slot.try_update_value(Option::take) { press.release(); }
    };
    let deferred = StoredValue::new(false);
    let resume_drawings = Trigger::new();
    let deferred_alias = StoredValue::new(false);
    let resume_alias = Trigger::new();
    let editing_alias = || document().active_element().is_some_and(|element| element.matches(".overview [data-label-input]").unwrap_or(false));
    let after_edit = move || {
        if deferred_alias.try_get_value() == Some(true) {
            request_animation_frame(move || {
                if !editing_alias() && deferred_alias.try_update_value(std::mem::take) == Some(true) { resume_alias.notify(); }
            });
        }
    };
    let label_blur = window_event_listener(leptos::ev::focusout, move |_| after_edit());
    let label_focus = window_event_listener(leptos::ev::focusin, move |_| after_edit());
    let toolbar = NodeRef::<leptos::html::Div>::new();
    let hold_toolbar = move || {
        if let Some(header) = toolbar.get_untracked() {
            let style = web_sys::HtmlElement::style(&header);
            let _ = style.remove_property("--drag-header-height");
            let height = header.get_bounding_client_rect().height();
            let _ = style.set_property("--drag-header-height", &format!("{height}px"));
        }
    };
    let hold_summary = move |event: web_sys::PointerEvent| {
        if !event.is_primary() || event.button() != 0 { return; }
        let Some(target) = event.target().and_then(|target| target.dyn_into::<web_sys::Element>().ok()) else { return };
        if target.closest(".slot .board-grip").ok().flatten().is_some() {
            hold_toolbar();
            return;
        }
        let details = target.closest(CHART_CONTROL).ok().flatten();
        if let Some(details) = details {
            release_slot();
            if details.closest(".card-heading, .card-body").ok().flatten().is_some()
                && let Some(slot) = details.closest(".slot[data-plot]").ok().flatten()
                .and_then(|el| el.dyn_into::<web_sys::HtmlElement>().ok())
            {
                let document_point = PressedChart::position(&details);
                let _ = slot.set_attribute("data-chart-press", "");
                pinned_slot.set_value(Some(PressedChart { slot, control: details.clone(), document_point, shift: (0.0, 0.0), frame: None }));
                PressedChart::track(pinned_slot);
            }
            chart_press.set_value(Some(ChartPress::Pointer(event.pointer_id())));
            pressed_details.set_value(Some(details));
        }
    };
    let resume = move || {
        release_slot();
        if let Some(Some(details)) = pressed_details.try_update_value(Option::take) {
            if let Some(parent) = details.parent_element().and_then(|p| p.dyn_into::<web_sys::HtmlDetailsElement>().ok()) {
                ui_kit::charts::remember_disclosure(&parent);
            }
        }
        chart_press.set_value(None);
        let pending = pending_report.try_update_value(Option::take).flatten();
        let redraw = deferred.get_value();
        if pending.is_some() || redraw { ui_kit::charts::preserve_chart_focus(); }
        if let Some(latest) = pending { report.set(Some(latest)); }
        if redraw {
            deferred.set_value(false);
            resume_drawings.notify();
        }
    };
    let hold_space = move |event: web_sys::KeyboardEvent| {
        if event.key() == " " && !event.repeat() && event.target()
            .and_then(|target| target.dyn_into::<web_sys::Element>().ok())
            .is_some_and(|el| el.matches(CHART_CONTROL).unwrap_or(false)
                && el.matches("button, input[type=checkbox], summary").unwrap_or(false)) {
            chart_press.set_value(Some(ChartPress::Space));
        }
    };
    let finish_press = move |press| {
        if chart_press.get_value() == Some(press) {
            chart_press.set_value(Some(ChartPress::Released));
            request_animation_frame(move || {
                if chart_press.try_get_value() == Some(Some(ChartPress::Released)) { resume(); }
            });
        }
    };
    let finish_pointer = move |event: web_sys::PointerEvent| finish_press(ChartPress::Pointer(event.pointer_id()));
    let up = window_event_listener(leptos::ev::pointerup, finish_pointer);
    let cancel = window_event_listener(leptos::ev::pointercancel, finish_pointer);
    let key_up = window_event_listener(leptos::ev::keyup, move |event| {
        if event.key() == " " { finish_press(ChartPress::Space); }
    });
    let blur = window_event_listener(leptos::ev::blur, move |_| resume());
    let resize = window_event_listener(leptos::ev::resize, move |_| {
        if toolbar.get_untracked().is_some_and(|header|
            header.closest(".overview:has(.slot[data-dragging])").ok().flatten().is_some()) {
            hold_toolbar();
        }
    });
    on_cleanup(move || { up.remove(); cancel.remove(); key_up.remove(); blur.remove(); resize.remove(); label_blur.remove(); label_focus.remove(); });
    // Prepare the series once per history update. Each card picks its own drawing
    // from this index; its ResizeObserver independently measures the space available.
    let drawings = Memo::new_owning(move |previous| {
        let _ = level();
        resume_drawings.track();
        charts_config.track();
        let _ = ui_kit::text::language();
        let _ = crate::userview::together_k();
        data.track();
        resume_alias.track();
        if editing_alias() && let Some(views) = previous {
            deferred_alias.set_value(true);
            return (views, false);
        }
        if chart_press.get_value().is_some() && let Some(views) = previous {
            deferred.set_value(true);
            return (views, false);
        }
        let views = data.with_untracked(|result| {
            let readings = result.as_ref()?.0.as_ref()?;
            let saved = untrack(layout);
            let mut views = untrack(|| chart_cards(readings, ChartPurpose::Drawing)).into_iter()
                .map(|card| (card.key, card.view)).collect::<BTreeMap<_, _>>();
            templates.with(|cards| {
                for card in cards {
                    let display = saved.card_display(&card.key);
                    let keys = saved.chart_series.get(&card.key).unwrap_or(&card.series);
                    if display == CardDisplay::Distribution {
                        let title = saved.titles.get(&card.key).unwrap_or(&card.name).clone();
                        let pie = report_readings.with(|r| latest.with(|values| numeric_selection(keys, r, values)));
                        let empty = t(if pie.is_none() && !keys.is_empty() { "ui.chart.pie_incompatible" } else { "energy.no_distribution_shares" });
                        let mut pie = pie.unwrap_or_default();
                        let sum_feature = saved.card_sum_feature(&card.key);
                        let sum = saved.card_sum(&card.key).then_some(pie.sum).flatten().map(|value| (t("energy.total"), value));
                        let featured = (saved.feature_value.get(&card.key).copied().unwrap_or(false) && !sum_feature).then_some(pie.first).flatten();
                        let featured_key = featured.as_ref().and_then(|_| keys.first().cloned());
                        if let Some(key) = &featured_key {
                            pie.slices.retain(|slice| slice.label_key.as_ref() != Some(key));
                        }
                        let show_label = saved.card_feature_label(&card.key);
                        let key = card.key.clone();
                        let drawing = ViewFn::from(move || view! {
                            <PieChart chart=key.clone() title=title.clone() unit=pie.unit.clone() slices=pie.slices.clone()
                                featured=featured.clone() featured_label_key=featured_key.clone() empty=empty.clone()
                                sum=sum.clone() sum_feature=sum_feature show_feature_label=show_label />
                        }.into_any());
                        views.insert(card.key.clone(), drawing);
                        continue;
                    }
                    if views.contains_key(&card.key) || display != CardDisplay::History { continue; }
                    let title = saved.titles.get(&card.key).unwrap_or(&card.name).clone();
                    let x = saved.chart_x(&card.key, card.x_series.as_deref());
                    let drawing = untrack(|| selected_chart(readings, keys, x.as_deref(), title, card.key.clone()));
                    views.insert(card.key.clone(), drawing);
                }
            });
            Some(views)
        });
        (views, true)
    });
    let visible_cards = Memo::new(move |_| {
        let saved = layout();
        templates.with(|cards| cards.iter().filter(|card| {
            if saved.card_display(&card.key) == CardDisplay::Distribution { return true; }
            let keys = saved.chart_series.get(&card.key).unwrap_or(&card.series);
            if keys.is_empty() { return true; }
            if saved.card_display(&card.key) == CardDisplay::History {
                let loaded = !first_live_round.get() || matches!(recorder.get(), Some(Ok(info)) if info.active);
                if loaded && let Some(available) = data.with(|answer| {
                    let readings = answer.as_ref()?.0.as_ref()?;
                    let x = saved.chart_x(&card.key, card.x_series.as_deref());
                    Some(x.as_deref().is_none_or(|key| readings.has_values(key))
                        && keys.iter().any(|key| readings.has_values(key)))
                }) {
                    return available;
                }
            }
            keys.iter().any(|key| Series::parse(key).is_none_or(|s| {
                let at = inactive.with(|entries| entries.get(key).copied());
                !crate::status::confirmed_inactive(s.unit, s.id, at)
                    && latest.with(|values| value_text(values, s.unit, s.id).is_some())
            }))
        }).map(|card| card.key.clone()).collect::<BTreeSet<_>>())
    });
    let cards = Memo::new_owning(move |previous| {
        let saved = layout();
        let visible = visible_cards.get();
        templates.track();
        resume_alias.track();
        if editing_alias() && let Some(cards) = previous {
            deferred_alias.set_value(true);
            return (cards, false);
        }
        ui_kit::charts::preserve_chart_focus();
        let mut cards = templates.get();
        cards.retain(|card| visible.contains(&card.key));
        for card in &mut cards {
            let key = card.key.clone();
            if saved.card_display(&key) != CardDisplay::Values {
                card.view = ViewFn::from(move || {
                    let key = key.clone();
                    (move || match drawings.with(|views| views.as_ref().map(|cards| cards.get(&key).cloned())) {
                        Some(Some(view)) => view.run(),
                        Some(None) => ui_kit::charts::card_table(view! { <p class="empty">{t("ui.chart.no_data")}</p> }.into_any()),
                        None => view! {
                            <p class="message info chart-history-loading" role="status">{t("overview.history_loading")}</p>
                            {ui_kit::charts::card_table(view! { <p role="status">{t("overview.history_loading")}</p> }.into_any())}
                        }.into_any(),
                    }).into_any()
                });
            } else if key.starts_with("chart:") || key.starts_with("custom:") {
                let keys = saved.chart_series.get(&key).unwrap_or(&card.series);
                card.view = selected_values(keys, latest, report_readings, saved.card_daily_extrema(&key).then_some(daily), saved.card_feature(&key, keys.len() == 1),
                    saved.card_sum(&key), saved.card_sum_feature(&key), saved.card_feature_label(&key));
            }
        }
        (cards, true)
    });
    let default_keys = Signal::derive(move || match units() {
        Some(Ok(discovery)) => defaults(&discovery, level()),
        _ => Vec::new(),
    });
    let missing_history = Memo::new(move |_| data.with(|answer| answer.as_ref().and_then(|(data, _)| data.as_ref())
        .map(|data| missing_series(&data.points)).unwrap_or_default()));
    let daily_keys = Memo::new(move |_| {
        let saved = layout();
        let visible = default_keys.get().into_iter().chain(saved.added.iter().cloned())
            .chain(saved.custom.keys().cloned()).collect::<BTreeSet<_>>();
        templates.with(|cards| cards.iter()
            .filter(|c| visible.contains(&c.key) && !saved.hidden.contains(&c.key)
                && saved.card_display(&c.key) == CardDisplay::Values && saved.card_daily_extrema(&c.key))
            .flat_map(|c| saved.chart_series.get(&c.key).unwrap_or(&c.series))
            .flat_map(|key| source_parts(key)).filter(|s| measurement_extrema(*s)).map(|s| s.key()).collect::<BTreeSet<_>>())
    });
    Effect::new(move |_| {
        let keys = daily_keys.get();
        range.track();
        past.track();
        selected_span.track();
        custom.track();
        let Some(Ok(info)) = recorder.get() else { return };
        let id = extrema_request.get_value().wrapping_add(1);
        extrema_request.set_value(id);
        if keys.is_empty() { daily.set(Bounds::new()); return; }
        let (from, to) = selected_interval();
        if info.active {
            generation.track();
            spawn_local(async move {
                let keys = keys.into_iter().collect::<Vec<_>>();
                let answer = read_history(&keys, from, to, true).await;
                if extrema_request.try_get_value() == Some(id) {
                    let bounds = answer.map(|answer| recorded_extrema(&answer, from as f64, to as f64)).unwrap_or_default();
                    let _ = daily.try_set(bounds);
                }
            });
        } else {
            let ranges = live.with(|(points, _)| {
                let samples: Points = keys.iter().filter_map(|key| Some((key.clone(), points.get(key)?.iter()
                    .filter(|p| p.0 >= from as f64 && p.0 < to as f64).copied().collect()))).collect();
                let mut bounds = samples.iter().filter_map(|(key, values)| {
                    extrema(values.iter().map(|p| (p.1, p.1))).map(|range| (key.clone(), range))
                }).collect();
                pump_extrema(&mut bounds, &samples);
                bounds
            });
            daily.set(ranges);
        }
    });
    let missing_values = Memo::new(move |_| {
        let mut missing = missing_history.get();
        latest.with(|values| {
            for (key, reading) in values {
                match reading {
                    Ok(value @ Reading::Value { .. }) => {
                        if Series::parse(key).zip(value.number()).is_some_and(|(s, number)| crate::status::inactive_indicator(s.unit, s.id, number)) {
                            missing.insert(key.clone());
                        } else {
                            missing.remove(key);
                        }
                    }
                    Ok(Reading::Missing { .. } | Reading::Invalid { .. }) => { missing.insert(key.clone()); }
                    Err(failure) if failure.code() == "device_not_available" => { missing.insert(key.clone()); }
                    Err(_) => {}
                }
            }
        });
        missing
    });
    let options = Memo::new(move |_| match units() {
        Some(Ok(discovery)) => missing_history.with(|missing| latest.with(|values| inactive.with(|inventory| data.with(|answer| {
            let history = answer.as_ref().and_then(|(data, _)| data.as_ref());
            let mut rows = series_options(recorded_series(Catalogue::embedded(), &discovery.enabled()), missing, values, inventory, history);
            rows.extend(derived_options(&discovery, values, history));
            rows.extend(report_readings.with(|r| report_options(r, &discovery)));
            rows
        })))),
        _ => Vec::new(),
    });
    let value_options = Memo::new(move |_| match units() {
        Some(Ok(discovery)) => missing_values.with(|missing| latest.with(|values| inactive.with(|inventory| {
            let mut rows = series_options(value_parts(&discovery).into_iter().flat_map(|u|
                Catalogue::embedded().datapoints_of(u).map(move |dp| Series::new(u, dp.id))), missing, values, inventory, None);
            rows.extend(derived_options(&discovery, values, None));
            rows.extend(report_readings.with(|r| report_options(r, &discovery)));
            rows
        }))),
        _ => Vec::new(),
    });

    let source = move || data.with(|value| value.as_ref().map(|(_, label)| label.clone()).filter(|label| !label.is_empty()));
    let active = move || matches!(recorder.get(), Some(Ok(info)) if info.active);

    let body = move || match blocked.get() {
        Some(None) => view! { <p class="message info" role="status">{t("overview.loading")}</p> }.into_any(),
        Some(Some(failure)) => view! { <ErrorBox failure=failure /> }.into_any(),
        None => view! {
            <Board rows=Signal::derive(rows) cards=cards.into() defaults=default_keys adding=adding series=options value_series=value_options on_preview=preview
                distribution=Callback::new(|_: String| true)
                distribution_available=distribution_available
                title_format=Callback::new(crate::format::dashboard_title) />
        }
        .into_any(),
    };

    view! {
        <section class="overview" data-first-live-round=move || (!active() && first_live_round.get()).then_some("") on:pointerdown=hold_summary on:keydown=hold_space>
            <div class="page-head" node_ref=toolbar>
                <h1>{move || t("overview.title")}</h1>
                <div class="board-tools">
                <button type="button" class="chart-add" data-board-action="add" disabled=move || !matches!(units(), Some(Ok(_)))
                    aria-label=move || t("ui.board.add_tile") title=move || t("ui.board.add_tile") on:click=move |_| adding.set(true)>{icon(Icon::Plus)}</button>
                </div>
                {move || active().then(|| crate::period::period_control(
                    selected_span,
                    move |span| {
                        let previous = selected_span.get_untracked();
                        selected_span.set(span);
                        if let Some(days) = span.days() {
                            let window = if previous == Span::Range {
                                let last = custom.get_untracked().1;
                                (last < current_day.get_untracked()).then(|| (zurich::midnight(last + 1) - 1, now_seconds() as i64))
                            } else { past.get_untracked() };
                            choose((days * zurich::DAY) as f64, window);
                        } else {
                            let (from, to) = custom.get_untracked();
                            choose_custom(from, to);
                        }
                    },
                    move || if selected_span.get() == Span::Range { custom.get().1 } else {
                        past.get().map_or_else(|| current_day.get(), |(end, _)| zurich::local_day(end))
                    },
                    move |direction| {
                        if selected_span.get_untracked() == Span::Range {
                            let (from, to) = custom.get_untracked();
                            let offset = direction * (to - from + 1);
                            return choose_custom(from + offset, to + offset);
                        }
                        let span = range.get_untracked();
                        let now = now_seconds() as i64;
                        let (end, live) = past.get_untracked().unwrap_or((now, now));
                        let last = zurich::local_day(end);
                        let next = if end + 1 == zurich::midnight(last + 1) {
                            zurich::midnight(last + 1 + direction * (span as i64 / zurich::DAY)) - 1
                        } else { end + direction * span as i64 };
                        choose(span, (next < live).then_some((next, live)));
                    },
                    move || if selected_span.get_untracked() == Span::Range {
                        let (from, to) = custom.get_untracked();
                        let today = current_day.get_untracked();
                        choose_custom(today - (to - from), today);
                    } else { choose(range.get_untracked(), None) },
                    move |day| {
                        let today = current_day.get_untracked();
                        let day = day.min(today);
                        if selected_span.get_untracked() == Span::Range {
                            let (from, to) = custom.get_untracked();
                            return choose_custom(day - (to - from), day);
                        }
                        let end = zurich::midnight(day + 1) - 1;
                        choose(range.get_untracked(), (day != today).then(|| (end, now_seconds() as i64)));
                    },
                    move || selected_span.get() != Span::Range && past.get().is_none(),
                    custom, choose_custom,
                ))}

                {move || source().map(|label| view! { <p class="source" data-recorder=if active() { "active" } else { "inactive" }>{label}</p> })}
            </div>
            <Alarm />
            {body}
        </section>
    }
}
