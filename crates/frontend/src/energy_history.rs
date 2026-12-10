//! Operating history for a single heating circuit.

use crate::format::{date_text, option_label};
use crate::state::{Failure, get, t, tf};
use crate::widgets::ErrorBox;
use catalogue::{Catalogue, Unit, energy::zurich, graphs::{CIRCUIT_STATE, Series}};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use wasm_bindgen::JsCast;

const DETAIL: &str = "circuit-history";

#[derive(Clone, Deserialize)]
struct History {
    resolution: String,
    series: BTreeMap<String, Vec<Reading>>,
    #[serde(default)]
    incomplete: BTreeSet<String>,
    next: Option<i64>,
}

#[derive(Clone, Deserialize)]
struct Reading {
    t: i64,
    v: Option<f64>,
    min: Option<f64>,
    max: Option<f64>,
}

#[derive(Debug, Clone, Copy, Ord, PartialOrd, Eq, PartialEq)]
enum Observation {
    State(i64),
    Mixed,
    Unknown,
    Gap,
}

/// A quarter's extrema distinguish a recorded state from several states in the same aggregate.
fn observation(reading: &Reading, raw: bool, codes: &[i64]) -> Observation {
    let Some(value) = reading.v else { return Observation::Gap };
    let candidate = match (reading.min, reading.max) {
        (Some(low), Some(high)) if low < high => return Observation::Mixed,
        (Some(low), Some(high)) if low == high => low,
        (None, None) if raw => value,
        _ => return Observation::Unknown,
    };
    codes.iter().find(|&&code| code as f64 == candidate).map_or(Observation::Unknown, |&code| Observation::State(code))
}

fn local_time(seconds: i64) -> String {
    let wall = zurich::local(seconds);
    let day = wall.div_euclid(zurich::DAY);
    let clock = wall.rem_euclid(zurich::DAY);
    let time = format!("{} {:02}:{:02}:{:02}", date_text(day), clock / 3600, clock / 60 % 60, clock % 60);
    if zurich::at_clock(day, clock).1 == zurich::Clock::Twice {
        format!("{time} UTC+{}", zurich::offset(seconds) / 3600)
    } else {
        time
    }
}

/// Only adjacent equal observations represent a single entry in the timeline.
fn chronology(readings: &[Reading], start: i64, end: i64, raw: bool, codes: &[i64]) -> Vec<(i64, Observation)> {
    let mut entries = Vec::new();
    for point in readings.iter().filter(|p| p.t >= start && p.t < end) {
        let state = observation(point, raw, codes);
        if entries.last().map(|(_, previous)| *previous) != Some(state) {
            entries.push((point.t, state));
        }
    }
    entries
}

#[derive(Clone, Default)]
struct Timeline {
    entries: Vec<(i64, Observation)>,
    incomplete: bool,
    window: (i64, i64),
}

pub(super) fn history_link(label: String, unit: Unit, start: i64, end: i64) -> impl IntoView {
    let href = format!("{}?from={start}&to={end}#{DETAIL}", crate::format::unit_href(unit));
    view! { <a href=href>{label}</a> }
}

#[component]
pub(super) fn CircuitHistory(unit: Unit) -> impl IntoView {
    let query = leptos_router::hooks::use_query_map();
    let hash = leptos_router::hooks::use_location().hash;
    move || {
        let query = query.read();
        let bound = |name| query.get(name)?.parse::<i64>().ok().filter(|n| (0..=253402300799).contains(n));
        let now = ui_kit::format::now_seconds() as i64;
        let selected = bound("from").zip(bound("to"));
        let (start, end) = selected.unwrap_or((now - 86400, now));
        let end = end.min(now + 1);
        let open = hash.get().trim_start_matches('#') == DETAIL;
        view! { <PeriodHistory unit=unit start=start end=end open=open rolling=selected.is_none() /> }
    }
}

#[component]
fn PeriodHistory(unit: Unit, start: i64, end: i64, open: bool, rolling: bool) -> impl IntoView {
    let window = Memo::new(move |_| {
        if rolling && let Some(at) = crate::live::round() {
            let now = ui_kit::format::now_seconds() as i64;
            if (end..=now).contains(&at) { return (at - zurich::DAY, at); }
        }
        (start, end)
    });
    let date_field = |first: bool| {
        let navigate = leptos_router::hooks::use_navigate();
        let day = |at| zurich::local(at).div_euclid(zurich::DAY);
        let today = day(ui_kit::format::now_seconds() as i64);
        let first_day = day(start).min(today);
        let last_day = day(end - 1).min(today);
        view! {
            <label>{t(if first { "energy.from" } else { "energy.to" })}
                <input type="date" prop:value=zurich::format_date(if first { first_day } else { last_day })
                    max=zurich::format_date(if first { last_day } else { today })
                    min=(!first).then(|| zurich::format_date(first_day))
                    on:change=move |ev| {
                        let Some(selected) = zurich::parse_date(&event_target_value(&ev)) else { return };
                        let now = ui_kit::format::now_seconds() as i64;
                        if selected > day(now) { return; }
                        let (start, end) = window.get_untracked();
                        let (from, to) = if first {
                            (zurich::midnight(selected), end)
                        } else {
                            (start, zurich::midnight(selected + 1).min(now + 1))
                        };
                        if from < to {
                            navigate(&format!("{}?from={from}&to={to}#{DETAIL}", crate::format::unit_href(unit)), Default::default());
                        }
                    } />
            </label>
        }
    };
    let series = Series::new(unit, CIRCUIT_STATE).key();
    let key = series.clone();
    let dp = Catalogue::embedded().find(unit, CIRCUIT_STATE).expect("catalogued circuit operating state");
    let result = RwSignal::new(None::<Result<Timeline, Failure>>);
    let opened = RwSignal::new(open);
    let loading = RwSignal::new(false);
    let requested = RwSignal::new(None);
    let load = Callback::new(move |(start, end): (i64, i64)| {
        if end <= start || loading.get_untracked() || requested.get_untracked() == Some((start, end)) { return; }
        requested.set(Some((start, end)));
        loading.set(true);
        let path = format!("/api/history?series={key}&from={start}&to={end}&whole_intervals=true");
        let key = key.clone();
        spawn_local(async move {
            let codes: Vec<_> = dp.options().into_iter().map(|(code, _)| code).collect();
            let mut timeline = Timeline { window: (start, end), ..Default::default() };
            let mut cursor = start;
            loop {
                let page = match get::<History>(&format!("{path}&state_cursor={cursor}")).await {
                    Ok(page) => page,
                    Err(error) => {
                        let _ = result.try_set(Some(Err(error)));
                        let _ = loading.try_set(false);
                        return;
                    }
                };
                if result.try_with_untracked(|_| ()).is_none() { return; }
                let points = page.series.get(&key).map_or(&[][..], Vec::as_slice);
                for (at, state) in chronology(points, cursor, end, page.resolution == "raw", &codes) {
                    if timeline.entries.last().map(|&(_, previous)| previous) != Some(state) {
                        timeline.entries.push((at, state));
                    }
                }
                timeline.incomplete |= page.incomplete.contains(&key);
                let Some(next) = page.next else { break };
                if next <= cursor || next >= end {
                    let _ = result.try_set(Some(Err(Failure::Unreachable("invalid circuit history continuation".to_owned()))));
                    let _ = loading.try_set(false);
                    return;
                }
                cursor = next;
            }
            let _ = result.try_set(Some(Ok(timeline)));
            let _ = loading.try_set(false);
        });
    });
    Effect::new(move |_| {
        if opened.get() && !loading.get() { load.run(window.get()); }
    });
    let body = move || {
        if end <= start { return view! { <p>{t("energy.circuit_history_empty")}</p> }.into_any() }
        result.with(|answer| match answer {
            None => view! { <p role="status">{t("value.loading")}</p> }.into_any(),
            Some(Err(error)) => view! {
                <ErrorBox failure=error.clone() />
                <button type="button" on:click=move |_| { requested.set(None); load.run(window.get_untracked()); }>{t("ui.view.retry")}</button>
            }.into_any(),
            Some(Ok(timeline)) => {
                let (start, end) = timeline.window;
                let states = &timeline.entries;
                if states.iter().all(|(_, state)| *state == Observation::Gap) {
                    return view! { <p data-history-series=series.clone()>{t("energy.circuit_history_empty")}</p> }.into_any();
                }
                let gap = timeline.incomplete && !states.iter().any(|(_, state)| *state == Observation::Gap);
                let rows = states.iter().enumerate().map(|(index, &(at, state))| {
                    let until = states.get(index + 1).map_or(end, |&(next, _)| next);
                    let (code, label) = match state {
                        Observation::State(code) => (Some(code.to_string()), option_label(dp, code)),
                        Observation::Mixed => (None, t("energy.circuit_history_mixed")),
                        Observation::Unknown => (None, t("energy.circuit_history_unknown")),
                        Observation::Gap => (None, t("energy.circuit_history_gap")),
                    };
                    view! { <tr data-at=at data-until=until data-state-code=code><td>{local_time(at)}</td><td>{local_time(until)}</td><td>{label}</td></tr> }
                }).collect_view();
                view! {
                    <table data-history-series=series.clone()>
                        <caption>{tf("energy.circuit_history_range", &[("from", local_time(start)), ("to", local_time(end))])}</caption>
                        <thead><tr><th scope="col">{t("energy.from")}</th><th scope="col">{t("energy.to")}</th><th scope="col">{t("table.state")}</th></tr></thead>
                        <tbody>{rows}</tbody>
                    </table>
                    {gap.then(|| view! { <small>{t("energy.circuit_history_gap")}</small> })}
                }.into_any()
            }
        })
    };
    view! {
        <details class="energy-circuit-history" open=open on:toggle=move |ev: web_sys::Event| {
            if let Some(details) = ev.target().and_then(|el| el.dyn_into::<web_sys::HtmlDetailsElement>().ok()) { opened.set(details.open()); }
        }>
            <summary id=DETAIL>{t("energy.circuit_history")}</summary>
            <div class="history-dates">{date_field(true)}{date_field(false)}</div>
            {body}
        </details>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chronological_states_keep_returns_and_interruptions_in_the_selected_period() {
        let readings: Vec<_> = [Some(1.), Some(0.), Some(0.), Some(1.), Some(0.), None, Some(0.), Some(1.)]
            .into_iter().enumerate().map(|(i, v)| Reading { t: i as i64, v, min: None, max: None }).collect();
        use Observation::{Gap, State};
        assert_eq!(chronology(&readings, 1, 7, true, &[0, 1]), [(1, State(0)), (3, State(1)), (4, State(0)), (5, Gap), (6, State(0))]);
    }

    #[test]
    fn f24_a_mixed_or_missing_circuit_reading_never_invents_a_state() {
        let classify = |raw, v, min, max| observation(&Reading { t: 0, v, min, max }, raw, &[0, 1, 2]);
        assert_eq!(classify(true, Some(1.0), None, None), Observation::State(1));
        for raw in [true, false] {
            assert_eq!(classify(raw, Some(1.0), Some(0.0), Some(2.0)), Observation::Mixed);
            assert_eq!(classify(raw, Some(2.0), Some(2.0), Some(2.0)), Observation::State(2));
            assert_eq!(classify(raw, Some(5.0), Some(5.0), Some(5.0)), Observation::Unknown);
            assert_eq!(classify(raw, None, None, None), Observation::Gap);
        }
        assert_eq!(classify(false, Some(1.0), None, None), Observation::Unknown);
    }
}
