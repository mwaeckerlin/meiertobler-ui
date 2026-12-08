//! The projection of the heat pump energy over the time without recorded values: a model per
//! consumer, fitted to the stored quarter hours of the last `FIT_DAYS` days, gives its mean power
//! in every hour; the heating models follow the outdoor temperature.

use crate::Unit;
use crate::energy::{Consumer, EnergyRow, QUARTER, zurich};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

const HOUR: i64 = 3600;

/// Days before now whose stored quarter hours the models are fitted to.
pub const FIT_DAYS: i64 = 365;

/// Covered hours a regression by degree hours needs, and every model for its uncertainty; with
/// fewer hours, or a regression without a factor above 0, the heating and cooling follow the line
/// through the origin and the mean point of their hours.
pub const MIN_FIT_HOURS: f64 = 48.0;

/// Monthly climate normals of the air temperature 2 m above ground in °C, January to December, of
/// the MeteoSwiss station Aadorf/Tänikon (TAE), about 13 km from Winterthur, period 1991–2020.
/// Source: <https://data.geo.admin.ch/ch.meteoschweiz.klima/normwerte/normwerte.zip>, file
/// `climate-reports-normtables_tre200m0_1991-2020_en.txt` (created 27.05.2025). Embedded, never
/// fetched at runtime.
pub const NORMALS: [f64; 12] = [0.4, 1.0, 4.8, 8.6, 13.0, 16.7, 18.4, 18.0, 13.6, 9.4, 4.3, 1.2];

/// Heating degree hours of one hour with the mean outdoor temperature `t` in °C, the Eurostat
/// definition of heating degree days applied to hourly means: 18 − t where t ≤ 15 °C, else 0.
pub fn heating_degree_hours(t: f64) -> f64 {
    if t <= 15.0 { 18.0 - t } else { 0.0 }
}

/// Cooling degree hours of one hour with the mean outdoor temperature `t` in °C, the Eurostat
/// definition of cooling degree days applied to hourly means: t − 21 where t ≥ 24 °C, else 0.
pub fn cooling_degree_hours(t: f64) -> f64 {
    if t >= 24.0 { t - 21.0 } else { 0.0 }
}

/// How the power of a consumer is projected, best first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Method {
    /// Power = a + b × heating degree hours.
    DegreeHoursHeating,
    /// Power = a + b × cooling degree hours.
    DegreeHoursCooling,
    /// Mean power per weekday and hour of the day.
    ProfileWeek,
    /// Mean power per hour of the day.
    ProfileDay,
    /// Mean power over all covered time.
    Mean,
    /// No covered time: nothing is projected.
    #[default]
    None,
}

/// How the energy of the time without recorded values of a report is projected.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Projection {
    /// Projected seconds of the elapsed seconds of the range, 0 to 1.
    #[serde(default)]
    pub share: f64,
    /// The method of each heat pump consumer of the report, by its code.
    #[serde(default)]
    pub methods: BTreeMap<String, Method>,
    /// The 95 % range of the measured and projected energy of the range.
    #[serde(default)]
    pub range_kwh: Option<[f64; 2]>,
    /// The 95 % range of the measured and projected costs of the range.
    #[serde(default)]
    pub range_chf: Option<[f64; 2]>,
    /// The share of the projected time whose hour has no recorded outdoor temperature, so the
    /// models by degree hours used the climate normal of its month.
    #[serde(default)]
    pub normals_share: f64,
}

/// What a projected report needs beside the buckets of its range.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Context {
    /// Empirical shares of recorded electricity, separate from the load forecasts.
    pub circuit_model: Option<std::sync::Arc<crate::circuit_model::CircuitModel>>,
    /// Independent fits keyed by their canonical 28-day block. A quarter belongs to exactly one.
    pub circuit_models: BTreeMap<i64, std::sync::Arc<crate::circuit_model::CircuitModel>>,
    /// Shares of measured partial quarters, valid only for these exact report boundaries.
    pub partial_circuit_shares: BTreeMap<(i64, i64), [(Consumer, f64); 2]>,
    /// The stored and fresh buckets of the last `FIT_DAYS` days before now.
    pub fit: Vec<EnergyRow>,
    /// The mean recorded outdoor temperature 1115 in °C of each hour, by the UTC start of the
    /// hour, for the fitted time and the range of the report.
    pub outdoor: BTreeMap<i64, f64>,
    /// The enabled circuits; each stands in the report, also without energy.
    pub circuits: Vec<Unit>,
}

impl Context {
    pub fn circuit_model_at(&self, time: i64) -> Option<&crate::circuit_model::CircuitModel> {
        self.circuit_models.get(&crate::circuit_model::block_start(time)).or(self.circuit_model.as_ref()).map(std::sync::Arc::as_ref)
    }

    /// The outdoor temperature of the hour starting at `hour`, and whether it is the climate
    /// normal of its local month, for want of a recorded value.
    pub fn temperature(&self, hour: i64) -> (f64, bool) {
        match self.outdoor.get(&hour) {
            Some(t) => (*t, false),
            None => {
                let (_, month, _) = zurich::civil_from_days(zurich::local_day(hour));
                (NORMALS[month as usize - 1], true)
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Shape {
    Linear { a: f64, b: f64, cooling: bool },
    /// Mean power per slot: 168 weekday hours or 24 hours of the day.
    Slots(Vec<f64>),
    Constant(f64),
    Nothing,
}

/// The model of one consumer.
#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    pub method: Method,
    shape: Shape,
    /// The standard deviation in kW of the hourly powers around the model, where it has
    /// `MIN_FIT_HOURS` covered hours.
    pub sigma: Option<f64>,
}

impl Model {
    /// The mean power in kW in the hour starting at `hour`.
    pub fn power(&self, hour: i64, context: &Context) -> f64 {
        match &self.shape {
            Shape::Linear { a, b, cooling } => a + b * degree_hours(context.temperature(hour).0, *cooling),
            Shape::Slots(values) => values[slot(hour, values.len())],
            Shape::Constant(power) => *power,
            Shape::Nothing => 0.0,
        }
    }

    pub fn uses_temperature(&self) -> bool {
        matches!(self.method, Method::DegreeHoursHeating | Method::DegreeHoursCooling)
    }
}

fn degree_hours(t: f64, cooling: bool) -> f64 {
    if cooling { cooling_degree_hours(t) } else { heating_degree_hours(t) }
}

/// The slot of an hour: weekday (Monday first) × hour of the day for 168 slots, the local hour of
/// the day for 24.
fn slot(hour: i64, count: usize) -> usize {
    let local = zurich::local(hour);
    let of_day = local.rem_euclid(zurich::DAY) / HOUR;
    let index = if count == 168 { (i64::from(zurich::weekday(local.div_euclid(zurich::DAY))) - 1) * 24 + of_day } else { of_day };
    index as usize
}

/// One hour with recorded values: its start, its covered hours and the energy of each consumer.
struct Observed {
    hour: i64,
    weight: f64,
    energy: BTreeMap<Consumer, f64>,
}

/// The covered hours of the buckets: a bucket counts as far as its heat pump rows say, and a
/// covered bucket without a row of a consumer counts 0 kWh for it.
fn observed(rows: &[EnergyRow]) -> Vec<Observed> {
    let historical: BTreeSet<i64> = rows.iter().filter(|row| row.consumer == Consumer::Pool && row.amount != 0.0)
        .map(|row| row.bucket - row.bucket.rem_euclid(HOUR)).collect();
    let mut covered: BTreeMap<i64, i64> = BTreeMap::new();
    let mut energy: BTreeMap<i64, BTreeMap<Consumer, f64>> = BTreeMap::new();
    for row in rows.iter().filter(|r| !r.consumer.heater() && !historical.contains(&(r.bucket - r.bucket.rem_euclid(HOUR)))) {
        let seconds = covered.entry(row.bucket).or_default();
        *seconds = (*seconds).max(row.covered.clamp(0, QUARTER));
        *energy.entry(row.bucket - row.bucket.rem_euclid(HOUR)).or_default().entry(row.consumer).or_default() += row.amount;
    }
    let mut hours: BTreeMap<i64, i64> = BTreeMap::new();
    for (bucket, seconds) in covered {
        *hours.entry(bucket - bucket.rem_euclid(HOUR)).or_default() += seconds;
    }
    hours
        .into_iter()
        .filter(|(_, seconds)| *seconds > 0)
        .map(|(hour, seconds)| Observed { hour, weight: seconds as f64 / HOUR as f64, energy: energy.remove(&hour).unwrap_or_default() })
        .collect()
}

/// One covered hour of one consumer: start, covered hours, mean power in kW.
type Point = (i64, f64, f64);

/// Weighted least squares of power = a + b × x; with a below 0, b again through the origin. `None`
/// below `MIN_FIT_HOURS` covered hours, with a single value of x, or with b not above 0.
fn linear(points: &[(f64, f64, f64)]) -> Option<(f64, f64)> {
    let sw: f64 = points.iter().map(|p| p.1).sum();
    let first = points.first()?.0;
    if sw < MIN_FIT_HOURS || points.iter().all(|p| p.0 == first) {
        return None;
    }
    let mx = points.iter().map(|(x, w, _)| w * x).sum::<f64>() / sw;
    let my = points.iter().map(|(_, w, y)| w * y).sum::<f64>() / sw;
    let sxx: f64 = points.iter().map(|(x, w, _)| w * (x - mx) * (x - mx)).sum();
    let sxy: f64 = points.iter().map(|(x, w, y)| w * (x - mx) * (y - my)).sum();
    let mut b = sxy / sxx;
    let mut a = my - b * mx;
    if a < 0.0 {
        a = 0.0;
        b = points.iter().map(|(x, w, y)| w * x * y).sum::<f64>() / points.iter().map(|(x, w, _)| w * x * x).sum::<f64>();
    }
    (b > 0.0 && b.is_finite()).then_some((a, b))
}

/// The line through the origin and the mean point of the covered hours, b = Σ w × y / Σ w × x: the
/// energy per degree hour. `None` without degree hours or with b not above 0.
fn through_origin(points: &[(f64, f64, f64)]) -> Option<(f64, f64)> {
    let sx: f64 = points.iter().map(|(x, w, _)| w * x).sum();
    let b = points.iter().map(|(_, w, y)| w * y).sum::<f64>() / sx;
    (sx > 0.0 && b > 0.0 && b.is_finite()).then_some((0.0, b))
}

/// The mean power per slot where every slot has at least one covered hour.
fn profile(points: &[Point], count: usize) -> Option<Vec<f64>> {
    let (mut weight, mut energy) = (vec![0.0; count], vec![0.0; count]);
    for (hour, w, y) in points {
        let s = slot(*hour, count);
        weight[s] += w;
        energy[s] += w * y;
    }
    weight.iter().all(|w| *w >= 1.0 - 1e-9).then(|| energy.iter().zip(&weight).map(|(e, w)| e / w).collect())
}

/// The shape of a method fitted to the points, where the points allow it. A degree hour model takes
/// the regression of `linear`, and where it fails, for too few hours or a factor not above 0, the
/// line through the origin.
fn shape(method: Method, points: &[Point], context: &Context) -> Option<Shape> {
    let sw: f64 = points.iter().map(|p| p.1).sum();
    match method {
        Method::DegreeHoursHeating | Method::DegreeHoursCooling => {
            let cooling = method == Method::DegreeHoursCooling;
            let xs: Vec<(f64, f64, f64)> = points.iter().map(|(hour, w, y)| (degree_hours(context.temperature(*hour).0, cooling), *w, *y)).collect();
            linear(&xs).or_else(|| through_origin(&xs)).map(|(a, b)| Shape::Linear { a, b, cooling })
        }
        Method::ProfileWeek => profile(points, 168).map(Shape::Slots),
        Method::ProfileDay => profile(points, 24).map(Shape::Slots),
        Method::Mean => (sw > 0.0).then(|| Shape::Constant(points.iter().map(|(_, w, y)| w * y).sum::<f64>() / sw)),
        Method::None => None,
    }
}

/// The methods tried for a consumer, best first: the circuits, the heating whose circuit is
/// unknown follow the heating degree hours, the cooling whose circuit is unknown the
/// cooling degree hours, the hot water its weekly or daily profile, and every consumer falls back
/// to its mean power. Historical pool classifications are excluded. A circuit takes heating and cooling together.
fn methods(consumer: Consumer) -> &'static [Method] {
    match consumer {
        Consumer::Cooling => &[Method::DegreeHoursCooling, Method::Mean],
        Consumer::HotWater => &[Method::ProfileWeek, Method::ProfileDay, Method::Mean],
        Consumer::Other | Consumer::HeaterBuffer | Consumer::HeaterHotWater => &[Method::Mean],
        Consumer::Circuit1 | Consumer::Circuit2 | Consumer::Circuit3 | Consumer::Heating => &[Method::DegreeHoursHeating, Method::Mean],
        Consumer::Pool => &[],
    }
}

fn fit(consumer: Consumer, hours: &[Observed], context: &Context) -> Model {
    let points: Vec<Point> = hours.iter().map(|h| (h.hour, h.weight, h.energy.get(&consumer).copied().unwrap_or(0.0) / h.weight)).collect();
    let sw: f64 = points.iter().map(|p| p.1).sum();
    for method in methods(consumer) {
        let Some(shape) = shape(*method, &points, context) else { continue };
        let mut model = Model { method: *method, shape, sigma: None };
        if sw >= MIN_FIT_HOURS {
            let squares: f64 = points.iter().map(|(hour, w, y)| w * (y - model.power(*hour, context)).powi(2)).sum();
            model.sigma = Some((squares / sw).sqrt());
        }
        return model;
    }
    Model { method: Method::None, shape: Shape::Nothing, sigma: None }
}

/// The model of every heat pump consumer, fitted to `context.fit`.
pub fn models(context: &Context) -> BTreeMap<Consumer, Model> {
    let rows = crate::energy::allocate_recorded_candidates(&context.fit, Some(context));
    let hours = observed(&rows);
    Consumer::HEAT_PUMP.into_iter().map(|c| (c, fit(c, &hours, context))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::energy::zurich::{DAY, midnight, parse_date};
    use crate::energy::{Assignment, Component, EnergySettings, FeeAllocation, PERIOD_FORMAT, Report, Step, TariffPeriod, Window, report_projected};

    const CIRCUIT: Consumer = Consumer::Circuit1;

    fn day(text: &str) -> i64 {
        parse_date(text).unwrap()
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    /// 30 Rp./kWh; with `time_of_use` 30 Rp. from 07:00 to 20:00 on working days and 10 Rp. otherwise.
    fn settings(time_of_use: bool) -> EnergySettings {
        let period = TariffPeriod {
            valid_from: "2026-01-01".into(),
            name: String::new(),
            time_of_use,
            components: vec![Component { name: "Energie".into(), price: 30.0, price_low: 10.0, ..Component::default() }],
            high_windows: vec![Window { days: vec![1, 2, 3, 4, 5], from: "07:00".into(), to: "20:00".into() }],
            low_dates: Vec::new(),
            fees: Vec::new(),
            vat_included: true,
            vat_percent: 8.1,
            template: None,
            format: PERIOD_FORMAT,
            date_proposed: false,
        };
        EnergySettings { periods: vec![period], fee_allocation: FeeAllocation::None, assignment: Assignment::default() }
    }

    /// Fully covered quarter hours of one consumer for `hours` hours from `start`, at the power
    /// `power` gives for the start of each hour.
    fn quarters(consumer: Consumer, start: i64, hours: i64, power: impl Fn(i64) -> f64) -> Vec<EnergyRow> {
        (0..hours * 4)
            .map(|q| {
                let bucket = start + q * QUARTER;
                EnergyRow { bucket, consumer, candidates: None, amount: power(bucket - bucket.rem_euclid(HOUR)) * 0.25, covered: QUARTER }
            })
            .collect()
    }

    /// An outdoor temperature from −2 to 9 °C in a cycle of twelve hours: 9 to 20 heating degree hours.
    fn cycle(hour: i64) -> f64 {
        (hour / HOUR).rem_euclid(12) as f64 - 2.0
    }

    fn outdoor(from: i64, to: i64) -> BTreeMap<i64, f64> {
        (from..to).step_by(HOUR as usize).map(|h| (h, cycle(h))).collect()
    }

    /// 0.5 kW and 0.1 kW per heating degree hour.
    fn linear_power(hour: i64) -> f64 {
        0.5 + 0.1 * heating_degree_hours(cycle(hour))
    }

    /// The three days before `d` recorded for circuit 1/1 at `linear_power`, with the outdoor
    /// temperature of those days and, with `report_weather`, of the day `d`.
    fn three_days_before(d: i64, report_weather: bool) -> Context {
        let (from, start) = (midnight(d - 3), midnight(d));
        let until = if report_weather { midnight(d + 1) } else { start };
        Context { fit: quarters(CIRCUIT, from, (start - from) / HOUR, linear_power), outdoor: outdoor(from, until), circuits: vec![Unit::sub(1, 1)], ..Context::default() }
    }

    fn projected(report: &Report, code: &str) -> f64 {
        report.total.consumers[code].projected_kwh
    }

    #[test]
    fn without_recorded_time_nothing_is_projected() {
        let d = day("2026-01-14");
        let context = Context { circuits: vec![Unit::sub(1, 1), Unit::sub(1, 2)], ..Context::default() };
        let r = report_projected(&[], &settings(false), d, d, Step::Hour, midnight(d + 2), &context);
        assert_eq!(r.consumers, vec![Consumer::Circuit1, Consumer::Circuit2, Consumer::HotWater], "enabled circuits and hot water without energy");
        assert_eq!(r.projection.methods.len(), 3);
        assert!(r.projection.methods.values().all(|m| *m == Method::None), "{:?}", r.projection.methods);
        assert_eq!((r.total.projected_seconds, r.projection.share, r.projection.range_kwh), (0, 0.0, None));
        assert!(close(r.total.projected_kwh, 0.0) && close(r.total.projected_chf, 0.0));
    }

    #[test]
    fn historical_pool_energy_is_preserved_without_becoming_a_zero_forecast_for_current_consumers() {
        let d = day("2026-02-02");
        let from = midnight(d - 2);
        let legacy = quarters(Consumer::Pool, from, 48, |_| 2.0);
        let context = Context { fit: legacy.clone(), circuits: vec![Unit::sub(1, 1), Unit::sub(1, 2)], ..Context::default() };
        assert!(models(&context).values().all(|model| model.method == Method::None));
        let future = report_projected(&[], &settings(false), d, d, Step::Day, midnight(d + 1), &context);
        assert_eq!((future.total.projected_seconds, future.total.forecast_seconds), (0, 0));
        assert!(future.projection.methods.values().all(|method| *method == Method::None));
        let past = report_projected(&legacy, &settings(false), d - 2, d - 1, Step::Day, midnight(d), &context);
        assert!(close(past.total.kwh, 96.0) && close(past.total.shared_kwh, 96.0));
        let mut mixed = legacy.clone();
        mixed.extend(quarters(CIRCUIT, from, 48, |_| 1.0));
        let mixed_context = Context { fit: mixed.clone(), ..context.clone() };
        assert!(models(&mixed_context).values().all(|model| model.method == Method::None), "the whole mixed interval is excluded from fitting");
        let past = report_projected(&mixed, &settings(false), d - 2, d - 1, Step::Day, midnight(d), &mixed_context);
        assert!(close(past.total.kwh, 144.0) && close(past.total.shared_kwh, 96.0) && close(past.total.consumers["circuit_1_1"].kwh, 48.0));
        let zero = Context { fit: quarters(CIRCUIT, from, 4, |_| 0.0), ..Context::default() };
        assert_eq!(models(&zero)[&CIRCUIT].method, Method::Mean, "actual zero-power coverage remains a valid basis");
    }

    #[test]
    fn a_few_recorded_hours_project_by_their_degree_hours_or_their_mean_power() {
        let d = day("2026-01-14");
        // four hours of 2 kW for circuit 1/1 and 0.5 kW of hot water from midnight, without a
        // recorded outdoor temperature; the other 20 hours of the day are projected
        let mut rows = quarters(CIRCUIT, midnight(d), 4, |_| 2.0);
        rows.extend(quarters(Consumer::HotWater, midnight(d), 4, |_| 0.5));
        let context = Context { fit: rows.clone(), circuits: vec![Unit::sub(1, 1)], ..Context::default() };
        let r = report_projected(&rows, &settings(false), d, d, Step::Day, midnight(d + 1), &context);
        // too few hours for a regression: the circuit follows the degree hours through the origin, the hot water its mean
        assert_eq!((r.projection.methods["circuit_1_1"], r.projection.methods["hot_water"]), (Method::DegreeHoursHeating, Method::Mean));
        let circuit = &r.total.consumers["circuit_1_1"];
        // January's normal 0.4 °C in the fitted and in the projected hours alike: 2 kW
        assert!(close(circuit.kwh, 8.0) && close(circuit.projected_kwh, 40.0) && close(circuit.projected_chf, 12.0), "{circuit:?}");
        assert!(close(circuit.chf, 8.0 * 0.30), "the measured cost stays the measured one");
        assert!(close(r.total.consumers["hot_water"].projected_kwh, 10.0));
        assert_eq!((r.total.projected_seconds, r.rows[0].projected_seconds), (20 * HOUR, 20 * HOUR));
        assert!(close(r.projection.share, 20.0 / 24.0) && close(r.total.projected_kwh, 50.0) && close(r.total.projected_chf, 15.0));
        assert_eq!((r.projection.range_kwh, r.projection.range_chf), (None, None), "four hours give no uncertainty");
        assert_eq!(r.projection.normals_share, 1.0, "the degree hours of every projected hour come from the climate normal");
        // the same four hours project July without heating: its normal 18.4 °C has no heating degree hours
        let july = day("2026-07-15");
        let r = report_projected(&[], &settings(false), july, july, Step::Day, midnight(july + 1), &context);
        assert!(close(r.total.consumers["circuit_1_1"].projected_kwh, 0.0) && close(r.total.consumers["hot_water"].projected_kwh, 12.0), "{:?}", r.total.consumers);
        // hours without heating degree hours cannot carry a degree hour model: the mean power
        let warm = Context { outdoor: (0..4).map(|h| (midnight(d) + h * HOUR, 20.0)).collect(), ..context.clone() };
        assert_eq!(models(&warm)[&CIRCUIT].method, Method::Mean);
    }

    #[test]
    fn enough_recorded_hours_fit_the_power_to_the_heating_degree_hours() {
        let d = day("2026-01-14");
        let context = three_days_before(d, true);
        let fitted = models(&context);
        let model = &fitted[&CIRCUIT];
        assert_eq!(model.method, Method::DegreeHoursHeating);
        let Shape::Linear { a, b, cooling: false } = &model.shape else { panic!("{model:?}") };
        assert!((a - 0.5).abs() < 1e-9 && (b - 0.1).abs() < 1e-9, "a = {a}, b = {b}");
        assert!(model.sigma.is_some_and(|s| s < 1e-9), "{model:?}");
        // the day after the recorded days has no recorded values: every hour is projected
        let r = report_projected(&[], &settings(false), d, d, Step::Hour, midnight(d + 1), &context);
        let start = midnight(d);
        let expected: f64 = (0..24).map(|h| linear_power(start + h * HOUR)).sum();
        assert!(close(projected(&r, "circuit_1_1"), expected), "{} against {expected}", projected(&r, "circuit_1_1"));
        assert!(close(r.rows[5].consumers["circuit_1_1"].projected_kwh, linear_power(start + 5 * HOUR)));
        assert_eq!((r.projection.methods["circuit_1_1"], r.projection.normals_share, r.projection.share), (Method::DegreeHoursHeating, 0.0, 1.0));
        let [low, high] = r.projection.range_kwh.expect("72 covered hours give an uncertainty");
        assert!(close(low, expected) && close(high, expected), "an exact fit has no spread: {low} {high}");
    }

    #[test]
    fn a_regression_without_a_rising_factor_falls_back_to_the_line_through_the_origin_except_for_the_pool() {
        let d = day("2026-01-14");
        let (from, start) = (midnight(d - 3), midnight(d));
        // 72 hours whose power falls as the heating degree hours rise: the regression has no factor above 0
        let falling = |hour: i64| 3.0 - 0.1 * heating_degree_hours(cycle(hour));
        let points = |consumer: Consumer| Context { fit: quarters(consumer, from, (start - from) / HOUR, falling), outdoor: outdoor(from, start), ..Context::default() };
        let circuit = &models(&points(CIRCUIT))[&CIRCUIT];
        let Shape::Linear { a, b, cooling: false } = &circuit.shape else { panic!("{circuit:?}") };
        // the energy per degree hour of the recorded hours
        let hours: Vec<i64> = (from..start).step_by(HOUR as usize).collect();
        let expected = hours.iter().map(|h| falling(*h)).sum::<f64>() / hours.iter().map(|h| heating_degree_hours(cycle(*h))).sum::<f64>();
        assert_eq!(circuit.method, Method::DegreeHoursHeating);
        assert!(close(*a, 0.0) && close(*b, expected), "a = {a}, b = {b} against {expected}");
        // Historical pool classifications create no new forecast allocation.
        assert_eq!(models(&points(Consumer::Pool))[&Consumer::Pool].method, Method::None);
        let few = Context { fit: quarters(Consumer::Pool, from, 4, |_| 2.0), outdoor: outdoor(from, start), ..Context::default() };
        assert_eq!(models(&few)[&Consumer::Pool].method, Method::None, "historical classifications create no new projection");
    }

    #[test]
    fn hours_without_a_recorded_outdoor_temperature_take_the_climate_normal() {
        let d = day("2026-01-14");
        let context = three_days_before(d, false);
        assert_eq!(models(&context)[&CIRCUIT].method, Method::DegreeHoursHeating);
        // January: 0.4 °C, so 17.6 heating degree hours in every hour
        let r = report_projected(&[], &settings(false), d, d, Step::Day, midnight(d + 1), &context);
        assert!(close(projected(&r, "circuit_1_1"), 24.0 * (0.5 + 0.1 * 17.6)), "{}", projected(&r, "circuit_1_1"));
        assert_eq!(r.projection.normals_share, 1.0);
        // July: 18.4 °C, no heating degree hours, the base power alone
        let july = day("2026-07-15");
        let r = report_projected(&[], &settings(false), july, july, Step::Day, midnight(july + 1), &context);
        assert!(close(projected(&r, "circuit_1_1"), 24.0 * 0.5), "{}", projected(&r, "circuit_1_1"));
        assert_eq!((NORMALS[0], NORMALS[6]), (0.4, 18.4));
    }

    #[test]
    fn a_fully_recorded_range_projects_nothing() {
        let d = day("2026-01-14");
        let rows = quarters(CIRCUIT, midnight(d), 24, |_| 2.0);
        let context = Context { fit: rows.clone(), circuits: vec![Unit::sub(1, 1)], ..Context::default() };
        let r = report_projected(&rows, &settings(false), d, d, Step::Day, midnight(d + 1), &context);
        assert_eq!((r.total.projected_seconds, r.projection.share, r.projection.range_kwh), (0, 0.0, None));
        assert!(close(r.total.projected_kwh, 0.0) && close(r.total.kwh, 48.0));
        assert_eq!(r.projection.methods["circuit_1_1"], Method::DegreeHoursHeating, "24 hours fit the line through the origin");
        // the time after now up to the end of the range is projected, apart from the elapsed time
        let half = report_projected(&rows[..48], &settings(false), d, d, Step::Day, midnight(d) + 12 * HOUR, &context);
        assert_eq!((half.total.projected_seconds, half.total.forecast_seconds, half.projection.share), (0, 12 * HOUR, 0.0));
        assert!(close(half.total.kwh, 24.0) && close(half.total.projected_kwh, 24.0) && close(half.total.projected_chf, 24.0 * 0.30), "{:?}", half.total);
    }

    #[test]
    fn the_hot_water_follows_its_week_or_its_day_where_every_slot_is_recorded() {
        // from Monday 2026-01-05, 00:00 local time; a power of its own for each hour of the week
        let monday = midnight(day("2026-01-05"));
        let power = |hour: i64| ((hour - monday) / HOUR) as f64 / 10.0 + 1.0;
        let context = |hours: i64| Context { fit: quarters(Consumer::HotWater, monday, hours, power), ..Context::default() };
        let method = |hours: i64| models(&context(hours))[&Consumer::HotWater].method;
        assert_eq!(method(168), Method::ProfileWeek);
        assert_eq!(method(167), Method::ProfileDay, "Sunday 23:00 is missing");
        assert_eq!(method(24), Method::ProfileDay);
        assert_eq!(method(23), Method::Mean, "23:00 is missing");
        assert_eq!(method(0), Method::None);
        let week = context(168);
        let fitted = models(&week);
        for h in [0, 30, 167] {
            assert!(close(fitted[&Consumer::HotWater].power(monday + 7 * DAY + h * HOUR, &week), power(monday + h * HOUR)), "hour {h} of the week");
        }
        let day_profile = context(24);
        let fitted = models(&day_profile);
        assert!(close(fitted[&Consumer::HotWater].power(monday + 3 * DAY + 7 * HOUR, &day_profile), power(monday + 7 * HOUR)), "07:00 of any day");
    }

    #[test]
    fn projected_energy_costs_the_high_or_the_low_tariff_of_its_time() {
        // Wednesday; four recorded hours of 2 kW from midnight
        let d = day("2026-01-14");
        let rows = quarters(CIRCUIT, midnight(d), 4, |_| 2.0);
        let context = Context { fit: rows.clone(), circuits: vec![Unit::sub(1, 1)], ..Context::default() };
        let r = report_projected(&rows, &settings(true), d, d, Step::Day, midnight(d + 1), &context);
        let c = &r.total.consumers["circuit_1_1"];
        // 04:00 to 07:00 and 20:00 to 24:00 low at 10 Rp., 07:00 to 20:00 high at 30 Rp.
        assert!(close(c.projected_kwh, 40.0) && close(c.projected_chf, 14.0 * 0.10 + 26.0 * 0.30), "{c:?}");
        assert!(close(c.energy_chf, 8.0 * 0.10), "the measured hours are low tariff");
        assert!(close(r.total.projected_chf, c.projected_chf));
    }

    #[test]
    fn the_uncertainty_range_follows_the_spread_of_the_hourly_powers() {
        let d = day("2026-01-14");
        let start = midnight(d - 3);
        // 72 hours alternating 1 and 3 kW: mean 2 kW, standard deviation 1 kW
        let alternating = |hour: i64| if (hour / HOUR).rem_euclid(2) == 0 { 1.0 } else { 3.0 };
        let context = Context { fit: quarters(Consumer::Other, start, 72, alternating), ..Context::default() };
        assert!(models(&context)[&Consumer::Other].sigma.is_some_and(|s| close(s, 1.0)));
        let r = report_projected(&[], &settings(false), d, d, Step::Day, midnight(d + 1), &context);
        assert!(close(projected(&r, "other"), 48.0), "{}", projected(&r, "other"));
        let margin = 1.96 * 24f64.sqrt();
        let [low, high] = r.projection.range_kwh.expect("72 covered hours give an uncertainty");
        assert!(close(low, 48.0 - margin) && close(high, 48.0 + margin), "{low} {high}");
        let [chf_low, chf_high] = r.projection.range_chf.expect("and a range of the costs");
        assert!(close(chf_low, (48.0 - margin) * 0.30) && close(chf_high, (48.0 + margin) * 0.30), "{chf_low} {chf_high}");
        // a negative low tariff: the bounds stay ordered and hold the estimate
        let mut mixed = settings(true);
        mixed.periods[0].components[0].price_low = -10.0;
        let r = report_projected(&[], &mixed, d, d, Step::Day, midnight(d + 1), &context);
        let [chf_low, chf_high] = r.projection.range_chf.expect("a range of the costs");
        let estimate = r.total.chf + r.total.projected_chf;
        assert!(chf_low <= estimate && estimate <= chf_high, "{chf_low} {estimate} {chf_high}");
        // each kWh of the margin costs between −0.10 and 0.30 CHF, whichever way it goes
        assert!(close(chf_low, estimate - margin * 0.30) && close(chf_high, estimate + margin * 0.30), "{chf_low} {chf_high}");
        // 47 covered hours: no uncertainty
        let short = Context { fit: quarters(Consumer::Other, start, 47, alternating), ..Context::default() };
        let r = report_projected(&[], &settings(false), d, d, Step::Day, midnight(d + 1), &short);
        assert!(projected(&r, "other") > 0.0);
        assert_eq!((r.projection.range_kwh, r.projection.range_chf), (None, None));
    }
}
