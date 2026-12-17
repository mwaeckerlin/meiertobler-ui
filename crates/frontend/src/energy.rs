//! The energy costs: energy and costs per consumer for a day, a month, a year or a range, and the
//! settings of the tariffs and of the assignment of the energy to the consumers.

use crate::format::{date_text, day_label, failure_text, now_seconds, number_plain, unit_name};
use ui_kit::charts::{ChartInteraction, Stack, StackedBarChart};
use crate::state::{Failure, get, lang, t, tf};
use crate::widgets::{ErrorBox, Help};
use ui_kit::editors::FormRow;
use catalogue::energy::{
    self, Component, Consumer, ConsumerCost, EnergySettings, Fee, FeeAllocation, Interval, MergeConflict, Report, ReportRow, Step, TariffPeriod, Window, zurich,
};
use catalogue::tariffs::{self, TemplateChoice};
use catalogue::Unit;
use i18n::Lang;
use leptos::prelude::*;
use leptos::task::spawn_local;
use leptos_router::components::Redirect;
use serde::Deserialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use wasm_bindgen::JsCast;

const HEATER_SETTINGS_ID: &str = "energy-heaters";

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

use crate::period::Span;

/// The first and the last local day of a selection.
fn bounds(span: Span, anchor: i64, range: (i64, i64)) -> (i64, i64) {
    match span {
        Span::Day | Span::Week | Span::Month => (anchor + 1 - span.days().expect("fixed number of days"), anchor),
        Span::Year => {
            let (year, _, _) = zurich::civil_from_days(anchor);
            (zurich::days_from_civil(year, 1, 1), zurich::days_from_civil(year, 12, 31))
        }
        Span::Range => (range.0.min(range.1), range.0.max(range.1)),
    }
}

/// Show one day by hour, seven or thirty days by day, and a year by month.
fn step_of(span: Span) -> Option<&'static str> {
    match span {
        Span::Day => Some("hour"),
        Span::Week | Span::Month => Some("day"),
        Span::Year => Some("month"),
        Span::Range => None,
    }
}

/// Move the anchor by one selected period.
fn shift(span: Span, anchor: i64, by: i64) -> i64 {
    match span {
        Span::Day | Span::Week | Span::Month => anchor + by * span.days().expect("fixed number of days"),
        Span::Range => anchor + by,
        Span::Year => zurich::days_from_civil(zurich::civil_from_days(anchor).0 + by, 1, 1),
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

/// Use the same circuit name in consumption rows, charts and the installation navigation.
pub(crate) fn consumer_label(code: &str) -> String {
    match Consumer::parse(code).and_then(Consumer::circuit) {
        Some(unit) => unit_name(unit),
        None => t(&format!("energy.consumer_{code}")),
    }
}

/// A circuit, the hot-water tank or one of the immersion heaters.
pub(super) fn electricity_consumer(consumer: Consumer) -> bool {
    consumer.individual_pump_use() || consumer.heater()
}

/// Old fee shares remain editable even if the former recipient has no electricity series.
fn fee_recipient_label(code: &str) -> String {
    if code == Consumer::Other.code() { t("energy.legacy_fee_share") } else { consumer_label(code) }
}

/// The colour slot of each consumer; slot 6 is used for fixed fees.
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
        Consumer::Other | Consumer::PumpTotal => 8,
    }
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
            "fee_share" => parts.push(tf("energy.log_fee_share", &[("consumer", fee_recipient_label(segments.next().unwrap_or_default()))])),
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
    let ordered: Vec<_> = report.consumers.iter().copied().filter(|c| electricity_consumer(*c)).collect();
    let energy_missing = |c: Consumer| report.allocation_missing(c) || report.heater_hours_without_power.contains_key(c.code());
    let source = |money, code| catalogue::graphs::ReportSeries { money, consumer: code }.key();
    let consumer_name = |c: Consumer, money| crate::labels::label(&source(money, c.code()), consumer_label(c.code()));
    let label = |c: Consumer, money| if energy_missing(c) {
        tf("energy.consumer_fees", &[("name", consumer_name(c, money))])
    } else { consumer_name(c, money) };
    let fees_key = source(true, "fees");
    let fees_name = crate::labels::label(&fees_key, t("energy.fees_unallocated"));
    // a row without any recorded or projected value is a gap in the chart; a row after now carries
    // its projection. A projected row carries the fee shares its projected energy allocates.
    let known = |r: &ReportRow| r.covered > 0 || r.kwh != 0.0 || r.projected_seconds > 0 || r.forecast_seconds > 0 || r.projected_kwh != 0.0;
    let mut money: Vec<Stack> = ordered
        .iter()
        .filter(|c| !energy_missing(**c) || report.rows.iter().any(|r| { let v = cost(r, **c); v.chf != 0.0 || v.projected_chf != 0.0 }))
        .map(|c| Stack {
            label: label(*c, true), label_key: Some(source(true, c.code())),
            edit_label: energy_missing(*c).then(|| consumer_name(*c, true)),
            slot: slot(*c),
            values: report.rows.iter().map(|r| report.row_cost(r, *c, false)).collect(),
            projected: false,
        })
        .collect();
    if report.rows.iter().any(|r| r.fees_unallocated_chf != 0.0) {
        money.push(Stack {
            label: fees_name.clone(), label_key: Some(fees_key.clone()), edit_label: None,
            slot: 6,
            values: report.rows.iter().map(|r| report.row_unallocated_cost(r, false)).collect(),
            projected: false,
        });
    }
    let mut energy: Vec<Stack> = ordered
        .iter()
        .filter(|c| !energy_missing(**c))
        .map(|c| Stack {
            label: label(*c, false), label_key: Some(source(false, c.code())), edit_label: None,
            slot: slot(*c),
            values: report.rows.iter().map(|r| {
                let v = cost(r, *c);
                (known(r) && !report.row_allocation_missing(r, *c, false)).then_some(v.kwh)
            }).collect(),
            projected: false,
        })
        .collect();
    // Each consumer's projection keeps the colour of its recorded amount.
    let projected = |r: &ReportRow| r.projected_seconds > 0 || r.forecast_seconds > 0 || r.projected_kwh != 0.0;
    for c in &ordered {
        let has = |value: fn(&ConsumerCost) -> f64| report.rows.iter().any(|r| value(&cost(r, *c)) != 0.0);
        let stack = |value: fn(&ConsumerCost) -> f64, money: bool| Stack {
            label: tf("energy.consumer_projection", &[("name", label(*c, money))]),
            label_key: Some(source(money, c.code())), edit_label: Some(consumer_name(*c, money)),
            slot: slot(*c),
            values: report.rows.iter().map(|r| {
                let value = value(&cost(r, *c));
                if money { report.row_cost(r, *c, true) } else {
                    (projected(r) && !report.row_allocation_missing(r, *c, true)).then_some(value)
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
            label: tf("energy.consumer_projection", &[("name", fees_name.clone())]),
            label_key: Some(fees_key), edit_label: Some(fees_name),
            slot: 6,
            values: report.rows.iter().map(|r| report.row_unallocated_cost(r, true)).collect(),
            projected: true,
        });
    }
    for (stacks, francs) in [(&mut money, true), (&mut energy, false)] {
        if total_chart(report, stacks, francs) {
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
                let key = source(francs, "total");
                let name = crate::labels::label(&key, t("energy.system_consumption"));
                let label = if estimate { tf("energy.consumer_projection", &[("name", name.clone())]) } else { name.clone() };
                stacks.push(Stack { label, label_key: Some(key), edit_label: estimate.then_some(name), slot: 1, values, projected: estimate });
            }
        }
    }
    (money, energy)
}

/// Use the installation series when a stack would omit part of any interval.
fn total_chart(report: &Report, stacks: &[Stack], money: bool) -> bool {
    report.rows.iter().enumerate().any(|(i, row)| {
        [false, true].into_iter().any(|projected| {
            let total = match (money, projected) {
                (true, true) => row.projected_chf, (true, false) => row.chf,
                (false, true) => row.projected_kwh, (false, false) => row.kwh,
            };
            let shown: f64 = stacks.iter().filter(|s| s.projected == projected).filter_map(|s| s.values[i]).sum();
            (shown - total).abs() > 1e-8
        })
    })
}

pub(crate) fn report_chart_title(money: bool, per: &str) -> String {
    if money { t("energy.period_cost") } else { tf("energy.chart_energy", &[("per", per.to_owned())]) }
}

pub(crate) fn report_chart_empty(report: &Report) -> String {
    t(if report.total.shared_kwh > 0.0 || report.total.shared_projected_kwh > 0.0 { "energy.circuit_chart_empty" } else { "energy.no_data" })
}

fn circuit_temperatures(inputs: catalogue::projection::CircuitInputs) -> [Option<f64>; 6] {
    [inputs.heat_target, inputs.cool_target, Some(inputs.heat_limit), Some(inputs.cool_limit), inputs.heat_shift, inputs.cool_shift]
}

/// Shared across refreshes of the same consumer's simulation controls.
#[derive(Clone, Default)]
struct SimulationWrites {
    sending: bool,
    confirmed: BTreeMap<(Unit, u32), (Option<f64>, f64)>,
    results: Vec<(Unit, &'static catalogue::Datapoint, Result<crate::state::WriteAnswer, Failure>)>,
}

impl SimulationWrites {
    fn baseline(&mut self, unit: Unit, id: u32, reported: Option<f64>) {
        let point = (unit, id);
        if self.confirmed.get(&point).is_some_and(|(previous, _)| *previous != reported) {
            self.confirmed.remove(&point);
        }
    }

    fn value(&self, unit: Unit, id: u32, reported: Option<f64>) -> Option<f64> {
        self.confirmed.get(&(unit, id)).filter(|(previous, _)| *previous == reported).map(|(_, value)| *value).or(reported)
    }

    fn finish_point(&mut self, unit: Unit, dp: &'static catalogue::Datapoint, reported: Option<f64>, value: f64, answer: Result<crate::state::WriteAnswer, Failure>) {
        if answer.as_ref().is_ok_and(|answer| answer.confirmed) {
            self.confirmed.insert((unit, dp.id), (reported, value));
        }
        self.results.push((unit, dp, answer));
    }

    fn result(&self, unit: Unit, id: u32) -> Option<Result<crate::state::WriteAnswer, Failure>> {
        self.results.iter().find(|(device, point, _)| *device == unit && point.id == id).map(|(_, _, answer)| answer.clone())
    }
}

fn circuit_setpoints(inputs: catalogue::projection::CircuitInputs) -> [(u32, Option<f64>); 4] {
    [(5201, inputs.heat_target), (5202, inputs.cool_target), (5203, inputs.heat_shift), (5204, inputs.cool_shift)]
}

#[derive(Clone)]
struct CircuitSimulationDraft {
    text: [String; 6],
    values: [Option<f64>; 6],
}

#[component]
fn CircuitSimulation(
    consumer: Consumer,
    baseline: catalogue::projection::CircuitInputs,
    scenario: RwSignal<BTreeMap<String, catalogue::projection::CircuitInputs>>,
    pending: StoredValue<BTreeMap<String, CircuitSimulationDraft>>,
    writes: RwSignal<SimulationWrites>,
) -> impl IntoView {
    let unit = consumer.circuit().expect("circuit simulation");
    writes.update_untracked(|state| {
        for (id, reported) in circuit_setpoints(baseline) { state.baseline(unit, id, reported); }
    });
    let sending = move || writes.with(|state| state.sending);
    let current = move || scenario.with(|inputs| inputs.get(consumer.code()).copied().unwrap_or(baseline));
    let values = circuit_temperatures;
    let text = move |v| values(v).map(|n| n.map(|n| n.to_string()).unwrap_or_default());
    let initial = scenario.with_untracked(|inputs| inputs.get(consumer.code()).copied().unwrap_or(baseline));
    let draft = RwSignal::new(pending.with_value(|drafts| drafts.get(consumer.code()).cloned())
        .unwrap_or_else(|| CircuitSimulationDraft { text: text(initial), values: values(initial) }));
    let valid = move || {
        let inputs = draft.with(|draft| draft.values);
        inputs.iter().zip(values(baseline)).all(|(input, base)| base.is_none() || input.is_some())
            && matches!((inputs[2], inputs[3]), (Some(heat), Some(cool)) if heat < cool)
    };
    let reset = move |_| {
        draft.set(CircuitSimulationDraft { text: text(baseline), values: values(baseline) });
        pending.update_value(|drafts| { drafts.remove(consumer.code()); });
        scenario.update(|inputs| { inputs.remove(consumer.code()); });
    };
    let targets = move || {
        let inputs = circuit_setpoints(current());
        writes.with(|state| inputs.into_iter().zip(circuit_setpoints(baseline)).filter_map(|((id, value), (_, reported))| {
            let value = value?;
            let dp = catalogue::Catalogue::embedded().find(unit, id)?;
            (state.value(unit, id, reported).is_some_and(|observed| observed != value) && crate::circuit_preferences::visible(unit, id)
                && crate::widgets::needed_level(unit, dp).is_some_and(|needed| ui_kit::view::level() >= needed))
                .then_some((dp, value, reported))
        }).collect::<Vec<_>>())
    };
    let send = move |_| {
        if !valid() || sending() || crate::state::offline_target().is_some() { return; }
        let changes = targets();
        if changes.is_empty() { return; }
        writes.update(|state| { state.sending = true; state.results.clear(); });
        spawn_local(async move {
            for (dp, value, reported) in changes {
                let result = crate::state::write(unit, dp.id, serde_json::json!(value)).await;
                let confirmed = result.as_ref().is_ok_and(|answer| answer.confirmed);
                writes.try_update(|state| state.finish_point(unit, dp, reported, value, result));
                if !confirmed { break; }
            }
            let _ = writes.try_update(|state| state.sending = false);
        });
    };
    view! {
        <fieldset class="energy-simulation" data-consumer=consumer.code() disabled=sending>
            <legend>{unit_name(unit)}</legend>
            {[(baseline.heat_target, Some(5201), "short.room_heating"), (baseline.cool_target, Some(5202), "short.room_cooling"),
                (Some(baseline.heat_limit), None, "energy.heat_limit"), (Some(baseline.cool_limit), None, "energy.cool_limit"),
                (baseline.heat_shift, Some(5203), ""), (baseline.cool_shift, Some(5204), "")]
                .into_iter().enumerate().filter_map(|(i, (reading, id, label))| {
                reading?;
                let dp = id.and_then(|id| catalogue::Catalogue::embedded().find(unit, id));
                let name = move || dp.map(|point| crate::format::datapoint_label(unit, point)).unwrap_or_else(|| t(label));
                let (min, max) = match i { 0 | 1 => (5., 30.), 2 | 3 => (-50., 60.), _ => (-5., 5.) };
                let unit = if i < 4 { "°C" } else { "K" };
                Some(view! { <label class="field"><span>{name} " (" {unit} ")"</span><input type="number" required min=min max=max step="0.1"
                    prop:value=move || draft.with(|draft| draft.text[i].clone())
                    aria-invalid=move || draft.with(|draft| {
                        let fields = draft.values;
                        (fields[i].is_none() || matches!(i, 2 | 3) && fields[2].zip(fields[3]).is_some_and(|(heat, cool)| heat >= cool)).then_some("true")
                    })
                    on:input=move |ev| {
                        let input = event_target::<web_sys::HtmlInputElement>(&ev);
                        let raw = input.value();
                        let value = raw.parse::<f64>().ok().filter(|_| input.check_validity());
                        draft.update(|draft| {
                            draft.text[i] = raw;
                            draft.values[i] = value;
                        });
                        if valid() {
                            pending.update_value(|drafts| { drafts.remove(consumer.code()); });
                            let [heat_target, cool_target, heat, cool, heat_shift, cool_shift] = draft.with_untracked(|draft| draft.values);
                            let v = catalogue::projection::CircuitInputs { heat_target, cool_target, heat_shift, cool_shift,
                                heat_limit: heat.unwrap_or(baseline.heat_limit), cool_limit: cool.unwrap_or(baseline.cool_limit), ..baseline };
                            scenario.update(|inputs| { inputs.insert(consumer.code().to_owned(), v); });
                        } else {
                            pending.update_value(|drafts| { drafts.insert(consumer.code().to_owned(), draft.get_untracked()); });
                        }
                    }/></label> })
            }).collect_view()}
            <button type="button" disabled=move || draft.with(|draft| draft.text == text(baseline)) on:click=reset>{t("energy.sim_reset")}</button>
            <button type="button" disabled=move || !valid() || sending() || targets().is_empty() || crate::state::offline_target().is_some() on:click=send>{t("energy.sim_send")}</button>
            {move || writes.with(|state| state.results.iter().filter(|(device, dp, _)| *device == unit && dp.id != 5801).cloned().collect::<Vec<_>>())
                .into_iter().map(|(_, dp, result)| view! { <crate::widgets::WriteResult dp=dp result=result /> }).collect_view()}
        </fieldset>
    }
}

#[component]
fn HotWaterSimulation(
    baseline: f64,
    minimum: f64,
    maximum: f64,
    pump: Option<Unit>,
    scenario: RwSignal<BTreeMap<String, catalogue::projection::CircuitInputs>>,
    draft: StoredValue<Option<(String, String)>>,
    writes: RwSignal<SimulationWrites>,
) -> impl IntoView {
    let key = Consumer::HotWater.code();
    let initial = scenario.with_untracked(|values| values.get(key).copied().unwrap_or_default());
    let (target_text, cold_text) = draft.get_value().unwrap_or_else(|| (
        initial.hot_water_target.unwrap_or(baseline).to_string(),
        initial.cold_water.map(|value| value.to_string()).unwrap_or_default(),
    ));
    let target = RwSignal::new(target_text);
    let cold = RwSignal::new(cold_text);
    let command = pump.and_then(|unit| catalogue::Catalogue::embedded().find(unit, 51131)
        .filter(|dp| dp.writable()).map(|dp| (unit, dp)));
    let target_name = move || command.map(|(unit, dp)| crate::format::datapoint_label(unit, dp))
        .unwrap_or_else(|| t("energy.hot_water_target"));
    let command_value = RwSignal::new(None::<f64>);
    let sending = move || writes.with(|state| state.sending);
    if let Some((unit, dp)) = command {
        spawn_local(async move {
            if let Ok(answer) = crate::state::read(unit, dp.id).await
                && crate::state::read_failure(unit, dp.id).is_none() && command_value.try_get_untracked().is_some() {
                let value = answer.reading.number().filter(|v| catalogue::validate(dp, &serde_json::json!(v)).is_ok());
                writes.try_update(|state| state.baseline(unit, dp.id, value));
                let _ = command_value.try_set(value);
            }
        });
    }
    let target_value = move || target.get().parse::<f64>().ok().filter(|value| (minimum..=maximum).contains(value));
    let valid = move || {
        let target = target_value()?;
        let cold = cold.get().parse::<f64>().ok()?;
        (cold >= 0. && cold < baseline.min(target)).then_some((target, cold))
    };
    let update = move |edited: bool| {
        draft.set_value(edited.then(|| (target.get_untracked(), cold.get_untracked())));
        let pair = valid();
        scenario.update(|values| {
            if let Some((target, cold)) = pair.filter(|(target, _)| *target != baseline) {
                values.insert(key.to_owned(), catalogue::projection::CircuitInputs {
                    hot_water_target: Some(target), cold_water: Some(cold), ..Default::default()
                });
            } else {
                values.remove(key);
            }
        });
    };
    view! {
        <fieldset class="energy-simulation" data-consumer=key disabled=sending>
            <legend>{consumer_label(key)}</legend>
            <label class="field"><span>{target_name} " (°C)"</span>
                <input type="number" required min=minimum max=maximum step="any" prop:value=move || target.get()
                    on:input=move |ev| { target.set(event_target_value(&ev)); update(true); }/>
            </label>
            <label class="field"><span>{t("energy.cold_water")} " (°C)"</span>
                <input type="number" min="0" step="any" prop:value=move || cold.get()
                    aria-invalid=move || { (!cold.get().is_empty() && valid().is_none()).then_some("true") }
                    on:input=move |ev| { cold.set(event_target_value(&ev)); update(true); }/>
            </label>
            <button type="button" disabled=move || target.get() == baseline.to_string() && cold.get().is_empty()
                on:click=move |_| { target.set(baseline.to_string()); cold.set(String::new()); update(false); }>{t("energy.sim_reset")}</button>
            {command.map(|(unit, dp)| {
                let writable = move || target_value().is_some_and(|next| {
                    let reported = command_value.get();
                    writes.with(|state| state.value(unit, dp.id, reported)).is_some_and(|old| next != old)
                        && catalogue::validate(dp, &serde_json::json!(next)).is_ok()
                }) && !sending() && crate::state::offline_target().is_none() && crate::state::read_failure(unit, dp.id).is_none()
                    && crate::widgets::needed_level(unit, dp).is_some_and(|level| ui_kit::view::level() >= level);
                let send = move |_| {
                    if !writable() { return; }
                    let Some(next) = target_value() else { return };
                    let reported = command_value.get_untracked();
                    writes.update(|state| { state.sending = true; state.results.clear(); });
                    spawn_local(async move {
                        let answer = crate::state::write(unit, dp.id, serde_json::json!(next)).await;
                        let _ = writes.try_update(|state| {
                            state.finish_point(unit, dp, reported, next, answer);
                            state.sending = false;
                        });
                    });
                };
                view! {
                    <Show when=move || command_value.get().is_some()>
                        <button type="button" disabled=move || !writable() on:click=send>{t("energy.sim_send")}</button>
                    </Show>
                    {move || writes.with(|state| state.result(unit, dp.id))
                        .map(|result| view! { <crate::widgets::WriteResult dp=dp result=result /> })}
                }
            })}
        </fieldset>
    }
}

#[component]
fn PoolSimulation(
    consumer: Consumer,
    pool: catalogue::projection::PoolInputs,
    scenario: RwSignal<BTreeMap<String, catalogue::projection::CircuitInputs>>,
    pending: StoredValue<BTreeMap<String, String>>,
    writes: RwSignal<SimulationWrites>,
) -> impl IntoView {
    use catalogue::circuit_label::PoolControl;
    let unit = consumer.circuit().expect("pool circuit");
    let internal = pool.control == PoolControl::Internal;
    let dp = catalogue::Catalogue::embedded().find(unit, 5801).expect("pool temperature setpoint");
    let base = pool.target;
    let initial = scenario.with_untracked(|values| values.get(consumer.code()).and_then(|v| v.pool_target)).or(base);
    let invalid = pending.with_value(|drafts| drafts.get(consumer.code()).cloned());
    let value = RwSignal::new(initial.filter(|_| invalid.is_none()));
    let draft = RwSignal::new(invalid.unwrap_or_else(|| initial.map(|v| v.to_string()).unwrap_or_default()));
    writes.update_untracked(|state| state.baseline(unit, dp.id, base));
    let sending = move || writes.with(|state| state.sending);
    let writable = move || internal && base.is_some() && value.get().is_some()
        && value.get() != writes.with(|state| state.value(unit, dp.id, base))
        && !sending() && crate::state::offline_target().is_none()
        && crate::circuit_preferences::visible(unit, 5801)
        && crate::widgets::needed_level(unit, dp).is_some_and(|level| ui_kit::view::level() >= level);
    let send = move |_| {
        if !writable() { return; }
        let Some(target) = value.get_untracked() else { return };
        writes.update(|state| { state.sending = true; state.results.clear(); });
        spawn_local(async move {
            let answer = crate::state::write(unit, dp.id, serde_json::json!(target)).await;
            let _ = writes.try_update(|state| {
                state.finish_point(unit, dp, base, target, answer);
                state.sending = false;
            });
        });
    };
    view! {
        <fieldset class="energy-simulation" data-consumer=consumer.code() disabled=sending>
            <legend>{unit_name(unit)}</legend>
            <label class="field"><span>{move || crate::format::datapoint_label(unit, dp)} " (°C)"</span>
                <input type="number" min="3" max="40" step="0.1" required prop:value=move || draft.get()
                    aria-invalid=move || (base.is_some() && value.get().is_none()).then_some("true")
                    on:input=move |ev| {
                        let input = event_target::<web_sys::HtmlInputElement>(&ev);
                        let raw = input.value();
                        let target = raw.parse::<f64>().ok().filter(|_| input.check_validity());
                        draft.set(raw.clone());
                        value.set(target);
                        if let Some(target) = target {
                            pending.update_value(|drafts| { drafts.remove(consumer.code()); });
                            scenario.update(|values| values.entry(consumer.code().to_owned()).or_default().pool_target = Some(target));
                        } else {
                            pending.update_value(|drafts| { drafts.insert(consumer.code().to_owned(), raw); });
                        }
                    }/>
            </label>
            <button type="button" disabled=move || draft.get() == base.map(|v| v.to_string()).unwrap_or_default() on:click=move |_| {
                draft.set(base.map(|v| v.to_string()).unwrap_or_default());
                value.set(base);
                pending.update_value(|drafts| { drafts.remove(consumer.code()); });
                scenario.update(|values| { values.remove(consumer.code()); });
            }>{t("energy.sim_reset")}</button>
            {internal.then(|| view! { <button type="button" disabled=move || !writable() on:click=send>{t("energy.sim_send")}</button> })}
            {move || internal.then(|| writes.with(|state| state.result(unit, dp.id))).flatten()
                .map(|result| view! { <crate::widgets::WriteResult dp=dp result=result /> })}
        </fieldset>
    }
}

#[component]
fn ReportView(report: Report, recalculating: bool) -> impl IntoView {
    let summary = crate::energy_summary::summary(&report);
    let no_tariffs = !report.tariffs;
    let empty = report.total.covered <= 0 && report.total.projected_seconds <= 0 && report.total.forecast_seconds <= 0;
    let labels: Vec<String> = report.rows.iter().map(|r| row_label(r, report.step)).collect();
    let (money, energy) = report_stacks(&report);
    let per = t(&format!("energy.per_{}", match report.step {
        Step::Hour => "hour",
        Step::Day => "day",
        Step::Month => "month",
        Step::Year => "year",
    }));
    view! {
        {summary}
        {no_tariffs.then(|| view! {
            <p class="facts" data-energy="tariff_setup">
                {t("energy.no_tariffs")} " "
                <a href=crate::state::url("settings#energy")>{t("energy.open_settings")}</a>
            </p>
        })}
        {empty.then(|| view! { <p data-energy="empty">{t("energy.no_data")}</p> })}
        {recalculating.then(|| view! { <p role="status" data-energy="recalculating">{t("energy.recalculating")}</p> })}
        <div class="grid">
            <StackedBarChart title=report_chart_title(true, &per) unit=t("energy.unit_chf") labels=labels.clone() stacks=money decimals=2 empty=report_chart_empty(&report) total=t("energy.total") />
            <StackedBarChart title=report_chart_title(false, &per) unit=t("energy.unit_kwh") labels=labels stacks=energy decimals=1 empty=report_chart_empty(&report) total=t("energy.total") />
        </div>
    }
}


#[derive(Clone, Copy, PartialEq, Eq)]
enum DayEnd {
    Today(i64),
    At { end: i64, live: i64 },
    Calendar,
}

impl DayEnd {
    fn timestamp(self, refreshed_at: i64) -> Option<i64> {
        match self {
            Self::Today(selected_at) => Some(selected_at.max(refreshed_at)),
            Self::At { end, .. } => Some(end),
            Self::Calendar => None,
        }
    }
}

#[component]
pub fn EnergyPage() -> impl IntoView {
    let chart_interaction = ChartInteraction::new(|| ());
    provide_context(chart_interaction);
    // the days of the report are those of Switzerland, whatever the time zone of the browser
    let now = || now_seconds() as i64;
    let today = zurich::local_day(now());
    let span = RwSignal::new(Span::Month);
    let anchor = RwSignal::new(today);
    let until = RwSignal::new(DayEnd::Today(now()));
    let opened_at = now();
    let latest_at = Memo::new(move |_| {
        let browser_now = now();
        crate::live::round().filter(|at| *at <= browser_now)
    });
    let range = RwSignal::new((today - 6, today));
    let answer = RwSignal::new(None::<Result<ReportAnswer, Failure>>);
    let scenario = RwSignal::new(BTreeMap::<String, catalogue::projection::CircuitInputs>::new());
    // Invalid drafts survive live changes to the reported baseline of their simulation.
    let pending_circuits = StoredValue::new(BTreeMap::new());
    let pending_pools = StoredValue::new(BTreeMap::new());
    let hot_water_draft = StoredValue::new(None);
    let hot_water_writes = RwSignal::new(SimulationWrites::default());
    let writes = StoredValue::new(Consumer::ALL.into_iter().filter(|consumer| consumer.circuit().is_some())
        .map(|consumer| (consumer, RwSignal::new(SimulationWrites::default()))).collect::<BTreeMap<_, _>>());
    // each request gets a number; an answer that is not the newest one is dropped
    let generation = RwSignal::new(0u64);
    let loading = RwSignal::new(false);
    let requested_round = StoredValue::new(None::<i64>);
    let report_path = move || {
        let selected = span.get();
        let window = until.get();
        let (mut path, follows_live) = match (selected, window) {
            (Span::Day, DayEnd::Today(_)) => {
                let at = latest_at.get_untracked().unwrap_or_default().max(opened_at);
                let end = window.timestamp(at).expect("a rolling day has an end");
                (format!("/api/energy/report?until={end}"), true)
            }
            (Span::Day, DayEnd::At { end, .. }) => (format!("/api/energy/report?until={end}"), false),
            (span, _) => {
                let (from, to) = bounds(span, anchor.get(), range.get());
                let today = zurich::local_day(now());
                let mut path = format!("/api/energy/report?from={}&to={}", zurich::format_date(from), zurich::format_date(to));
                if let Some(step) = step_of(span) {
                    path.push_str(&format!("&step={step}"));
                }
                (path, (from..=to).contains(&today))
            }
        };
        let inputs = scenario.get();
        if !inputs.is_empty() {
            let json = serde_json::to_string(&inputs).expect("finite circuit temperatures");
            path.push_str(&format!("&simulation={}", js_sys::encode_uri_component(&json)));
        }
        (path, follows_live)
    };
    let load = move |path: String, recorded_at: Option<i64>| {
        requested_round.set_value(recorded_at);
        let id = generation.get_untracked() + 1;
        generation.set(id);
        loading.set(true);
        spawn_local(async move {
            let result = get::<ReportAnswer>(&path).await;
            if generation.try_get_untracked() == Some(id) {
                let _ = answer.try_set(Some(result));
                let _ = loading.try_set(false);
            }
        });
    };
    Effect::new(move |_| {
        // The fresh discovery also updates the server's circuit classification.
        crate::state::track_units();
        let (path, follows_live) = report_path();
        load(path, follows_live.then(|| latest_at.get_untracked()).flatten());
    });
    Effect::new(move |_| {
        let Some(at) = latest_at.get() else { return; };
        if loading.get() || requested_round.get_value() == Some(at) { return; }
        let (path, follows_live) = untrack(report_path);
        if follows_live { load(path, Some(at)); }
    });

    let choose_day = move |day: i64| {
        anchor.set(day);
        until.set(if day == zurich::local_day(now()) { DayEnd::Today(now()) } else { DayEnd::Calendar });
    };
    // «Früher» and «Später» of the day move by 24 hours; 24 hours that would end after now give way
    // to the calendar day after the day they end on
    let step_day = move |by: i64| {
        let window = until.get_untracked();
        let at = latest_at.get_untracked().unwrap_or_default().max(opened_at);
        let Some(end) = window.timestamp(at) else {
            return choose_day(anchor.get_untracked() + by);
        };
        let live = match window { DayEnd::At { live, .. } => live, _ => end };
        let next = end + by * zurich::DAY;
        if next > live {
            choose_day(zurich::local_day(end) + by);
        } else {
            anchor.set(zurich::local_day(next));
            until.set(if next == live { DayEnd::Today(next) } else { DayEnd::At { end: next, live } });
        }
    };
    let move_range = move |days: i64| range.update(|(from, to)| { *from += days; *to += days; });
    let step = move |direction| match span.get_untracked() {
        Span::Day => step_day(direction),
        Span::Range => {
            let (from, to) = range.get_untracked();
            move_range(direction * ((to - from).abs() + 1));
        }
        period => anchor.update(|a| *a = shift(period, *a, direction)),
    };
    let reset = move || {
        let today = zurich::local_day(now());
        if span.get_untracked() == Span::Range {
            let (from, to) = range.get_untracked();
            move_range(today - from.max(to));
        }
        choose_day(today);
    };
    let end_day = move || match (span.get(), until.get().timestamp(latest_at.get().unwrap_or_default().max(opened_at))) {
        (Span::Day, Some(end)) => zurich::local_day(end),
        (period, _) => bounds(period, anchor.get(), range.get()).1,
    };
    let choose_end = move |day| {
        if span.get_untracked() == Span::Range {
            let (from, to) = range.get_untracked();
            move_range(day - from.max(to));
        } else {
            choose_day(day);
        }
    };
    let select = move |period| {
        if period == Span::Day { choose_day(anchor.get_untracked()); }
        span.set(period);
    };

    // The simulator always uses the newest answer. Keep the chart's text input mounted
    // while its name is being edited, then render the newest report and personal labels together.
    let labels = Memo::new(move |_| ui_kit::view::layout().labels);
    let pending_draw = StoredValue::new(false);
    let finish_edit = Trigger::new();
    let editing_name = || document().active_element()
        .is_some_and(|el| el.matches(".energy-page [data-label-input]").unwrap_or(false));
    let resume_report = move || {
        if pending_draw.try_get_value() == Some(true) {
            request_animation_frame(move || {
                if !editing_name() && pending_draw.try_update_value(std::mem::take) == Some(true) { finish_edit.notify(); }
            });
        }
    };
    let displayed = Memo::new_owning(move |previous| {
        answer.track();
        labels.track();
        finish_edit.track();
        let pressing = chart_interaction.defer_redraw();
        let editing = editing_name();
        if (editing || pressing) && let Some(previous) = previous {
            if editing { pending_draw.set_value(true); }
            return (previous, false);
        }
        pending_draw.set_value(false);
        (answer.get_untracked(), true)
    });

    let body = move || match displayed.get() {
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

    let baselines = Memo::new(move |_| answer.with(|a| a.as_ref().and_then(|r| r.as_ref().ok())
        .and_then(|a| a.report.as_ref()).map(|r| r.projection.circuit_inputs.clone()).unwrap_or_default()));
    let pools = Memo::new(move |_| answer.with(|a| a.as_ref().and_then(|r| r.as_ref().ok())
        .and_then(|a| a.report.as_ref()).map(|r| r.projection.pool_inputs.clone()).unwrap_or_default()));
    let hot_water = Memo::new(move |_| answer.with(|a| {
        let params = a.as_ref()?.as_ref().ok()?.report.as_ref()?.projection.hot_water_inputs.as_ref()?;
        let pump = match params.sources.as_slice() {
            [source] => Unit::parse(source).filter(|unit| unit.kind() == catalogue::UnitKind::HeatPump && unit.key() == *source),
            _ => None,
        };
        Some((params.target?, params.minimum, params.maximum, pump))
    }));
    let pool_forms = move || pools.get().into_iter().filter_map(|(code, pool)| {
        Some((Consumer::parse(&code)?, pool))
    }).collect::<Vec<_>>();
    let pool_key = |(consumer, pool): &(Consumer, catalogue::projection::PoolInputs)| {
        let internal = pool.control == catalogue::circuit_label::PoolControl::Internal;
        (*consumer, internal, pool.target.map(f64::to_bits))
    };
    let circuit_forms = move || {
        let pools = pools.get();
        baselines.get().into_iter().filter_map(|(code, baseline)| {
            if pools.contains_key(&code) { return None; }
            let consumer = Consumer::parse(&code)?;
            consumer.circuit().filter(|unit| !crate::circuit_preferences::is_pool(*unit))?;
            Some((consumer, baseline))
        }).collect::<Vec<_>>()
    };
    let circuit_key = |(consumer, baseline): &(Consumer, catalogue::projection::CircuitInputs)| {
        (*consumer, circuit_temperatures(*baseline).map(|value| value.map(f64::to_bits)))
    };
    view! {
        <section class="energy-page" on:focusout=move |_| resume_report() on:focusin=move |_| resume_report()
            on:pointerdown=move |event| chart_interaction.pointer_down(event)
            on:keydown=move |event| chart_interaction.key_down(event)>
            <div class="page-head">
                <h1 id="energy-title">{move || t("energy.title")}</h1>
                {crate::period::period_control(span, select, end_day, step, reset, choose_end, || false, range, move |from, to| range.set((from, to)))}
            </div>
            {body}
            {move || (hot_water.get().is_some() || !pools.get().is_empty() || !baselines.get().is_empty()).then(|| view! { <h2>{t("energy.simulation")}</h2> })}
            <For each=pool_forms key=pool_key
                children={move |(consumer, pool)| view! {
                    <PoolSimulation consumer=consumer pool=pool scenario=scenario pending=pending_pools writes={writes.with_value(|writes| writes[&consumer])} />
                }} />
            <For each=circuit_forms key=circuit_key
                children={move |(consumer, baseline)| view! {
                    <CircuitSimulation consumer=consumer baseline=baseline scenario=scenario pending=pending_circuits writes={writes.with_value(|writes| writes[&consumer])} />
                }} />
            {move || hot_water.get().map(|(baseline, minimum, maximum, pump)| view! {
                <HotWaterSimulation baseline=baseline minimum=minimum maximum=maximum pump=pump scenario=scenario
                    draft=hot_water_draft writes=hot_water_writes />
            })}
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
/// and any available help text `help.energy.field_<label>`.
fn field(path: &str, label: &'static str, control: impl FnOnce(String) -> AnyView) -> AnyView {
    let id = control_id(path);
    let key = format!("energy.field_{label}");
    let help = format!("help.energy.field_{label}");
    let help = i18n::table(i18n::Lang::De).contains_key(&help).then_some(help);
    let name = Signal::derive(move || t(&key));
    let control = control(id.clone());
    let help = help.map(|key| Callback::new(move |caption| view! {
        <Help text_key=key.clone() name=name caption=Some(caption) />
    }.into_any()));
    view! {
        <FormRow label=name control=id field=path.to_owned() help=help>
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
                if !before && filled(p)
                    && !baseline.with_untracked(|saved| saved.periods.iter().any(|period| period.valid_from == p.valid_from))
                {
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
                        <FormRow label=days_name field=format!("{at}/days")>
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
                .filter(|code| Consumer::parse(code).is_some_and(electricity_consumer) || shares.get(*code).is_some_and(|v| *v > 0.0))
                .map(|code| {
                    let value = shares.get(code).copied().unwrap_or(0.0);
                    let consumer = code.clone();
                    let label = Signal::derive(move || fee_recipient_label(&consumer));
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
    let first = consumers.iter().find(|c| Consumer::parse(c).is_some_and(electricity_consumer)).cloned();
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
            {field("assignment/climate_station", "climate_station", |id| {
                let station = a.climate_station.as_deref().unwrap_or(catalogue::climate::LEGACY_STATION);
                let stations = catalogue::climate::STATIONS.iter().map(|(name, _)| (name.to_string(), name.to_string())).collect();
                select_control(id, station.to_owned(), stations, editable, move |name| {
                    draft.update_untracked(|d| d.assignment.climate_station = Some(name));
                })
            })}
            <div class="energy-row">
                {field("assignment/heat_limit", "heat_limit", |id| number_control(id, a.heat_limit, editable, move |v| {
                    draft.update_untracked(|d| d.assignment.heat_limit = v);
                }))}
                {field("assignment/cool_limit", "cool_limit", |id| number_control(id, a.cool_limit, editable, move |v| {
                    draft.update_untracked(|d| d.assignment.cool_limit = v);
                }))}
            </div>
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
    check("assignment/heat_limit".into(), assignment.heat_limit);
    check("assignment/cool_limit".into(), assignment.cool_limit);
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

    /// Advance the baseline of the submitted snapshot without replacing a field being edited.
    pub async fn acknowledge(self, sent: EnergySettings) -> Result<(), Failure> {
        let started = crate::state::generation();
        let answer = get::<SettingsAnswer>("/api/energy/settings").await?;
        if !crate::state::is_current(started) || self.answer.try_get_untracked().is_none() { return Ok(()); }
        let matches = energy::validate_all(sent.clone()).is_ok_and(|mut expected| {
            // The acknowledgement contains the stored settings, without the editor's proposed dates.
            for period in &mut expected.periods {
                period.date_proposed = false;
            }
            expected == answer.settings
        });
        self.baseline.set(sent);
        if !matches {
            let newer = editable(answer.settings.clone());
            let (_, conflicts) = energy::merge(&self.baseline.get_untracked(), &self.draft.get_untracked(), &newer, &BTreeSet::new());
            self.list_conflicts(conflicts);
            self.newer.set(Some((answer, newer)));
            return Err(Failure::Api { status: 409, body: crate::state::ErrorBody {
                code: "settings_conflict".into(), message: "energy settings changed after the save".into(), params: Value::Null,
            } });
        }
        self.answer.set(Some(Ok(answer)));
        Ok(())
    }

    /// Reads the settings another save stored meanwhile, after a save was refused because of
    /// them, and names the values both changed. The draft stays exactly as it is; `take_over`
    /// carries it over once the user chose for every such value.
    pub async fn rebase(self) {
        let started = crate::state::generation();
        let result = get::<SettingsAnswer>("/api/energy/settings").await;
        let Ok(a) = result else { return };
        if !crate::state::is_current(started) || self.answer.try_get_untracked().is_none() {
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
        (self.editable() && self.baseline.with(|baseline| &draft != baseline)).then_some(draft)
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

    pub fn awaiting_conflict_resolution(self) -> bool {
        self.newer.with_untracked(Option::is_some)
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

    let presentation = Memo::new(move |_| answer.with(|a| a.as_ref().map(|result| result.as_ref()
        .map(|a| (a.enabled, a.reason.clone(), a.may_configure, a.consumers.clone())).map_err(Clone::clone))));
    let body = move || match presentation.get() {
        None => view! { <p class="message info" role="status">{t("value.loading")}</p> }.into_any(),
        Some(Err(failure)) => view! { <ErrorBox failure=failure /> }.into_any(),
        Some(Ok((false, reason, _, _))) => {
            let reason = reason.unwrap_or_default();
            view! { <p class="message info" data-energy="inactive" data-reason=reason.clone()>{inactive_text(&reason)}</p> }.into_any()
        }
        Some(Ok((true, _, editable, consumers))) => {
            let read_only = (!editable).then(|| view! { <p class="message info" data-energy="read_only">{t("operating.forbidden")}</p> });
            let recalculating = move || answer.with(|a| matches!(a, Some(Ok(a)) if a.recalculating))
                .then(|| view! { <p class="message info" data-energy="recalculating">{t("energy.recalculating")}</p> });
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
    }
}
