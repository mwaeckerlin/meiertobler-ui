//! The projection of the heat pump energy over the time without recorded values: a model per
//! consumer, fitted to the stored quarter hours of the last `FIT_DAYS` days, gives its mean power
//! in every hour; the heating models follow the outdoor temperature.

use crate::Unit;
use crate::energy::{Consumer, EnergyRow, QUARTER, pump_allocation_inputs, zurich};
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
    /// Separate weather-dependent heating and cooling demand of one circuit.
    CircuitHeatingCooling,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hot_water_inputs: Option<HotWaterInputs>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub pool_inputs: BTreeMap<String, PoolInputs>,
    /// Latest recorded circuit mode selection (SmartGuard 5004), by consumer.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub circuit_modes: BTreeMap<String, i64>,
    /// MeteoSwiss station used for a projected hour without an outdoor measurement.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub climate_station: Option<String>,
    /// Device room targets and outdoor switching limits used by the circuit forecasts.
    #[serde(default)]
    pub circuit_inputs: BTreeMap<String, CircuitInputs>,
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

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CircuitInputs {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hot_water_target: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cold_water: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pool_target: Option<f64>,
    pub heat_target: Option<f64>,
    pub cool_target: Option<f64>,
    #[serde(default)]
    pub heat_shift: Option<f64>,
    #[serde(default)]
    pub cool_shift: Option<f64>,
    pub heat_limit: f64,
    pub cool_limit: f64,
}

impl Default for CircuitInputs {
    fn default() -> Self {
        Self { hot_water_target: None, cold_water: None, pool_target: None, heat_target: None, cool_target: None, heat_shift: None, cool_shift: None, heat_limit: 15.0, cool_limit: 24.0 }
    }
}

impl CircuitInputs {
    fn degrees(self, temperature: f64, cooling: bool) -> f64 {
        if cooling && temperature >= self.cool_limit {
            (temperature - self.cool_target.unwrap_or(21.0) - self.cool_shift.unwrap_or(0.0)).max(0.0)
        } else if !cooling && temperature <= self.heat_limit {
            (self.heat_target.unwrap_or(18.0) + self.heat_shift.unwrap_or(0.0) - temperature).max(0.0)
        } else {
            0.0
        }
    }
}

/// What a projected report needs beside the buckets of its range.
pub type HistoricalInputs = BTreeMap<String, BTreeMap<i64, CircuitInputs>>;

/// The active setpoint reported by all supplying heat pumps (1131), and their common setting range.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HotWaterInputs {
    pub target: Option<f64>,
    pub sources: Vec<String>,
    pub minimum: f64,
    pub maximum: f64,
    pub air_source: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PoolInputs {
    pub control: crate::circuit_label::PoolControl,
    pub target: Option<f64>,
    pub hysteresis: Option<f64>,
    pub flow_target: Option<f64>,
    pub sensor: Option<f64>,
    pub kw_per_degree: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Context {
    pub hot_water_inputs: Option<HotWaterInputs>,
    pub pool_inputs: BTreeMap<String, PoolInputs>,
    /// Circuits identified as pools by the device configuration.
    pub pool_circuits: BTreeSet<Unit>,
    pub circuit_modes: BTreeMap<String, i64>,
    pub climate_normals: Option<crate::climate::Normals>,
    pub circuit_inputs: BTreeMap<String, CircuitInputs>,
    pub historical_inputs: HistoricalInputs,
    pub simulation: BTreeMap<String, CircuitInputs>,
    /// Empirical shares of recorded electricity, separate from the load forecasts.
    pub circuit_model: Option<std::sync::Arc<crate::circuit_model::CircuitModel>>,
    /// Independent fits keyed by their canonical 28-day block. A quarter belongs to exactly one.
    pub circuit_models: BTreeMap<i64, std::sync::Arc<crate::circuit_model::CircuitModel>>,
    /// Shares of measured partial quarters, valid only for these exact report boundaries.
    pub partial_circuit_shares: BTreeMap<(i64, i64), [(Consumer, f64); 2]>,
    /// The stored and fresh buckets of the last `FIT_DAYS` days before now.
    pub fit: Vec<EnergyRow>,
    /// Confirmed historical consumers outside the fit, used only to attribute measured energy.
    pub assignment_history: Vec<EnergyRow>,
    /// The reader supplied original archive rows, including old shared rows without circuit masks.
    pub use_legacy_circuit_topology: bool,
    /// The mean recorded outdoor temperature 1115 in °C of each hour, by the UTC start of the
    /// hour, for the fitted time and the range of the report.
    pub outdoor: BTreeMap<i64, f64>,
    /// The enabled circuits; each stands in the report, also without energy.
    pub circuits: Vec<Unit>,
    /// Installed destinations of the heat pump, including a hot-water tank when present.
    pub installed_recipients: BTreeSet<Consumer>,
}

impl Context {
    pub(crate) fn with_legacy_circuit_allocations<'a>(&self, rows: std::borrow::Cow<'a, [EnergyRow]>) -> std::borrow::Cow<'a, [EnergyRow]> {
        if self.use_legacy_circuit_topology && rows.iter().any(|r| matches!(r.consumer, Consumer::Heating | Consumer::Cooling)) {
            return std::borrow::Cow::Owned(crate::energy::allocate_archived(rows.into_owned(), &self.circuits));
        }
        rows
    }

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
                let index = month as usize - 1;
                let temperature = self.climate_normals.as_ref().map_or(NORMALS[index], |normals| normals.temperature(index, hour));
                (temperature, true)
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Shape {
    Seasonal { consumer: Consumer, heat_kw: f64, cool_kw: f64 },
    Linear { a: f64, b: f64, cooling: bool },
    /// Mean power per slot: 168 weekday hours or 24 hours of the day.
    Slots(Vec<f64>),
    Constant(f64),
    Nothing,
}

/// The model of one consumer.
#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    hot_water_change: Option<(f64, f64, f64, bool)>,
    pub pool_kw_per_degree: Option<f64>,
    /// Active hypothetical target and its reference, both settings, never measured pool temperatures.
    pool_change: Option<(f64, f64)>,
    pub method: Method,
    shape: Shape,
    /// The standard deviation in kW of the hourly powers around the model, where it has
    /// `MIN_FIT_HOURS` covered hours.
    pub sigma: Option<f64>,
}

impl Model {
    /// The mean power in kW in the hour starting at `hour`.
    pub fn power(&self, hour: i64, context: &Context) -> f64 {
        self.power_in_mode(hour, context, None)
    }

    /// Missing observations before now use the unrestricted model. The selected operating mode
    /// constrains only future hours. The controller publishes no frost-protection setpoint.
    pub fn projected_energy(&self, consumer: Consumer, hour: i64, missing: i64, future: i64, context: &Context) -> f64 {
        let mode = context.circuit_modes.get(consumer.code()).copied();
        let power_seconds = if future == 0 || !matches!(mode, Some(4 | 5)) {
            self.power(hour, context) * (missing + future) as f64
        } else {
            let past = if missing > 0 { self.power(hour, context) * missing as f64 } else { 0.0 };
            past + self.power_in_mode(hour, context, mode) * future as f64
        };
        let baseline = power_seconds / HOUR as f64;
        if let Some(factor) = self.hot_water_factor(hour, context) {
            if future == 0 || baseline == 0. { return baseline }
            return baseline * (missing as f64 + future as f64 * factor) / (missing + future) as f64;
        }
        if baseline > 0.0 && let Some(delta) = self.pool_power_change(hour, context) {
            return (baseline + delta * (missing + future) as f64 / HOUR as f64).max(0.);
        }
        baseline
    }

    /// Apply just the simulated change to the value derived from recorded hours.
    pub(crate) fn adjust_gap_energy(&self, recorded: f64, hour: i64, seconds: i64, context: &Context) -> f64 {
        if let Some(factor) = self.hot_water_factor(hour, context) { return recorded * factor; }
        let hours = seconds as f64 / HOUR as f64;
        if recorded > 0.0 && let Some(delta) = self.pool_power_change(hour, context) {
            return (recorded + delta * hours).max(0.);
        }
        if let Shape::Seasonal { consumer, .. } = &self.shape && context.simulation.contains_key(consumer.code()) {
            let baseline = self.power_with_inputs(hour, context, None, false);
            let scenario = self.power(hour, context);
            return if baseline > 0.0 { recorded * scenario / baseline } else { recorded + scenario * hours };
        }
        recorded
    }

    fn hot_water_factor(&self, hour: i64, context: &Context) -> Option<f64> {
        let (reference, target, cold, air_source) = self.hot_water_change?;
        // With the same draw volume, the heat needed rises with the difference from the inlet
        // temperature. For an air-source pump, account for the change in temperature lift.
        let mut factor = (target - cold) / (reference - cold);
        if air_source {
            let air = context.temperature(hour).0;
            if air < reference.min(target) {
                factor *= (reference + 273.15) / (target + 273.15) * (target - air) / (reference - air);
            }
        }
        Some(factor)
    }

    fn pool_power_change(&self, hour: i64, context: &Context) -> Option<f64> {
        let slope = self.pool_kw_per_degree?;
        let (reference, target) = self.pool_change?;
        let outdoor = context.temperature(hour).0;
        Some(slope * ((target - outdoor).max(0.) - (reference - outdoor).max(0.)))
    }

    fn power_in_mode(&self, hour: i64, context: &Context, mode: Option<i64>) -> f64 {
        self.power_with_inputs(hour, context, mode, true)
    }

    fn power_with_inputs(&self, hour: i64, context: &Context, mode: Option<i64>, scenario: bool) -> f64 {
        match &self.shape {
            Shape::Seasonal { consumer, heat_kw, cool_kw } => {
                let key = consumer.code();
                let input = scenario.then(|| context.simulation.get(key)).flatten()
                    .or_else(|| context.circuit_inputs.get(key)).copied().unwrap_or_default();
                let temperature = context.temperature(hour).0;
                let heat = if mode == Some(5) { 0.0 } else { heat_kw * input.degrees(temperature, false) };
                let cool = if mode == Some(4) { 0.0 } else { cool_kw * input.degrees(temperature, true) };
                heat + cool
            }
            Shape::Linear { cooling: true, .. } if mode == Some(4) => 0.0,
            Shape::Linear { cooling: false, .. } if mode == Some(5) => 0.0,
            Shape::Linear { a, b, cooling } => a + b * degree_hours(context.temperature(hour).0, *cooling),
            Shape::Slots(values) => values[slot(hour, values.len())],
            Shape::Constant(power) => *power,
            Shape::Nothing => 0.0,
        }
    }

    pub fn uses_temperature(&self) -> bool {
        self.pool_change.is_some() || self.hot_water_change.is_some_and(|(_, _, _, air)| air)
            || matches!(self.method, Method::DegreeHoursHeating | Method::DegreeHoursCooling | Method::CircuitHeatingCooling)
    }

    pub fn uses_temperature_at(&self, hour: i64, context: &Context, mode: Option<i64>, future: bool) -> bool {
        (future || self.hot_water_change.is_none()) && self.forecast_uses_temperature(mode)
            && (self.pool_change.is_none() && self.hot_water_change.is_none() || self.power(hour, context) > 0.)
    }

    pub fn forecast_uses_temperature(&self, mode: Option<i64>) -> bool {
        match (&self.shape, mode) {
            (Shape::Seasonal { heat_kw, .. }, Some(4)) => *heat_kw > 0.0,
            (Shape::Seasonal { cool_kw, .. }, Some(5)) => *cool_kw > 0.0,
            (Shape::Linear { cooling: true, .. }, Some(4)) | (Shape::Linear { cooling: false, .. }, Some(5)) => false,
            _ => self.uses_temperature(),
        }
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

/// Local calendar days on either side of a gap that may supply matching clock hours.
pub const GAP_PROFILE_DAYS: i64 = 28;
const GAP_RECENT_DAYS: i64 = 7;
const YEAR_OFFSETS: [i64; 2] = [-365, 365];
const YEAR_MATCH_DAYS: i64 = 14;

fn annual_days(day: i64) -> impl Iterator<Item = (i64, std::ops::RangeInclusive<i64>)> {
    YEAR_OFFSETS.into_iter().map(move |offset| {
        let date = day + offset;
        (date, date - YEAR_MATCH_DAYS..=date + YEAR_MATCH_DAYS)
    })
}

/// Archive spans outside the regular fit which can supply comparisons for unresolved buckets.
/// Nearby days may contribute other hours as a last resort. In the annual window only matching
/// local clock hours qualify, including both occurrences of the repeated autumn hour.
pub fn assignment_history_windows(buckets: impl IntoIterator<Item = i64>, before: i64) -> Vec<std::ops::Range<i64>> {
    const ALL_HOURS: u32 = (1 << 24) - 1;
    let mut target = BTreeMap::<i64, u32>::new();
    for bucket in buckets {
        *target.entry(zurich::local_day(bucket)).or_default() |= 1 << slot(bucket, 24);
    }
    let mut candidate = BTreeMap::<i64, u32>::new();
    for (day, slots) in target {
        for date in day - GAP_PROFILE_DAYS..=day + GAP_PROFILE_DAYS {
            let hours = if date.abs_diff(day) <= GAP_RECENT_DAYS as u64 { ALL_HOURS } else { slots };
            *candidate.entry(date).or_default() |= hours;
        }
        for (_, dates) in annual_days(day) {
            for date in dates {
                *candidate.entry(date).or_default() |= slots;
            }
        }
    }
    let mut windows: Vec<std::ops::Range<i64>> = Vec::new();
    for (day, slots) in candidate {
        let from = zurich::midnight(day);
        if from >= before { break; }
        let to = zurich::midnight(day + 1).min(before);
        let mut add = |start, end| {
            if let Some(last) = windows.last_mut().filter(|last| last.end == start) {
                last.end = end;
            } else {
                windows.push(start..end);
            }
        };
        if slots == ALL_HOURS {
            add(from, to);
        } else {
            for hour in (from..to).step_by(HOUR as usize).filter(|&t| slots & (1 << slot(t, 24)) != 0) {
                add(hour, (hour + HOUR).min(to));
            }
        }
    }
    windows
}

pub(crate) struct GapProfile(Vec<Observed>);

pub(crate) struct GapEstimate {
    energy: BTreeMap<Consumer, f64>,
    weight: f64,
    pub(crate) method: Method,
}

impl GapEstimate {
    pub(crate) fn energy(&self, consumer: Consumer, seconds: i64) -> f64 {
        self.energy.get(&consumer).copied().unwrap_or_default() / self.weight * seconds as f64 / HOUR as f64
    }
}

impl GapProfile {
    pub(crate) fn new(rows: &[EnergyRow], context: Option<&Context>, start: i64, end: i64, now: i64) -> Option<Self> {
        // Include the two local UTC offsets at the edges of the date range.
        let reach = (GAP_PROFILE_DAYS + 1) * zurich::DAY;
        let (from, to) = (start.saturating_sub(reach), end.saturating_add(reach).min(now));
        let rows: Vec<_> = rows.iter().filter(|row| (from..to).contains(&row.bucket)).cloned().collect();
        let hours = if let Some(context) = context {
            let rows = context.with_legacy_circuit_allocations(std::borrow::Cow::Owned(rows));
            let rows = crate::energy::allocate_recorded_candidates(&rows, Some(context));
            observed(&pump_allocation_inputs(&rows))
        } else { observed(&pump_allocation_inputs(&rows)) };
        (!hours.is_empty()).then_some(Self(hours))
    }

    pub(crate) fn at(&self, hour: i64) -> Option<GapEstimate> {
        self.nearby(hour, true, |_| true)
    }

    /// The observations whose energy already has a confirmed consumer assignment.
    pub(crate) fn for_allocation(rows: &[EnergyRow]) -> Self {
        Self(observed(rows))
    }

    /// Compare matching local slots first. A matching hour near the same time of year is more
    /// representative than a recent hour at a different time of day.
    pub(crate) fn for_unassigned_with_recipients(&self, hour: i64, mask: u8) -> Option<GapEstimate> {
        let eligible = |sample: &Observed| {
            Consumer::MEASURED_RECIPIENTS.iter().enumerate().any(|(index, consumer)| {
                mask & (1 << index) != 0 && sample.energy.get(consumer).is_some_and(|energy| *energy > 0.)
            })
        };
        self.nearby(hour, false, eligible)
            .or_else(|| self.annual(hour, eligible))
            .or_else(|| self.nearby(hour, true, eligible))
    }

    fn annual(&self, hour: i64, eligible: impl Fn(&Observed) -> bool) -> Option<GapEstimate> {
        let day = zurich::local_day(hour);
        let clock = slot(hour, 24);
        let weekday = zurich::weekday(day);
        let mut best = None;
        for (date, days) in annual_days(day) {
            let start = zurich::midnight(*days.start());
            let end = zurich::midnight(*days.end() + 1);
            let from = self.0.partition_point(|s| s.hour < start);
            let to = self.0.partition_point(|s| s.hour < end);
            for sample in self.0[from..to].iter().filter(|s| slot(s.hour, 24) == clock && eligible(s)) {
                let candidate_day = zurich::local_day(sample.hour);
                let key = (zurich::weekday(candidate_day) != weekday, candidate_day.abs_diff(date), sample.hour > hour);
                keep_comparison(&mut best, key, sample, Method::ProfileDay);
            }
        }
        best.map(|(_, estimate)| estimate)
    }

    fn nearby(&self, hour: i64, use_other_hours: bool, eligible: impl Fn(&Observed) -> bool) -> Option<GapEstimate> {
        let day = zurich::local_day(hour);
        let week = slot(hour, 168);
        let clock = slot(hour, 24);
        let reach = (GAP_PROFILE_DAYS + 1) * zurich::DAY;
        let from = self.0.partition_point(|sample| sample.hour < hour.saturating_sub(reach));
        let to = self.0.partition_point(|sample| sample.hour <= hour.saturating_add(reach));
        let mut best = None;
        for sample in &self.0[from..to] {
            if sample.hour == hour || !eligible(sample) { continue; }
            let days = day.abs_diff(zurich::local_day(sample.hour));
            if days > GAP_PROFILE_DAYS as u64 { continue; }
            let (tier, method) = if slot(sample.hour, 168) == week { (0, Method::ProfileWeek) }
                else if slot(sample.hour, 24) == clock { (1, Method::ProfileDay) }
                else if use_other_hours && days <= GAP_RECENT_DAYS as u64 { (2, Method::Mean) }
                else { continue };
            keep_comparison(&mut best, (tier, sample.hour > hour), sample, method);
        }
        best.map(|(_, value)| value)
    }
}

fn keep_comparison<K: Ord>(best: &mut Option<(K, GapEstimate)>, key: K, sample: &Observed, method: Method) {
    if best.as_ref().is_some_and(|(current, _)| *current < key) { return; }
    if best.as_ref().is_none_or(|(current, _)| key < *current) {
        *best = Some((key, GapEstimate { energy: BTreeMap::new(), weight: 0., method }));
    }
    if let Some((_, estimate)) = best {
        for (&consumer, &energy) in &sample.energy {
            *estimate.energy.entry(consumer).or_default() += energy;
        }
        estimate.weight += sample.weight;
    }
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
        Method::None | Method::CircuitHeatingCooling => None,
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
        Consumer::PumpTotal | Consumer::HeaterBuffer | Consumer::HeaterHotWater => &[Method::Mean],
        Consumer::Circuit1 | Consumer::Circuit2 | Consumer::Circuit3 | Consumer::Heating => &[Method::DegreeHoursHeating, Method::Mean],
        Consumer::Other | Consumer::Pool => &[],
    }
}

fn fit(consumer: Consumer, hours: &[Observed], context: &Context) -> Model {
    let points: Vec<Point> = hours.iter().map(|h| (h.hour, h.weight, h.energy.get(&consumer).copied().unwrap_or(0.0) / h.weight)).collect();
    let sw: f64 = points.iter().map(|p| p.1).sum();
    let pool = consumer.circuit().is_some_and(|unit| context.pool_circuits.contains(&unit));
    if !pool && context.circuit_inputs.contains_key(consumer.code()) {
        let history = context.historical_inputs.get(consumer.code());
        let input_at = |hour: &i64| history.and_then(|series| series.get(hour)).copied().unwrap_or_default();
        let slope = |cooling| {
            let seasonal: Vec<_> = points.iter().filter_map(|(hour, weight, power)| {
                let degrees = input_at(hour).degrees(context.temperature(*hour).0, cooling);
                (degrees > 0.0).then_some((degrees, *weight, *power))
            }).collect();
            through_origin(&seasonal).map_or(0.0, |(_, factor)| factor)
        };
        let (heat_kw, cool_kw) = (slope(false), slope(true));
        if heat_kw > 0.0 || cool_kw > 0.0 {
            let sigma = (sw >= MIN_FIT_HOURS).then(|| {
                let error: f64 = points.iter().map(|(hour, weight, power)| {
                    let temperature = context.temperature(*hour).0;
                    let input = input_at(hour);
                    let estimate = heat_kw * input.degrees(temperature, false) + cool_kw * input.degrees(temperature, true);
                    weight * (power - estimate).powi(2)
                }).sum();
                (error / sw).sqrt()
            });
            return Model { method: Method::CircuitHeatingCooling, shape: Shape::Seasonal { consumer, heat_kw, cool_kw }, sigma, pool_kw_per_degree: None, pool_change: None, hot_water_change: None };
        }
    }
    let candidates: &[Method] = if pool { &[Method::ProfileWeek, Method::ProfileDay, Method::Mean] } else { methods(consumer) };
    for method in candidates {
        let Some(shape) = shape(*method, &points, context) else { continue };
        let mut model = Model { method: *method, shape, sigma: None, pool_kw_per_degree: None, pool_change: None, hot_water_change: None };
        if consumer == Consumer::HotWater && let Some(device) = &context.hot_water_inputs
            && let Some(input) = context.simulation.get(consumer.code())
            && let (Some(reference), Some(target), Some(cold)) = (device.target, input.hot_water_target, input.cold_water)
            && reference != target && (device.minimum..=device.maximum).contains(&target) && (0.0..reference.min(target)).contains(&cold) {
            model.hot_water_change = Some((reference, target, cold, device.air_source));
        }
        if pool {
            // Fit electrical load against the recorded target-to-air difference. External control
            // can set a different actual water temperature; only the change is estimated.
            let history = context.historical_inputs.get(consumer.code());
            let paired: Vec<_> = points.iter().filter_map(|(hour, weight, power)| {
                let target = history?.get(hour)?.pool_target?;
                Some(((target - context.outdoor.get(hour)?).max(0.), *weight, *power))
            }).collect();
            model.pool_kw_per_degree = linear(&paired).map(|(_, slope)| slope);
            if model.pool_kw_per_degree.is_some() {
                let reference = context.pool_inputs.get(consumer.code()).and_then(|p| p.target);
                let target = context.simulation.get(consumer.code()).and_then(|p| p.pool_target);
                model.pool_change = reference.zip(target).filter(|(a, b)| a != b);
            }
        }
        if sw >= MIN_FIT_HOURS {
            let squares: f64 = points.iter().map(|(hour, w, y)| w * (y - model.power(*hour, context)).powi(2)).sum();
            model.sigma = Some((squares / sw).sqrt());
        }
        return model;
    }
    Model { method: Method::None, shape: Shape::Nothing, sigma: None, pool_kw_per_degree: None, pool_change: None, hot_water_change: None }
}

/// The model of every heat pump consumer, fitted to `context.fit`.
pub fn models(context: &Context) -> BTreeMap<Consumer, Model> {
    let original = context.with_legacy_circuit_allocations(std::borrow::Cow::Borrowed(&context.fit));
    let rows = crate::energy::allocate_recorded_candidates(&original, Some(context));
    let hours = observed(&pump_allocation_inputs(&rows));
    Consumer::HEAT_PUMP.into_iter().map(|c| (c, fit(c, &hours, context))).collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn hot_water_target_changes_future_draw_and_air_source_lift_without_changing_the_historical_profile() {
        let code = Consumer::HotWater.code().to_owned();
        let mut context = Context {
            hot_water_inputs: Some(HotWaterInputs { target: Some(50.), minimum: 40., maximum: 65., sources: vec!["1007/1".into()], air_source: false }),
            outdoor: [(0, 5.), (HOUR, 20.)].into(),
            simulation: [(code.clone(), CircuitInputs { hot_water_target: Some(55.), cold_water: Some(10.), ..Default::default() })].into(),
            ..Default::default()
        };
        let hours = [Observed { hour: 0, weight: 1., energy: [(Consumer::HotWater, 2.)].into() }];
        let projected = |context: &Context, hour, missing, future| fit(Consumer::HotWater, &hours, context).projected_energy(Consumer::HotWater, hour, missing, future, context);
        assert!(close(projected(&context, 0, 0, HOUR), 2.25));
        assert!(close(projected(&context, 0, HOUR, 0), 2.));
        context.hot_water_inputs.as_mut().unwrap().air_source = true;
        let expected = 2.25 * 323.15 / 328.15 * 50. / 45.;
        assert!(close(projected(&context, 0, 0, HOUR), expected));
        assert!(close(projected(&context, 0, HOUR / 2, HOUR / 2), (2. + expected) / 2.));
        assert!(projected(&context, HOUR, 0, HOUR) > expected);
        context.simulation.get_mut(&code).unwrap().cold_water = None;
        assert!(close(projected(&context, 0, 0, HOUR), 2.));
    }

    #[test]
    fn selected_station_supplies_missing_temperatures_only() {
        let hour = midnight(day("2026-01-14"));
        let mut context = Context { climate_normals: Some(*crate::climate::normals("Lugano").unwrap()), ..Default::default() };
        let january_mean = (0..24).map(|h| context.temperature(hour + h * HOUR).0).sum::<f64>() / 24.0;
        assert!(close(january_mean, 3.8));
        let july = midnight(day("2026-07-14"));
        assert!((0..24).any(|h| cooling_degree_hours(context.temperature(july + h * HOUR).0) > 0.0));
        context.outdoor.insert(hour, -2.0);
        assert_eq!(context.temperature(hour), (-2.0, false));
    }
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
    fn projected_pump_consumption_uses_recipients_and_the_tariff_in_both_paths() {
        let day = day("2026-01-19");
        let start = midnight(day);
        let past = midnight(day - 7);
        let restored_at = start + 8 * HOUR;
        let now = start + 23 * HOUR;
        let mut tariff = settings(true);
        tariff.fee_allocation = FeeAllocation::Energy;
        tariff.periods[0].fees.push(crate::energy::Fee {
            name: "Grundgebühr".into(), amount: 365.0, interval: crate::energy::Interval::Year,
        });
        let mut fit = quarters(Consumer::PumpTotal, past + 8 * HOUR, 1, |_| 12.0);
        fit.extend(quarters(Consumer::Circuit1, past + 8 * HOUR, 1, |_| 4.0));
        fit.extend(quarters(Consumer::Circuit2, past + 23 * HOUR, 1, |_| 3.0));
        let context = Context { fit, ..Context::default() };
        let report = |context| crate::energy::report_window(&[], &tariff, start, start + DAY, now, context);
        let expected = models(&context);
        let future = |consumer| expected[&consumer].projected_energy(consumer, now, 0, HOUR, &context);
        let future_total = expected.keys().copied().map(future).sum::<f64>();
        let with_recipients = report(&context);
        let restored = with_recipients.rows.iter().find(|row| row.start == restored_at).unwrap();
        let forecast = with_recipients.rows.iter().find(|row| row.start == now).unwrap();
        assert_eq!((restored.covered, restored.projected_seconds, restored.forecast_seconds), (0, HOUR, 0));
        assert_eq!((forecast.covered, forecast.projected_seconds, forecast.forecast_seconds), (0, 0, HOUR));
        assert_eq!(with_recipients.total.kwh, 0.0);
        assert!(!with_recipients.total.has_unknown_pump_use(true));
        assert!(close(restored.consumers[Consumer::Circuit1.code()].projected_kwh, 12.0));
        assert!(close(restored.projected_chf, 12.0 * 0.30));
        assert!(close(restored.tariff_breakdown.high.projected_chf.unwrap(), 12.0 * 0.30));
        assert!(close(forecast.consumers[Consumer::Circuit2.code()].projected_kwh, future(Consumer::Circuit2) + future(Consumer::PumpTotal)));
        assert!(close(forecast.projected_kwh, future_total));
        assert!(close(forecast.tariff_breakdown.low.projected_chf.unwrap(), future_total * 0.10));
        assert!(close(forecast.projected_chf, future_total * 0.10 + 1.0 / 24.0));

        let mut legacy = context.clone();
        legacy.fit.iter_mut().filter(|row| row.consumer == Consumer::PumpTotal).for_each(|row| {
            row.consumer = Consumer::Other;
            row.amount -= 1.0;
        });
        assert_eq!(report(&legacy), with_recipients);

        let fit = quarters(Consumer::PumpTotal, past + 8 * HOUR, 1, |_| 8.0);
        let installation = Context {
            fit: fit.clone(),
            installed_recipients: [Consumer::Circuit1, Consumer::HotWater].into_iter().collect(),
            ..Context::default()
        };
        let installed = report(&installation);
        let without_recipients = report(&Context { fit, ..Context::default() });
        for (at, energy) in [(restored_at, 8.0), (now, 8.0)] {
            let assigned = installed.rows.iter().find(|row| row.start == at).unwrap();
            assert!(close(assigned.consumers[Consumer::Circuit1.code()].projected_kwh, energy / 2.0));
            assert!(close(assigned.consumers[Consumer::HotWater.code()].projected_kwh, energy / 2.0));
            let whole = without_recipients.rows.iter().find(|row| row.start == at).unwrap();
            assert!(close(whole.projected_kwh, energy));
            assert!(!whole.consumers.contains_key(Consumer::Other.code()));
            assert!(!whole.consumers.contains_key(Consumer::PumpTotal.code()));
        }
    }

    #[test]
    fn rolling_day_fills_only_uncovered_time_from_swiss_weekday_hours() {
        let start = midnight(day("2026-03-30"));
        let prior_monday = midnight(day("2026-03-23"));
        let prior_tuesday = midnight(day("2026-03-24"));
        let mut fit = quarters(Consumer::HotWater, prior_monday + 8 * HOUR, 2, |hour|
            if hour == prior_monday + 8 * HOUR { 4.0 } else { 0.0 });
        fit.extend(quarters(Consumer::HotWater, prior_monday + 7 * HOUR, 1, |_| 30.0));
        fit.extend(quarters(Consumer::HotWater, prior_tuesday + 8 * HOUR, 3, |_| 8.0));
        let destination = start + 8 * HOUR;
        let mut recorded = quarters(Consumer::HotWater, destination, 1, |_| 16.0);
        recorded.truncate(1);
        recorded.extend(quarters(Consumer::PumpTotal, start + 11 * HOUR, 1, |_| 0.));
        fit.extend(recorded.iter().cloned());
        let context = Context { fit, ..Context::default() };
        let now = start + 23 * HOUR;
        let report = crate::energy::report_window(&recorded, &settings(true), start, start + DAY, now, &context);
        let row = |hour: i64| report.rows.iter().find(|row| row.start == start + hour * HOUR).unwrap();
        assert_eq!((row(8).covered, row(8).projected_seconds, row(8).forecast_seconds), (QUARTER, 3 * QUARTER, 0));
        assert!(close(row(8).kwh, 4.) && close(row(8).projected_kwh, 3.) && close(row(8).projected_chf, 0.9));
        assert_eq!((row(9).covered, row(9).projected_seconds, row(9).projected_kwh), (0, HOUR, 0.));
        assert!(close(row(10).projected_kwh, 8.0), "same local hour on Tuesday is the next choice");
        assert_eq!((row(11).covered, row(11).projected_seconds, row(11).kwh, row(11).projected_kwh), (HOUR, 0, 0., 0.),
            "a measured zero of the whole pump preserves coverage across every consumer");
        let fitted = models(&context);
        let future = &fitted[&Consumer::HotWater];
        assert_eq!((row(23).projected_seconds, row(23).forecast_seconds), (0, HOUR));
        assert!(close(row(23).projected_kwh, future.projected_energy(Consumer::HotWater, now, 0, HOUR, &context)));
    }

    #[test]
    fn past_gap_may_use_later_recorded_hours_but_never_its_own_partial_hour() {
        let day = day("2026-02-02");
        let start = midnight(day);
        let later = midnight(day + 7);
        let own = quarters(Consumer::HotWater, start + 6 * HOUR, 1, |_| 99.0);
        let mut fit = quarters(Consumer::HotWater, later + 6 * HOUR, 1, |_| 9.0);
        fit.extend(quarters(Consumer::HotWater, later + 7 * HOUR, 1, |_| 3.0));
        fit.push(own[0].clone());
        let context = Context { fit, ..Context::default() };
        let before_donor = crate::energy::report_window(&own[..1], &settings(false), start, start + DAY, start + DAY, &context);
        assert!(before_donor.rows[6].projected_kwh != 6.75, "later hours must already have happened");
        let report = crate::energy::report_window(&own[..1], &settings(false), start, start + DAY, later + DAY, &context);
        assert!(close(report.rows[6].projected_kwh, 6.75));
        assert!(close(report.rows[7].projected_kwh, 3.0));
    }

    #[test]
    fn rolling_day_simulation_changes_the_gap_only() {
        let day = day("2026-02-02");
        let start = midnight(day);
        let (donor, gap) = (midnight(day - 7) + 8 * HOUR, start + 8 * HOUR);
        let mut fit = quarters(CIRCUIT, donor, 1, |_| 4.0);
        fit.extend(quarters(Consumer::HotWater, donor, 1, |_| 2.0));
        let base = CircuitInputs { heat_target: Some(20.), ..Default::default() };
        let mut context = Context {
            fit, outdoor: [(donor, 5.), (gap, 5.)].into(),
            circuit_inputs: [(CIRCUIT.code().to_owned(), base)].into(),
            hot_water_inputs: Some(HotWaterInputs { target: Some(50.), minimum: 40., maximum: 65., sources: vec!["1007/1".into()], air_source: false }),
            ..Context::default()
        };
        let measured = quarters(Consumer::HotWater, gap, 1, |_| 3.0);
        let report = |context: &Context| crate::energy::report_window(&measured[..1], &settings(false), start, start + DAY, start + DAY, context);
        let original = report(&context);
        context.simulation.insert(CIRCUIT.code().to_owned(), CircuitInputs { heat_target: Some(19.), ..base });
        context.simulation.insert(Consumer::HotWater.code().to_owned(), CircuitInputs { hot_water_target: Some(55.), cold_water: Some(10.), ..Default::default() });
        let changed = report(&context);
        let (original, changed) = (&original.rows[8], &changed.rows[8]);
        let baseline_heat = original.consumers[CIRCUIT.code()].projected_kwh;
        let baseline_water = original.consumers[Consumer::HotWater.code()].projected_kwh;
        assert!(close(baseline_heat, 3.) && close(baseline_water, 1.5));
        assert!(close(changed.consumers[CIRCUIT.code()].projected_kwh, baseline_heat * 14. / 15.));
        assert!(close(changed.consumers[Consumer::HotWater.code()].projected_kwh, baseline_water * 45. / 40.));
        assert_eq!((changed.covered, changed.kwh, changed.chf), (original.covered, original.kwh, original.chf));
        assert_ne!(changed.projected_chf, original.projected_chf);
    }

    #[test]
    fn daily_report_can_fill_elapsed_gaps_without_a_forecast_fit() {
        let day = day("2026-02-02");
        let start = midnight(day);
        let recorded = quarters(Consumer::HotWater, start + 8 * HOUR, 1, |_| 4.0);
        let report = report_projected(&recorded, &settings(false), day, day, Step::Day, start + 12 * HOUR, &Context::default());
        assert_eq!((report.total.covered, report.total.projected_seconds, report.total.forecast_seconds), (HOUR, 11 * HOUR, 0));
        assert!(close(report.total.kwh, 4.) && close(report.total.projected_kwh, 44.));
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
    fn pool_scenario_changes_only_the_projected_load_using_observed_target_and_weather() {
        let code = CIRCUIT.code().to_owned();
        let mut context = Context {
            pool_circuits: [CIRCUIT.circuit().unwrap()].into(),
            pool_inputs: [(code.clone(), PoolInputs { target: Some(28.), ..Default::default() })].into(),
            ..Default::default()
        };
        let mut hours = Vec::new();
        for i in 0..48 {
            let time = i * HOUR;
            let air = if i % 2 == 0 { 12. } else { 20. };
            context.outdoor.insert(time, air);
            context.historical_inputs.entry(code.clone()).or_default().insert(time, CircuitInputs { pool_target: Some(28.), ..Default::default() });
            hours.push(Observed { hour: time, weight: 1., energy: [(CIRCUIT, 0.25 * (28. - air))].into() });
        }
        let baseline = fit(CIRCUIT, &hours, &context);
        assert!(close(baseline.pool_kw_per_degree.unwrap(), 0.25));
        let energy = baseline.projected_energy(CIRCUIT, 0, 0, HOUR, &context);
        for (target, difference) in [(28., 0.), (29., 0.25), (26., -0.5)] {
            context.simulation.insert(code.clone(), CircuitInputs { pool_target: Some(target), ..Default::default() });
            let model = fit(CIRCUIT, &hours, &context);
            assert!(close(model.projected_energy(CIRCUIT, 0, 0, HOUR, &context), energy + difference));
            assert!(close(model.projected_energy(CIRCUIT, 0, 0, 0, &context), 0.));
        }
        context.historical_inputs.clear();
        let unsupported = fit(CIRCUIT, &hours, &context);
        assert_eq!(unsupported.pool_kw_per_degree, None);
        assert!(close(unsupported.projected_energy(CIRCUIT, 0, 0, HOUR, &context), energy));
    }

    #[test]
    fn device_labelled_pool_projects_its_measured_load_independently_of_room_targets() {
        let context = Context {
            pool_circuits: [CIRCUIT.circuit().unwrap()].into(),
            circuit_inputs: [(CIRCUIT.code().into(), CircuitInputs::default())].into(),
            outdoor: [(0, 0.0), (HOUR, 30.0)].into(),
            ..Default::default()
        };
        let hours = [Observed { hour: 0, weight: 1.0, energy: [(CIRCUIT, 2.5)].into() }];
        let model = fit(CIRCUIT, &hours, &context);
        assert_eq!(model.method, Method::Mean);
        assert!(close(model.power(HOUR, &context), 2.5));
        assert_eq!(fit(CIRCUIT, &[], &context).method, Method::None);
    }

    #[test]
    fn a_selected_circuit_mode_applies_only_after_now() {
        let inputs = CircuitInputs { heat_target: Some(20.0), cool_target: Some(22.0), ..Default::default() };
        let mut context = Context {
            outdoor: [(0, 10.0), (HOUR, 28.0)].into(),
            circuit_inputs: [(CIRCUIT.code().into(), inputs)].into(),
            historical_inputs: [(CIRCUIT.code().into(), [(0, inputs), (HOUR, inputs)].into())].into(),
            ..Default::default()
        };
        let observations = [
            Observed { hour: 0, weight: 1.0, energy: [(CIRCUIT, 2.0)].into() },
            Observed { hour: HOUR, weight: 1.0, energy: [(CIRCUIT, 3.0)].into() },
        ];
        for (mode, winter, summer) in [(0, 2.0, 3.0), (4, 2.0, 0.0), (5, 0.0, 3.0)] {
            context.circuit_modes.insert(CIRCUIT.code().into(), mode);
            let model = fit(CIRCUIT, &observations, &context);
            assert!(close(model.projected_energy(CIRCUIT, 0, 0, HOUR, &context), winter));
            assert!(close(model.projected_energy(CIRCUIT, HOUR, 0, HOUR, &context), summer));
            assert!(close(model.projected_energy(CIRCUIT, 0, HOUR / 2, HOUR / 2, &context), (2.0 + winter) / 2.0));
            assert!(close(model.projected_energy(CIRCUIT, HOUR, HOUR, 0, &context), 3.0));
        }
    }

    #[test]
    fn applying_a_setpoint_preserves_the_forecast_calibrated_at_the_old_target() {
        let name = CIRCUIT.code().to_owned();
        let old = CircuitInputs { heat_target: Some(20.0), ..Default::default() };
        let new = CircuitInputs { heat_target: Some(22.0), ..old };
        let mut context = Context {
            outdoor: [(0, 0.0), (HOUR, 0.0)].into(),
            circuit_inputs: [(name.clone(), old)].into(),
            historical_inputs: [(name.clone(), [(0, old)].into())].into(),
            simulation: [(name.clone(), new)].into(),
            ..Default::default()
        };
        let hours = [Observed { hour: 0, weight: 1.0, energy: [(CIRCUIT, 2.0)].into() }];
        assert!(close(fit(CIRCUIT, &hours, &context).power(HOUR, &context), 2.2));
        context.circuit_inputs.insert(name, new);
        context.simulation.clear();
        assert!(close(fit(CIRCUIT, &hours, &context).power(HOUR, &context), 2.2));
    }

    #[test]
    fn circuit_simulation_keeps_the_fit_and_projects_heating_and_cooling_separately() {
        let heat = Observed { hour: 0, weight: 1.0, energy: [(CIRCUIT, 2.0)].into() };
        let cool = Observed { hour: HOUR, weight: 1.0, energy: [(CIRCUIT, 3.0)].into() };
        let name = CIRCUIT.code().to_owned();
        let inputs = CircuitInputs { heat_target: Some(20.0), cool_target: Some(23.0), ..Default::default() };
        let mut context = Context {
            outdoor: [(0, 10.0), (HOUR, 29.0), (2 * HOUR, 18.0)].into(),
            circuit_inputs: [(name.clone(), inputs)].into(),
            historical_inputs: [(name.clone(), [(0, inputs), (HOUR, inputs)].into())].into(),
            ..Default::default()
        };
        let model = fit(CIRCUIT, &[heat, cool], &context);
        assert_eq!(model.method, Method::CircuitHeatingCooling);
        assert!(close(model.power(0, &context), 2.0));
        assert!(close(model.power(HOUR, &context), 3.0));
        assert_eq!(model.power(2 * HOUR, &context), 0.0);
        context.simulation.insert(name, CircuitInputs { heat_target: Some(19.0), cool_limit: 30.0, ..inputs });
        assert!(close(model.power(0, &context), 1.8));
        assert_eq!(model.power(HOUR, &context), 0.0);
    }

    #[test]
    fn two_circuit_setpoint_changes_reduce_chart_rows_and_report_costs() {
        let start = day("2026-01-01");
        let mut context = three_days_before(start, true);
        let second = Consumer::Circuit2;
        context.circuits.push(second.circuit().unwrap());
        context.fit.extend(quarters(second, midnight(start - 3), 72, linear_power));
        let baseline = CircuitInputs { heat_target: Some(21.0), ..Default::default() };
        for consumer in [CIRCUIT, second] {
            context.circuit_inputs.insert(consumer.code().into(), baseline);
        }
        let mut scenario = context.clone();
        for (consumer, target) in [(CIRCUIT, 20.0), (second, 19.0)] {
            scenario.simulation.insert(consumer.code().into(), CircuitInputs { heat_target: Some(target), ..baseline });
        }
        for (end, step) in [(day("2026-01-31"), Step::Day), (day("2026-12-31"), Step::Month)] {
            let report = |inputs| report_projected(&[], &settings(false), start, end, step, midnight(start), inputs);
            let original = report(&context);
            let changed = report(&scenario);
            for consumer in [CIRCUIT, second] {
                let key = consumer.code();
                assert!(changed.total.consumers[key].projected_kwh < original.total.consumers[key].projected_kwh);
                assert!(changed.rows[0].consumers[key].projected_chf < original.rows[0].consumers[key].projected_chf);
            }
            assert!(changed.total.projected_chf < original.total.projected_chf);
            assert!(close(changed.total.projected_chf, changed.rows.iter().map(|row| row.projected_chf).sum()));
            assert_eq!(changed.projection.circuit_inputs, original.projection.circuit_inputs);
        }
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
    fn forecast_weather_reports_only_projected_seconds_and_keeps_measured_and_normal_values_separate() {
        let d = day("2026-01-14");
        let start = midnight(d);
        let mut context = three_days_before(d, false);
        context.outdoor.insert(start, 2.0);
        context.outdoor.insert(start + HOUR, 9.0);
        let recorded = quarters(CIRCUIT, start, 1, |_| 1.0);
        let report = report_projected(&recorded[..1], &settings(false), d, d, Step::Hour, midnight(d + 1), &context);
        assert_eq!(report.rows[0].measured_outdoor.unwrap().seconds, 2700);
        assert_eq!(report.rows[0].measured_outdoor.unwrap().mean, 2.0);
        assert!(report.rows[0].climate_outdoor.is_none());
        assert!(report.rows[2].measured_outdoor.is_none());
        let measured = report.total.measured_outdoor.unwrap();
        assert_eq!((measured.minimum, measured.maximum, measured.seconds), (2.0, 9.0, 6300));
        assert!(close(measured.mean, 6.0));
        let normals = report.total.climate_outdoor.unwrap();
        assert_eq!((normals.mean, normals.seconds), (NORMALS[0], 22 * HOUR));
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
        let context = Context {
            fit: quarters(Consumer::PumpTotal, start, 72, alternating),
            installed_recipients: [CIRCUIT].into_iter().collect(),
            ..Context::default()
        };
        assert!(models(&context)[&Consumer::PumpTotal].sigma.is_some_and(|s| close(s, 1.0)));
        let r = report_projected(&[], &settings(false), d, d, Step::Day, midnight(d + 1), &context);
        assert!(close(projected(&r, CIRCUIT.code()), 48.0), "{}", projected(&r, CIRCUIT.code()));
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
        let short = Context { fit: quarters(Consumer::PumpTotal, start, 47, alternating), ..context };
        let r = report_projected(&[], &settings(false), d, d, Step::Day, midnight(d + 1), &short);
        assert!(projected(&r, CIRCUIT.code()) > 0.0);
        assert_eq!((r.projection.range_kwh, r.projection.range_chf), (None, None));
    }
}
