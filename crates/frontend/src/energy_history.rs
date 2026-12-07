//! Recorded operating states of the heating circuits during the selected energy report.

use crate::energy::{consumer_label, limits_text};
use crate::format::{date_text, option_label};
use crate::state::{Failure, get, t, tf};
use crate::widgets::ErrorBox;
use catalogue::{Catalogue, Unit, energy::{Consumer, ConsumerCost, zurich}, graphs::{CIRCUIT_STATE, Series}};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use wasm_bindgen::JsCast;

const DETAIL: &str = "energy-circuit-history";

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
    let clock = zurich::local(seconds).rem_euclid(86400);
    format!("{} {:02}:{:02}", date_text(zurich::local_day(seconds)), clock / 3600, clock / 60 % 60)
}


pub(super) fn history_link(label: String) -> impl IntoView {
    view! { <a href=format!("#{DETAIL}") on:click=move |event| {
        event.prevent_default();
        if let Some(summary) = document().get_element_by_id(DETAIL).and_then(|el| el.dyn_into::<web_sys::HtmlElement>().ok())
            && let Some(details) = summary.parent_element().and_then(|el| el.dyn_into::<web_sys::HtmlDetailsElement>().ok()) {
            details.set_open(true);
            let _ = summary.focus();
            summary.scroll_into_view();
        }
    }>{label}</a> }
}

#[component]
pub(super) fn CircuitHistory(circuits: Vec<Consumer>, start: i64, end: i64, amounts: BTreeMap<String, ConsumerCost>, partial: bool) -> impl IntoView {
    let keys: Vec<_> = circuits.iter().filter_map(|c| c.circuit().map(|unit| (*c, Series::new(unit, CIRCUIT_STATE).key()))).collect();
    let series = keys.iter().map(|(_, key)| key.as_str()).collect::<Vec<_>>().join(",");
    let result = RwSignal::new(None::<Result<History, Failure>>);
    let started = RwSignal::new(false);
    let load = Callback::new(move |()| {
        if end <= start || started.get_untracked() { return }
        started.set(true);
        result.set(None);
        let path = format!("/api/history?series={series}&from={start}&to={end}&whole_intervals=true");
        spawn_local(async move {
            let answer = get::<History>(&path).await;
            let _ = result.try_set(Some(answer));
        });
    });
    let retry = move |_| {
        started.set(false);
        load.run(());
    };
    let bounds = circuits.iter().filter_map(|code| {
        let v = amounts.get(code.code())?;
        let actual = v.possible_kwh > 0.0 || v.possible_chf != 0.0 || v.possible_negative_chf != 0.0;
        let projected = v.projected_possible_kwh > 0.0 || v.projected_possible_chf != 0.0 || v.projected_possible_negative_chf != 0.0;
        if !actual && !projected { return None }
        let amounts = |key, energy: [f64; 2], money: [f64; 2]| {
            let value = format!("{} kWh · {} CHF", limits_text(energy[0], energy[1], 1), limits_text(money[0], money[1], 2));
            tf(key, &[("value", value)])
        };
        let recorded = actual.then(|| amounts("energy.circuit_bounds_recorded", [v.kwh, v.kwh + v.possible_kwh], [v.chf + v.possible_negative_chf, v.chf + v.possible_chf]));
        let forecast = projected.then(|| amounts("energy.circuit_bounds_projected",
            [v.projected_kwh, v.projected_kwh + v.projected_possible_kwh], [v.projected_chf + v.projected_possible_negative_chf, v.projected_chf + v.projected_possible_chf]));
        Some(view! {
            <dt>{consumer_label(code.code())}</dt>
            <dd>{recorded}{forecast.map(|text| view! { <span class="note">{text}</span> })}{partial.then(|| view! { " " {t("energy.partial_short")} })}
            </dd>
        })
    }).collect::<Vec<_>>();
    let body = move || {
        if end <= start { return view! { <p>{t("energy.circuit_history_future")}</p> }.into_any() }
        result.with(|answer| match answer {
            None => view! { <p role="status">{t("value.loading")}</p> }.into_any(),
            Some(Err(error)) => view! { <ErrorBox failure=error.clone() /><button type="button" on:click=retry>{t("ui.view.retry")}</button> }.into_any(),
            Some(Ok(history)) => {
                let dp = Catalogue::embedded().find(Unit::sub(1, 1), CIRCUIT_STATE).expect("catalogued circuit operating state");
                let codes: Vec<_> = dp.options().into_iter().map(|(code, _)| code).collect();
                let rows = keys.iter().map(|(consumer, key)| {
                    let mut observations: BTreeSet<_> = history.series.get(key).into_iter().flatten().filter(|p| p.t >= start && p.t < end)
                        .map(|p| observation(p, history.resolution == "raw", &codes)).collect();
                    if history.incomplete.contains(key) { observations.insert(Observation::Gap); }
                    let none = observations.is_empty() || observations.iter().all(|v| *v == Observation::Gap);
                    let values = observations.into_iter().filter(|v| !none || *v != Observation::Gap).map(|value| {
                        let (code, label) = match value {
                            Observation::State(code) => (Some(code.to_string()), option_label(dp, code)),
                            Observation::Mixed => (None, t("energy.circuit_history_mixed")),
                            Observation::Unknown => (None, t("energy.circuit_history_unknown")),
                            Observation::Gap => (None, t("energy.circuit_history_gap")),
                        };
                        view! { <li data-state-code=code>{label}</li> }
                    }).collect_view();
                    view! { <tr data-history-series=key.clone()><th scope="row">{consumer_label(consumer.code())}</th><td>
                        {none.then(|| view! { <span>{t("energy.circuit_history_empty")}</span> })}
                        {(!none).then(|| view! { <ul class="circuit-state-list">{values}</ul> })}
                    </td></tr> }
                }).collect_view();
                view! {
                    <table class="circuit-history-table">
                        <caption>{tf("energy.circuit_history_range", &[("from", local_time(start)), ("to", local_time(end))])}</caption>
                        <thead><tr><th scope="col">{t("table.unit")}</th><th scope="col">{t("energy.circuit_history_observed")}</th></tr></thead>
                        <tbody>{rows}</tbody>
                    </table>
                }.into_any()
            }
        })
    };
    view! {
        <details class="energy-circuit-history" on:toggle=move |ev: web_sys::Event| {
            if ev.target().and_then(|node| node.dyn_into::<web_sys::HtmlDetailsElement>().ok()).is_some_and(|details| details.open()) { load.run(()) }
        }>
            <summary id=DETAIL>{t("energy.circuit_history")}</summary>
            {(!bounds.is_empty()).then(|| view! {
                <p>{t("energy.circuit_history_limits")}</p>
                <dl class="circuit-bounds-list" data-energy="possible_amounts">{bounds}</dl>
            })}
            {body}
        </details>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
