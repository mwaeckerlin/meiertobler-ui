//! The energy costs: energy and costs per consumer for a day, a month, a year or a range, and the
//! settings of the tariffs and of the assignment of the energy to the consumers.

use crate::format::{date_text, day_label, failure_text, now_seconds, number, number_plain, unit_name};
use ui_kit::charts::{Stack, StackedBarChart};
use crate::state::{Failure, get, lang, t, tf, url};
use crate::widgets::{ErrorBox, Help};
use ui_kit::editors::FormRow;
use catalogue::energy::{
    self, Component, Consumer, ConsumerCost, EnergySettings, Fee, FeeAllocation, Interval, MergeConflict, Part, Report, ReportRow, Step, TariffPeriod, Window, zurich,
};
use catalogue::tariffs::{self, TemplateChoice};
use catalogue::Unit;
use i18n::Lang;
use leptos::prelude::*;
use leptos::task::spawn_local;
use leptos_router::components::Redirect;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use wasm_bindgen::JsCast;

/// The place of the tariff and allocation settings: the group «Energiekosten» of the settings page.
fn settings_href() -> String {
    url("settings#energy")
}

const HEATER_SETTINGS_ID: &str = "energy-heaters";

pub(crate) fn heater_settings_link() -> AnyView {
    view! { <a href=url(&format!("settings#{HEATER_SETTINGS_ID}"))>{t("energy.heater_settings")}</a> }.into_any()
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
struct ReportAnswer {
    active: bool,
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    report: Option<Report>,
    #[serde(default)]
    recalculating: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
struct SettingsAnswer {
    enabled: bool,
    #[serde(default)]
    reason: Option<String>,
    may_configure: bool,
    settings: EnergySettings,
    /// The state of the stored settings, which a save names so it never replaces a newer one.
    #[serde(default)]
    version: Option<String>,
    #[serde(default)]
    recalculating: bool,
    /// The consumers a fixed share of the fees can go to, by code, in the order of the form.
    #[serde(default)]
    consumers: Vec<String>,
}

/// What the page shows: one day, one month, one year, or a range of days.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Span {
    Day,
    Month,
    Year,
    Range,
}

const SPANS: [(Span, &str); 4] =
    [(Span::Day, "energy.span_day"), (Span::Month, "energy.span_month"), (Span::Year, "energy.span_year"), (Span::Range, "energy.span_range")];

/// The first and the last local day of a selection.
fn bounds(span: Span, anchor: i64, range: (i64, i64)) -> (i64, i64) {
    let (year, month, _) = zurich::civil_from_days(anchor);
    let first_of_month = zurich::days_from_civil(year, month, 1);
    match span {
        Span::Day => (anchor, anchor),
        Span::Month => (first_of_month, first_of_month + zurich::days_in_month(year, month) - 1),
        Span::Year => (zurich::days_from_civil(year, 1, 1), zurich::days_from_civil(year, 12, 31)),
        Span::Range => (range.0.min(range.1), range.0.max(range.1)),
    }
}

/// A day is shown per hour, a month per day, a year per month; a range lets the service choose.
fn step_of(span: Span) -> Option<&'static str> {
    match span {
        Span::Day => Some("hour"),
        Span::Month => Some("day"),
        Span::Year => Some("month"),
        Span::Range => None,
    }
}

/// The anchor one day, month or year earlier or later.
fn shift(span: Span, anchor: i64, by: i64) -> i64 {
    let (year, month, _) = zurich::civil_from_days(anchor);
    match span {
        Span::Day | Span::Range => anchor + by,
        Span::Month => {
            let index = year * 12 + i64::from(month) - 1 + by;
            zurich::days_from_civil(index.div_euclid(12), (index.rem_euclid(12) + 1) as u32, 1)
        }
        Span::Year => zurich::days_from_civil(year + by, 1, 1),
    }
}

/// The label of a row of the report on the axis and in the table.
fn row_label(row: &ReportRow, step: Step) -> String {
    match step {
        Step::Hour => row.label.get(11..).unwrap_or(&row.label).to_owned(),
        Step::Day => day_label(&row.label),
        Step::Month => match row.label.split_once('-') {
            Some((y, m)) if matches!(lang(), Lang::De | Lang::Fr) => format!("{m}.{y}"),
            Some((y, m)) => format!("{m}/{y}"),
            None => row.label.clone(),
        },
        Step::Year => row.label.clone(),
    }
}

/// A share as the language writes a percentage, in whole percent; a share above 0 and below 1 %
/// reads «< 1 %» and one above 99 % and below 100 % «> 99 %», so rounding never hides that a share
/// exists or is incomplete.
fn percent(part: f64, whole: f64) -> String {
    let share = part / whole * 100.0;
    if share > 0.0 && share < 1.0 {
        tf("energy.percent_below", &[("value", number(1.0, 0))])
    } else if share > 99.0 && share < 100.0 {
        tf("energy.percent_above", &[("value", number(99.0, 0))])
    } else {
        tf("energy.percent", &[("value", number(share, 0))])
    }
}

/// Keep the circuit number next to the name configured on the appliance.
pub(crate) fn consumer_label(code: &str) -> String {
    match Consumer::parse(code).and_then(Consumer::circuit) {
        Some(unit) => crate::format::circuit_name(unit, crate::state::configured_unit_label(unit).as_deref()),
        None => t(&format!("energy.consumer_{code}")),
    }
}

/// The colour slot of a consumer in the charts; slot 6 is the row of the unallocated fees. The
/// heating and cooling of an unknown circuit take a muted colour of the first and of the second circuit.
pub(crate) fn slot(consumer: Consumer) -> usize {
    match consumer {
        Consumer::Circuit1 => 1,
        Consumer::Circuit2 => 7,
        Consumer::Circuit3 => 9,
        Consumer::Heating => 10,
        Consumer::Cooling => 11,
        Consumer::HotWater => 2,
        Consumer::Pool => 3,
        Consumer::HeaterBuffer => 4,
        Consumer::HeaterHotWater => 5,
        Consumer::Other => 8,
    }
}

/// The code of a projection method as the service sends it: `degree_hours_heating`, `mean`, ….
fn method_code(method: &impl Serialize) -> String {
    serde_json::to_value(method).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default()
}

/// The sentence for a report the service cannot give, by its reason.
fn inactive_text(reason: &str) -> String {
    let key = format!("energy.inactive_{reason}");
    if i18n::table(lang()).contains_key(&key) { t(&key) } else { t("energy.inactive") }
}

/// The place of a value in the settings as the user reads it: `Tarifperiode ab 01.01.2026 · Preisbestandteil 2 · Preis`.
pub fn field_label(path: &str) -> String {
    let mut parts = Vec::new();
    let mut segments = path.split('/');
    while let Some(segment) = segments.next() {
        match segment {
            "period" => {
                let key = segments.next().unwrap_or_default();
                let date = zurich::parse_date(key).map(date_text).unwrap_or_else(|| key.trim_start_matches('#').to_owned());
                parts.push(tf("energy.log_period", &[("date", date)]));
            }
            "component" | "window" | "fee" => match segments.next().filter(|n| !n.is_empty()) {
                Some(n) => parts.push(tf(&format!("energy.log_{segment}"), &[("number", n.to_owned())])),
                None => parts.push(t(&format!("energy.log_{segment}s"))),
            },
            "fee_share" => parts.push(tf("energy.log_fee_share", &[("consumer", consumer_label(segments.next().unwrap_or_default()))])),
            "template" => {
                let field = segments.next().unwrap_or("city");
                parts.push(t(&format!("energy.field_template_{field}")));
                // the number of an option names its place, not a field
                if field == "option" {
                    segments.next();
                }
            }
            "assignment" => {}
            field => parts.push(t(&format!("energy.field_{field}"))),
        }
    }
    parts.join(" · ")
}

/// A value of the energy settings in the change log.
pub fn setting_value_text(field: &str, value: Option<&Value>) -> String {
    let last = field.rsplit('/').next().unwrap_or_default();
    match value {
        // a pool circuit stored as nothing, before the automatic detection, means no pool
        None | Some(Value::Null) if last == "pool_circuit" => t("energy.no_pool"),
        Some(Value::String(text)) if last == "pool_circuit" && text == energy::POOL_AUTO => t("energy.pool_auto"),
        Some(Value::String(text)) if last == "pool_circuit" && text == energy::POOL_NONE => t("energy.no_pool"),
        None | Some(Value::Null) => t("energy.not_set"),
        Some(Value::String(text)) if text.is_empty() => t("energy.not_set"),
        Some(Value::String(text)) if last == "interval" || last == "fee_allocation" => t(&format!("energy.option_{text}")),
        Some(Value::String(text)) if last == "pool_circuit" => Unit::parse(text).map(unit_name).unwrap_or_else(|| text.clone()),
        Some(value) => i18n::plain_value(lang(), value),
    }
}

/// A refusal of the service with the place it names, else the sentence of the failure.
pub fn failure_with_field(failure: &Failure) -> String {
    let params = failure.params();
    match params.get("field").and_then(Value::as_str) {
        Some(field) => format!("{} {}", failure_text(failure), tf("energy.at_field", &[("field", field_label(field))])),
        None => failure_text(failure),
    }
}

/// The stacks of the cost chart and of the energy chart of a report, one value per row: each
/// consumer's recorded amount, the fixed fees no consumer carries, and «<name>: Hochrechnung», the
/// projected amount of each consumer and of those fees on top. The page «Energiekosten» and the
/// charts per day of the overview draw the same stacks, so their totals agree.
pub(crate) fn report_stacks(report: &Report) -> (Vec<Stack>, Vec<Stack>) {
    let cost = |row: &ReportRow, c: Consumer| row.consumers.get(c.code()).cloned().unwrap_or_default();
    let ordered: Vec<_> = report.consumers.iter().copied().filter(|c| *c != Consumer::Other).collect();
    let energy_missing = |c: Consumer| report.circuit_allocation_missing(c) || report.heater_hours_without_power.contains_key(c.code());
    let label = |c: Consumer| if energy_missing(c) {
        tf("energy.consumer_fees", &[("name", consumer_label(c.code()))])
    } else { consumer_label(c.code()) };
    // a row without any recorded or projected value is a gap in the chart; a row after now carries
    // its projection. A projected row carries the fee shares its projected energy allocates.
    let known = |r: &ReportRow| r.covered > 0 || r.kwh != 0.0 || r.projected_seconds > 0 || r.forecast_seconds > 0 || r.projected_kwh != 0.0;
    let mut money: Vec<Stack> = ordered
        .iter()
        .filter(|c| !energy_missing(**c) || report.rows.iter().any(|r| { let v = cost(r, **c); v.chf != 0.0 || v.projected_chf != 0.0 }))
        .map(|c| Stack {
            label: label(*c),
            slot: slot(*c),
            values: report.rows.iter().map(|r| report.row_cost(r, *c, false)).collect(),
            projected: false,
        })
        .collect();
    if report.rows.iter().any(|r| r.fees_unallocated_chf != 0.0) {
        money.push(Stack {
            label: t("energy.fees_unallocated"),
            slot: 6,
            values: report.rows.iter().map(|r| report.row_unallocated_cost(r, false)).collect(),
            projected: false,
        });
    }
    let mut energy: Vec<Stack> = ordered
        .iter()
        .filter(|c| !energy_missing(**c))
        .map(|c| Stack {
            label: label(*c),
            slot: slot(*c),
            values: report.rows.iter().map(|r| {
                let v = cost(r, *c);
                (known(r) && !report.row_circuit_allocation_missing(r, *c, false)).then_some(v.kwh)
            }).collect(),
            projected: false,
        })
        .collect();
    // Each consumer's projection keeps the colour of its recorded amount.
    let projected = |r: &ReportRow| r.projected_seconds > 0 || r.forecast_seconds > 0 || r.projected_kwh != 0.0;
    for c in &ordered {
        let has = |value: fn(&ConsumerCost) -> f64| report.rows.iter().any(|r| value(&cost(r, *c)) != 0.0);
        let stack = |value: fn(&ConsumerCost) -> f64, money: bool| Stack {
            label: tf("energy.consumer_projection", &[("name", label(*c))]),
            slot: slot(*c),
            values: report.rows.iter().map(|r| {
                let value = value(&cost(r, *c));
                if money { report.row_cost(r, *c, true) } else {
                    (projected(r) && !report.row_circuit_allocation_missing(r, *c, true)).then_some(value)
                }
            }).collect(),
            projected: true,
        };
        if has(|v| v.projected_chf) {
            money.push(stack(|v| v.projected_chf, true));
        }
        if has(|v| v.projected_kwh) {
            energy.push(stack(|v| v.projected_kwh, false));
        }
    }
    if report.rows.iter().any(|r| r.projected_fees_unallocated_chf != 0.0) {
        money.push(Stack {
            label: tf("energy.consumer_projection", &[("name", t("energy.fees_unallocated"))]),
            slot: 6,
            values: report.rows.iter().map(|r| report.row_unallocated_cost(r, true)).collect(),
            projected: true,
        });
    }
    for (stacks, francs) in [(&mut money, true), (&mut energy, false)] {
        if total_chart(report, francs) {
            stacks.clear();
            for estimate in [false, true] {
                let values: Vec<_> = report.rows.iter().map(|r| {
                    let value = match (francs, estimate) {
                        (true, true) => r.projected_chf, (true, false) => r.chf,
                        (false, true) => r.projected_kwh, (false, false) => r.kwh,
                    };
                    (value != 0.0 || if estimate { projected(r) } else { r.covered > 0 }).then_some(value)
                }).collect();
                if !values.iter().flatten().any(|&v| v != 0.0) { continue }
                let name = t("energy.system_consumption");
                let label = if estimate { tf("energy.consumer_projection", &[("name", name)]) } else { name };
                stacks.push(Stack { label, slot: 1, values, projected: estimate });
            }
        }
    }
    (money, energy)
}

/// Show the installation total when consumption exists but no individual series has an amount.
fn total_chart(report: &Report, money: bool) -> bool {
    let has_amount = |row: &ReportRow| if money { row.chf != 0.0 || row.projected_chf != 0.0 } else { row.kwh != 0.0 || row.projected_kwh != 0.0 };
    report.rows.iter().any(has_amount) && !report.rows.iter().any(|row| {
        money && (row.fees_unallocated_chf != 0.0 || row.projected_fees_unallocated_chf != 0.0)
        || report.consumers.iter().filter(|c| **c != Consumer::Other).filter_map(|c| row.consumers.get(c.code())).any(|v| {
            if money { v.chf != 0.0 || v.projected_chf != 0.0 }
            else { v.kwh != 0.0 || v.projected_kwh != 0.0 }
        })
    })
}

pub(crate) fn report_chart_title(money: bool, per: &str) -> String {
    if money { t("energy.period_cost") } else { tf("energy.chart_energy", &[("per", per.to_owned())]) }
}

pub(crate) fn report_chart_empty(report: &Report) -> String {
    t(if report.total.shared_kwh > 0.0 || report.total.shared_projected_kwh > 0.0 { "energy.circuit_chart_empty" } else { "energy.no_data" })
}

/// Round outwards so a displayed lower or upper bound never excludes a possible amount.
pub(super) fn limits_text(low: f64, high: f64, decimals: usize) -> String {
    if low == high { return number(low, decimals) }
    let scale = 10_f64.powi(decimals as i32);
    let low_label = number((low * scale).floor() / scale, decimals);
    let high_label = number((high * scale).ceil() / scale, decimals);
    format!("{low_label} – {high_label}")
}

fn bounded_cell(field: &'static str, label: String, assigned: f64, bounds: [f64; 2], decimals: usize, unit: &str, partial: bool) -> AnyView {
    let [low, high] = bounds;
    let span = format!("{}{unit}", limits_text(low, high, decimals));
    view! {
        <td class="num" data-field=field data-label=label data-value=assigned.to_string() data-state="bounded"
            data-definite=assigned.to_string() data-min=low.to_string() data-max=high.to_string() data-partial=partial.then_some("true")>
            <span class="energy-amount">{span}
                {partial.then(|| view! {
                " " <span class="partial" data-energy="partial_mark">{t("energy.partial_short")}</span>
            })}</span>
        </td>
    }.into_any()
}

const REPORT_COLUMNS: [(&str, &str); 6] = [
    ("kwh", "energy.recorded_kwh"),
    ("kwh_projected", "energy.projected_kwh"),
    ("kwh_share", "energy.share_kwh"),
    ("chf", "energy.recorded_chf"),
    ("chf_projected", "energy.projected_chf"),
    ("chf_share", "energy.share_chf"),
];

/// The same column name labels a value in the comparison table and in its printed row.
fn report_column_label(field: &str) -> String {
    t(REPORT_COLUMNS.iter().find(|(name, _)| *name == field).expect("a report value has a column").1)
}

#[component]
fn ReportView(report: Report, recalculating: bool) -> impl IntoView {
    let summary = crate::energy_summary::summary(&report);
    let total = report.total.clone();
    let uncertain = total.consumers.get(Consumer::Other.code()).cloned().unwrap_or_default();
    let circuits: Vec<_> = report.consumers.iter().copied().filter(|c| c.circuit().is_some()).collect();
    let has_circuits = !circuits.is_empty();
    let circuit_history = has_circuits.then(|| view! {
        <crate::energy_history::CircuitHistory circuits=circuits start=total.start end=total.start + total.seconds
            amounts=total.consumers.clone() partial=total.partial />
    });
    let cost = |row: &ReportRow, c: Consumer| row.consumers.get(c.code()).cloned().unwrap_or_default();
    let mut notices: Vec<AnyView> = Vec::new();
    if !report.tariffs {
        notices.push(
            view! {
                <p class="message warning" data-energy="no_tariff">
                    {t("energy.no_tariff")} " " <a href=settings_href()>{t("energy.open_settings")}</a>
                </p>
            }
            .into_any(),
        );
    }
    if report.vat_unchecked {
        notices.push(
            view! {
                <p class="message warning" data-energy="vat_unchecked">
                    {t("energy.vat_unchecked")} " " <a href=settings_href()>{t("energy.open_settings")}</a>
                </p>
            }
            .into_any(),
        );
    }
    // a price the stored tariff selection needs and nobody entered: the sums leave it out
    if !report.partial.is_empty() {
        let items = report
            .partial
            .iter()
            .map(|m| {
                let key = match m.part {
                    Part::Energy => "energy.partial_energy",
                    // the text names the price itself, a grid price or a levy alike
                    Part::Grid | Part::Levy => "energy.partial_grid",
                };
                let date = zurich::parse_date(&m.valid_from).map(date_text).unwrap_or_else(|| m.valid_from.clone());
                let name = name_caption(&m.name).unwrap_or_else(|| m.name.clone());
                view! { <li data-missing=m.name.clone()>{tf(key, &[("name", name), ("date", date)])}</li> }
            })
            .collect_view();
        notices.push(
            view! {
                <div class="message warning" data-energy="partial">
                    <p>{t("energy.costs_partial")} " " <a href=settings_href()>{t("energy.open_settings")}</a></p>
                    <ul>{items}</ul>
                </div>
            }
            .into_any(),
        );
    }
    // time before the first tariff period is priced with that period's prices
    if let Some(from) = &report.assumed_from {
        let date = zurich::parse_date(from).map(date_text).unwrap_or_else(|| from.clone());
        notices.push(
            view! {
                <p class="message warning" data-energy="tariff_assumed">
                    {tf("energy.tariff_assumed", &[("date", date)])} " " <a href=settings_href()>{t("energy.open_settings")}</a>
                </p>
            }
            .into_any(),
        );
    }
    if total.projected_untariffed_kwh > 0.0 {
        notices.push(
            view! {
                <p class="message warning" data-energy="untariffed_projected">
                    {tf("energy.untariffed_projected", &[("kwh", number(total.projected_untariffed_kwh, 1))])} " "
                    <a href=settings_href()>{t("energy.open_settings")}</a>
                </p>
            }
            .into_any(),
        );
    }
    if total.seconds <= 0 && total.forecast_seconds > 0 {
        notices.push(view! { <p class="message info" data-energy="future">{t("energy.future_projected")}</p> }.into_any());
    } else if total.seconds <= 0 {
        notices.push(view! { <p class="message info" data-energy="future">{t("energy.future")}</p> }.into_any());
    } else if total.covered <= 0 && report.projection.share > 0.0 {
        notices.push(view! { <p class="message info" data-energy="all_projected">{t("energy.all_projected")}</p> }.into_any());
    } else if total.covered <= 0 {
        notices.push(view! { <p class="message info" data-energy="empty">{t("energy.no_data")}</p> }.into_any());
    } else if total.covered < total.seconds {
        let share = percent(total.covered as f64, total.seconds as f64);
        notices.push(view! { <p class="message warning" data-energy="gaps">{tf("energy.gaps", &[("share", share)])}</p> }.into_any());
    }
    if total.untariffed_kwh > 0.0 {
        notices.push(view! { <p class="message warning" data-energy="untariffed">{tf("energy.untariffed", &[("kwh", number(total.untariffed_kwh, 1))])}</p> }.into_any());
    }
    for (code, hours) in &report.heater_hours_without_power {
        let text = tf("energy.heater_without_power", &[("name", consumer_label(code)), ("hours", number(*hours, 1))]);
        notices.push(view! { <p class="message warning" data-energy="heater">{text}" "{heater_settings_link()}</p> }.into_any());
    }
    if recalculating {
        notices.push(view! { <p class="message info" data-energy="recalculating">{t("energy.recalculating")}</p> }.into_any());
    }

    let share = |part: f64, whole: f64| if whole.abs() > 1e-9 { percent(part, whole) } else { String::new() };
    // a sum that leaves out a price nobody entered says so beside the amount
    let partial = total.partial;
    let pump_note = (uncertain.kwh != 0.0 || uncertain.chf != 0.0 || uncertain.projected_kwh != 0.0 || uncertain.projected_chf != 0.0).then(|| {
        let explain = |key, kwh, chf| tf(key, &[("energy", number(kwh, 2)), ("cost", number(chf, 2))]);
        let observed = (uncertain.kwh != 0.0 || uncertain.chf != 0.0).then(|| explain("energy.pump_use_recorded", uncertain.kwh, uncertain.chf));
        let projected = (uncertain.projected_kwh != 0.0 || uncertain.projected_chf != 0.0).then(|| explain("energy.pump_use_projected", uncertain.projected_kwh, uncertain.projected_chf));
        view! { <p class="note" data-energy="pump_use">{t("energy.pump_use")} " " {observed} " " {projected}
            {partial.then(|| view! { " " <span class="partial">{t("energy.partial_short")}</span> })}
        </p> }
    });
    let unpriced_heater = !report.heater_hours_without_power.is_empty();
    // The denominator is the recorded system total until only a projection can give a share.
    let recorded_energy = total.kwh.abs() > 1e-9;
    let recorded_cost = total.chf.abs() > 1e-9;
    let label_for = |field: &str| match field {
        "kwh_share" => t(if recorded_energy { "energy.share_recorded_energy" } else { "energy.share_projected_energy" }),
        "chf_share" => t(if recorded_cost { "energy.share_recorded_cost" } else { "energy.share_projected_cost" }),
        _ => report_column_label(field),
    };
    // an amount carries its unrounded value, so a sum can be checked against its parts
    let amount = |field: &'static str, value: f64, decimals: usize, incomplete: bool, shared: Option<f64>| {
        let uncertain = shared.map(|_| match field { "kwh" => uncertain.kwh, "kwh_projected" => uncertain.projected_kwh, "chf" => uncertain.chf, _ => uncertain.projected_chf });
        view! {
            <td class="num" data-field=field data-label=report_column_label(field) data-value=value.to_string() data-shared=shared.map(|v| v.to_string()) data-uncertain-use=uncertain.map(|v| v.to_string()) data-partial=incomplete.then_some("true")>
                <span class="energy-amount">{number(value, decimals)}{incomplete.then(|| view! { " " <span class="partial" data-energy="partial_mark">{t("energy.partial_short")}</span> })}</span>
            </td>
        }
    };
    let row_of = |c: Consumer| {
        let value = cost(&total, c);
        let heater_unrated = report.heater_hours_without_power.contains_key(c.code());
        let missing = heater_unrated || report.circuit_allocation_missing(c);
        let recorded_missing = report.row_circuit_allocation_missing(&total, c, false);
        let projected_missing = report.row_circuit_allocation_missing(&total, c, true);
        let share_missing = missing || recorded_missing || projected_missing;
        let unknown_label = if heater_unrated { "energy.heater_rating_missing" } else { "energy.not_assigned" };
        let unknown = |field: &'static str, assigned: f64| view! {
            <td class="num" data-field=field data-label=label_for(field) data-state=if heater_unrated { "unrated" } else { "unassigned" } data-assigned-value=assigned.to_string() title=t(if heater_unrated { unknown_label } else { "energy.circuit_unassigned" })>
                <span class="energy-amount" aria-label=t(unknown_label)>{if field == "kwh" { t(unknown_label) } else { "—".into() }}</span>
            </td>
        }.into_any();
        let cell = |field: &'static str, base: f64, decimals: usize, francs: bool| {
            let projected = field.ends_with("projected");
            let (lower, upper) = match field {
                "kwh" => (0.0, value.possible_kwh),
                "kwh_projected" => (0.0, value.projected_possible_kwh),
                "chf" => (value.possible_negative_chf, value.possible_chf),
                "chf_projected" => (value.projected_possible_negative_chf, value.projected_possible_chf),
                _ => (0.0, 0.0),
            };
            if lower < upper {
                return bounded_cell(field, label_for(field), base, [base + lower, base + upper], decimals, "", francs && partial)
            }
            let absent = if francs { missing && base == 0.0 || (c.circuit().is_some() && report.row_cost(&total, c, projected).is_none()) }
                else { missing || if projected { projected_missing } else { recorded_missing } };
            if absent && (!francs || base == 0.0) { unknown(field, base) } else { amount(field, base, decimals, francs && partial, None).into_any() }
        };
        let fees_only = missing && value.possible_kwh == 0.0 && value.projected_possible_kwh == 0.0 && (value.chf != 0.0 || value.projected_chf != 0.0);
        let part = |field: &'static str| {
            let money = field == "chf_share";
            let recorded = if money { recorded_cost } else { recorded_energy };
            let combine = |current: f64, projection: f64| if recorded { current } else { current + projection };
            let (base, extra_low, extra_high, whole) = if money {
                (combine(value.chf, value.projected_chf), combine(value.possible_negative_chf, value.projected_possible_negative_chf),
                 combine(value.possible_chf, value.projected_possible_chf), combine(total.chf, total.projected_chf))
            } else {
                (combine(value.kwh, value.projected_kwh), 0.0, combine(value.possible_kwh, value.projected_possible_kwh),
                 combine(total.kwh, total.projected_kwh))
            };
            if extra_low < extra_high && whole.abs() > 1e-9 {
                let a = 100.0 * (base + extra_low) / whole;
                let b = 100.0 * (base + extra_high) / whole;
                bounded_cell(field, label_for(field), 100.0 * base / whole, [a.min(b), a.max(b)], 0, "%", money && partial)
            } else if heater_unrated || (recorded && recorded_missing) || (!recorded && projected_missing) {
                unknown(field, 0.0)
            } else {
                view! { <td class="num" data-field=field data-label=label_for(field)><span class="energy-amount">{share(base, whole)}</span></td> }.into_any()
            }
        };
        let name = consumer_label(c.code());
        let heading = if c.circuit().is_some() {
            crate::energy_history::history_link(name).into_any()
        } else {
            name.into_any()
        };
        view! {
            <tr data-consumer=c.code() data-allocation=if missing { Some("unknown") } else { share_missing.then_some("partial") }>
                <th scope="row">{heading}
                    {fees_only.then(|| view! { <small class="note">{t("energy.fees_only")}</small> })}
                </th>
                {cell("kwh", value.kwh, 1, false)}
                {cell("kwh_projected", value.projected_kwh, 1, false)}
                {part("kwh_share")}
                {cell("chf", value.chf, 2, true)}
                {cell("chf_projected", value.projected_chf, 2, true)}
                {part("chf_share")}
            </tr>
        }
    };
    let rows = report.consumers.iter().copied().filter(|c| *c != Consumer::Other).map(row_of).collect_view();
    // the unallocated fees, credits included, keep their row
    let fees = (total.fees_unallocated_chf != 0.0 || total.projected_fees_unallocated_chf != 0.0).then(|| {
        view! {
            <tr data-consumer="fees">
                <th scope="row">{t("energy.fees_unallocated")}</th>
                <td></td>
                <td></td>
                <td></td>
                <td class="num" data-field="chf" data-label=report_column_label("chf") data-value=total.fees_unallocated_chf.to_string()><span class="energy-amount">{number(total.fees_unallocated_chf, 2)}</span></td>
                <td class="num" data-field="chf_projected" data-label=report_column_label("chf_projected") data-value=total.projected_fees_unallocated_chf.to_string()>
                    <span class="energy-amount">{number(total.projected_fees_unallocated_chf, 2)}</span>
                </td>
                <td class="num" data-field="chf_share" data-label=label_for("chf_share")><span class="energy-amount">{if recorded_cost {
                    share(total.fees_unallocated_chf, total.chf)
                } else { share(total.fees_unallocated_chf + total.projected_fees_unallocated_chf, total.chf + total.projected_chf) }}</span></td>
            </tr>
        }
    });

    let labels: Vec<String> = report.rows.iter().map(|r| row_label(r, report.step)).collect();
    let (money, energy) = report_stacks(&report);
    let per = t(&format!("energy.per_{}", match report.step {
        Step::Hour => "hour",
        Step::Day => "day",
        Step::Month => "month",
        Step::Year => "year",
    }));
    let coverage = if total.seconds > 0 { percent(total.covered as f64, total.seconds as f64) } else { percent(0.0, 1.0) };
    let projection = &report.projection;
    let projected_share = percent(projection.share, 1.0);
    // the time after now up to the end of the range, whose energy is projected
    let forecast = (total.forecast_seconds > 0).then(|| {
        view! { <p data-energy="forecast">{tf("energy.coverage_forecast", &[("hours", number(total.forecast_seconds as f64 / 3600.0, 1))])}</p> }
    });
    // how each consumer is projected, and how sure the sum is: only where time is projected
    let estimate = (projection.share > 0.0 || total.forecast_seconds > 0).then(|| {
        let methods = report
            .consumers
            .iter()
            .filter(|c| **c != Consumer::Other)
            .filter_map(|c| projection.methods.get(c.code()).map(|m| (c.code(), method_code(m))))
            .map(|(code, method)| {
                view! {
                    <dt>{consumer_label(code)}</dt>
                    <dd data-consumer=code data-method=method.clone()>{t(&format!("energy.projection_{method}"))}</dd>
                }
            })
            .collect_view();
        let range_kwh = projection
            .range_kwh
            .map(|[low, high]| view! { <p data-energy="range_kwh">{tf("energy.projection_range_kwh", &[("low", number(low, 1)), ("high", number(high, 1))])}</p> });
        let range_chf = projection
            .range_chf
            .map(|[low, high]| view! { <p data-energy="range_chf">{tf("energy.projection_range_chf", &[("low", number(low, 2)), ("high", number(high, 2))])}</p> });
        let normals = (projection.normals_share > 0.0)
            .then(|| view! { <p data-energy="normals">{tf("energy.projection_normals", &[("share", percent(projection.normals_share, 1.0))])}</p> });
        view! {
            <p>{t("energy.projection_methods")}</p>
            <dl data-energy="methods">{methods}</dl>
            {range_kwh}
            {range_chf}
            {normals}
        }
    });
    // the hours after now, the methods, the estimate ranges and the climate normals stand in «Mehr dazu»
    let projection_details = (forecast.is_some() || estimate.is_some()).then(|| view! { <div class="energy-projection" data-energy="projection">{forecast}{estimate}</div> });
    // The consumer table is followed by one coverage line and the notices with their links.
    view! {
        {summary}
        <details class="energy-breakdown"><summary>{t("energy.period_details")}</summary><div class="scroll">
            <table class="energy-source-amounts energy-grid" data-range=format!("{} {}", report.from, report.to)>
                <caption>{t("energy.period_details")}</caption>
                <thead>
                    <tr>
                        <th scope="col">{t("energy.consumer")}</th>
                        {REPORT_COLUMNS.into_iter().map(|(field, _)| view! { <th scope="col" class="num">{ui_kit::text::abbreviated(&label_for(field))}</th> }).collect_view()}
                    </tr>
                </thead>
                <tbody>{rows}{fees}</tbody>
                <tfoot>
                    <tr data-consumer="total">
                        <th scope="row">{t("energy.total")}</th>
                        {amount("kwh", total.kwh, 1, unpriced_heater, Some(total.shared_kwh))}
                        {amount("kwh_projected", total.projected_kwh, 1, false, Some(total.shared_projected_kwh))}
                        <td></td>
                        {amount("chf", total.chf, 2, partial || unpriced_heater, Some(total.shared_chf))}
                        {amount("chf_projected", total.projected_chf, 2, partial, Some(total.shared_projected_chf))}
                        <td></td>
                    </tr>
                </tfoot>
            </table>
        </div>
        {pump_note}
        {(total.shared_kwh > 0.0 || total.shared_projected_kwh > 0.0 || total.shared_chf != 0.0 || total.shared_projected_chf != 0.0).then(|| view! {
            <div class="message info" data-energy="circuit_bounds">
                {(!has_circuits).then(|| view! { <p>{t("energy.circuit_history_no_units")}</p> })}
                {(total.shared_kwh > 0.0 || total.shared_chf != 0.0).then(|| view! {
                    <p>{tf("energy.circuit_joint_recorded", &[("value", number(total.shared_kwh, 1)), ("cost", number(total.shared_chf, 2))])}
                        {partial.then(|| view! { " " <span class="partial">{t("energy.partial_short")}</span> })}</p>
                })}
                {(total.shared_projected_kwh > 0.0 || total.shared_projected_chf != 0.0).then(|| view! {
                    <p>{tf("energy.circuit_joint_projected", &[("value", number(total.shared_projected_kwh, 1)), ("cost", number(total.shared_projected_chf, 2))])}
                        {partial.then(|| view! { " " <span class="partial">{t("energy.partial_short")}</span> })}</p>
                })}
                {has_circuits.then(|| view! {
                    <p>{crate::energy_history::history_link(t("energy.circuit_bounds_link"))}</p>
                })}
            </div>
        })}
        </details>
        <div
            class="energy-coverage"
            data-covered=total.covered.to_string()
            data-seconds=total.seconds.to_string()
            data-projected=total.projected_seconds.to_string()
            data-forecast=total.forecast_seconds.to_string()
        >
            <p>{tf("energy.coverage", &[("share", coverage), ("projected", projected_share)])}</p>
        </div>
        {notices}
        {circuit_history}
        <div class="grid">
            <StackedBarChart title=report_chart_title(true, &per) unit=t("energy.unit_chf") labels=labels.clone() stacks=money decimals=2 empty=report_chart_empty(&report) total=t("energy.total") />
            <StackedBarChart title=report_chart_title(false, &per) unit=t("energy.unit_kwh") labels=labels stacks=energy decimals=1 empty=report_chart_empty(&report) total=t("energy.total") />
        </div>
        <section class="energy-method" aria-labelledby="energy-method">
            <h2 id="energy-method">{t("energy.method_title")}</h2>
            <div data-energy="method_summary">{text_blocks(&t("energy.method_summary"))}</div>
            <details data-energy="method_more">
                <summary>{t("energy.method_more")}</summary>
                {text_blocks(&t("energy.method_power"))}
                {text_blocks(&t("energy.method_assignment"))}
                {text_blocks(&t("energy.method_projection"))}
                {text_blocks(&t("energy.method_tariff"))}
                {projection_details}
            </details>
        </section>
    }
}

#[component]
pub fn EnergyPage() -> impl IntoView {
    // the days of the report are those of Switzerland, whatever the time zone of the browser
    let now = || now_seconds() as i64;
    let today = zurich::local_day(now());
    let span = RwSignal::new(Span::Month);
    let anchor = RwSignal::new(today);
    // the day of today shows the 24 hours up to now, and an earlier stretch of 24 hours after
    // «Früher»: their end; `None` while the day shows a calendar day from 00:00 to 24:00
    let until = RwSignal::new(Some(now()));
    let range = RwSignal::new((today - 6, today));
    let answer = RwSignal::new(None::<Result<ReportAnswer, Failure>>);
    // each request gets a number; an answer that is not the newest one is dropped
    let generation = RwSignal::new(0u64);
    Effect::new(move |_| {
        let path = match (span.get(), until.get()) {
            (Span::Day, Some(end)) => format!("/api/energy/report?until={end}"),
            (span, _) => {
                let (from, to) = bounds(span, anchor.get(), range.get());
                let mut path = format!("/api/energy/report?from={}&to={}", zurich::format_date(from), zurich::format_date(to));
                if let Some(step) = step_of(span) {
                    path.push_str(&format!("&step={step}"));
                }
                path
            }
        };
        let id = generation.get_untracked() + 1;
        generation.set(id);
        answer.set(None);
        spawn_local(async move {
            let result = get::<ReportAnswer>(&path).await;
            if generation.try_get_untracked() == Some(id) {
                let _ = answer.try_set(Some(result));
            }
        });
    });

    let date_field = move |name: &'static str, label: &'static str, value: Signal<i64>, set: Callback<i64>| {
        view! {
            <label class="field">
                <span>{t(label)}</span>
                <input
                    type="date"
                    name=name
                    prop:value=move || zurich::format_date(value.get())
                    on:change=move |ev| {
                        if let Some(day) = zurich::parse_date(&event_target_value(&ev)) {
                            set.run(day);
                        }
                    }
                />
            </label>
        }
    };
    // a day chosen in the date field: today is the 24 hours up to now, any other day, also one to
    // come, its calendar day
    let choose_day = move |day: i64| {
        let now = now();
        if day == zurich::local_day(now) {
            anchor.set(day);
            until.set(Some(now));
        } else {
            until.set(None);
            anchor.set(day);
        }
    };
    // «Früher» and «Später» of the day move by 24 hours; 24 hours that would end after now give way
    // to the calendar day after the day they end on
    let step_day = move |by: i64| match until.get_untracked() {
        Some(end) if end + by * zurich::DAY <= now() => {
            let next = end + by * zurich::DAY;
            anchor.set(zurich::local_day(next));
            until.set(Some(next));
        }
        Some(end) => choose_day(zurich::local_day(end) + by),
        None => choose_day(anchor.get_untracked() + by),
    };
    let picker = move || match span.get() {
        Span::Day => {
            let shown = Signal::derive(move || until.get().map_or_else(|| anchor.get(), zurich::local_day));
            date_field("day", "energy.date", shown, Callback::new(choose_day)).into_any()
        }
        Span::Month => view! {
            <label class="field">
                <span>{t("energy.month")}</span>
                <input
                    type="month"
                    name="month"
                    prop:value=move || zurich::format_date(anchor.get())[..7].to_owned()
                    on:change=move |ev| {
                        if let Some(day) = zurich::parse_date(&format!("{}-01", event_target_value(&ev).trim())) {
                            anchor.set(day);
                        }
                    }
                />
            </label>
        }
        .into_any(),
        Span::Year => view! {
            <label class="field">
                <span>{t("energy.year")}</span>
                <input
                    type="number"
                    name="year"
                    min="1970"
                    max="9999"
                    inputmode="numeric"
                    prop:value=move || zurich::civil_from_days(anchor.get()).0.to_string()
                    on:change=move |ev| {
                        if let Some(day) = zurich::parse_date(&format!("{}-01-01", event_target_value(&ev).trim())) {
                            anchor.set(day);
                        }
                    }
                />
            </label>
        }
        .into_any(),
        Span::Range => view! {
            {date_field("from", "energy.from", Signal::derive(move || range.get().0), Callback::new(move |d| range.update(|r| r.0 = d)))}
            {date_field("to", "energy.to", Signal::derive(move || range.get().1), Callback::new(move |d| range.update(|r| r.1 = d)))}
        }
        .into_any(),
    };
    let stepper = move || {
        (span.get() != Span::Range).then(|| {
            view! {
                <button type="button" on:click=move |_| match span.get_untracked() {
                    Span::Day => step_day(-1),
                    span => anchor.update(|a| *a = shift(span, *a, -1)),
                }>
                    {t("energy.previous")}
                </button>
                <button type="button" on:click=move |_| match span.get_untracked() {
                    Span::Day => step_day(1),
                    span => anchor.update(|a| *a = shift(span, *a, 1)),
                }>
                    {t("energy.next")}
                </button>
            }
        })
    };

    let body = move || match answer.get() {
        None => view! { <p class="message info" role="status">{t("energy.loading")}</p> }.into_any(),
        Some(Err(failure)) => view! { <ErrorBox failure=failure /> }.into_any(),
        Some(Ok(a)) if !a.active => {
            let reason = a.reason.clone().unwrap_or_default();
            view! { <p class="message info" data-energy="inactive" data-reason=reason.clone()>{inactive_text(&reason)}</p> }.into_any()
        }
        Some(Ok(a)) => match a.report {
            Some(report) => view! { <ReportView report=report recalculating=a.recalculating /> }.into_any(),
            None => view! { <p class="message info" data-energy="inactive">{t("energy.inactive")}</p> }.into_any(),
        },
    };

    view! {
        <section class="energy-page">
            <h1>{move || t("energy.title")}</h1>
            <div class="toolbar energy-toolbar">
                <fieldset class="range">
                    <legend>{move || t("energy.span")}</legend>
                    {SPANS
                        .into_iter()
                        .map(|(value, label)| {
                            view! {
                                <button
                                    type="button"
                                    aria-pressed=move || (span.get() == value).to_string()
                                    on:click=move |_| {
                                        // the day of today is the 24 hours up to now, any other day its calendar day
                                        if value == Span::Day {
                                            let now = now();
                                            until.set((anchor.get_untracked() == zurich::local_day(now)).then_some(now));
                                        }
                                        span.set(value)
                                    }
                                >
                                    {move || t(label)}
                                </button>
                            }
                        })
                        .collect_view()}
                </fieldset>
                <div class="energy-picker">{picker}{stepper}</div>
            </div>
            {body}
            <p><a href=settings_href()>{move || t("energy.open_settings")}</a></p>
        </section>
    }
}


/// The id of the control of a place in the settings.
fn control_id(path: &str) -> String {
    format!("energy-{}", path.replace(['/', '#'], "-"))
}

/// The decimals a number of the settings is shown with: as many as it has, at most four.
fn places(value: f64) -> usize {
    let text = format!("{value}");
    text.split_once('.').map_or(0, |(_, fraction)| fraction.len().min(4))
}

fn number_text(value: f64) -> String {
    if value.is_finite() { number_plain(value, places(value)) } else { String::new() }
}

/// A line of the form (`FormRow`): its label with its help, its control and the unit of its value.
/// `label` names the text `energy.field_<label>`, whose unit in brackets stands beside the control,
/// and the help `help.energy.field_<label>`.
fn field(path: &str, label: &'static str, control: impl FnOnce(String) -> AnyView) -> AnyView {
    let id = control_id(path);
    let key = format!("energy.field_{label}");
    let help = format!("help.energy.field_{label}");
    let name = Signal::derive(move || t(&key));
    let control = control(id.clone());
    view! {
        <FormRow label=name control=id field=path.to_owned() help=move || view! { <Help text_key=help.clone() name=name /> }>
            {control}
        </FormRow>
    }
    .into_any()
}

fn text_control(id: String, value: String, editable: bool, set: impl Fn(String) + 'static) -> AnyView {
    view! { <input id=id type="text" prop:value=value disabled=!editable on:input=move |ev| set(event_target_value(&ev)) /> }.into_any()
}

/// A number typed as the language writes it; a text that is no number is kept as not a number,
/// which the check refuses.
fn number_control(id: String, value: f64, editable: bool, set: impl Fn(f64) + 'static) -> AnyView {
    // a text that is no number stays as typed when the form is drawn anew
    let shown = if value.is_finite() { number_text(value) } else { typed_text(value) };
    let input = move |ev: leptos::ev::Event| {
        let text = event_target_value(&ev);
        set(finite_number(&text).unwrap_or_else(|| not_a_number(&text)))
    };
    view! { <input id=id type="text" class="amount" inputmode="decimal" autocomplete="off" prop:value=shown disabled=!editable on:input=input /> }.into_any()
}

/// A number that may stay empty.
fn optional_number_control(id: String, value: Option<f64>, editable: bool, set: impl Fn(Option<f64>) + 'static) -> AnyView {
    // a text that is no number stays as typed and is refused before a save; an empty field is none
    let shown = match value {
        Some(v) if !v.is_finite() => typed_text(v),
        other => other.map(number_text).unwrap_or_default(),
    };
    let input = move |ev: leptos::ev::Event| {
        let text = event_target_value(&ev);
        if text.trim().is_empty() {
            set(None);
        } else {
            set(Some(finite_number(&text).unwrap_or_else(|| not_a_number(&text))))
        }
    };
    view! {
        <input
            id=id
            type="text"
            class="amount"
            inputmode="decimal"
            autocomplete="off"
            placeholder=t("energy.not_set")
            prop:value=shown
            disabled=!editable
            on:input=input
        />
    }
    .into_any()
}

/// A date picker.
fn date_control(id: String, value: String, editable: bool, set: impl Fn(String) + 'static) -> AnyView {
    view! { <input id=id type="date" prop:value=value disabled=!editable on:change=move |ev| set(event_target_value(&ev)) /> }.into_any()
}

/// A time of day as `HH:MM`; a text field, because the time picker of a browser has no 24:00.
fn time_control(id: String, value: String, editable: bool, set: impl Fn(String) + 'static) -> AnyView {
    view! {
        <input
            id=id
            type="text"
            class="time"
            inputmode="numeric"
            autocomplete="off"
            placeholder="07:00"
            prop:value=value
            disabled=!editable
            on:input=move |ev| set(event_target_value(&ev).trim().to_owned())
        />
    }
    .into_any()
}

fn check_control(id: String, value: bool, editable: bool, set: impl Fn(bool) + 'static) -> AnyView {
    view! { <input id=id type="checkbox" prop:checked=value disabled=!editable on:change=move |ev| set(event_target_checked(&ev)) /> }.into_any()
}

fn select_control(id: String, value: String, options: Vec<(String, String)>, editable: bool, set: impl Fn(String) + 'static) -> AnyView {
    view! {
        <select id=id disabled=!editable on:change=move |ev| set(event_target_value(&ev))>
            {options
                .into_iter()
                .map(|(key, label)| {
                    let selected = key == value;
                    view! { <option value=key selected=selected>{label}</option> }
                })
                .collect_view()}
        </select>
    }
    .into_any()
}

/// The text of a bound condition in the language of the interface.
fn condition_text(condition: &str) -> String {
    t(&format!("energy.condition_{condition}"))
}

/// The caption of an original component or product name of the data in the language of the
/// interface; a name the user typed or changed has none and stays as typed.
fn name_caption(name: &str) -> Option<String> {
    tariffs::component_caption(name)
        .map(|c| t(&format!("energy.component_{c}")))
        .or_else(|| tariffs::product_caption(name).map(|c| t(&format!("energy.product_{c}"))))
}

/// A text of several paragraphs (`i18n::blocks`) as one element per paragraph or list; the text
/// stays text, never markup, with its abbreviations written out on hover.
fn text_blocks(text: &str) -> impl IntoView + use<> {
    i18n::blocks(text)
        .into_iter()
        .map(|block| match block {
            i18n::Block::Paragraph(text) => view! { <p>{ui_kit::text::abbreviated(&text)}</p> }.into_any(),
            i18n::Block::List(items) => view! { <ul>{items.into_iter().map(|item| view! { <li>{ui_kit::text::abbreviated(&item)}</li> }).collect_view()}</ul> }.into_any(),
        })
        .collect_view()
}

/// The settings as the form edits them: in a period stored before option lines carried their option,
/// the line of a chosen option is marked at once, before the user can add a line of the same name.
fn editable(mut settings: EnergySettings) -> EnergySettings {
    for period in &mut settings.periods {
        tariffs::upgrade(period);
    }
    settings
}

/// The value of a choice of the tariff select: the tariff type and the product of a sheet.
fn tariff_value(sheet: &tariffs::Sheet, product: &str) -> String {
    format!("{}\u{1f}{}", sheet.tariff_profile, product)
}

/// The way a period is entered: by hand, or a city and one of its published tariffs, which fills
/// the prices per kWh, the high tariff hours and whether VAT is included, and leaves the fees.
fn template_form(key: &str, period: &TariffPeriod, editable: bool, reshape: impl Fn(Box<dyn Fn(&mut TariffPeriod)>) + Clone + 'static) -> AnyView {
    let choice = period.template.clone();
    let city = choice.as_ref().map(|c| c.city.clone()).unwrap_or_default();
    // a city whose tariffs are not in the data yet is named as in preparation
    let cities: Vec<(String, String)> = std::iter::once((String::new(), t("energy.template_manual")))
        .chain(tariffs::CITIES.iter().map(|c| {
            let ready = tariffs::sheets().iter().any(|s| s.city == *c);
            ((*c).to_owned(), if ready { (*c).to_owned() } else { tf("energy.template_pending", &[("city", (*c).to_owned())]) })
        }))
        .collect();
    let set_city = reshape.clone();
    let city_field = field(&format!("{key}/template/city"), "template_city", |id| {
        select_control(id, city.clone(), cities, editable, move |v| {
            set_city(Box::new(move |p| p.template = (!v.is_empty()).then(|| TemplateChoice::city(&v))));
        })
    });
    let Some(choice) = choice.filter(|c| !c.city.is_empty()) else {
        return view! { <div class="energy-row energy-template">{city_field}</div> }.into_any();
    };
    let sheets: Vec<&'static tariffs::Sheet> = tariffs::sheets().iter().filter(|s| s.city == choice.city).collect();
    let mut tariff_options = vec![(String::new(), t("energy.template_choose"))];
    for entry in tariffs::choices(&choice.city) {
        let (sheet, product) = (entry.sheet, entry.product);
        let kind = t(if sheet.single() { "energy.template_single" } else { "energy.template_double" });
        // the official product name stays recognizable; only its explaining annotation is translated
        let name = tariffs::product_caption(&product.name).map(|c| t(&format!("energy.product_{c}"))).unwrap_or_else(|| product.name.clone());
        let mut label = format!("{name}, {kind}");
        if product.dynamic() || sheet.dynamic() {
            label = format!("{label} · {}", t("energy.template_dynamic"));
        }
        // the annual consumption a product is for, in the label; every condition below it once chosen
        for condition in sheet.product_conditions(product) {
            label = format!("{label} · {}", condition_text(condition));
        }
        // the profile tells apart two choices of the city that read the same otherwise
        if let (true, Some(caption)) = (entry.qualified, sheet.caption()) {
            label = format!("{label} · {}", t(&format!("energy.profile_{caption}")));
        }
        tariff_options.push((tariff_value(sheet, &product.name), label));
    }
    // a note that goes with every tariff of a utility of the city, such as what PMI means at AIL
    let mut utility_notes: Vec<&'static str> = Vec::new();
    for sheet in &sheets {
        for note in tariffs::utility_notes(&sheet.utility) {
            if !utility_notes.contains(&note) {
                utility_notes.push(note);
            }
        }
    }
    let utility_notes = utility_notes.into_iter().map(|n| view! { <p class="explanation" data-energy="utility_note" data-note=n>{t(&format!("energy.note_{n}"))}</p> }).collect_view();
    let current = if choice.product.is_empty() { String::new() } else { format!("{}\u{1f}{}", choice.tariff, choice.product) };
    let set_tariff = reshape.clone();
    let city_name = choice.city.clone();
    let tariff_field = field(&format!("{key}/template/tariff"), "template_tariff", |id| {
        select_control(id, current, tariff_options, editable, move |v| {
            let city = city_name.clone();
            set_tariff(Box::new(move |p| {
                let Some((tariff, product)) = v.split_once('\u{1f}') else {
                    p.template = Some(TemplateChoice::city(&city));
                    return;
                };
                let next = TemplateChoice { tariff: tariff.into(), product: product.into(), ..TemplateChoice::city(&city) };
                tariffs::apply(p, &next);
            }));
        })
    });
    // what the chosen sheet offers besides the product, and what it leaves for the user
    let found = choice.found();
    let details = found.map(|(sheet, product)| {
        let options = sheet
            .options()
            .map(|option| {
                let id = control_id(&format!("{key}/template/option/{}", option.name));
                let on = choice.options.contains(&option.name);
                let toggle = reshape.clone();
                let condition = sheet.option_conditions(option).into_iter().map(condition_text).collect::<Vec<_>>().join(" ");
                // an option adds or removes its own line, known by the option whatever the user named
                // it, and leaves every other value as it stands
                let control = check_control(id.clone(), on, editable, move |checked| toggle(Box::new(move |p| tariffs::set_option(p, option, checked))));
                view! {
                    <label class="option" for=id.clone()>
                        {control}
                        {name_caption(&option.name).unwrap_or_else(|| option.name.clone())}
                    </label>
                    <p class="condition">{condition}</p>
                }
            })
            .collect_view();
        // the prices the calculation needs and the data has no fixed value for: a line of their own
        // for the user to enter them on, which the report then counts as entered
        let by_hand = tariffs::by_hand(sheet, product);
        let required = by_hand
            .iter()
            .map(|&(_, item)| {
                let present = period.components.iter().any(|c| c.by_hand.as_deref() == Some(item.name.as_str()));
                let add = reshape.clone();
                let action = if present {
                    view! { <span data-energy="by_hand_present">{t("energy.by_hand_present")}</span> }.into_any()
                } else {
                    view! {
                        <button type="button" class="add" disabled=!editable on:click=move |_| add(Box::new(move |p| {
                            if !p.components.iter().any(|c| c.by_hand.as_deref() == Some(item.name.as_str())) {
                                p.components.push(tariffs::by_hand_line(item));
                            }
                        }))>
                            {t("energy.by_hand_add")}
                        </button>
                    }
                    .into_any()
                };
                view! { <li data-unpublished=item.name.clone() data-by-hand="">{name_caption(&item.name).unwrap_or_else(|| item.name.clone())}": "{t("energy.template_unpublished")}" "{action}</li> }
            })
            .collect_view();
        let unpublished = tariffs::unpublished(sheet)
            .filter(|c| !by_hand.iter().any(|(_, item)| item.name == c.name))
            .map(|c| view! { <li data-unpublished=c.name.clone()>{name_caption(&c.name).unwrap_or_else(|| c.name.clone())}": "{t("energy.template_unpublished")}</li> })
            .collect_view();
        let windows_missing = !sheet.single() && tariffs::high_windows(&sheet.ht_window).is_none();
        let source = tariffs::source_link(&product.source).unwrap_or_default().to_owned();
        // the conditions of the tariff and of the product together, the supply area and the scope of
        // the installation and its meter apart
        let part = |scope: tariffs::Scope, kind: &'static str| {
            sheet
                .conditions(product, scope)
                .into_iter()
                .map(|c| view! { <p class="condition" data-condition=c data-energy=kind>{condition_text(c)}</p> })
                .collect_view()
        };
        let conditions = part(tariffs::Scope::Condition, "condition");
        let area = part(tariffs::Scope::Area, "supplier_area");
        let scope = part(tariffs::Scope::Note, "scope");
        let dynamic = product.dynamic().then(|| view! { <div class="message info" data-energy="dynamic">{text_blocks(&t("energy.template_dynamic_note"))}</div> });
        view! {
            <div class="energy-template-details">
                <div class="energy-conditions">{conditions}</div>
                {area}
                {scope}
                {dynamic}
                {(sheet.options().next().is_some()).then(|| view! { <fieldset class="energy-options"><legend>{t("energy.template_options")}</legend>{options}</fieldset> })}
                <ul class="energy-unpublished">{required}{unpublished}</ul>
                {windows_missing.then(|| view! { <p class="message info" data-energy="windows_missing">{t("energy.template_windows_missing")}</p> })}
                <p class="energy-source">
                    <a href=source target="_blank" rel="noopener">{t("energy.template_source")}</a>
                    " · "{choice.utility.clone()}" · "{tf("energy.template_data", &[("version", choice.data.clone())])}
                </p>
            </div>
        }
    });
    let pending = sheets.is_empty().then(|| view! { <p class="message info" data-energy="template_pending">{tf("energy.template_pending", &[("city", choice.city.clone())])}</p> });
    let mut areas: Vec<(String, String)> = Vec::new();
    for sheet in &sheets {
        if let Some(first) = sheet.products().next() {
            for area in sheet.conditions(first, tariffs::Scope::Area) {
                if !areas.iter().any(|(utility, _)| *utility == sheet.utility) {
                    areas.push((sheet.utility.clone(), condition_text(area)));
                }
            }
        }
    }
    let areas = (choice.product.is_empty() && !areas.is_empty()).then(|| {
        let items = areas.into_iter().map(|(utility, area)| view! { <li><strong>{utility}</strong>": "{area}</li> }).collect_view();
        view! { <ul class="energy-conditions" data-energy="supplier_areas">{items}</ul> }
    });
    view! {
        <div class="energy-row energy-template">{city_field}{tariff_field}</div>
        {utility_notes}
        {pending}
        {areas}
        {details}
    }
    .into_any()
}

/// The place of a tariff period in the form: its start date, or its number while the start date
/// is no date.
fn period_key(index: usize, period: &TariffPeriod) -> String {
    format!("period/{}", if zurich::parse_date(&period.valid_from).is_some() { period.valid_from.clone() } else { format!("#{}", index + 1) })
}

/// The form of one tariff period; `redraw` draws the whole form anew after a change of its shape.
/// `baseline` holds the stored settings, whose low prices return when the tariff times go off.
fn period_form(index: usize, period: &TariffPeriod, editable: bool, draft: RwSignal<EnergySettings>, baseline: RwSignal<EnergySettings>, redraw: Callback<()>) -> AnyView {
    let key = period_key(index, period);
    let edit = move |change: Box<dyn Fn(&mut TariffPeriod)>| {
        draft.update_untracked(|d| {
            if let Some(p) = d.periods.get_mut(index) {
                change(p);
            }
        });
    };
    let reshape = move |change: Box<dyn Fn(&mut TariffPeriod)>| {
        edit(change);
        redraw.run(());
    };
    // a period just added, still on the date «Tarifperiode hinzufügen» proposed and first filled from
    // a template, starts when its tariffs apply, unless another period starts from then up to its date
    let from_template = move |change: Box<dyn Fn(&mut TariffPeriod)>| {
        draft.update_untracked(|d| {
            let taken: Vec<String> = d.periods.iter().enumerate().filter(|(j, _)| *j != index).map(|(_, p)| p.valid_from.clone()).collect();
            if let Some(p) = d.periods.get_mut(index) {
                let filled = |p: &TariffPeriod| p.template.as_ref().is_some_and(|t| !t.product.is_empty());
                let before = filled(p);
                change(p);
                if !before && filled(p) {
                    tariffs::start_at_validity(p, &taken);
                }
            }
        });
        redraw.run(());
    };
    let components = period
        .components
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let at = format!("{key}/component/{}", i + 1);
            let low = period.time_of_use.then(|| {
                field(&format!("{at}/price_low"), "price_low", |id| {
                    number_control(id, c.price_low, editable, move |v| edit(Box::new(move |p| if let Some(c) = p.components.get_mut(i) { c.price_low = v })))
                })
            });
            // the name stays as stored or typed; an original name of the data is explained below its
            // row, and the explanation follows the name while the user types
            let name = RwSignal::new(c.name.clone());
            let explained = move || {
                let name = name.get();
                let caption = name_caption(&name).map(|caption| view! { <span class="explanation" data-energy="component_caption">{caption}</span> });
                let notes = tariffs::name_notes(&name)
                    .into_iter()
                    .map(|n| view! { <span class="explanation" data-energy="name_note" data-note=n>{t(&format!("energy.note_{n}"))}</span> })
                    .collect_view();
                view! { {caption}{notes} }
            };
            view! {
                <div class="energy-row" data-component=(i + 1).to_string()>
                    {field(&format!("{at}/name"), "component_name", |id| {
                        text_control(id, c.name.clone(), editable, move |v| {
                            name.set(v.clone());
                            edit(Box::new(move |p| if let Some(c) = p.components.get_mut(i) { c.name = v.clone() }))
                        })
                    })}
                    {field(&format!("{at}/price"), if period.time_of_use { "price_high" } else { "price" }, |id| {
                        number_control(id, c.price, editable, move |v| edit(Box::new(move |p| if let Some(c) = p.components.get_mut(i) { c.price = v })))
                    })}
                    {low}
                    {field(&format!("{at}/vat"), "vat", |id| {
                        let unknown = c.vat.is_none();
                        view! {
                            <input id=id type="checkbox" prop:checked={c.vat == Some(true)} prop:indeterminate=unknown disabled=!editable
                                on:change=move |ev| { let on = event_target_checked(&ev); edit(Box::new(move |p| if let Some(c) = p.components.get_mut(i) { c.vat = Some(on) })) } />
                            {unknown.then(|| view! { <span class="condition" data-energy="vat_unknown">{t("energy.vat_unknown")}</span> })}
                        }
                        .into_any()
                    })}
                    {editable.then(|| view! {
                        <button type="button" class="remove" on:click=move |_| reshape(Box::new(move |p| { if i < p.components.len() { p.components.remove(i); } }))>
                            {t("energy.remove_component")}
                        </button>
                    })}
                    {explained}
                </div>
            }
        })
        .collect_view();
    let windows = period.time_of_use.then(|| {
        let rows = period
            .high_windows
            .iter()
            .enumerate()
            .map(|(i, w)| {
                let at = format!("{key}/window/{}", i + 1);
                let days = (1..=7u32)
                    .map(|day| {
                        let id = control_id(&format!("{at}/days/{day}"));
                        let checked = w.days.contains(&day);
                        let control = check_control(id.clone(), checked, editable, move |on| {
                            edit(Box::new(move |p| {
                                if let Some(w) = p.high_windows.get_mut(i) {
                                    w.days.retain(|d| *d != day);
                                    if on {
                                        w.days.push(day);
                                        w.days.sort_unstable();
                                    }
                                }
                            }))
                        });
                        view! {
                            <label class="weekday" for=id>
                                {control}
                                {t(&format!("energy.weekday_{day}"))}
                            </label>
                        }
                    })
                    .collect_view();
                let days_name = Signal::derive(|| t("energy.field_days"));
                view! {
                    <div class="energy-row" data-window=(i + 1).to_string()>
                        <FormRow label=days_name field=format!("{at}/days") help=move || view! { <Help text_key="help.energy.field_days".to_owned() name=days_name /> }>
                            {days}
                        </FormRow>
                        {field(&format!("{at}/from"), "from", |id| time_control(id, w.from.clone(), editable, move |v| edit(Box::new(move |p| if let Some(w) = p.high_windows.get_mut(i) { w.from = v.clone() }))))}
                        {field(&format!("{at}/to"), "to", |id| time_control(id, w.to.clone(), editable, move |v| edit(Box::new(move |p| if let Some(w) = p.high_windows.get_mut(i) { w.to = v.clone() }))))}
                        {editable.then(|| view! {
                            <button type="button" class="remove" on:click=move |_| reshape(Box::new(move |p| { if i < p.high_windows.len() { p.high_windows.remove(i); } }))>
                                {t("energy.remove_window")}
                            </button>
                        })}
                    </div>
                }
            })
            .collect_view();
        let low_dates = period.low_dates.join(", ");
        view! {
            <fieldset class="energy-group">
                <legend>{t("energy.windows")}</legend>
                {rows}
                {editable.then(|| view! {
                    <button type="button" class="add" on:click=move |_| reshape(Box::new(|p| p.high_windows.push(Window { days: vec![1, 2, 3, 4, 5], from: "07:00".into(), to: "20:00".into() })))>
                        {t("energy.add_window")}
                    </button>
                })}
                {field(&format!("{key}/low_dates"), "low_dates", |id| text_control(id, low_dates.clone(), editable, move |v| edit(Box::new(move |p| {
                    p.low_dates = v.split([',', ' ', ';']).map(str::trim).filter(|d| !d.is_empty()).map(str::to_owned).collect();
                }))))}
            </fieldset>
        }
    });
    let fees = period
        .fees
        .iter()
        .enumerate()
        .map(|(i, f)| {
            let at = format!("{key}/fee/{}", i + 1);
            let intervals = vec![("month".to_owned(), t("energy.option_month")), ("year".to_owned(), t("energy.option_year"))];
            let current = if f.interval == Interval::Year { "year" } else { "month" }.to_owned();
            view! {
                <div class="energy-row" data-fee=(i + 1).to_string()>
                    {field(&format!("{at}/name"), "fee_name", |id| text_control(id, f.name.clone(), editable, move |v| edit(Box::new(move |p| if let Some(f) = p.fees.get_mut(i) { f.name = v.clone() }))))}
                    {field(&format!("{at}/amount"), "amount", |id| number_control(id, f.amount, editable, move |v| edit(Box::new(move |p| if let Some(f) = p.fees.get_mut(i) { f.amount = v }))))}
                    {field(&format!("{at}/interval"), "interval", |id| select_control(id, current.clone(), intervals.clone(), editable, move |v| edit(Box::new(move |p| if let Some(f) = p.fees.get_mut(i) {
                        f.interval = if v == "year" { Interval::Year } else { Interval::Month };
                    }))))}
                    {editable.then(|| view! {
                        <button type="button" class="remove" on:click=move |_| reshape(Box::new(move |p| { if i < p.fees.len() { p.fees.remove(i); } }))>
                            {t("energy.remove_fee")}
                        </button>
                    })}
                </div>
            }
        })
        .collect_view();
    let legend = match zurich::parse_date(&period.valid_from) {
        Some(day) => tf("energy.period_title", &[("date", date_text(day))]),
        None => t("energy.period_new"),
    };
    view! {
        <fieldset class="energy-period" data-period=period.valid_from.clone()>
            <legend>{legend}</legend>
            <div class="tariff-groups">
            <fieldset class="energy-group">
            <legend>{t("energy.field_template_tariff")}</legend>
            {template_form(&key, period, editable, from_template)}
            <div class="energy-row">
                // the start date names the period and every field of it, so the form is drawn anew;
                // the focused field keeps the focus, a field of this period under the new date
                {field(&format!("{key}/valid_from"), "valid_from", |id| {
                    // the ids of this period's fields continue the id of the period with «-»
                    let old_prefix = format!("{}-", control_id(&key));
                    date_control(id, period.valid_from.clone(), editable, move |v| {
                        let focused = web_sys::window().and_then(|w| w.document()).and_then(|d| d.active_element()).map(|e| e.id()).filter(|id| !id.is_empty());
                        reshape(Box::new(move |p| {
                            // a date the user chose stays, also the one the editor proposed
                            p.valid_from = v.clone();
                            p.date_proposed = false;
                        }));
                        let new_prefix = draft.with_untracked(|d| d.periods.get(index).map(|p| format!("{}-", control_id(&period_key(index, p)))));
                        let Some(focused) = focused else { return };
                        let target = match new_prefix {
                            Some(new_prefix) if focused.starts_with(&old_prefix) => focused.replacen(&old_prefix, &new_prefix, 1),
                            _ => focused,
                        };
                        request_animation_frame(move || {
                            let control = web_sys::window().and_then(|w| w.document()).and_then(|d| d.get_element_by_id(&target));
                            if let Some(control) = control.and_then(|c| c.dyn_into::<web_sys::HtmlElement>().ok()) {
                                let _ = control.focus();
                            }
                        });
                    })
                })}
                {field(&format!("{key}/name"), "name", |id| text_control(id, period.name.clone(), editable, move |v| edit(Box::new(move |p| p.name = v.clone()))))}
            </div>
            <div class="energy-row">
                {field(&format!("{key}/time_of_use"), "time_of_use", |id| check_control(id, period.time_of_use, editable, move |on| {
                    let stored = baseline.get_untracked();
                    reshape(Box::new(move |p| {
                        p.time_of_use = on;
                        // a low price that is no number leaves the form with the tariff times; the
                        // stored low price stands again, else the price
                        if !on {
                            let before = stored.periods.iter().find(|s| s.valid_from == p.valid_from);
                            for (i, c) in p.components.iter_mut().enumerate().filter(|(_, c)| !c.price_low.is_finite()) {
                                let fallback = if c.price.is_finite() { c.price } else { 0.0 };
                                c.price_low = before.and_then(|s| s.components.get(i)).map(|s| s.price_low).filter(|v| v.is_finite()).unwrap_or(fallback);
                            }
                        }
                    }))
                }))}
                {field(&format!("{key}/vat_included"), "vat_included", |id| check_control(id, period.vat_included, editable, move |on| edit(Box::new(move |p| p.vat_included = on))))}
                {field(&format!("{key}/vat_percent"), "vat_percent", |id| number_control(id, period.vat_percent, editable, move |v| edit(Box::new(move |p| p.vat_percent = v))))}
            </div>
            </fieldset>
            <fieldset class="energy-group">
                <legend>{t("energy.components")}</legend>
                {components}
                {editable.then(|| view! {
                    <button type="button" class="add" on:click=move |_| reshape(Box::new(|p| p.components.push(Component { name: String::new(), price: 0.0, price_low: 0.0, vat: Some(true), ..Component::default() })))>
                        {t("energy.add_component")}
                    </button>
                })}
            </fieldset>
            {windows}
            <fieldset class="energy-group">
                <legend>{t("energy.fees")}</legend>
                {fees}
                {editable.then(|| view! {
                    <button type="button" class="add" on:click=move |_| reshape(Box::new(|p| p.fees.push(Fee { name: String::new(), amount: 0.0, interval: Interval::Month })))>
                        {t("energy.add_fee")}
                    </button>
                })}
            </fieldset>
            </div>
            {editable.then(|| view! {
                <button type="button" class="remove" on:click=move |_| {
                    draft.update_untracked(|d| { if index < d.periods.len() { d.periods.remove(index); } });
                    redraw.run(());
                }>
                    {t("energy.remove_period")}
                </button>
            })}
        </fieldset>
    }
    .into_any()
}

/// The fixed-fee allocation, hot-water recognition and immersion-heater power.
fn options_form(
    settings: &EnergySettings,
    consumers: &[String],
    editable: bool,
    draft: RwSignal<EnergySettings>,
    redraw: Callback<()>,
) -> AnyView {
    let mode = match settings.fee_allocation {
        FeeAllocation::None => "none",
        FeeAllocation::Energy => "energy",
        FeeAllocation::Fixed { .. } => "fixed",
    };
    let modes: Vec<(String, String)> = ["none", "energy", "fixed"].into_iter().map(|m| (m.to_owned(), t(&format!("energy.option_{m}")))).collect();
    let shares = match &settings.fee_allocation {
        FeeAllocation::Fixed { shares } => {
            let rows = consumers
                .iter()
                .map(|code| {
                    let value = shares.get(code).copied().unwrap_or(0.0);
                    let consumer = code.clone();
                    let label = Signal::derive(move || consumer_label(&consumer));
                    let id = control_id(&format!("fee_share/{code}"));
                    let key = code.clone();
                    let control = number_control(id.clone(), value, editable, move |v| {
                        draft.update_untracked(|d| {
                            if let FeeAllocation::Fixed { shares } = &mut d.fee_allocation {
                                shares.insert(key.clone(), v);
                            }
                        });
                    });
                    view! {
                        <FormRow label=label control=id field=format!("fee_share/{code}") unit="%".to_owned()>
                            {control}
                        </FormRow>
                    }
                })
                .collect_view();
            Some(view! { <div class="energy-row shares">{rows}</div> })
        }
        _ => None,
    };
    let a = &settings.assignment;
    let first = consumers.iter().find(|c| c.as_str() != Consumer::Pool.code()).or(consumers.first()).cloned();
    view! {
        <fieldset class="energy-period" data-section="fees">
            <legend>{t("energy.allocation")}</legend>
            {field("fee_allocation", "fee_allocation", |id| select_control(id, mode.to_owned(), modes, editable, move |v| {
                draft.update_untracked(|d| d.fee_allocation = match v.as_str() {
                    "none" => FeeAllocation::None,
                    // the whole fee at first to the first consumer the service lists
                    "fixed" => FeeAllocation::Fixed { shares: first.iter().map(|code| (code.clone(), 100.0)).collect() },
                    _ => FeeAllocation::Energy,
                });
                redraw.run(());
            }))}
            {shares}
        </fieldset>
        <fieldset class="energy-period" data-section="assignment">
            <legend>{t("energy.assignment")}</legend>
            <div class="energy-row">
                {field("assignment/hot_water_rise", "hot_water_rise", |id| number_control(id, a.hot_water_rise, editable, move |v| {
                    draft.update_untracked(|d| d.assignment.hot_water_rise = v);
                }))}
            </div>
            <div class="energy-row" id=HEATER_SETTINGS_ID role="group" aria-label=t("energy.heater_settings") tabindex="-1">
                {field("assignment/heater_buffer_kw", "heater_buffer_kw", |id| optional_number_control(id, a.heater_buffer_kw, editable, move |v| {
                    draft.update_untracked(|d| d.assignment.heater_buffer_kw = v);
                }))}
                {field("assignment/heater_hot_water_kw", "heater_hot_water_kw", |id| optional_number_control(id, a.heater_hot_water_kw, editable, move |v| {
                    draft.update_untracked(|d| d.assignment.heater_hot_water_kw = v);
                }))}
            </div>
        </fieldset>
    }
    .into_any()
}

/// The address the tariff settings had as a page of their own leads to their group on the settings page.
#[component]
pub fn EnergySettingsPage() -> impl IntoView {
    view! { <Redirect path="/settings#energy" /> }
}

/// The energy settings of the settings page: the answer of the service, the settings as loaded
/// and the draft the form edits. The settings page saves the draft with its other settings.
#[derive(Clone, Copy)]
pub struct EnergyForm {
    answer: RwSignal<Option<Result<SettingsAnswer, Failure>>>,
    baseline: RwSignal<EnergySettings>,
    draft: RwSignal<EnergySettings>,
    /// The form is drawn anew when its shape changes; typing only changes the draft.
    shape: RwSignal<u32>,
    /// The refused values of the last save, each with the place it names.
    refused: RwSignal<Vec<Failure>>,
    /// The settings another save stored since the page loaded them, after a refused save; the
    /// draft stays as it is until the user takes them over.
    newer: RwSignal<Option<(SettingsAnswer, EnergySettings)>>,
    /// The values both the draft and the newer settings changed.
    conflicts: RwSignal<Vec<MergeConflict>>,
    /// The choice of the user per conflicting place: `true` keeps his value.
    choices: RwSignal<BTreeMap<String, bool>>,
    /// The draft could not be carried over to the newer settings; it stays as it is.
    merge_failed: RwSignal<bool>,
    /// How the settings page refuses texts that are no number: it names and marks their fields.
    report: StoredValue<Option<Callback<Vec<Failure>>>>,
    /// How the settings page drops the refusal of a save once the draft was carried over to the
    /// newer settings.
    applied: StoredValue<Option<Callback<()>>>,
}

thread_local! {
    /// The texts typed into number fields that are no number. The draft holds such a value as a
    /// not-a-number whose payload is the position of its text here, so the text stays with its
    /// value wherever the draft moves it: to a new start date of its period, or to another
    /// position when a line before it is added or removed.
    static TYPED: std::cell::RefCell<Vec<String>> = Default::default();
}

/// The bits of a quiet not-a-number and of its payload.
const QUIET_NAN: u64 = 0x7ff8_0000_0000_0000;
const NAN_PAYLOAD: u64 = 0x0007_ffff_ffff_ffff;

/// A number as the language writes it; a text that is no finite number is none.
fn finite_number(text: &str) -> Option<f64> {
    i18n::parse_number(text).filter(|v| v.is_finite())
}

/// The value of a text that is no number: a not-a-number that carries the text.
fn not_a_number(text: &str) -> f64 {
    let position = TYPED.with(|typed| {
        let mut typed = typed.borrow_mut();
        match typed.iter().position(|t| t == text) {
            Some(i) => i,
            None => {
                typed.push(text.to_owned());
                typed.len() - 1
            }
        }
    });
    f64::from_bits(QUIET_NAN | (position as u64 + 1))
}

/// The text a value that is no number carries; empty for any other value.
fn typed_text(value: f64) -> String {
    if !value.is_nan() {
        return String::new();
    }
    let position = (value.to_bits() & NAN_PAYLOAD) as usize;
    TYPED.with(|typed| position.checked_sub(1).and_then(|i| typed.borrow().get(i).cloned()).unwrap_or_default())
}

/// Forgets the typed texts; only once no draft holds a value that carries one.
fn forget_typed() {
    TYPED.with(|typed| typed.borrow_mut().clear());
}

/// Every number of the settings that is no number, by its place in the form of the change log,
/// with the text typed for it. An optional number left empty is none and no refusal.
pub fn unreadable_numbers(settings: &EnergySettings) -> Vec<(String, String)> {
    let mut places = Vec::new();
    let mut check = |place: String, value: f64| {
        if !value.is_finite() {
            places.push((place, typed_text(value)));
        }
    };
    for (index, period) in settings.periods.iter().enumerate() {
        let key = period_key(index, period);
        for (i, component) in period.components.iter().enumerate() {
            check(format!("{key}/component/{}/price", i + 1), component.price);
            check(format!("{key}/component/{}/price_low", i + 1), component.price_low);
        }
        for (i, fee) in period.fees.iter().enumerate() {
            check(format!("{key}/fee/{}/amount", i + 1), fee.amount);
        }
        check(format!("{key}/vat_percent"), period.vat_percent);
    }
    if let FeeAllocation::Fixed { shares } = &settings.fee_allocation {
        for (code, share) in shares {
            check(format!("fee_share/{code}"), *share);
        }
    }
    let assignment = &settings.assignment;
    check("assignment/hot_water_rise".into(), assignment.hot_water_rise);
    for (place, power) in [("assignment/heater_buffer_kw", assignment.heater_buffer_kw), ("assignment/heater_hot_water_kw", assignment.heater_hot_water_kw)] {
        if let Some(kw) = power {
            check(place.into(), kw);
        }
    }
    places
}

impl EnergyForm {
    /// Reads the settings; a later reading replaces the draft with the stored settings.
    pub fn load() -> EnergyForm {
        let form = EnergyForm {
            answer: RwSignal::new(None),
            baseline: RwSignal::new(EnergySettings::default()),
            draft: RwSignal::new(EnergySettings::default()),
            shape: RwSignal::new(0),
            refused: RwSignal::new(Vec::new()),
            newer: RwSignal::new(None),
            conflicts: RwSignal::new(Vec::new()),
            choices: RwSignal::new(BTreeMap::new()),
            merge_failed: RwSignal::new(false),
            report: StoredValue::new(None),
            applied: StoredValue::new(None),
        };
        spawn_local(form.refresh());
        form
    }

    /// Sets how the settings page refuses texts that are no number.
    pub fn on_unreadable(self, report: Callback<Vec<Failure>>) {
        self.report.set_value(Some(report));
    }

    /// Sets how the settings page drops the refusal of a save once the draft was carried over.
    pub fn on_applied(self, applied: Callback<()>) {
        self.applied.set_value(Some(applied));
    }

    /// Forgets the newer settings of a refused save and their conflicts.
    fn forget_newer(self) {
        let _ = self.newer.try_set(None);
        let _ = self.conflicts.try_set(Vec::new());
        let _ = self.choices.try_set(BTreeMap::new());
        let _ = self.merge_failed.try_set(false);
    }

    /// Reads the stored settings again; they become the draft.
    pub async fn refresh(self) {
        let started = crate::state::generation();
        let result = get::<SettingsAnswer>("/api/energy/settings").await;
        if !crate::state::is_current(started) {
            return;
        }
        if let Ok(a) = &result {
            let _ = self.baseline.try_set(editable(a.settings.clone()));
            let _ = self.draft.try_set(editable(a.settings.clone()));
            let _ = self.refused.try_set(Vec::new());
            self.forget_newer();
            forget_typed();
            self.redraw();
        }
        let _ = self.answer.try_set(Some(result));
    }

    /// Reads the settings another save stored meanwhile, after a save was refused because of
    /// them, and names the values both changed. The draft stays exactly as it is; `take_over`
    /// carries it over once the user chose for every such value.
    pub async fn rebase(self) {
        let started = crate::state::generation();
        let result = get::<SettingsAnswer>("/api/energy/settings").await;
        let Ok(a) = result else { return };
        if !crate::state::is_current(started) {
            return;
        }
        let newer = editable(a.settings.clone());
        let (_, conflicts) = energy::merge(&self.baseline.get_untracked(), &self.draft.get_untracked(), &newer, &BTreeSet::new());
        self.list_conflicts(conflicts);
        let _ = self.merge_failed.try_set(false);
        let _ = self.newer.try_set(Some((a, newer)));
    }

    /// Lists the values both changed. A choice of the user stays where its place is listed again
    /// with the same two values; a place whose values changed waits for a new choice.
    fn list_conflicts(self, conflicts: Vec<MergeConflict>) {
        let before = self.conflicts.get_untracked();
        let _ = self.choices.try_update(|choices| {
            choices.retain(|field, _| before.iter().find(|c| &c.field == field).is_some_and(|old| conflicts.contains(old)))
        });
        let _ = self.conflicts.try_set(conflicts);
    }

    /// Whether the user chose for every value both changed.
    fn decided(self) -> bool {
        let choices = self.choices.get();
        self.conflicts.with(|list| list.iter().all(|c| choices.contains_key(&c.field)))
    }

    /// Carries the draft over to the newer settings: what only this user changed, what only the
    /// other save changed, and per value both changed the side the user chose. The newer settings
    /// become the state the next save names. Nothing is carried over while a number field holds a
    /// text that is no number, or while a value both changed has no choice, also one the user
    /// changed after the refused save; a draft that cannot be carried over stays as it is.
    fn take_over(self) {
        let Some((answer, newer)) = self.newer.get_untracked() else { return };
        // a text that is no number would enter the merge as a removed value
        let unreadable = self.unreadable();
        if !unreadable.is_empty() {
            match self.report.get_value() {
                Some(report) => report.run(unreadable),
                None => self.refuse(unreadable),
            }
            return;
        }
        let mine = self.draft.get_untracked();
        let baseline = self.baseline.get_untracked();
        let (_, conflicts) = energy::merge(&baseline, &mine, &newer, &BTreeSet::new());
        let choices = self.choices.get_untracked();
        if conflicts != self.conflicts.get_untracked() || conflicts.iter().any(|c| !choices.contains_key(&c.field)) {
            self.list_conflicts(conflicts);
            return;
        }
        let wins: BTreeSet<String> = choices.into_iter().filter(|(_, mine)| *mine).map(|(field, _)| field).collect();
        let (merged, _) = energy::merge(&baseline, &mine, &newer, &wins);
        let Ok(mut draft) = serde_json::from_value::<EnergySettings>(merged) else {
            self.merge_failed.set(true);
            return;
        };
        // a period just added keeps the mark of its proposed date, which JSON does not carry
        for period in &mut draft.periods {
            period.date_proposed = mine.periods.iter().any(|p| p.date_proposed && p.valid_from == period.valid_from);
        }
        self.baseline.set(newer);
        self.draft.set(draft);
        self.answer.set(Some(Ok(answer)));
        self.forget_newer();
        self.redraw();
        // the refusal of the save and its marks no longer apply
        match self.applied.get_value() {
            Some(applied) => applied.run(()),
            None => self.refuse(Vec::new()),
        }
    }

    fn redraw(self) {
        let _ = self.shape.try_update(|n| *n += 1);
    }

    /// Whether this user may change the energy settings here.
    pub fn editable(self) -> bool {
        self.answer.with(|a| matches!(a, Some(Ok(a)) if a.enabled && a.may_configure))
    }

    /// The draft where it differs from the stored settings; read again after every edit.
    pub fn changed(self) -> Option<EnergySettings> {
        self.shape.track();
        let draft = self.draft.get_untracked();
        (self.editable() && draft != self.baseline.get_untracked()).then_some(draft)
    }

    /// The numbers of the draft that are no numbers, each as a refusal naming its place and the
    /// text typed; a save with any of them sends nothing.
    pub fn unreadable(self) -> Vec<Failure> {
        unreadable_numbers(&self.draft.get_untracked())
            .into_iter()
            .map(|(field, value)| {
                // a required number field left empty names no text
                let code = if value.trim().is_empty() { "energy_number_missing" } else { "energy_not_number" };
                Failure::Api {
                    status: 0,
                    body: crate::state::ErrorBody {
                        code: code.into(),
                        message: format!("{field}: «{value}» is no number"),
                        params: serde_json::json!({ "field": field, "value": value }),
                    },
                }
            })
            .collect()
    }

    /// The state of the stored settings the draft was loaded with.
    pub fn version(self) -> Option<String> {
        self.answer.with_untracked(|a| a.as_ref().and_then(|a| a.as_ref().ok()).and_then(|a| a.version.clone()))
    }

    /// Drops every change of the draft; after a refused save the newer stored settings show.
    pub fn cancel(self) {
        if let Some((answer, newer)) = self.newer.get_untracked() {
            self.baseline.set(newer);
            self.answer.set(Some(Ok(answer)));
        }
        self.draft.set(self.baseline.get_untracked());
        self.refused.set(Vec::new());
        self.forget_newer();
        forget_typed();
        self.redraw();
    }

    /// Shows the refusals of the service for the energy settings; an empty list removes them.
    pub fn refuse(self, failures: Vec<Failure>) {
        self.refused.set(failures);
    }

    /// The id of the control of the place a refusal names.
    pub fn control_of(field: &str) -> String {
        control_id(field)
    }
}

/// A value of a conflict as the user reads it: removed, several values (a list or a period), or
/// the value.
fn conflict_value(field: &str, value: &Value) -> String {
    match value {
        Value::Null => t("energy.conflict_removed"),
        value if value.is_array() || value.is_object() => t("energy.conflict_list"),
        value => setting_value_text(field, Some(value)),
    }
}

/// Whether a place of the change log belongs to the whole value of a conflict: the place itself,
/// a place below it, and for the allocation of the fixed fees its shares (`fee_share/<consumer>`),
/// which the change log names apart from `fee_allocation`.
fn compared_place(conflict: &str, place: &str) -> bool {
    place == conflict || place.strip_prefix(conflict).is_some_and(|rest| rest.starts_with('/')) || (conflict == "fee_allocation" && place.starts_with("fee_share/"))
}

/// The values both the draft and a save made meanwhile changed, each with both values to choose
/// from, and «Übernehmen», which carries the draft over once every value is decided.
#[component]
fn ConflictPanel(form: EnergyForm) -> impl IntoView {
    let EnergyForm { newer, conflicts, choices, merge_failed, draft, .. } = form;
    move || {
        newer.with(Option::is_some).then(|| {
            // every value that differs between the stored settings and the draft, by its place, so
            // a list or a period both changed shows what each side holds
            let mine = draft.get_untracked();
            let differences = newer.with(|n| n.as_ref().map(|(_, stored)| energy::diff(stored, &mine))).unwrap_or_default();
            // a number field of the draft holding a text that is no number shows that text
            let typed: BTreeMap<String, String> = unreadable_numbers(&mine).into_iter().collect();
            // with fixed shares a consumer without a share has 0 %
            let fixed = |s: &EnergySettings| matches!(s.fee_allocation, FeeAllocation::Fixed { .. });
            let (mine_fixed, stored_fixed) = (fixed(&mine), newer.with(|n| n.as_ref().is_some_and(|(_, s)| fixed(s))));
            let rows = conflicts
                .get()
                .into_iter()
                .enumerate()
                .map(|(i, conflict)| {
                    let field = conflict.field.clone();
                    let name = format!("energy-conflict-{i}");
                    let choose = {
                        let field = field.clone();
                        move |mine: bool| {
                            let field = field.clone();
                            move |_| choices.update(|c| {
                                c.insert(field.clone(), mine);
                            })
                        }
                    };
                    // a choice kept from before a further refused save shows as chosen
                    let chosen = move |mine: bool| {
                        let field = field.clone();
                        move || choices.with(|c| c.get(&field) == Some(&mine))
                    };
                    // a list or a period both changed is one choice: the chosen side replaces the
                    // other with all its lines, also lines this list does not show
                    let whole = [&conflict.mine, &conflict.theirs].iter().any(|v| v.is_array() || v.is_object());
                    // the values of that list or period that differ, each with both sides
                    let compared = whole.then(|| {
                        let lines = differences
                            .iter()
                            .filter(|d| compared_place(&conflict.field, &d.field))
                            .map(|d| {
                                let share = d.field.starts_with("fee_share/");
                                let side = |value: &Option<Value>, fixed: bool| match value {
                                    Some(v) => setting_value_text(&d.field, Some(v)),
                                    None if share && fixed => setting_value_text(&d.field, Some(&Value::from(0.0))),
                                    None => t("energy.conflict_removed"),
                                };
                                let own = match typed.get(&d.field) {
                                    // a required number field left empty holds no text
                                    Some(text) if text.trim().is_empty() => t("energy.not_set"),
                                    Some(text) => text.clone(),
                                    None => side(&d.new, mine_fixed),
                                };
                                view! {
                                    <li data-field=d.field.clone()>
                                        <span class="name">{field_label(&d.field)}</span>
                                        <span data-side="mine">{tf("energy.conflict_mine", &[("value", own)])}</span>
                                        <span data-side="theirs">{tf("energy.conflict_theirs", &[("value", side(&d.old, stored_fixed))])}</span>
                                    </li>
                                }
                            })
                            .collect_view();
                        view! {
                            <details data-energy="conflict_details">
                                <summary>{t("energy.conflict_details")}</summary>
                                <ul>{lines}</ul>
                            </details>
                        }
                    });
                    view! {
                        <li data-field=conflict.field.clone()>
                            <span class="name">{field_label(&conflict.field)}</span>
                            <label>
                                <input type="radio" name=name.clone() value="mine" prop:checked=chosen(true) on:change=choose(true) />
                                {tf("energy.conflict_mine", &[("value", conflict_value(&conflict.field, &conflict.mine))])}
                            </label>
                            <label>
                                <input type="radio" name=name value="theirs" prop:checked=chosen(false) on:change=choose(false) />
                                {tf("energy.conflict_theirs", &[("value", conflict_value(&conflict.field, &conflict.theirs))])}
                            </label>
                            {whole.then(|| view! { <span class="explanation" data-energy="conflict_whole">{t("energy.conflict_whole")}</span> })}
                            {compared}
                        </li>
                    }
                })
                .collect_view();
            // the other save changed only values this user left as they were
            let intro = if conflicts.with(Vec::is_empty) { t("energy.conflicts_none") } else { t("energy.conflicts") };
            view! {
                <div class="message warning" role="alert" data-energy="conflicts">
                    <p>{intro}</p>
                    {(!conflicts.with(Vec::is_empty)).then(|| view! { <ul>{rows}</ul> })}
                    {move || merge_failed.get().then(|| view! { <p>{t("energy.merge_failed")}</p> })}
                    <button type="button" disabled=move || !form.decided() on:click=move |_| form.take_over()>{t("energy.conflict_apply")}</button>
                </div>
            }
        })
    }
}

/// The tariffs, the allocation of the fixed fees and the assignment of the energy; the settings
/// page shows them in its group «Energiekosten» and saves them with its other settings.
#[component]
pub fn EnergyEditor(form: EnergyForm) -> impl IntoView {
    let EnergyForm { answer, baseline, draft, shape, refused, .. } = form;
    let hash = leptos_router::hooks::use_location().hash;
    Effect::new(move |previous: Option<bool>| {
        let wanted = hash.get().trim_start_matches('#') == HEATER_SETTINGS_ID && answer.with(|a| matches!(a, Some(Ok(settings)) if settings.enabled));
        if wanted && previous != Some(true) {
            crate::operating::focus_target(HEATER_SETTINGS_ID);
        }
        wanted
    });
    let redraw = Callback::new(move |_: ()| form.redraw());
    let add_period = move |_| {
        let today = zurich::format_date(zurich::local_day(now_seconds() as i64));
        draft.update_untracked(|d| {
            d.periods.push(TariffPeriod {
                valid_from: today.clone(),
                name: String::new(),
                time_of_use: false,
                components: vec![Component { name: String::new(), price: 0.0, price_low: 0.0, vat: Some(true), ..Component::default() }],
                high_windows: Vec::new(),
                low_dates: Vec::new(),
                fees: Vec::new(),
                vat_included: true,
                vat_percent: 8.1,
                template: None,
                format: energy::PERIOD_FORMAT,
                date_proposed: true,
            })
        });
        redraw.run(());
    };

    let body = move || match answer.get() {
        None => view! { <p class="message info" role="status">{t("value.loading")}</p> }.into_any(),
        Some(Err(failure)) => view! { <ErrorBox failure=failure /> }.into_any(),
        Some(Ok(a)) if !a.enabled => {
            let reason = a.reason.clone().unwrap_or_default();
            view! { <p class="message info" data-energy="inactive" data-reason=reason.clone()>{inactive_text(&reason)}</p> }.into_any()
        }
        Some(Ok(a)) => {
            let editable = a.may_configure;
            let read_only = (!editable).then(|| view! { <p class="message info" data-energy="read_only">{t("operating.forbidden")}</p> });
            let recalculating = a.recalculating.then(|| view! { <p class="message info" data-energy="recalculating">{t("energy.recalculating")}</p> });
            let consumers = a.consumers.clone();
            let fields = move || {
                shape.track();
                let settings = draft.get_untracked();
                let periods = settings.periods.iter().enumerate().map(|(i, p)| period_form(i, p, editable, draft, baseline, redraw)).collect_view();
                view! {
                    <div class="energy-periods">{periods}</div>
                    {editable.then(|| view! { <button type="button" class="add" on:click=add_period>{t("energy.add_period")}</button> })}
                    <div class="tariff-options">{options_form(&settings, &consumers, editable, draft, redraw)}</div>
                }
            };
            view! {
                {read_only}
                {recalculating}
                <div class="energy-settings">
                    // the values a save made meanwhile changed as well; the draft stays until the user decides
                    <ConflictPanel form=form />
                    {fields}
                    {move || refused.get().into_iter().map(|failure| {
                        let detail = failure.detail();
                        view! {
                            <div class="message error" role="alert">
                                <p>{failure_with_field(&failure)}</p>
                                {(!detail.is_empty()).then(|| view! { <details><summary>{t("error.details")}</summary><p class="detail">{detail}</p></details> })}
                            </div>
                        }
                    }).collect_view()}
                </div>
            }
            .into_any()
        }
    };

    view! {
        <p>{move || t("energy.settings_intro")}</p>
        {body}
        <p>
            <a href=url("energy")>{move || t("energy.title")}</a>
            " · "
            <a href=url("changes?scope=local")>{move || t("energy.changes")}</a>
        </p>
    }
}
