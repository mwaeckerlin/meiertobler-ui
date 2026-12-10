//! Consumption and costs over the entire selected period, with each shared amount counted once.

use crate::energy::{consumer_label, slot};
use crate::energy_history::history_link;
use crate::format::{number, with_unit};
use crate::state::t;
use catalogue::energy::{Consumer, ConsumerCost, Report, ReportRow};
use leptos::prelude::*;
use ui_kit::pie_chart::{PieChart, PieSlice};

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
    fn amount(self, money: bool) -> Option<f64> {
        if money { self.chf } else { self.kwh }
    }
}

struct PeriodAmount {
    consumer: Option<Consumer>,
    amount: Period,
    partial: [bool; 2],
}

impl PeriodAmount {
    fn code(&self) -> &'static str {
        self.consumer.map_or("fees", Consumer::code)
    }

    fn label(&self) -> String {
        self.consumer.map_or_else(|| t("energy.fees_unallocated"), |c| consumer_label(c.code()))
    }
}

/// Allocate whole percentage points to the displayed amounts by largest remainder.
pub(super) fn shares(values: impl Iterator<Item = Option<f64>>) -> Vec<Option<f64>> {
    let values: Vec<_> = values.collect();
    let sum: f64 = values.iter().flatten().sum();
    if sum.abs() <= 1e-9 { return vec![None; values.len()]; }
    let mut points = vec![None; values.len()];
    let mut remainder = Vec::new();
    let mut used = 0.;
    for (i, value) in values.into_iter().enumerate() {
        if let Some(value) = value {
            let exact = 100. * (value / sum);
            let floor = exact.floor();
            used += floor;
            points[i] = Some(floor);
            remainder.push((i, exact - floor));
        }
    }
    remainder.sort_by(|a, b| b.1.total_cmp(&a.1));
    for (i, _) in remainder.into_iter().take((100. - used).round() as usize) {
        points[i] = points[i].map(|v| v + 1.);
    }
    points
}

fn quantity(value: f64, field: &str) -> String {
    match field {
        "kwh" => format!("{} kWh", number(value, 1)),
        "chf" => with_unit(value, Some("CHF")),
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

fn cells(value: Period, shares: Period, partial: [bool; 2]) -> impl IntoView {
    FIELDS.into_iter().zip([value.kwh, shares.kwh, value.chf, shares.chf]).map(|((field, label), reading)| {
        let incomplete = reading.is_some() && if field.starts_with("kwh") { partial[0] } else { partial[1] };
        view! {
            <td class="num" data-field=field data-label=t(label) data-value=reading.map(|v| v.to_string())
                data-state=reading.is_none().then_some("unassigned") data-partial=incomplete.then_some("true")>
                <span class="energy-amount">
                    {match reading {
                        None => "—".into_any(),
                        Some(v) => quantity(v, field).into_any(),
                    }}
                </span>
            </td>
        }
    }).collect_view()
}

pub(super) fn covered(row: &ReportRow) -> bool {
    row.covered > 0 || row.kwh != 0.0 || row.projected_seconds > 0 || row.forecast_seconds > 0 || row.projected_kwh != 0.0
}

fn period_amounts(report: &Report) -> (Period, Vec<PeriodAmount>) {
    let total = &report.total;
    let covered = covered(total);
    let whole = Period {
        kwh: covered.then_some(total.kwh + total.projected_kwh),
        chf: (report.tariffs && (covered || total.chf != 0.0 || total.projected_chf != 0.0)).then_some(total.chf + total.projected_chf),
    };
    let uncertain_use = total.has_unknown_pump_use(false) || total.has_unknown_pump_use(true);
    let mut amounts: Vec<_> = report.consumers.iter().copied().filter(|c| !matches!(c, Consumer::Other | Consumer::Pool | Consumer::Heating | Consumer::Cooling)).filter_map(|c| {
        let actual = total.consumers.get(c.code())?;
        if matches!(c, Consumer::HeaterBuffer | Consumer::HeaterHotWater) && actual.hours.is_none() { return None; }
        let v = actual;
        let (energy_open, money_open) = if c.circuit().is_some() { unresolved(report, c, v) } else { (false, false) };
        let unrated = report.heater_hours_without_power.contains_key(c.code());
        let partial_use = c.individual_pump_use() && uncertain_use;
        let missing = partial_use && v.modelled_kwh.is_none() && report.allocation_missing(c);
        let amount = Period {
            kwh: (covered && !missing && !energy_open && !unrated).then_some(v.kwh + v.projected_kwh + v.modelled_kwh.unwrap_or_default()),
            chf: (report.tariffs && !money_open && !unrated && (covered && !missing || v.chf != 0.0 || v.projected_chf != 0.0 || v.modelled_chf.is_some())).then_some(v.chf + v.projected_chf + v.modelled_chf.unwrap_or_default()),
        };
        if amount.kwh.is_none() && amount.chf.is_none() { return None; }
        Some(PeriodAmount { consumer: Some(c), amount, partial: [partial_use, partial_use || total.partial] })
    }).collect();
    let fee = total.fees_unallocated_chf + total.projected_fees_unallocated_chf;
    if fee != 0.0 {
        amounts.push(PeriodAmount { consumer: None, amount: Period { kwh: None, chf: Some(fee) }, partial: [false; 2] });
    }
    (whole, amounts)
}

pub(super) fn summary(report: &Report) -> AnyView {
    let total = &report.total;
    let (whole, amounts) = period_amounts(report);
    let energy_shares = shares(amounts.iter().map(|part| part.amount.kwh));
    let cost_shares = shares(amounts.iter().map(|part| part.amount.chf));
    let total_shares = Period { kwh: energy_shares.iter().any(Option::is_some).then_some(100.0), chf: cost_shares.iter().any(Option::is_some).then_some(100.0) };
    let rows = amounts.into_iter().zip(energy_shares.into_iter().zip(cost_shares)).map(|(part, (kwh, chf))| {
        let code = part.code();
        let name = part.label();
        let label = match part.consumer.and_then(Consumer::circuit) {
            Some(unit) => history_link(name, unit, total.start, total.start + total.seconds).into_any(),
            None => name.into_any(),
        };
        view! {
            <tr data-consumer=code>
                <th scope="row">{label}</th>
                {cells(part.amount, Period { kwh, chf }, part.partial)}
            </tr>
        }
    }).collect_view();
    let unrated = !report.heater_hours_without_power.is_empty();
    view! {
        <div class="scroll"><table class="energy-costs energy-grid" aria-labelledby="energy-title" data-energy="table" data-range=format!("{} {}",report.from,report.to)>
            <thead><tr><th scope="col">{t("energy.consumer")}</th>{FIELDS.into_iter().map(|(_,label)| view!{
                <th class="num" scope="col">{t(label)}</th>
            }).collect_view()}</tr></thead>
            <tbody>{rows}</tbody>
            <tfoot><tr data-consumer="total"><th scope="row">{t("energy.total")}</th>
                {cells(whole,total_shares,[unrated,total.partial || unrated])}
            </tr></tfoot>
        </table></div>
    }.into_any()
}

/// A distribution of the complete report period, including recorded and projected amounts.
pub(super) fn distribution(report: Option<&Report>, money: bool, title: String, chart: String) -> AnyView {
    let mut slices = Vec::new();
    let mut empty = t("energy.no_data");
    if let Some(report) = report {
        let (whole, amounts) = period_amounts(report);
        if let Some(total) = whole.amount(money) {
            empty = t("energy.no_distribution_shares");
            slices = amounts.into_iter().filter_map(|part| {
                let amount = part.amount.amount(money).filter(|value| *value != 0.0)?;
                Some(PieSlice { id: part.code().into(), label: part.label(),
                    slot: part.consumer.map_or(6, slot), amount, share: None })
            }).collect();
            // Unresolved consumers must not increase the displayed share of the known consumers.
            let remainder = total - slices.iter().map(|part| part.amount).sum::<f64>();
            if remainder.abs() > 1e-8 {
                let other = Consumer::Other;
                slices.push(PieSlice { id: other.code().into(), label: consumer_label(other.code()), slot: slot(other), amount: remainder, share: None });
            }
            if !slices.is_empty() && total != 0.0 && slices.iter().all(|part| part.amount.is_sign_positive() == total.is_sign_positive()) {
                let percentages = shares(slices.iter().map(|part| Some(part.amount)));
                for (part, share) in slices.iter_mut().zip(percentages) { part.share = share; }
            }
        }
    }
    let (unit, decimals) = if money { ("energy.unit_chf", 2) } else { ("energy.unit_kwh", 1) };
    view! { <PieChart chart=chart title=title total_label=t("energy.total") unit=t(unit) decimals=decimals slices=slices empty=empty /> }.into_any()
}
