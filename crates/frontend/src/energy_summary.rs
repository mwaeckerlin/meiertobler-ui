//! Consumption and costs over the entire selected period, with each shared amount counted once.

use crate::energy::{consumer_label, electricity_consumer};
use crate::energy_history::history_link;
use crate::format::{number, with_unit};
use crate::state::t;
use catalogue::energy::{Consumer, ConsumerCost, Report, ReportRow};
use leptos::prelude::*;
use ui_kit::pie_chart::rounded_shares;
use std::collections::{BTreeMap, BTreeSet};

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

fn quantity(value: f64, field: &str) -> String {
    match field {
        "kwh" => format!("{} kWh", number(value, 1)),
        "chf" => with_unit(value, Some("CHF")),
        _ => format!("{}%", number(value, 0)),
    }
}

fn unresolved(rows: &[ReportRow], consumer: Consumer, amount: &ConsumerCost) -> (bool, bool) {
    if let Some(flags) = &amount.unresolved { return (flags.kwh, flags.chf) }
    // Older servers only supply the candidate bounds and the joint total of each report row.
    let mut energy = false;
    let mut money = false;
    for row in rows {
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
                data-state=reading.is_none().then_some("missing") data-partial=incomplete.then_some("true")>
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
    report_amounts(report, &report.total, &report.rows)
}

fn report_amounts(report: &Report, total: &ReportRow, rows: &[ReportRow]) -> (Period, Vec<PeriodAmount>) {
    let covered = covered(total);
    let whole = Period {
        kwh: covered.then_some(total.kwh + total.projected_kwh),
        chf: (report.tariffs && (covered || total.chf != 0.0 || total.projected_chf != 0.0)).then_some(total.chf + total.projected_chf),
    };
    let uncertain_use = total.has_unknown_pump_use(false) || total.has_unknown_pump_use(true);
    let mut amounts: Vec<_> = report.consumers.iter().copied().filter(|c| electricity_consumer(*c)).filter_map(|c| {
        let actual = total.consumers.get(c.code())?;
        if matches!(c, Consumer::HeaterBuffer | Consumer::HeaterHotWater) && actual.hours.is_none() { return None; }
        let v = actual;
        let (energy_open, money_open) = if c.circuit().is_some() { unresolved(rows, c, v) } else { (false, false) };
        let unrated = report.heater_hours_without_power.contains_key(c.code());
        let partial_use = c.individual_pump_use() && uncertain_use;
        let missing = partial_use && v.modelled_kwh.is_none() && v.kwh == 0.0 && v.projected_kwh == 0.0
            && (report.row_allocation_missing(total, c, false) || report.row_allocation_missing(total, c, true));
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

/// Stable editor keys use report codes; names and units are supplied when rendering.
fn amounts_by_key(whole: Period, parts: &[PeriodAmount]) -> BTreeMap<String, f64> {
    let mut result = BTreeMap::new();
    for (metric, money) in [("kwh", false), ("chf", true)] {
        let Some(total) = whole.amount(money) else { continue };
        result.insert(format!("report/{metric}/total"), total);
        for part in parts {
            if let Some(value) = part.amount.amount(money) {
                result.insert(format!("report/{metric}/{}", part.code()), value);
            }
        }
    }
    result
}

fn tariff_key(key: &str) -> bool {
    key.rsplit_once('/').is_some_and(|(_, code)| code.starts_with("tariff_"))
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct ReportReadings {
    pub totals: BTreeMap<String, f64>,
    pub partial: BTreeSet<String>,
    /// Interval totals at their report timestamps. A missing reading breaks the curve.
    pub intervals: Vec<(i64, BTreeMap<String, f64>)>,
}

impl ReportReadings {
    pub fn from_report(report: &Report, start: i64, end: i64) -> Self {
        let mut readings = Self::default();
        for row in report.rows.iter().filter(|row| row.end > start && row.start < end) {
            let (whole, amounts) = report_amounts(report, row, std::slice::from_ref(row));
            let mut values = amounts_by_key(whole, &amounts);
            let bands = &row.tariff_breakdown;
            for (code, band) in [("tariff_high", &bands.high), ("tariff_low", &bands.low), ("tariff_flat", &bands.flat)] {
                for (metric, recorded, projected) in [
                    ("kwh", band.kwh, band.projected_kwh),
                    ("chf", band.chf, band.projected_chf),
                ] {
                    let key = format!("report/{metric}/{code}");
                    if recorded.is_some() || projected.is_some() {
                        values.insert(key.clone(), recorded.unwrap_or_default() + projected.unwrap_or_default());
                    }
                    if metric == "chf" && row.partial || row.untariffed_kwh > 0.0
                        || row.projected_untariffed_kwh > 0.0 {
                        readings.partial.insert(key);
                    }
                }
            }
            for (key, value) in &values {
                *readings.totals.entry(key.clone()).or_default() += value;
            }
            for consumer in row.consumers.keys().filter(|code| Consumer::parse(code).is_some_and(electricity_consumer)) {
                for (metric, total) in [("kwh", whole.kwh), ("chf", whole.chf)] {
                    let key = format!("report/{metric}/{consumer}");
                    if total.is_some() && !values.contains_key(&key) { readings.partial.insert(key); }
                }
            }
            readings.intervals.push((row.start.max(start), values));
        }
        readings
    }

    pub fn keys(&self, money: bool) -> Vec<String> {
        let prefix = if money { "report/chf/" } else { "report/kwh/" };
        let total = format!("{prefix}total");
        let mut keys: Vec<_> = self.totals.iter().filter(|(key, _)| key.starts_with(prefix) && **key != total && !tariff_key(key)).collect();
        keys.sort_by(|a,b| b.1.total_cmp(a.1).then_with(|| a.0.cmp(b.0)));
        std::iter::once(total).chain(keys.into_iter().map(|(key, _)| key.clone())).collect()
    }
}

pub(super) fn summary(report: &Report) -> AnyView {
    let total = &report.total;
    let (whole, amounts) = period_amounts(report);
    let energy_shares = rounded_shares(amounts.iter().map(|part| part.amount.kwh));
    let cost_shares = rounded_shares(amounts.iter().map(|part| part.amount.chf));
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
