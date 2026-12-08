//! Consumption and costs over the entire selected period, with each shared amount counted once.

use crate::energy::consumer_label;
use crate::energy_history::history_link;
use crate::format::number;
use crate::state::t;
use catalogue::energy::{Consumer, ConsumerCost, Report};
use leptos::prelude::*;

const FIELDS: [(&str, &str); 4] = [
    ("kwh", "energy.period_consumption"), ("kwh_share", "energy.period_share"),
    ("chf", "energy.period_cost"), ("chf_share", "energy.period_share"),
];

#[derive(Clone, Copy)]
struct Period {
    kwh: Option<f64>,
    chf: Option<f64>,
}

impl Period {
    fn value(self, field: &str, whole: Self) -> Option<f64> {
        let percentage = |value: Option<f64>, total: Option<f64>| {
            value.zip(total).and_then(|(v, all)| (all.abs() > 1e-9).then(|| 100.0 * v / all))
        };
        match field {
            "kwh" => self.kwh,
            "chf" => self.chf,
            "kwh_share" => percentage(self.kwh, whole.kwh),
            _ => percentage(self.chf, whole.chf),
        }
    }
}

fn quantity(value: f64, field: &str) -> String {
    match field {
        "kwh" => format!("{} kWh", number(value, 1)),
        "chf" => format!("{} CHF", number(value, 2)),
        _ => format!("{}%", number(value, 0)),
    }
}

fn unresolved(report: &Report, consumer: Consumer, amount: &ConsumerCost) -> (bool, bool) {
    if let Some(flags) = &amount.unresolved { return (flags.kwh, flags.chf) }
    // Older servers only supply the candidate bounds and the joint total of each report row.
    let mut energy = false;
    let mut money = false;
    for row in &report.rows {
        let Some(v) = row.consumers.get(consumer.code()) else { continue };
        let allocated: f64 = row.consumers.values().filter(|value| !value.modelled_rough).filter_map(|value| value.modelled_kwh).sum();
        let shared = row.shared_kwh > allocated + 1e-9;
        energy |= v.projected_possible_kwh > 0.0 || v.possible_kwh > 0.0 && shared;
        money |= v.projected_possible_chf > 0.0 || v.projected_possible_negative_chf < 0.0
            || (v.possible_chf > 0.0 || v.possible_negative_chf < 0.0)
                && (shared || row.shared_fee_chf != 0.0 || v.scenario_chf.is_some())
            || v.possible_kwh > 0.0 && row.untariffed_kwh > 0.0 && shared;
    }
    (energy, money)
}

fn cells(value: Period, whole: Period, partial: [bool; 2], why: &'static str) -> impl IntoView {
    FIELDS.into_iter().map(|(field, label)| {
        let reading = value.value(field, whole);
        let incomplete = reading.is_some() && if field.starts_with("kwh") { partial[0] } else { partial[1] };
        view! {
            <td class="num" data-field=field data-label=t(label) data-value=reading.map(|v| v.to_string())
                data-state=reading.is_none().then_some("unassigned") data-partial=incomplete.then_some("true")>
                <span class="energy-amount">
                    {reading.map_or_else(|| view! { <span title=t(why) aria-label=t(why)>"—"</span> }.into_any(), |v| quantity(v, field).into_any())}
                    {incomplete.then(|| view! { " " <span class="partial" data-energy="partial_mark">{t("energy.partial_short")}</span> })}
                </span>
            </td>
        }
    }).collect_view()
}

pub(super) fn summary(report: &Report) -> AnyView {
    let total = &report.total;
    let covered = total.covered > 0 || total.kwh != 0.0 || total.projected_seconds > 0 || total.forecast_seconds > 0 || total.projected_kwh != 0.0;
    let whole = Period {
        kwh: covered.then_some(total.kwh + total.projected_kwh),
        chf: (report.tariffs && (covered || total.chf != 0.0 || total.projected_chf != 0.0)).then_some(total.chf + total.projected_chf),
    };
    let mut group = Period { kwh: Some(total.shared_kwh + total.shared_projected_kwh), chf: report.tariffs.then_some(total.shared_chf + total.shared_projected_chf) };
    let mut show_group = false;
    let rows = report.consumers.iter().copied().filter(|c| !matches!(c, Consumer::Other | Consumer::Pool | Consumer::Heating | Consumer::Cooling)).map(|c| {
        let v = total.consumers.get(c.code()).cloned().unwrap_or_default();
        let (mut energy_open, mut money_open) = (false, false);
        if c.circuit().is_some() {
            (energy_open, money_open) = unresolved(report, c, &v);
            show_group |= energy_open || money_open;
            group.kwh = group.kwh.map(|n| n + v.kwh + v.projected_kwh);
            group.chf = group.chf.map(|n| n + v.chf + v.projected_chf);
        }
        let unrated = report.heater_hours_without_power.contains_key(c.code());
        let amount = Period {
            kwh: (covered && !energy_open && !unrated).then_some(v.kwh + v.projected_kwh + v.modelled_kwh.unwrap_or_default()),
            chf: (report.tariffs && !money_open && !unrated && (covered || v.chf != 0.0 || v.projected_chf != 0.0)).then_some(v.chf + v.projected_chf + v.modelled_chf.unwrap_or_default()),
        };
        let name = consumer_label(c.code());
        let label = if let Some(unit) = c.circuit() {
            history_link(name, unit, total.start, total.start + total.seconds).into_any()
        } else { name.into_any() };
        view! {
            <tr data-consumer=c.code()>
                <th scope="row">{label}
                    {(v.modelled_kwh.is_some() && amount.kwh.is_some()).then(|| view! { <small class="energy-model-label">{t("energy.row_model")}</small> })}
                </th>
                {cells(amount, whole, [false, total.partial], if unrated { "energy.heater_rating_missing" } else { "energy.period_unavailable" })}
            </tr>
        }
    }).collect_view();
    let shared = show_group.then(|| view! {
        <div class="energy-group" data-energy="shared_heat">
            <strong>{t("energy.period_circuits")}</strong>
            {FIELDS.into_iter().map(|(field, label)| {
                let v = group.value(field, whole);
                view! { <span class="group-amount" data-field=field data-value=v.map(|n| n.to_string()) aria-label=t(label)>{v.map(|n| quantity(n, field)).unwrap_or_else(|| "—".into())}</span> }
            }).collect_view()}
        </div>
    });
    let fee = total.fees_unallocated_chf + total.projected_fees_unallocated_chf;
    let fees = (total.fees_unallocated_chf != 0.0 || total.projected_fees_unallocated_chf != 0.0).then(|| view! {
        <tr data-consumer="fees"><th scope="row">{t("energy.fees_unallocated")}</th>
            {cells(Period { kwh: None, chf: Some(fee) }, whole, [false;2], "energy.period_unavailable")}
        </tr>
    });
    let unrated = !report.heater_hours_without_power.is_empty();
    view! {
        <div class="scroll"><table class="energy-costs energy-grid" data-energy="table" data-range=format!("{} {}",report.from,report.to)>
            <caption data-energy="scope">
                <div class="energy-scope">{t("energy.scope_note")}
                    <crate::widgets::Help text_key="help.energy.period_costs".to_owned() name=Signal::derive(|| t("energy.period_cost")) />
                </div>
                {shared}
            </caption>
            <thead><tr><th scope="col">{t("energy.consumer")}</th>{FIELDS.into_iter().map(|(field,label)| view!{
                <th class="num" scope="col" aria-label=t(label)>{if field.ends_with("_share") {t("energy.period_share")} else {t(label)}}</th>
            }).collect_view()}</tr></thead>
            <tbody>{rows}{fees}</tbody>
            <tfoot><tr data-consumer="total"><th scope="row">{t("energy.total")}</th>
                {cells(whole,whole,[unrated,total.partial || unrated],"energy.period_unavailable")}
            </tr></tfoot>
        </table></div>
    }.into_any()
}
