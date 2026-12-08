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

/// Even raw history may be thinned. Its min/max retain changes hidden by an average.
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
    let time = format!("{} {:02}:{:02}", date_text(day), clock / 3600, clock / 60 % 60);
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
        let now = (js_sys::Date::now() / 1000.0) as i64;
        let (start, end) = bound("from").zip(bound("to")).unwrap_or((now - 86400, now));
        let open = hash.get().trim_start_matches('#') == DETAIL;
        view! { <PeriodHistory unit=unit start=start end=end open=open /> }
    }
}

#[component]
fn PeriodHistory(unit: Unit, start: i64, end: i64, open: bool) -> impl IntoView {
    let series = Series::new(unit, CIRCUIT_STATE).key();
    let path = format!("/api/history?series={series}&from={start}&to={end}&whole_intervals=true");
    let result = RwSignal::new(None::<Result<History, Failure>>);
    let started = RwSignal::new(false);
    let load = Callback::new(move |()| {
        if end <= start || started.get_untracked() { return }
        started.set(true);
        result.set(None);
        let path = path.clone();
        spawn_local(async move {
            let answer = get::<History>(&path).await;
            let _ = result.try_set(Some(answer));
        });
    });
    if open { load.run(()); }
    let body = move || {
        if end <= start { return view! { <p>{t("energy.circuit_history_empty")}</p> }.into_any() }
        result.with(|answer| match answer {
            None => view! { <p role="status">{t("value.loading")}</p> }.into_any(),
            Some(Err(error)) => view! {
                <ErrorBox failure=error.clone() />
                <button type="button" on:click=move |_| { started.set(false); load.run(()); }>{t("ui.view.retry")}</button>
            }.into_any(),
            Some(Ok(history)) => {
                let dp = Catalogue::embedded().find(unit, CIRCUIT_STATE).expect("catalogued circuit operating state");
                let codes: Vec<_> = dp.options().into_iter().map(|(code, _)| code).collect();
                let points = history.series.get(&series).map_or(&[][..], Vec::as_slice);
                let states = chronology(points, start, end, history.resolution == "raw", &codes);
                if states.iter().all(|(_, state)| *state == Observation::Gap) {
                    return view! { <p data-history-series=series.clone()>{t("energy.circuit_history_empty")}</p> }.into_any();
                }
                let gap = history.incomplete.contains(&series) && !states.iter().any(|(_, state)| *state == Observation::Gap);
                let rows = states.into_iter().map(|(at, state)| {
                    let (code, label) = match state {
                        Observation::State(code) => (Some(code.to_string()), option_label(dp, code)),
                        Observation::Mixed => (None, t("energy.circuit_history_mixed")),
                        Observation::Unknown => (None, t("energy.circuit_history_unknown")),
                        Observation::Gap => (None, t("energy.circuit_history_gap")),
                    };
                    view! { <tr data-at=at data-state-code=code><td>{local_time(at)}</td><td>{label}</td></tr> }
                }).collect_view();
                view! {
                    <table data-history-series=series.clone()>
                        <caption>{tf("energy.circuit_history_range", &[("from", local_time(start)), ("to", local_time(end))])}</caption>
                        <thead><tr><th scope="col">{t("changes.time")}</th><th scope="col">{t("table.state")}</th></tr></thead>
                        <tbody>{rows}</tbody>
                    </table>
                    {gap.then(|| view! { <small>{t("energy.circuit_history_gap")}</small> })}
                }.into_any()
            }
        })
    };
    view! {
        <details class="energy-circuit-history" open=open on:toggle=move |ev: web_sys::Event| {
            if ev.target().and_then(|el| el.dyn_into::<web_sys::HtmlDetailsElement>().ok()).is_some_and(|details| details.open()) {
                load.run(());
            }
        }>
            <summary id=DETAIL>{t("energy.circuit_history")}</summary>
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
