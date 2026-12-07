//! The overview: the answers to the daily questions first (is everything in order, is it warm
//! enough, what does it cost, what can I do), then the charts of the recorded history or, without a
//! recorder, of the values sampled since the page opened. Every card comes from the catalogue of
//! this page; ui-kit arranges them by the default of the level and the changes of the user.

use crate::energy::consumer_label;
use crate::format::{datapoint_name, day_label, local_day, now_seconds, number, option_label, unit_href, unit_name, with_unit};
use crate::state::{Discovery, Failure, get, read, t, tf, units, url};
use crate::widgets::{ErrorBox, Help};
use catalogue::energy::{Report, zurich};
use catalogue::graphs::{self, Counter, Series, counter_parts, counter_value, recorded_series};
use catalogue::{Catalogue, Reading, Unit, UnitKind, shift};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::sync::Arc;
use ui_kit::board::{Board, Card, Row, SeriesOption};
use ui_kit::charts::{BarChart, Line, LineChart, Scatter, Segment, Stack, StackedBarChart, Timeline, TimelineRow, Together, pair, unchanged_with_source};
use ui_kit::icons::{Icon, icon};
use ui_kit::text::abbreviated;
use ui_kit::view::{Level, Size, count_visit, layout, level, set_level, stored};
use wasm_bindgen::JsCast;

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

#[derive(Clone, Debug, Deserialize, PartialEq)]
struct ReportAnswer {
    active: bool,
    #[serde(default)]
    report: Option<Report>,
}

type Points = BTreeMap<String, Vec<(f64, f64)>>;
/// The lowest minimum and the highest maximum of the averages of each series.
type Bounds = BTreeMap<String, (f64, f64)>;
type Latest = BTreeMap<String, Result<Reading, Failure>>;

const RANGES: [(f64, &str); 4] = [(86400.0, "range.day"), (7.0 * 86400.0, "range.week"), (30.0 * 86400.0, "range.month"), (365.0 * 86400.0, "range.year")];

/// The visits of the overview during which the line that offers the levels stands.
const LEVEL_HINT_VISITS: u32 = 5;

fn key(unit: Unit, id: u32) -> String {
    Series::new(unit, id).key()
}

fn dp_of(unit: Unit, id: u32) -> Option<&'static catalogue::Datapoint> {
    Catalogue::embedded().find(unit, id)
}

fn label_of(unit: Unit, id: u32) -> String {
    dp_of(unit, id).map(datapoint_name).unwrap_or_default()
}

/// The datapoints of the cards of the current values, in their order; the heat pump alarm feeds
/// the status of the header and the fault banner.
fn card_series(discovery: &Discovery) -> Vec<Series> {
    let enabled = discovery.enabled();
    let mut series = vec![Series::new(Unit::Controller, graphs::OUTDOOR)];
    for u in enabled.iter().filter(|u| u.kind() == UnitKind::Circuit) {
        series.extend([graphs::FLOW, graphs::CIRCUIT_SETPOINTS[0]].iter().chain(graphs::CIRCUIT_STATUS.iter()).map(|id| Series::new(*u, *id)));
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

/// The series of the added value cards (`value:<series>`).
fn added_series() -> Vec<Series> {
    layout().added.iter().filter_map(|k| k.strip_prefix("value:")).filter_map(Series::parse).filter(|s| dp_of(s.unit, s.id).is_some()).collect()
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

fn counter_series(points: &Points, unit: Unit, counter: Counter) -> Vec<(f64, f64)> {
    let parts = counter_parts(Catalogue::embedded(), unit, counter);
    let Some((first, _)) = parts.first() else { return Vec::new() };
    let times: Vec<f64> = points.get(&key(unit, *first)).map(|p| p.iter().map(|q| q.0).collect()).unwrap_or_default();
    times
        .into_iter()
        .filter_map(|t| {
            let value_at = |id: u32| points.get(&key(unit, id)).and_then(|p| p.iter().find(|q| (q.0 - t).abs() <= 120.0)).map(|q| q.1);
            counter_value(&parts, value_at).map(|v| (t, v))
        })
        .collect()
}

/// The segments of a state: each reading holds until the next reading, or until a recorded gap
/// (`gaps`) comes first. The last reading holds until `end` only where `end` lies within three
/// typical steps of it; otherwise it holds for one typical step, so no state is drawn through
/// time without readings. A single reading, without a step, holds until `end`, so it stays in
/// the drawing and the table; it never counts as unchanged (`TimelineRow::readings`).
fn segments(points: &[(f64, f64)], gaps: &[f64], end: f64, label: impl Fn(i64) -> String, slot: impl Fn(i64) -> usize) -> Vec<Segment> {
    let step = {
        let mut steps: Vec<f64> = points.windows(2).map(|w| w[1].0 - w[0].0).filter(|d| *d > 0.0).collect();
        steps.sort_by(|a, b| a.total_cmp(b));
        steps.get(steps.len() / 2).copied()
    };
    let mut out: Vec<Segment> = Vec::new();
    for (i, (t, v)) in points.iter().enumerate() {
        let value = *v as i64;
        let next = match points.get(i + 1) {
            Some(p) => p.0,
            None => match step {
                Some(step) if end - t > 3.0 * step => t + step,
                Some(_) | None => end,
            },
        };
        let gap = gaps.iter().copied().filter(|g| g > t && *g < next).fold(f64::INFINITY, f64::min);
        let to = next.min(gap);
        if to <= *t {
            continue;
        }
        match out.last_mut() {
            Some(last) if last.label == label(value) && (t - last.to).abs() < 1e-6 => last.to = to,
            _ => out.push(Segment { from: *t, to, slot: slot(value), label: label(value) }),
        }
    }
    out
}

fn state_row(points: &Points, gaps: &Gaps, unit: Unit, id: u32, end: f64, prefix: Option<String>) -> Option<TimelineRow> {
    let dp = dp_of(unit, id)?;
    let values = points.get(&key(unit, id))?;
    let gaps: &[f64] = gaps.get(&key(unit, id)).map(Vec::as_slice).unwrap_or_default();
    let options: Vec<i64> = dp.options().into_iter().map(|(k, _)| k).collect();
    let label = |v: i64| {
        if id == graphs::ALARM {
            if v == 0 { t("alarm.none") } else { tf("alarm.number", &[("number", v.to_string())]) }
        } else if dp.labels.is_none() && (v == 0 || v == 1) {
            // the recorder stores a boolean as 0 or 1; the chart and its table read it as the user does
            crate::format::boolean_text(dp, v == 1)
        } else {
            option_label(dp, v)
        }
    };
    let slot = |v: i64| options.iter().position(|o| *o == v).map(|p| p % 8 + 1).unwrap_or(if v == 0 { 1 } else { 8 });
    let name = datapoint_name(dp);
    Some(TimelineRow { label: prefix.map(|p| format!("{p} · {name}")).unwrap_or(name), segments: segments(values, gaps, end, label, slot), readings: values.len() })
}

fn reading_of(latest: &Latest, unit: Unit, id: u32) -> Option<f64> {
    latest.get(&key(unit, id)).and_then(|r| r.as_ref().ok()).and_then(Reading::number)
}

/// The text of a current value for a card, and its state; `None` where the device refuses the
/// datapoint, which then has no row (the page «Fehler» lists it).
fn value_text(latest: &Latest, unit: Unit, id: u32) -> Option<(String, &'static str, Option<String>)> {
    let dp = dp_of(unit, id)?;
    match latest.get(&key(unit, id)) {
        None => Some((t("value.loading"), "loading", None)),
        Some(Err(failure)) if crate::format::is_refused(failure) => None,
        Some(Err(failure)) => Some((t("value.unavailable"), "error", Some(crate::format::failure_text(failure)))),
        Some(Ok(reading)) => {
            let (text, note, state) = crate::format::tile_text(dp, reading);
            // the shift reads with its sign, as on the page «Raumtemperatur»
            let text = reading.number().filter(|_| id == shift::HEATING).map_or(text, |v| crate::format::signed_text(dp, v));
            Some((text, state, note))
        }
    }
}

/// The worst state of a card's values.
fn worst(states: &[&'static str]) -> &'static str {
    ["error", "warning", "loading"].into_iter().find(|s| states.contains(s)).unwrap_or("ok")
}

/// What a card with one figure shows now: its value, its state and its context line.
type FigureBody = Arc<dyn Fn() -> (String, &'static str, Option<String>) + Send + Sync>;
/// What a card of rows shows now: name, value and plain line of each row, and its state.
type RowsBody = Arc<dyn Fn() -> (Vec<(String, String, Option<String>)>, &'static str) + Send + Sync>;

/// The title of a card (a link where it has a page) with its help, drawn once: only the values
/// below it follow the readings, so an open help stays open.
fn card_header(symbol: Icon, title: String, href: Option<String>, help: Option<(String, Option<Unit>)>) -> AnyView {
    let help_name = title.clone();
    view! {
        <header>
            <span class="metric-symbol" aria-hidden="true">{icon(symbol)}</span>
            <h3>{match href { Some(href) => view! { <a href=href>{abbreviated(&title)}</a> }.into_any(), None => abbreviated(&title) }}</h3>
            {help.map(|(key, unit)| match unit {
                Some(unit) => view! { <Help text_key=key name=Signal::derive(move || help_name.clone()) unit=unit /> }.into_any(),
                None => view! { <Help text_key=key name=Signal::derive(move || help_name.clone()) /> }.into_any(),
            })}
        </header>
    }
    .into_any()
}

/// Keep the quantity together when an incomplete reading also carries a qualification.
fn metric_value(value: &str) -> AnyView {
    let currency_first = value.starts_with("CHF ") || value.starts_with("CHF\u{a0}");
    if !currency_first && !value.trim_start_matches(['+', '-', '−']).starts_with(|c: char| c.is_ascii_digit()) {
        return abbreviated(value);
    }
    let qualifier = format!(" {}", t("energy.partial_short"));
    let quantity = value.strip_suffix(&qualifier).unwrap_or(value);
    let suffix = value[quantity.len()..].to_owned();
    let unit_at = quantity.find(|c: char| c.is_alphabetic() || matches!(c, '°' | '%'));
    let reading = match unit_at {
        Some(0) if currency_first => view! {
            <span class="metric-unit">{abbreviated("CHF")}</span>{quantity[3..].to_owned()}
        }.into_any(),
        Some(at) if at > 0 => view! {
            {quantity[..at].to_owned()}<span class="metric-unit">{abbreviated(&quantity[at..])}</span>
        }.into_any(),
        _ => abbreviated(quantity),
    };
    view! { <span class="metric-quantity">{reading}</span>{suffix} }.into_any()
}

/// A card with one figure: its title, help, value and context line.
fn figure_card(symbol: Icon, title: String, href: Option<String>, help: Option<(String, Option<Unit>)>, body: FigureBody) -> AnyView {
    let shown = Memo::new(move |_| body());
    view! {
        <article class="card figure" data-state=move || shown.get().1>
            {card_header(symbol, title, href, help)}
            <p class="value">{move || metric_value(&shown.get().0)}</p>
            {move || shown.get().2.map(|c| view! { <p class="context">{abbreviated(&c)}</p> })}
        </article>
    }
    .into_any()
}

/// A card of rows: name and value of each datapoint the device offers, and at most one action.
fn rows_card(class: &'static str, symbol: Icon, title: String, href: Option<String>, help: Option<(String, Option<Unit>)>, body: RowsBody, action: Option<AnyView>) -> AnyView {
    let shown = Memo::new(move |_| body());
    view! {
        <article class=format!("card {class}") data-state=move || shown.get().1>
            {card_header(symbol, title, href, help)}
            <dl>
                {move || {
                    shown
                        .get()
                        .0
                        .into_iter()
                        .map(|(name, value, small)| view! {
                            <div class="metric-pair"><dt>{abbreviated(&name)}</dt><dd>{metric_value(&value)}{small.map(|s| view! { <small>{abbreviated(&s)}</small> })}</dd></div>
                        })
                        .collect_view()
                }}
            </dl>
            {action.map(|a| view! { <p class="actions">{a}</p> })}
        </article>
    }
    .into_any()
}

/// The energy and the cost from a local midnight up to a time, from the reports of 24 hours that
/// end at that time (`/api/energy/report?until=`): their hours are cut exactly at that time, so
/// nothing after it counts. Each hour adds its recorded amount, the estimate of its gaps and its
/// fixed fees.
#[derive(Clone, Debug, Default, PartialEq)]
struct Elapsed {
    tariffs: bool,
    chf: f64,
    kwh: f64,
    /// CHF and kWh by consumer.
    consumers: BTreeMap<String, (f64, f64)>,
    /// A price is missing for part of the time: the costs leave it out (as «unvollständig» on
    /// the page «Energiekosten»).
    incomplete: bool,
    /// Time before the first tariff period counts with that period's prices, from this day.
    assumed_from: Option<String>,
}

impl Elapsed {
    /// Adds the hours of `report` that start at `start` or later and before `end`.
    fn add(&mut self, report: &Report, start: i64, end: i64) {
        self.tariffs = report.tariffs;
        for row in report.rows.iter().filter(|r| r.start >= start && r.start < end) {
            // the estimate of the time before the cutoff only: a forecast after it stays out
            let spread = row.projected_seconds + row.forecast_seconds;
            let past = if spread > 0 { row.projected_seconds as f64 / spread as f64 } else { 1.0 };
            self.chf += row.chf + row.projected_chf * past;
            self.kwh += row.kwh + row.projected_kwh * past;
            for (code, cost) in &row.consumers {
                let entry = self.consumers.entry(code.clone()).or_default();
                entry.0 += cost.chf + cost.projected_chf * past;
                entry.1 += cost.kwh + cost.projected_kwh * past;
            }
            self.incomplete |= row.partial || row.untariffed_kwh > 0.0 || row.projected_untariffed_kwh * past > 0.0;
            if row.assumed {
                self.assumed_from = report.assumed_from.clone().or(self.assumed_from.take());
            }
        }
    }
}

/// Sums the hours from the local midnight `start` up to `until`, one report of 24 hours after the
/// other back from `until`, so a day of 25 hours counts whole as well.
async fn elapsed_since(start: i64, until: i64) -> Result<Elapsed, String> {
    let mut sum = Elapsed::default();
    let mut end = until;
    loop {
        let answer = get::<ReportAnswer>(&format!("/api/energy/report?until={end}")).await.map_err(|f| crate::format::failure_text(&f))?;
        let report = match answer {
            ReportAnswer { active: false, .. } => return Err(t("energy.inactive_no_database")),
            ReportAnswer { report: None, .. } => return Err(t("energy.no_data")),
            ReportAnswer { report: Some(r), .. } => r,
        };
        sum.add(&report, start, end);
        end -= zurich::DAY;
        if end <= start {
            return Ok(sum);
        }
    }
}

/// The cost card: today until now and yesterday until the same Swiss clock time, by consumer.
#[derive(Clone, Debug, PartialEq)]
struct CostToday {
    /// The time the estimate runs until.
    at: f64,
    /// How the clock time of `at` existed yesterday: a time the clock skipped compares with
    /// 03:00, a time it showed twice with the first one.
    clock: zurich::Clock,
    tariffs: bool,
    today: f64,
    yesterday: f64,
    /// The consumers with the largest share of today, largest first.
    largest: Vec<(String, f64)>,
    incomplete: bool,
    assumed_from: Option<String>,
}

async fn cost_today(now: i64) -> Result<CostToday, String> {
    let today_start = zurich::midnight(zurich::local_day(now));
    let today = elapsed_since(today_start, now).await?;
    let (cutoff, clock) = zurich::yesterday_at_clock(now);
    let yesterday = elapsed_since(zurich::midnight(zurich::local_day(now) - 1), cutoff).await?;
    let pick = |(chf, kwh): (f64, f64)| if today.tariffs { chf } else { kwh };
    let mut largest: Vec<(String, f64)> = today.consumers.iter().map(|(code, v)| (code.clone(), pick(*v))).filter(|(_, v)| *v > 0.0).collect();
    largest.sort_by(|a, b| b.1.total_cmp(&a.1));
    largest.truncate(2);
    Ok(CostToday {
        at: now as f64,
        clock,
        tariffs: today.tariffs,
        today: pick((today.chf, today.kwh)),
        yesterday: pick((yesterday.chf, yesterday.kwh)),
        largest,
        incomplete: today.tariffs && (today.incomplete || yesterday.incomplete),
        assumed_from: today.assumed_from.or(yesterday.assumed_from),
    })
}

/// The energy or the cost per day of a report as the stacks of the page «Energiekosten»: each
/// consumer's recorded amount, the fixed fees no consumer carries, and the projection of each on top.
fn per_day(report: &Report, money: bool) -> (Vec<String>, Vec<Stack>) {
    let labels: Vec<String> = report.rows.iter().map(|r| day_label(&r.label)).collect();
    let (cost, energy) = crate::energy::report_stacks(report);
    (labels, if money { cost } else { energy })
}

/// The short name of a series at the end of its line.
fn short_of(unit: Unit, id: u32) -> String {
    let key = match (unit.kind(), id) {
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
    t(key)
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
}

impl Data {
    fn line(&self, unit: Unit, id: u32, prefix: &str, slot: usize) -> Line {
        let k = key(unit, id);
        Line {
            key: k.clone(),
            label: format!("{prefix}{}", label_of(unit, id)),
            short: format!("{prefix}{}", short_of(unit, id)),
            slot,
            points: self.points.get(&k).cloned().unwrap_or_default(),
            bounds: self.bounds.get(&k).copied(),
            default_off: false,
            gaps: self.gaps.get(&k).cloned().unwrap_or_default(),
            explicit_gaps: self.explicit_gaps,
        }
    }

    fn unchanged(&self, unit: Unit, id: u32) -> Option<f64> {
        let k = key(unit, id);
        let points = self.points.get(&k)?;
        let gaps: &[f64] = self.gaps.get(&k).map(Vec::as_slice).unwrap_or_default();
        unchanged_with_source(points, self.bounds.get(&k).copied(), gaps, self.from, self.to, self.explicit_gaps).then(|| points.last().map(|p| p.1)).flatten()
    }
}

/// The ratio is undefined when either power reading is missing or the heat pump draws no electricity.
fn cop_line(key: String, heating: &Line, electrical: &Line) -> Line {
    let mut line = Line::new(key, t("chart.cop"), t("short.cop"), 3, Vec::new());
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
    line.gaps.sort_unstable_by(f64::total_cmp);
    line.gaps.dedup();
    line
}

/// Keep the first failed reading after each valid run, including while the browser has no database history.
fn append_live((points, gaps): &mut (Points, Gaps), key: String, time: f64, value: Option<f64>) {
    if let Some(v) = value {
        points.entry(key).or_default().push((time, v));
    } else if let Some(&(last, _)) = points.get(&key).and_then(|series| series.last()) {
        let breaks = gaps.entry(key).or_default();
        if breaks.last().is_none_or(|at| *at < last) { breaks.push(time); }
    }
}

#[cfg(test)]
mod power_tests {
    use super::*;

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
    fn f30_live_gaps_survive_without_a_history_database() {
        let mut samples = (Points::new(), Gaps::new());
        for (time, value) in [(0.0, None), (3.0, Some(20.0)), (6.0, None), (9.0, None), (12.0, Some(21.0)), (15.0, None)] {
            append_live(&mut samples, "flow".into(), time, value);
        }
        assert_eq!(samples.0["flow"], [(3.0, 20.0), (12.0, 21.0)]);
        assert_eq!(samples.1["flow"], [6.0, 15.0]);
    }
}

/// The chart cards of the overview, the own charts of the user included. Each card draws its
/// chart when the board shows it, from the data of its data.
fn chart_cards(data: &Data, expert: bool) -> Vec<Card> {
    let enabled = data.discovery.enabled();
    let circuits: Vec<Unit> = enabled.iter().copied().filter(|u| u.kind() == UnitKind::Circuit).collect();
    let pumps: Vec<Unit> = enabled.iter().copied().filter(|u| u.kind() == UnitKind::HeatPump).collect();
    let prefix = |u: Unit| if pumps.len() > 1 { format!("{} · ", unit_name(u)) } else { String::new() };
    let mut cards: Vec<Card> = Vec::new();
    let detail = t("board.detail_chart");
    let mut chart = |key: String, row: &'static str, name: String, size: Size, view: ViewFn| {
        cards.push(Card { key, row, name, detail: detail.clone(), size, view });
    };
    let range = (data.from, data.to);
    let line_chart = move |title: String, unit: String, lines: Vec<Line>, note: Option<String>, key: String, together: Vec<Together>, facts: Vec<(String, String)>| {
        ViewFn::from(move || {
            let (title, unit, lines, key, together, facts) = (title.clone(), unit.clone(), lines.clone(), key.clone(), together.clone(), facts.clone());
            match note.clone() {
                Some(note) => view! { <LineChart title=title unit=unit lines=lines note=note chart=key together=together facts=facts series_open=expert range=range /> }.into_any(),
                None => view! { <LineChart title=title unit=unit lines=lines chart=key together=together facts=facts series_open=expert range=range /> }.into_any(),
            }
        })
    };
    let together_k = crate::userview::together_k();

    let mut outdoor = vec![data.line(Unit::Controller, graphs::OUTDOOR, "", 1)];
    for (i, u) in pumps.iter().enumerate() {
        outdoor.push(data.line(*u, graphs::CONDENSER_IN, &prefix(*u), 2 + 2 * i));
        outdoor.push(data.line(*u, graphs::CONDENSER_OUT, &prefix(*u), 3 + 2 * i));
    }
    let title = t("chart.outdoor_heat_pump");
    chart("chart:outdoor".into(), "temperatures", title.clone(), Size::Medium, line_chart(title, "°C".into(), outdoor, None, "chart:outdoor".into(), Vec::new(), Vec::new()));

    for c in &circuits {
        let mut lines = vec![data.line(*c, graphs::FLOW, "", 1), data.line(*c, graphs::RETURN, "", 2)];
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
                data.unchanged(*c, *id).map(|v| format!("{} {}", datapoint_name(dp), with_unit(v, dp.unit.as_deref())))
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
                        ("name", datapoint_name(dp)),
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
        let title = tf("chart.circuit", &[("name", unit_name(*c))]);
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
    let title = t("chart.hot_water");
    chart("chart:hot_water".into(), "temperatures", title.clone(), Size::Medium, line_chart(title, "°C".into(), hot_water, None, "chart:hot_water".into(), together, Vec::new()));

    let buffers: Vec<Line> = [(Unit::sub(2, 1), 1), (Unit::sub(4, 1), 2)].into_iter().filter(|(u, _)| enabled.contains(u)).map(|(u, slot)| data.line(u, graphs::TANK_TEMPERATURE, "", slot)).collect();
    if !buffers.is_empty() {
        let title = t("chart.buffers");
        chart("chart:buffers".into(), "temperatures", title.clone(), Size::Medium, line_chart(title, "°C".into(), buffers, None, "chart:buffers".into(), Vec::new(), Vec::new()));
    }

    for u in &pumps {
        let electrical = data.line(*u, graphs::POWER_ELECTRICAL, "", 1);
        let heating = data.line(*u, graphs::POWER_HEATING, "", 2);
        let cop = cop_line(format!("{}/cop", u.key()), &heating, &electrical);
        let power_key = format!("chart:power:{}", u.key());
        let title = format!("{}{}", prefix(*u), t("chart.power"));
        chart(power_key.clone(), "power", title.clone(), Size::Medium, line_chart(title, t("unit.kw"), vec![electrical, heating], Some(t("chart.power_resolution")), power_key, Vec::new(), Vec::new()));
        let cop_key = format!("chart:cop:{}", u.key());
        let title = format!("{}{}", prefix(*u), t("chart.cop"));
        chart(cop_key.clone(), "power", title.clone(), Size::Medium, line_chart(title, String::new(), vec![cop], Some(t("chart.cop_note")), cop_key, Vec::new(), Vec::new()));
        let hours = daily_differences(&counter_series(&data.points, *u, Counter::CompressorHours));
        let cycles = daily_differences(&counter_series(&data.points, *u, Counter::CompressorCycles));
        let title = format!("{}{}", prefix(*u), t("chart.compressor_hours"));
        let shown = title.clone();
        chart(
            format!("chart:hours:{}", u.key()),
            "compressor",
            title,
            Size::Medium,
            ViewFn::from(move || view! { <BarChart title=shown.clone() unit=t("unit.hours_short") bars=hours.clone() series=1 /> }.into_any()),
        );
        let title = format!("{}{}", prefix(*u), t("chart.compressor_cycles"));
        let shown = title.clone();
        chart(
            format!("chart:cycles:{}", u.key()),
            "compressor",
            title,
            Size::Medium,
            ViewFn::from(move || view! { <BarChart title=shown.clone() unit=t("chart.cycles_unit") bars=cycles.clone() series=2 /> }.into_any()),
        );
    }

    let outdoor_points = data.points.get(&key(Unit::Controller, graphs::OUTDOOR)).cloned().unwrap_or_default();
    for c in &circuits {
        let flow = data.points.get(&key(*c, graphs::FLOW)).cloned().unwrap_or_default();
        let scatter: Vec<(f64, f64)> = pair(&outdoor_points, &flow).into_iter().map(|(_, o, f)| (o, f)).collect();
        let references: Vec<(String, f64)> = [5223u32, 5224, 5225].into_iter().filter_map(|id| data.points.get(&key(*c, id)).and_then(|p| p.last()).map(|p| (short_of(*c, id), p.1))).collect();
        let title = tf("chart.heating_curve", &[("name", unit_name(*c))]);
        let shown = title.clone();
        let card_key = format!("chart:curve:{}", c.key());
        let chart_key = card_key.clone();
        chart(
            card_key,
            "curve",
            title,
            Size::Medium,
            ViewFn::from(move || {
                view! { <Scatter title=shown.clone() x_unit=t("chart.outdoor_axis") y_unit=t("chart.flow_axis") points=scatter.clone() references=references.clone() unit="°C".to_owned() chart=chart_key.clone() /> }.into_any()
            }),
        );
    }

    let mut rows: Vec<TimelineRow> = graphs::CONTROLLER_STATES.iter().filter_map(|id| state_row(&data.points, &data.gaps, Unit::Controller, *id, data.to, None)).collect();
    for c in &circuits {
        rows.extend(graphs::CIRCUIT_STATES.iter().filter_map(|id| state_row(&data.points, &data.gaps, *c, *id, data.to, Some(unit_name(*c)))));
    }
    for u in &pumps {
        rows.extend(state_row(&data.points, &data.gaps, *u, graphs::ALARM, data.to, Some(unit_name(*u))));
    }
    let title = t("chart.timeline");
    let shown = title.clone();
    let (from, to) = (data.from, data.to);
    chart("chart:timeline".into(), "states", title, Size::Full, ViewFn::from(move || view! { <Timeline title=shown.clone() rows=rows.clone() from=from to=to /> }.into_any()));

    // energy and cost per day from the report of the period
    if let Some(report) = &data.report {
        for (money, card_key, title_key, unit_key, decimals) in [(false, "chart:energy_day", "energy.chart_energy", "energy.unit_kwh", 1usize), (true, "chart:cost_day", "energy.chart_cost", "energy.unit_chf", 2)] {
            let (labels, stacks) = per_day(report, money);
            let title = tf(title_key, &[("per", t("energy.per_day"))]);
            let shown = title.clone();
            chart(
                card_key.into(),
                "power",
                title,
                Size::Medium,
                ViewFn::from(move || {
                    view! { <StackedBarChart title=shown.clone() unit=t(unit_key) labels=labels.clone() stacks=stacks.clone() decimals=decimals empty=t("energy.no_data") total=t("energy.total") /> }.into_any()
                }),
            );
        }
    }

    // the own charts of the user
    for (custom_key, series) in layout().custom {
        let lines: Vec<Line> = series
            .iter()
            .filter_map(|k| Series::parse(k))
            .enumerate()
            .map(|(i, s)| {
                let part = if s.unit == Unit::Controller { String::new() } else { format!("{} · ", unit_name(s.unit)) };
                let mut line = data.line(s.unit, s.id, &part, 1 + i);
                line.short = format!("{part}{}", label_of(s.unit, s.id));
                line
            })
            .collect();
        let unit = series.first().and_then(|k| Series::parse(k)).and_then(|s| dp_of(s.unit, s.id)).map(|dp| crate::format::unit_label(dp.unit.as_deref())).unwrap_or_default();
        let title = lines.iter().map(|l| l.short.clone()).collect::<Vec<_>>().join(", ");
        chart(custom_key.clone(), "custom", title.clone(), Size::Medium, line_chart(title, unit, lines, None, custom_key, Vec::new(), Vec::new()));
    }
    cards
}

/// The cards of the current values: outdoor, hot water, costs, heat pumps, circuits, grid, and
/// the value cards the user added. Each card draws its title once; its values follow the readings.
fn value_cards(discovery: &Discovery, latest: RwSignal<Latest>, bounds: Memo<Option<(f64, f64)>>, cost: RwSignal<Option<Result<CostToday, String>>>, range: RwSignal<f64>) -> Vec<Card> {
    let enabled = discovery.enabled();
    let mut cards: Vec<Card> = Vec::new();
    let mut card = |key: String, row: &'static str, name: String, detail: String, size: Size, view: ViewFn| cards.push(Card { key, row, name, detail, size, view });
    let detail = t("board.detail_value");

    card(
        "outdoor".into(),
        "now",
        label_of(Unit::Controller, graphs::OUTDOOR),
        detail.clone(),
        Size::Small,
        ViewFn::from(move || {
            let body: FigureBody = Arc::new(move || {
                latest.with(|l| {
                    let (value, state, note) = value_text(l, Unit::Controller, graphs::OUTDOOR).unwrap_or((t("value.unavailable"), "error", None));
                    let range_name = RANGES.iter().find(|(span, _)| *span == range.get()).map(|(_, k)| t(k)).unwrap_or_default();
                    let context = note.or_else(|| bounds.get().map(|(low, high)| tf("overview.outdoor_range", &[("range", range_name), ("min", with_unit(low, Some("°C")).replace(' ', "\u{a0}")), ("max", with_unit(high, Some("°C")).replace(' ', "\u{a0}"))])));
                    (value, state, context)
                })
            });
            figure_card(Icon::Temperature, label_of(Unit::Controller, graphs::OUTDOOR), Some(unit_href(Unit::Controller)), Some(("help.controller.1115".into(), Some(Unit::Controller))), body)
        }),
    );

    let tank = enabled.contains(&Unit::sub(3, 1));
    let pumps: Vec<Unit> = enabled.iter().copied().filter(|u| u.kind() == UnitKind::HeatPump).collect();
    if tank || !pumps.is_empty() {
        let pump = pumps.first().copied();
        let (unit, id) = if tank { (Unit::sub(3, 1), graphs::TANK_TEMPERATURE) } else { (pump.unwrap_or(Unit::Controller), graphs::HEAT_PUMP_HOT_WATER) };
        card(
            "hot_water".into(),
            "now",
            t("chart.hot_water"),
            detail.clone(),
            Size::Small,
            ViewFn::from(move || {
                let body: FigureBody = Arc::new(move || {
                    latest.with(|l| {
                        let (value, state, note) = value_text(l, unit, id).unwrap_or((t("value.unavailable"), "error", None));
                        let setpoint = pump.and_then(|p| reading_of(l, p, graphs::HOT_WATER_SETPOINT).map(|v| (p, v)));
                        let context = note.unwrap_or_else(|| match setpoint {
                            Some((p, v)) => tf("overview.hot_water_context", &[("name", label_of(unit, id)), ("setpoint", with_unit(v, dp_of(p, graphs::HOT_WATER_SETPOINT).and_then(|d| d.unit.as_deref())).replace(' ', "\u{a0}"))]),
                            None => label_of(unit, id),
                        });
                        (value, state, Some(context))
                    })
                });
                figure_card(Icon::Water, t("chart.hot_water"), Some(unit_href(unit)), None, body)
            }),
        );
    }

    card(
        "cost".into(),
        "now",
        t("nav.energy"),
        detail.clone(),
        Size::Small,
        ViewFn::from(move || {
            let body: FigureBody = Arc::new(move || match cost.get() {
                None => (t("value.loading"), "loading", None),
                Some(Err(text)) => (t("value.unavailable"), "info", Some(text)),
                Some(Ok(c)) => {
                    let amount = |v: f64| if c.tariffs { tf("overview.chf", &[("amount", number(v, 2))]).replace(' ', "\u{a0}") } else { tf("overview.kwh", &[("amount", number(v, 1))]) };
                    let parts = c.largest.iter().map(|(code, v)| format!("{} {}", consumer_label(code), amount(*v))).collect::<Vec<_>>().join(" · ");
                    let time = crate::format::time_of_day(c.at);
                    let mut lines = vec![tf("overview.cost_context", &[("time", time.clone()), ("parts", parts), ("yesterday", amount(c.yesterday))])];
                    // a clock time the change of the clock skipped or repeated yesterday is named
                    match c.clock {
                        zurich::Clock::Missing => lines.push(tf("overview.cost_yesterday_missing", &[("time", time)])),
                        zurich::Clock::Twice => lines.push(tf("overview.cost_yesterday_twice", &[("time", time)])),
                        zurich::Clock::Once => {}
                    }
                    // the qualifications of the page «Energiekosten»: no tariff, a missing price,
                    // time before the first tariff period
                    if !c.tariffs {
                        lines.push(t("overview.cost_no_tariff"));
                    }
                    if let Some(from) = &c.assumed_from {
                        let date = zurich::parse_date(from).map(crate::format::date_text).unwrap_or_else(|| from.clone());
                        lines.push(tf("energy.tariff_assumed", &[("date", date)]));
                    }
                    let value = if c.incomplete { format!("{} {}", amount(c.today), t("energy.partial_short")) } else { amount(c.today) };
                    let state = if !c.tariffs || c.incomplete || c.assumed_from.is_some() { "warning" } else { "ok" };
                    (value, state, Some(lines.join(" ")))
                }
            });
            figure_card(Icon::Energy, t("nav.energy"), Some(url("energy")), Some(("help.overview.cost".into(), None)), body)
        }),
    );

    for u in pumps.iter().copied() {
        card(
            format!("pump:{}", u.key()),
            "now",
            unit_name(u),
            detail.clone(),
            Size::Small,
            ViewFn::from(move || {
                let body: RowsBody = Arc::new(move || {
                    latest.with(|l| {
                        let mut rows = Vec::new();
                        let mut states = Vec::new();
                        for id in [graphs::POWER_HEATING, graphs::POWER_ELECTRICAL] {
                            if let Some((value, state, note)) = value_text(l, u, id) {
                                rows.push((label_of(u, id), value, note));
                                states.push(state);
                            }
                        }
                        let cop = match (reading_of(l, u, graphs::POWER_HEATING), reading_of(l, u, graphs::POWER_ELECTRICAL)) {
                            (Some(h), Some(e)) if e > 0.0 => number(h / e, 1),
                            (Some(_), Some(_)) => t("chart.cop_idle"),
                            _ => t("value.loading"),
                        };
                        rows.push((t("chart.cop"), cop, None));
                        (rows, worst(&states))
                    })
                });
                rows_card("pump", Icon::Brand, unit_name(u), Some(unit_href(u)), None, body, None)
            }),
        );
    }

    let circuits: Vec<(Unit, Option<String>)> = discovery
        .units
        .iter()
        .filter(|state| state.enabled())
        .filter_map(|state| {
            let unit = state.unit().filter(|u| u.kind() == UnitKind::Circuit)?;
            Some((unit, state.config.as_ref().and_then(|c| c.label.clone()).filter(|l| !l.is_empty())))
        })
        .collect();
    for (u, label) in circuits {
        let name = match &label {
            Some(label) => format!("{} · {label}", unit_name(u)),
            None => unit_name(u),
        };
        let card_name = name.clone();
        card(
            format!("circuit:{}", u.key()),
            "rooms",
            card_name,
            detail.clone(),
            Size::Medium,
            ViewFn::from(move || {
                let body: RowsBody = Arc::new(move || {
                    latest.with(|l| {
                        let mut rows = Vec::new();
                        let mut states = Vec::new();
                        for id in [graphs::CIRCUIT_SETPOINTS[0], shift::HEATING, graphs::CIRCUIT_STATUS[0], graphs::CIRCUIT_STATUS[1], graphs::FLOW] {
                            if let Some((value, state, note)) = value_text(l, u, id) {
                                rows.push((label_of(u, id), value, note));
                                states.push(state);
                            }
                        }
                        (rows, worst(&states))
                    })
                });
                let adjust = format!("{}#shift-{}", url("temperature"), u.key().replace('/', "-"));
                let action = view! { <a href=adjust class:button=move || level() == Level::Beginner>{move || t("overview.circuit_adjust")}</a> }.into_any();
                rows_card("circuit", Icon::Circuit, name.clone(), Some(unit_href(u)), Some(("overview.circuit_help".into(), Some(u))), body, Some(action))
            }),
        );
    }

    card(
        "grid".into(),
        "rooms",
        t("overview.grid"),
        detail.clone(),
        Size::Medium,
        ViewFn::from(move || {
            let body: RowsBody = Arc::new(move || {
                latest.with(|l| {
                    let (lock_value, lock_state, lock_plain) = crate::status::lock_line();
                    let (grid_value, grid_state, _) = crate::status::grid_line();
                    let mut rows = vec![(label_of(Unit::Controller, crate::status::LOCK), lock_value, lock_plain), (label_of(Unit::Controller, crate::status::GRID), grid_value, None)];
                    // the operating mode of the SmartGuard, where the device offers it
                    if let Some((value, _, note)) = value_text(l, Unit::Controller, 1106) {
                        rows.push((label_of(Unit::Controller, 1106), value, note));
                    }
                    let state = if lock_state == "loading" || grid_state == "loading" { "loading" } else if lock_state == "info" || grid_state == "info" { "info" } else { "ok" };
                    (rows, state)
                })
            });
            rows_card("grid", Icon::Energy, t("overview.grid"), Some(unit_href(Unit::Controller)), Some(("help.overview.grid".into(), Some(Unit::Controller))), body, None)
        }),
    );

    // a value card for any readable datapoint: of the enabled parts, at «Profi» of every part
    let parts: Vec<Unit> = if level() == Level::Expert {
        std::iter::once(Unit::Controller).chain(discovery.units.iter().filter_map(|s| s.unit())).collect()
    } else {
        std::iter::once(Unit::Controller).chain(enabled.iter().copied()).collect()
    };
    for u in parts {
        for dp in Catalogue::embedded().datapoints_of(u) {
            let (id, part) = (dp.id, unit_name(u));
            let series = Series::new(u, id);
            card(
                format!("value:{}", series.key()),
                "now",
                datapoint_name(dp),
                tf("board.detail_part", &[("part", part.clone())]),
                Size::Small,
                ViewFn::from(move || {
                    let part = part.clone();
                    let body: FigureBody = Arc::new(move || {
                        latest.with(|l| {
                            let (value, state, note) = value_text(l, u, id).unwrap_or((t("value.unavailable"), "quiet", None));
                            (value, state, Some(note.unwrap_or_else(|| part.clone())))
                        })
                    });
                    figure_card(Icon::Parts, label_of(u, id), Some(unit_href(u)), None, body)
                }),
            );
        }
    }
    cards
}

/// The default of the level, in its order.
fn defaults(discovery: &Discovery, level: Level) -> Vec<String> {
    let enabled = discovery.enabled();
    let circuits: Vec<String> = enabled.iter().filter(|u| u.kind() == UnitKind::Circuit).map(Unit::key).collect();
    let pumps: Vec<String> = enabled.iter().filter(|u| u.kind() == UnitKind::HeatPump).map(Unit::key).collect();
    let water = enabled.contains(&Unit::sub(3, 1)) || !pumps.is_empty();
    let mut keys = vec!["outdoor".to_owned()];
    if water {
        keys.push("hot_water".into());
    }
    keys.push("cost".into());
    if level == Level::Beginner {
        keys.extend(circuits.iter().map(|c| format!("circuit:{c}")));
        keys.push("chart:outdoor".into());
        keys.push("chart:hot_water".into());
        return keys;
    }
    keys.extend(pumps.iter().map(|p| format!("pump:{p}")));
    keys.extend(circuits.iter().map(|c| format!("circuit:{c}")));
    keys.push("grid".into());
    keys.push("chart:outdoor".into());
    keys.extend(circuits.iter().map(|c| format!("chart:circuit:{c}")));
    keys.push("chart:hot_water".into());
    if enabled.contains(&Unit::sub(2, 1)) || enabled.contains(&Unit::sub(4, 1)) {
        keys.push("chart:buffers".into());
    }
    for p in &pumps {
        keys.extend([format!("chart:power:{p}"), format!("chart:cop:{p}")]);
    }
    for p in &pumps {
        keys.extend([format!("chart:hours:{p}"), format!("chart:cycles:{p}")]);
    }
    keys.extend(circuits.iter().map(|c| format!("chart:curve:{c}")));
    keys.push("chart:timeline".into());
    keys
}

/// The rows of the board, in their order.
fn rows() -> Vec<Row> {
    [
        ("now", "overview.now"),
        ("rooms", "overview.rooms"),
        ("temperatures", "overview.temperatures"),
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

/// The recorded series an own chart can show: every recorded datapoint with a unit.
fn series_options(discovery: &Discovery) -> Vec<SeriesOption> {
    recorded_series(Catalogue::embedded(), &discovery.enabled())
        .into_iter()
        .filter_map(|s| {
            let dp = dp_of(s.unit, s.id)?;
            let unit = dp.unit.as_deref().map(|u| crate::format::unit_label(Some(u))).filter(|u| !u.is_empty())?;
            Some(SeriesOption { key: s.key(), name: datapoint_name(dp), part: unit_name(s.unit), unit })
        })
        .collect()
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
    let latest = RwSignal::new(Latest::new());
    let history = RwSignal::new(None::<Result<HistoryAnswer, Failure>>);
    let report = RwSignal::new(None::<Report>);
    let pressed_summary = StoredValue::new(None::<i32>);
    let pending_report = StoredValue::new(None::<Report>);
    let cost = RwSignal::new(None::<Result<CostToday, String>>);
    let range = RwSignal::new(RANGES[0].0);
    let editing = RwSignal::new(false);
    // the settings lead here with `#customize`: the overview opens for arranging
    let hash = leptos_router::hooks::use_location().hash;
    Effect::new(move |_| {
        if hash.get().trim_start_matches('#') == "customize" {
            editing.set(true);
        }
    });
    let opened = now_seconds();
    let started = RwSignal::new(false);

    spawn_local(async move {
        let info = get::<RecorderInfo>("/api/recorder").await;
        let _ = recorder.try_set(Some(info));
    });

    // the line that offers the levels counts this visit
    Effect::new(move |counted: Option<bool>| {
        if counted == Some(true) || stored().is_none() {
            return counted.unwrap_or(false);
        }
        // one count beyond the last visit with the line, so the sixth visit has none
        count_visit(LEVEL_HINT_VISITS + 1);
        true
    });

    // each request gets a number; an answer that is not the newest one is dropped
    let generation = RwSignal::new(0u64);
    let fetch_history = move |series: Vec<String>| {
        let span = range.get_untracked();
        let Some(id) = generation.try_get_untracked().map(|g| g + 1) else { return };
        let _ = generation.try_set(id);
        spawn_local(async move {
            let now = now_seconds();
            let url = format!("/api/history?series={}&from={}&to={}", series.join(","), (now - span) as i64, now as i64 + 1);
            let answer = get::<HistoryAnswer>(&url).await;
            if generation.try_get_untracked() == Some(id) {
                let _ = history.try_set(Some(answer));
            }
        });
    };

    // the costs of today and yesterday by the hour, and the days of the period for the charts per day
    let fetch_costs = move || {
        let span = range.get_untracked();
        spawn_local(async move {
            let now = now_seconds();
            let today = zurich::local_day(now as i64);
            let value = cost_today(now as i64).await;
            let _ = cost.try_set(Some(value));
            let days = (span / 86400.0).ceil() as i64;
            let path = format!("/api/energy/report?from={}&to={}&step=day", zurich::format_date(today - days + 1), zurich::format_date(today));
            if let Ok(ReportAnswer { active: true, report: Some(r) }) = get::<ReportAnswer>(&path).await {
                if pressed_summary.try_get_value().flatten().is_some() {
                    let _ = pending_report.try_set_value(Some(r));
                } else {
                    let _ = report.try_set(Some(r));
                }
            }
        });
    };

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
                if info.active {
                    fetch_history(keys.clone());
                }
                // the costs once every fifteen rounds of a minute
                if round_number % 15 == 0 {
                    fetch_costs();
                }
                round_number = round_number.wrapping_add(1);
                let mut series = charted.clone();
                for s in card_series(&discovery).into_iter().chain(graphs::CONTROLLER_FAULTS.iter().map(|id| Series::new(Unit::Controller, *id))).chain(added_series()) {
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
                    let result = read(s.unit, s.id).await.map(|a| a.reading);
                    if !info.active {
                        let value = result.as_ref().ok().and_then(Reading::number);
                        let _ = live.try_update(|samples| append_live(samples, s.key(), round, value));
                    }
                    let _ = latest.try_update(|m| {
                        m.insert(s.key(), result);
                    });
                }
                gloo_timers::future::TimeoutFuture::new(interval).await;
            }
        });
    });
    on_cleanup(move || {
        let _ = started.try_set(false);
        ui_kit::charts::forget_pointers();
    });

    let choose = move |span: f64| {
        range.set(span);
        if let Some(Ok(discovery)) = units() {
            let keys = recorded_series(Catalogue::embedded(), &discovery.enabled()).iter().map(Series::key).collect();
            fetch_history(keys);
        }
        fetch_costs();
    };

    // what the page still waits for (`Some(None)`) or failed on (`Some(Some(…))`): the parts, the
    // recorder and, with a recorder, the history; `None` when it can show its values
    let blocked = Memo::new(move |_| {
        if !matches!(units(), Some(Ok(_))) {
            return Some(None);
        }
        match recorder.get() {
            None => Some(None),
            Some(Err(failure)) => Some(Some(failure)),
            Some(Ok(info)) if info.active => history.with(|h| match h {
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
                _ => return Some((None, t("overview.history_loading"))),
            };
            let mut bounds = Bounds::new();
            let mut gaps = Gaps::new();
            let points: Points = answer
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
            let source = if answer.resolution == "raw" { t("overview.source_raw") } else { t("overview.source_aggregate") };
            Some((Some(Data { discovery, points, bounds, gaps, explicit_gaps: answer.explicit_gaps, from: now - range.get(), to: now, report: report.get() }), source))
        } else {
            let (points, gaps) = live.get();
            Some((Some(Data { discovery, points, bounds: Bounds::new(), gaps, explicit_gaps: false, from: opened, to: now, report: None }), t("overview.source_live")))
        }
    });

    let outdoor_bounds = Memo::new(move |_| {
        data.with(|d| {
            let points = d.as_ref()?.0.as_ref()?.points.get(&key(Unit::Controller, graphs::OUTDOOR))?;
            let (low, high) = points.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), p| (a.min(p.1), b.max(p.1)));
            low.is_finite().then_some((low, high))
        })
    });

    let has_report = Memo::new(move |_| report.with(Option::is_some));
    let custom = Memo::new(move |_| layout().custom);
    // A longer legend or setpoint note can move a summary between pointerdown and pointerup.
    // Readings keep arriving. Paint the latest drawings after the native click or cancellation.
    let pressed_details = StoredValue::new_local(None::<web_sys::HtmlDetailsElement>);
    let deferred = StoredValue::new(false);
    let resume_drawings = Trigger::new();
    let hold_summary = move |event: web_sys::PointerEvent| {
        if !event.is_primary() || event.button() != 0 { return; }
        let details = event.target().and_then(|target| target.dyn_into::<web_sys::Element>().ok())
            .and_then(|element| element.closest(".chart details > summary").ok().flatten())
            .and_then(|summary| summary.parent_element()?.dyn_into::<web_sys::HtmlDetailsElement>().ok());
        if let Some(details) = details {
            // Keep the chart at its document coordinates while the cards and alarm above it update.
            // Scrolling still moves it through the viewport and dragging away still cancels the click.
            if let Some(frame) = details.closest(".slot > .chart-frame, .slot > .chart").ok().flatten()
                && let Some(slot) = frame.parent_element().and_then(|el| el.dyn_into::<web_sys::HtmlElement>().ok())
                && let Some(window) = web_sys::window()
                && let (Ok(x), Ok(y)) = (window.scroll_x(), window.scroll_y())
            {
                let rect = frame.get_bounding_client_rect();
                let style = web_sys::HtmlElement::style(&slot);
                for (property, value) in [("--press-left", rect.x() + x), ("--press-top", rect.y() + y), ("--press-width", rect.width()), ("--press-height", rect.height())] {
                    let _ = style.set_property(property, &format!("{value}px"));
                }
                let _ = slot.set_attribute("data-chart-press", "");
            }
            pressed_summary.set_value(Some(event.pointer_id()));
            pressed_details.set_value(Some(details));
        }
    };
    let resume = move || {
        if let Some(Some(details)) = pressed_details.try_update_value(Option::take) {
            ui_kit::charts::remember_disclosure(&details);
            if let Some(slot) = details.closest(".slot[data-chart-press]").ok().flatten() {
                let _ = slot.remove_attribute("data-chart-press");
            }
        }
        pressed_summary.set_value(None);
        if let Some(Some(latest)) = pending_report.try_update_value(Option::take) {
            report.set(Some(latest));
        }
        if deferred.get_value() {
            deferred.set_value(false);
            resume_drawings.notify();
        }
    };
    let finish_press = move |event: web_sys::PointerEvent| {
        let id = Some(event.pointer_id());
        if pressed_summary.get_value() == id {
            request_animation_frame(move || {
                if pressed_summary.try_get_value() == Some(id) { resume(); }
            });
        }
    };
    let up = window_event_listener(leptos::ev::pointerup, finish_press);
    let cancel = window_event_listener(leptos::ev::pointercancel, finish_press);
    let blur = window_event_listener(leptos::ev::blur, move |_| resume());
    on_cleanup(move || { up.remove(); cancel.remove(); blur.remove(); });
    // Prepare the series once per history update. Each card picks its own drawing
    // from this index; its ResizeObserver independently measures the space available.
    let drawings = Memo::new_owning(move |previous| {
        resume_drawings.track();
        custom.track();
        let _ = ui_kit::text::language();
        let _ = crate::userview::together_k();
        let expert = level() == Level::Expert;
        data.track();
        if pressed_summary.get_value().is_some() && let Some(views) = previous {
            deferred.set_value(true);
            return (views, false);
        }
        let views = data.with_untracked(|result| {
            let readings = result.as_ref()?.0.as_ref()?;
            Some(untrack(|| chart_cards(readings, expert)).into_iter().map(|card| (card.key, card.view)).collect::<BTreeMap<_, _>>())
        });
        (views, true)
    });
    // New readings do not change the board arrangement.
    let cards = Signal::derive(move || {
        let Some(Ok(discovery)) = units() else { return Vec::new() };
        let expert = level() == Level::Expert;
        let mut cards = value_cards(&discovery, latest, outdoor_bounds, cost, range);
        let skeleton = Data { discovery, points: Points::new(), bounds: Bounds::new(), gaps: Gaps::new(), explicit_gaps: false, from: 0.0, to: 1.0, report: if has_report.get() { report.get_untracked() } else { None } };
        // the own charts are the only part of the layout the list of cards follows
        custom.track();
        cards.extend(untrack(|| chart_cards(&skeleton, expert)).into_iter().map(|card| {
            let key = card.key.clone();
            Card {
                view: ViewFn::from(move || {
                    let key = key.clone();
                    (move || match drawings.with(|views| views.as_ref().map(|cards| cards.get(&key).cloned())) {
                        Some(Some(view)) => view.run(),
                        Some(None) => ().into_any(),
                        None => view! { <p class="message info" role="status">{t("overview.history_loading")}</p> }.into_any(),
                    })
                    .into_any()
                }),
                ..card
            }
        }));
        cards
    });
    let default_keys = Signal::derive(move || match units() {
        Some(Ok(discovery)) => defaults(&discovery, level()),
        _ => Vec::new(),
    });
    let options = Signal::derive(move || match units() {
        Some(Ok(discovery)) => series_options(&discovery),
        _ => Vec::new(),
    });

    let source = move || data.get().map(|(_, s)| s).unwrap_or_default();
    let active = move || matches!(recorder.get(), Some(Ok(info)) if info.active);

    // the first visits of a user who chose no level: the other two levels, one click each
    let hint = move || {
        let s = stored()?;
        (!s.layout.chosen && s.layout.visits <= LEVEL_HINT_VISITS && level() == Level::Standard).then(|| {
            view! {
                <p class="level-hint">
                    {tf("ui.level.hint", &[("level", Level::Standard.name())])}
                    <button type="button" class="link" on:click=move |_| set_level(Level::Beginner)>{tf("ui.level.less", &[("level", Level::Beginner.name())])}</button>
                    <button type="button" class="link" on:click=move |_| set_level(Level::Expert)>{tf("ui.level.more", &[("level", Level::Expert.name())])}</button>
                </p>
            }
        })
    };
    let beginner_end = move || {
        (level() == Level::Beginner).then(|| {
            view! {
                <p class="level-more">
                    {t("ui.level.beginner_more")}
                    <button type="button" class="link" on:click=move |_| set_level(Level::Standard)>{tf("ui.level.switch_to", &[("level", Level::Standard.name())])}</button>
                </p>
            }
        })
    };

    let body = move || match blocked.get() {
        Some(None) => view! { <p class="message info" role="status">{t("overview.loading")}</p> }.into_any(),
        Some(Some(failure)) => view! { <ErrorBox failure=failure /> }.into_any(),
        None => view! {
            <Board rows=Signal::derive(rows) cards=cards defaults=default_keys editing=editing series=options />
            {beginner_end}
        }
        .into_any(),
    };

    view! {
        <section class="overview" on:pointerdown=hold_summary>
            <div class="page-head">
                <h1>{move || t("overview.title")}</h1>
                {move || active().then(|| view! {
                    <fieldset class="range">
                        <legend>{t("range.title")}</legend>
                        {RANGES
                            .iter()
                            .map(|(span, label)| {
                                let span = *span;
                                view! {
                                    <button type="button" aria-pressed=move || (range.get() == span).to_string() on:click=move |_| choose(span)>
                                        {t(label)}
                                    </button>
                                }
                            })
                            .collect_view()}
                    </fieldset>
                })}
                <button type="button" class="customize" aria-label=move || t("ui.board.customize") title=move || t("ui.board.customize")
                    aria-pressed=move || editing.get().to_string() on:click=move |_| editing.update(|e| *e = !*e)>
                    {icon(Icon::Settings)} <span class="customize-label">{move || t("ui.board.customize")}</span>
                </button>
                <p class="source" data-recorder=move || if active() { "active" } else { "inactive" }>{source}</p>
            </div>
            {hint}
            <Alarm />
            {move || match units() {
                Some(Err(failure)) => view! { <ErrorBox failure=failure /> }.into_any(),
                _ => body(),
            }}
        </section>
    }
}
