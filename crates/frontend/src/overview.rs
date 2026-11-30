//! The overview: the current alarm, live tiles and the graphs, from the recorder's history or,
//! without a recorder, from the values sampled since the page opened.

use crate::charts::{BarChart, Line, LineChart, Scatter, Segment, Timeline, TimelineRow, Tile};
use crate::format::{datapoint_name, day_label, local_day, now_seconds, number, option_label, unit_name};
use crate::state::{Discovery, Failure, get, read, t, tf, units};
use crate::widgets::ErrorBox;
use catalogue::graphs::{self, Counter, Series, counter_parts, counter_value, recorded_series};
use catalogue::{Catalogue, Reading, Unit, UnitKind};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Clone, Debug, Deserialize, PartialEq)]
struct RecorderInfo {
    active: bool,
    interval_seconds: f64,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
struct HistoryPoint {
    t: f64,
    v: Option<f64>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
struct HistoryAnswer {
    resolution: String,
    series: BTreeMap<String, Vec<HistoryPoint>>,
}

type Points = BTreeMap<String, Vec<(f64, f64)>>;

const RANGES: [(f64, &str); 4] = [(86400.0, "range.day"), (7.0 * 86400.0, "range.week"), (30.0 * 86400.0, "range.month"), (365.0 * 86400.0, "range.year")];

fn key(unit: Unit, id: u32) -> String {
    Series::new(unit, id).key()
}

fn label_of(unit: Unit, id: u32) -> String {
    Catalogue::embedded().find(unit, id).map(datapoint_name).unwrap_or_default()
}

/// The points of the datapoints whose values are known, in time order.
fn line(points: &Points, unit: Unit, id: u32, label: String, slot: usize, dashed: bool) -> Line {
    Line { label, slot, dashed, points: points.get(&key(unit, id)).cloned().unwrap_or_default() }
}

/// Pairs two series by time: equal times, or for live samples the nearest within two minutes.
fn pair(a: &[(f64, f64)], b: &[(f64, f64)]) -> Vec<(f64, f64, f64)> {
    a.iter()
        .filter_map(|(t, x)| {
            b.iter()
                .min_by(|p, q| (p.0 - t).abs().total_cmp(&(q.0 - t).abs()))
                .filter(|p| (p.0 - t).abs() <= 120.0)
                .map(|p| (*t, *x, p.1))
        })
        .collect()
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

fn segments(points: &[(f64, f64)], end: f64, label: impl Fn(i64) -> String, slot: impl Fn(i64) -> usize) -> Vec<Segment> {
    let mut out: Vec<Segment> = Vec::new();
    for (i, (t, v)) in points.iter().enumerate() {
        let value = *v as i64;
        let to = points.get(i + 1).map(|p| p.0).unwrap_or(end);
        match out.last_mut() {
            Some(last) if last.label == label(value) && (t - last.to).abs() < 1e-6 => last.to = to,
            _ => out.push(Segment { from: *t, to, slot: slot(value), label: label(value) }),
        }
    }
    out
}

fn state_row(points: &Points, unit: Unit, id: u32, end: f64, prefix: Option<String>) -> Option<TimelineRow> {
    let dp = Catalogue::embedded().find(unit, id)?;
    let values = points.get(&key(unit, id))?;
    let options: Vec<i64> = dp.options().into_iter().map(|(k, _)| k).collect();
    let label = |v: i64| {
        if id == graphs::ALARM {
            if v == 0 { t("alarm.none") } else { tf("alarm.number", &[("number", v.to_string())]) }
        } else {
            option_label(dp, v)
        }
    };
    let slot = |v: i64| options.iter().position(|o| *o == v).map(|p| p % 8 + 1).unwrap_or(if v == 0 { 1 } else { 8 });
    let name = datapoint_name(dp);
    Some(TimelineRow { label: prefix.map(|p| format!("{p} · {name}")).unwrap_or(name), segments: segments(values, end, label, slot) })
}

fn reading_of(latest: &BTreeMap<String, Result<Reading, Failure>>, unit: Unit, id: u32) -> Option<f64> {
    latest.get(&key(unit, id)).and_then(|r| r.as_ref().ok()).and_then(Reading::number)
}

#[component]
fn Charts(discovery: Discovery, points: Points, from: f64, to: f64) -> impl IntoView {
    let enabled = discovery.enabled();
    let circuits: Vec<Unit> = enabled.iter().copied().filter(|u| u.kind() == UnitKind::Circuit).collect();
    let pumps: Vec<Unit> = enabled.iter().copied().filter(|u| u.kind() == UnitKind::HeatPump).collect();
    let pump_name = |u: Unit| if pumps.len() > 1 { format!("{} · ", unit_name(u)) } else { String::new() };

    let mut outdoor = vec![line(&points, Unit::Controller, graphs::OUTDOOR, t("chart.outdoor"), 1, false)];
    for (i, u) in pumps.iter().enumerate() {
        outdoor.push(line(&points, *u, graphs::CONDENSER_IN, format!("{}{}", pump_name(*u), label_of(*u, graphs::CONDENSER_IN)), 2 + 2 * i, false));
        outdoor.push(line(&points, *u, graphs::CONDENSER_OUT, format!("{}{}", pump_name(*u), label_of(*u, graphs::CONDENSER_OUT)), 3 + 2 * i, false));
    }
    let mut temperature_charts = vec![view! { <LineChart title=t("chart.outdoor_heat_pump") unit="°C".to_owned() lines=outdoor /> }.into_any()];
    for c in &circuits {
        let mut lines = vec![
            line(&points, *c, graphs::FLOW, label_of(*c, graphs::FLOW), 1, false),
            line(&points, *c, graphs::RETURN, label_of(*c, graphs::RETURN), 2, false),
        ];
        for (i, id) in graphs::CIRCUIT_SETPOINTS.iter().enumerate() {
            lines.push(line(&points, *c, *id, label_of(*c, *id), 3 + i, true));
        }
        for id in graphs::CIRCUIT_LIMITS {
            lines.push(line(&points, *c, id, label_of(*c, id), 0, true));
        }
        temperature_charts.push(view! { <LineChart title=tf("chart.circuit", &[("name", unit_name(*c))]) unit="°C".to_owned() lines=lines /> }.into_any());
    }
    let mut hot_water = Vec::new();
    for u in &pumps {
        hot_water.push(line(&points, *u, graphs::HEAT_PUMP_HOT_WATER, format!("{}{}", pump_name(*u), label_of(*u, graphs::HEAT_PUMP_HOT_WATER)), 1, false));
        hot_water.push(line(&points, *u, graphs::HOT_WATER_SETPOINT, format!("{}{}", pump_name(*u), label_of(*u, graphs::HOT_WATER_SETPOINT)), 3, true));
    }
    if enabled.contains(&Unit::sub(3, 1)) {
        hot_water.push(line(&points, Unit::sub(3, 1), graphs::TANK_TEMPERATURE, label_of(Unit::sub(3, 1), graphs::TANK_TEMPERATURE), 2, false));
    }
    temperature_charts.push(view! { <LineChart title=t("chart.hot_water") unit="°C".to_owned() lines=hot_water /> }.into_any());
    let buffers: Vec<Line> = [(Unit::sub(2, 1), 1), (Unit::sub(4, 1), 2)]
        .into_iter()
        .filter(|(u, _)| enabled.contains(u))
        .map(|(u, slot)| line(&points, u, graphs::TANK_TEMPERATURE, unit_name(u), slot, false))
        .collect();
    if !buffers.is_empty() {
        temperature_charts.push(view! { <LineChart title=t("chart.buffers") unit="°C".to_owned() lines=buffers /> }.into_any());
    }

    let mut power_charts = Vec::new();
    let mut compressor_charts = Vec::new();
    for u in &pumps {
        let electrical = line(&points, *u, graphs::POWER_ELECTRICAL, label_of(*u, graphs::POWER_ELECTRICAL), 1, false);
        let heating = line(&points, *u, graphs::POWER_HEATING, label_of(*u, graphs::POWER_HEATING), 2, false);
        let cop: Vec<(f64, f64)> =
            pair(&heating.points, &electrical.points).into_iter().filter(|(_, _, e)| *e > 0.0).map(|(t, h, e)| (t, h / e)).collect();
        power_charts.push(
            view! { <LineChart title=format!("{}{}", pump_name(*u), t("chart.power")) unit=t("unit.kw") lines=vec![electrical, heating] note=t("chart.power_resolution") /> }
                .into_any(),
        );
        power_charts.push(
            view! {
                <LineChart
                    title=format!("{}{}", pump_name(*u), t("chart.cop"))
                    unit=t("chart.cop_unit")
                    lines=vec![Line { label: t("chart.cop"), slot: 3, dashed: false, points: cop }]
                    note=t("chart.cop_note")
                />
            }
            .into_any(),
        );
        let hours = daily_differences(&counter_series(&points, *u, Counter::CompressorHours));
        let cycles = daily_differences(&counter_series(&points, *u, Counter::CompressorCycles));
        compressor_charts.push(view! { <BarChart title=format!("{}{}", pump_name(*u), t("chart.compressor_hours")) unit=t("unit.hours_short") bars=hours series=1 /> }.into_any());
        compressor_charts.push(view! { <BarChart title=format!("{}{}", pump_name(*u), t("chart.compressor_cycles")) unit=t("chart.cycles_unit") bars=cycles series=2 /> }.into_any());
    }

    let outdoor_points = points.get(&key(Unit::Controller, graphs::OUTDOOR)).cloned().unwrap_or_default();
    let curves: Vec<AnyView> = circuits
        .iter()
        .map(|c| {
            let flow = points.get(&key(*c, graphs::FLOW)).cloned().unwrap_or_default();
            let scatter: Vec<(f64, f64)> = pair(&outdoor_points, &flow).into_iter().map(|(_, o, f)| (o, f)).collect();
            let references: Vec<(String, f64)> = [5223u32, 5224, 5225]
                .into_iter()
                .filter_map(|id| points.get(&key(*c, id)).and_then(|p| p.last()).map(|p| (label_of(*c, id), p.1)))
                .collect();
            view! { <Scatter title=tf("chart.heating_curve", &[("name", unit_name(*c))]) x_unit=t("chart.outdoor_axis") y_unit=t("chart.flow_axis") points=scatter references=references /> }
                .into_any()
        })
        .collect();

    let mut rows: Vec<TimelineRow> = graphs::CONTROLLER_STATES.iter().filter_map(|id| state_row(&points, Unit::Controller, *id, to, None)).collect();
    for c in &circuits {
        rows.extend(graphs::CIRCUIT_STATES.iter().filter_map(|id| state_row(&points, *c, *id, to, Some(unit_name(*c)))));
    }
    for u in &pumps {
        rows.extend(state_row(&points, *u, graphs::ALARM, to, Some(unit_name(*u))));
    }

    view! {
        <section class="charts" aria-labelledby="temperatures">
            <h2 id="temperatures">{t("overview.temperatures")}</h2>
            <div class="grid">{temperature_charts}</div>
        </section>
        <section class="charts" aria-labelledby="power">
            <h2 id="power">{t("overview.power")}</h2>
            <div class="grid">{power_charts}</div>
        </section>
        <section class="charts" aria-labelledby="compressor">
            <h2 id="compressor">{t("overview.compressor")}</h2>
            <div class="grid">{compressor_charts}</div>
        </section>
        <section class="charts" aria-labelledby="curve">
            <h2 id="curve">{t("overview.heating_curve")}</h2>
            <div class="grid">{curves}</div>
        </section>
        <section class="charts" aria-labelledby="states">
            <h2 id="states">{t("overview.states")}</h2>
            <Timeline title=t("chart.timeline") rows=rows from=from to=to />
        </section>
    }
}

/// The datapoints of the tiles, in their order; the heat pump alarm feeds the fault banner.
fn tile_series(discovery: &Discovery) -> Vec<Series> {
    let enabled = discovery.enabled();
    let mut tiles = vec![Series::new(Unit::Controller, graphs::OUTDOOR)];
    tiles.extend(enabled.iter().filter(|u| u.kind() == UnitKind::Circuit).map(|u| Series::new(*u, graphs::FLOW)));
    if enabled.contains(&Unit::sub(3, 1)) {
        tiles.push(Series::new(Unit::sub(3, 1), graphs::TANK_TEMPERATURE));
    }
    for u in enabled.iter().filter(|u| u.kind() == UnitKind::HeatPump) {
        tiles.push(Series::new(*u, graphs::POWER_ELECTRICAL));
        tiles.push(Series::new(*u, graphs::POWER_HEATING));
        tiles.push(Series::new(*u, graphs::ALARM));
    }
    tiles.extend(graphs::CONTROLLER_STATES.iter().map(|id| Series::new(Unit::Controller, *id)));
    tiles
}

#[component]
fn Tiles(discovery: Discovery, latest: BTreeMap<String, Result<Reading, Failure>>) -> impl IntoView {
    let catalogue = Catalogue::embedded();
    let pumps: Vec<Unit> = discovery.enabled().into_iter().filter(|u| u.kind() == UnitKind::HeatPump).collect();
    let mut views: Vec<AnyView> = tile_series(&discovery)
        .into_iter()
        .filter(|s| s.id != graphs::ALARM)
        .map(|s| (s.unit, s.id))
        .filter_map(|(unit, id)| {
            let dp = catalogue.find(unit, id)?;
            // the notes of a value stand below it in small type, so the figure stays the value
            let (value, note, state) = match latest.get(&key(unit, id)) {
                None => (t("value.loading"), None, "loading"),
                Some(Ok(Reading::Value { value, notes })) if !notes.is_empty() => (
                    crate::format::value_text(dp, value),
                    Some(notes.iter().map(crate::format::note_text).collect::<Vec<_>>().join(" ")),
                    "warning",
                ),
                Some(Ok(reading)) => {
                    let (text, state) = crate::format::reading_text(dp, reading);
                    (text, None, state)
                }
                Some(Err(failure)) => (crate::format::failure_text(failure), None, "error"),
            };
            let label = if unit == Unit::Controller { datapoint_name(dp) } else { format!("{} · {}", unit_name(unit), datapoint_name(dp)) };
            Some(view! { <Tile label=label value=value state=state note=note /> }.into_any())
        })
        .collect();
    for u in &pumps {
        let cop = match (reading_of(&latest, *u, graphs::POWER_HEATING), reading_of(&latest, *u, graphs::POWER_ELECTRICAL)) {
            (Some(h), Some(e)) if e > 0.0 => number(h / e, 1),
            (Some(_), Some(_)) => t("chart.cop_idle"),
            _ => t("value.loading"),
        };
        views.push(view! { <Tile label=format!("{} · {}", unit_name(*u), t("chart.cop")) value=cop state="ok" /> }.into_any());
    }
    view! { <section class="tiles" aria-label=t("overview.current")>{views}</section> }
}

#[component]
fn Alarm(discovery: Discovery, latest: BTreeMap<String, Result<Reading, Failure>>) -> impl IntoView {
    let catalogue = Catalogue::embedded();
    let mut active: Vec<String> = Vec::new();
    let mut known = true;
    for id in graphs::CONTROLLER_FAULTS {
        match latest.get(&key(Unit::Controller, id)) {
            Some(Ok(reading)) if reading.number() == Some(1.0) => {
                active.push(catalogue.find(Unit::Controller, id).map(datapoint_name).unwrap_or_default())
            }
            Some(Ok(_)) => {}
            _ => known = false,
        }
    }
    for u in discovery.enabled().into_iter().filter(|u| u.kind() == UnitKind::HeatPump) {
        match latest.get(&key(u, graphs::ALARM)) {
            Some(Ok(reading)) => match reading.number() {
                Some(0.0) => {}
                Some(n) => active.push(format!("{}: {}", unit_name(u), tf("alarm.number", &[("number", number(n, 0))]))),
                None => known = false,
            },
            _ => known = false,
        }
    }
    let (state, text) = if !active.is_empty() {
        ("error", tf("alarm.active", &[("list", active.join("; "))]))
    } else if known {
        ("success", t("alarm.clear"))
    } else {
        ("info", t("alarm.reading"))
    };
    view! {
        <section class=format!("message alarm {state}") role="status" aria-live="polite" data-state=state>
            <h2>{t("alarm.title")}</h2>
            <p>{text}</p>
        </section>
    }
}

#[component]
pub fn Overview() -> impl IntoView {
    let recorder = RwSignal::new(None::<Result<RecorderInfo, Failure>>);
    let live = RwSignal::new(Points::new());
    let latest = RwSignal::new(BTreeMap::<String, Result<Reading, Failure>>::new());
    let history = RwSignal::new(None::<Result<HistoryAnswer, Failure>>);
    let range = RwSignal::new(RANGES[0].0);
    let opened = now_seconds();
    let started = RwSignal::new(false);

    spawn_local(async move {
        let info = get::<RecorderInfo>("/api/recorder").await;
        let _ = recorder.try_set(Some(info));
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

    Effect::new(move |_| {
        let (Some(Ok(discovery)), Some(Ok(info))) = (units(), recorder.get()) else { return };
        if started.get_untracked() {
            return;
        }
        started.set(true);
        let recorded = recorded_series(Catalogue::embedded(), &discovery.enabled());
        let keys: Vec<String> = recorded.iter().map(Series::key).collect();
        // with a recorder, the graphs come from the history; only the tiles are read live
        let series: Vec<Series> = if info.active {
            let tiles = tile_series(&discovery);
            recorded.into_iter().filter(|s| tiles.contains(s)).collect()
        } else {
            recorded
        };
        let faults: Vec<Series> = graphs::CONTROLLER_FAULTS.iter().map(|id| Series::new(Unit::Controller, *id)).collect();
        let interval = (info.interval_seconds.max(1.0) * 1000.0) as u32;
        spawn_local(async move {
            loop {
                if info.active {
                    fetch_history(keys.clone());
                }
                for s in series.iter().chain(faults.iter()) {
                    if started.try_get_untracked() != Some(true) {
                        return;
                    }
                    let result = read(s.unit, s.id).await.map(|a| a.reading);
                    let now = now_seconds();
                    if let Ok(reading) = &result {
                        if let Some(v) = reading.number() {
                            let _ = live.try_update(|m| m.entry(s.key()).or_default().push((now, v)));
                        }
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
        // the pointer is no longer over a chart of this page
        crate::charts::forget_pointers();
    });

    let choose = move |span: f64| {
        range.set(span);
        if let Some(Ok(discovery)) = units() {
            let keys = recorded_series(Catalogue::embedded(), &discovery.enabled()).iter().map(Series::key).collect();
            fetch_history(keys);
        }
    };

    let body = move || {
        let Some(Ok(discovery)) = units() else { return view! { <p class="message info" role="status">{t("overview.loading")}</p> }.into_any() };
        let latest_values = latest.get();
        let (points, from, to, source) = match recorder.get() {
            None => return view! { <p class="message info" role="status">{t("overview.loading")}</p> }.into_any(),
            Some(Err(failure)) => return view! { <ErrorBox failure=failure /> }.into_any(),
            Some(Ok(info)) if info.active => {
                let now = now_seconds();
                match history.get() {
                    None => (Points::new(), now - range.get(), now, t("overview.history_loading")),
                    Some(Err(failure)) => return view! { <ErrorBox failure=failure /> }.into_any(),
                    Some(Ok(answer)) => {
                        let points = answer
                            .series
                            .into_iter()
                            .map(|(k, p)| (k, p.into_iter().filter_map(|q| q.v.map(|v| (q.t, v))).collect()))
                            .collect();
                        let source = if answer.resolution == "raw" { t("overview.source_raw") } else { t("overview.source_aggregate") };
                        (points, now - range.get(), now, source)
                    }
                }
            }
            Some(Ok(_)) => (live.get(), opened, now_seconds(), t("overview.source_live")),
        };
        let active = recorder.get().and_then(|r| r.ok()).is_some_and(|i| i.active);
        view! {
            <Alarm discovery=discovery.clone() latest=latest_values.clone() />
            <Tiles discovery=discovery.clone() latest=latest_values />
            <div class="toolbar">
                <p class="source" data-recorder=if active { "active" } else { "inactive" }>{source}</p>
                {active
                    .then(|| {
                        view! {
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
                        }
                    })}
            </div>
            <Charts discovery=discovery points=points from=from to=to />
        }
        .into_any()
    };

    view! {
        <section class="overview">
            <h1>{move || t("overview.title")}</h1>
            {move || match units() {
                Some(Err(failure)) => view! { <ErrorBox failure=failure /> }.into_any(),
                _ => body().into_any(),
            }}
        </section>
    }
}
