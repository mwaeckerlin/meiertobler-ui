//! Empirical division of shared heat-pump electricity between two heating circuits.

use crate::energy::{Consumer, EnergyRow, QUARTER, Samples, zurich};
use crate::graphs::{Bucket, Series, Timings, buckets};
use crate::Unit;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CircuitModelInfo {
    /// UTC seconds, including the start and excluding the end of the assigned block.
    #[serde(default)] pub block_start: i64,
    #[serde(default)] pub block_end: i64,
    /// The actual historical training window, separate from the quarters the result can serve.
    #[serde(default)] pub calibration_from: i64,
    #[serde(default)] pub calibration_until: i64,
    #[serde(default)] pub provisional: bool,
    pub hours: usize,
    pub days: usize,
    /// Held-out error in the measured total electrical power, not a per-circuit error.
    pub validation_kw: f64,
    /// Held-out error on the same hours, using only outdoor temperature and buffer change.
    #[serde(default)]
    pub comparison_kw: Option<f64>,
    /// Percentage shares under different averaging intervals, not statistical bounds.
    pub sensitivity: BTreeMap<String, [f64; 2]>,
    /// Controller setpoints used as reference temperatures; their observation times may
    /// cover only part of the fit period.
    #[serde(default)]
    pub references: BTreeMap<String, ReferenceTemperature>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReferenceTemperature {
    pub celsius: f64,
    pub first_observed: i64,
    pub last_observed: i64,
}

impl CircuitModelInfo {
    /// A split cannot enter the report as an estimate if weather and buffer alone predict
    /// the held-out total load equally well. A missing comparison provides no such evidence.
    pub fn supports_allocation(&self) -> bool {
        self.comparison_kw.is_some_and(|comparison| {
            let tolerance = 1e-9 * (1. + self.validation_kw.abs().max(comparison.abs()));
            self.validation_kw + tolerance < comparison
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CircuitModel {
    pub info: CircuitModelInfo,
    circuits: [Consumer; 2],
    targets: [u32; 2],
    weights: [f64; 3],
    mask: u8,
    // First circuit's fraction in each quarter with both flow temperatures and states.
    shares: BTreeMap<i64, f64>,
}

pub const BLOCK: i64 = 28 * crate::energy::zurich::DAY;

pub fn block_start(time: i64) -> i64 { time.div_euclid(BLOCK) * BLOCK }

impl CircuitModel {
    pub fn interval_series(&self) -> Vec<String> {
        self.circuits.iter().zip(self.targets).flat_map(|(consumer, target)| {
            let unit = consumer.circuit().expect("a fitted circuit");
            [1001, 5003, target].map(|id| Series::new(unit, id).key())
        }).collect()
    }

    fn interval_shares(&self, samples: &Samples, timings: &Timings, start: i64, end: i64, now: i64) -> Option<[(Consumer, f64); 2]> {
        let observed = |unit, id| {
            let series = samples.get(&Series::new(unit, id).key())?;
            let bucket = buckets(series, timings, QUARTER, start, end, now).pop()?;
            matches!(bucket.runs.as_slice(), [run] if run.start == start && run.end == end).then_some(bucket)
        };
        let mut demand = [0.; 2];
        for (i, (consumer, target)) in self.circuits.iter().zip(self.targets).enumerate() {
            let unit = consumer.circuit()?;
            let state = observed(unit, 5003)?;
            let setpoint = observed(unit, target)?;
            let reference = self.info.references.get(consumer.code())?.celsius;
            if state.min != Some(1.) || state.max != Some(1.) || setpoint.min != Some(reference) || setpoint.max != Some(reference) {
                return None;
            }
            demand[i] = (observed(unit, 1001)?.avg? - reference).max(0.);
        }
        let share = fraction(self.weights, &Quarter { demand, ..Default::default() })?;
        Some([(self.circuits[0], share), (self.circuits[1], 1.-share)])
    }

    pub fn shares(&self, time: i64, candidates: Option<u8>) -> Option<[(Consumer, f64); 2]> {
        if candidates.is_some_and(|bits| bits != self.mask) { return None }
        let first = *self.shares.get(&time)?;
        Some([(self.circuits[0], first), (self.circuits[1], 1. - first)])
    }
}

/// The two partial quarters a measured half-open reporting interval can contain.
pub fn partial_quarters(start: i64, end: i64) -> Vec<(i64, i64)> {
    let mut parts = Vec::with_capacity(2);
    if start < end {
        let head = start.div_euclid(QUARTER) * QUARTER;
        let tail = end.div_euclid(QUARTER) * QUARTER;
        if start > head { parts.push((start, end.min(head + QUARTER))); }
        if tail >= start && tail < end { parts.push((tail, end)); }
    }
    parts
}

impl crate::energy::Context {
    /// A cut quarter can use only the demand observed during the same stretch as its pump energy.
    /// Leave mixed uses, missing coverage and changed setpoints without an individual estimate.
    pub fn observe_partial_circuit_interval(&mut self, rows: &[EnergyRow], samples: &Samples, timings: &Timings, start: i64, end: i64, now: i64) {
        let bucket = start.div_euclid(QUARTER) * QUARTER;
        let Some(model) = self.circuit_model_at(bucket) else { return };
        if end <= start || end > now || end > bucket + QUARTER || end - start >= QUARTER { return; }
        if start < model.info.calibration_from || (end > model.info.calibration_until
            && (bucket != model.info.calibration_until || bucket != now.div_euclid(QUARTER)*QUARTER)) {
            return;
        }
        let mut demand = rows.iter().filter(|r| r.bucket == bucket && r.amount > 0. && !r.consumer.heater());
        let Some(heat) = demand.next() else { return };
        if demand.next().is_some() || heat.consumer != Consumer::Heating || heat.candidates != Some(model.mask) || heat.covered != end-start {
            return;
        }
        if let Some(shares) = model.interval_shares(samples, timings, start, end, now) {
            self.partial_circuit_shares.insert((start, end), shares);
        }
    }
}

#[derive(Default)]
struct Quarter {
    demand: [f64; 2],
    heating_kwh: f64,
    complete: bool,
    other_use: bool,
    outdoor: Option<f64>,
}

struct Observation {
    day: i64,
    x: [f64; 3],
    kw: f64,
    outdoor: Option<f64>,
}

fn reading_at(data: &[(i64, Option<f64>)], time: i64, timings: &Timings, now: i64) -> Option<f64> {
    let index = data.partition_point(|sample| sample.0 <= time).checked_sub(1)?;
    let (start, value) = data[index];
    let next = data.get(index + 1).map(|sample| sample.0);
    (timings.held_until(start, next, now) > time).then_some(value).flatten()
}

fn whole_buckets(
    samples: &Samples, unit: Unit, id: u32, from: i64, to: i64, timings: &Timings, now: i64,
) -> Option<BTreeMap<i64, Bucket>> {
    let series = samples.get(&Series::new(unit, id).key())?;
    let complete = buckets(series, timings, QUARTER, from, to, now)
        .into_iter()
        .filter(|bucket| matches!(bucket.runs.as_slice(), [run]
            if run.start == bucket.bucket && run.end == bucket.bucket + QUARTER))
        .map(|bucket| (bucket.bucket, bucket));
    Some(complete.collect())
}

/// The setpoint is a temperature reference. Its first and last observations let the reader
/// see which part of the period relies on assuming that the setting stayed the same.
fn reference(samples: &Samples, unit: Unit, id: u32, from: i64, to: i64) -> Option<ReferenceTemperature> {
    let mut observations = samples.get(&Series::new(unit, id).key())?
        .iter()
        .filter(|(time, _)| (from..to).contains(time))
        .filter_map(|(time, value)| value.map(|value| (*time, value)));
    let (first_observed, celsius) = observations.next()?;
    if !celsius.is_finite() {
        return None;
    }
    let mut last_observed = first_observed;
    for (time, value) in observations {
        if value != celsius {
            return None;
        }
        last_observed = time;
    }
    Some(ReferenceTemperature { celsius, first_observed, last_observed })
}

fn observations(
    data: &BTreeMap<i64, Quarter>, buffer: &[(i64, Option<f64>)],
    timings: &Timings, now: i64, length: i64,
) -> Vec<Observation> {
    let mut observations = Vec::new();
    let hours = length as f64 / 3600.0;
    for &start in data.keys().filter(|start| start.rem_euclid(length) == 0) {
        let end = start + length;
        let quarters: Option<Vec<_>> = (start..end).step_by(QUARTER as usize)
            .map(|time| data.get(&time).filter(|q| q.complete && !q.other_use))
            .collect();
        let Some(quarters) = quarters else { continue };
        let (Some(initial), Some(final_value)) = (
            reading_at(buffer, start, timings, now),
            reading_at(buffer, end, timings, now),
        ) else { continue };

        let count = quarters.len() as f64;
        let average_demand = |index: usize| quarters.iter().map(|q| q.demand[index]).sum::<f64>() / count;
        let outdoor = quarters.iter().map(|q| q.outdoor).sum::<Option<f64>>().map(|sum| sum / count);
        let kwh = quarters.iter().map(|q| q.heating_kwh).sum::<f64>();
        observations.push(Observation {
            day: zurich::local_day(start),
            x: [average_demand(0), average_demand(1), (final_value - initial) / hours],
            kw: kwh / hours,
            outdoor,
        });
    }
    observations
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

#[derive(Default)]
struct NormalEquations {
    gram: [[f64; 3]; 3],
    rhs: [f64; 3],
}

impl NormalEquations {
    fn observe(&mut self, x: [f64; 3], kw: f64) {
        for i in 0..3 {
            self.rhs[i] += x[i] * kw;
            for j in 0..3 {
                self.gram[i][j] += x[i] * x[j];
            }
        }
    }

    // Solve for the columns selected by the mask. The other coefficients are zero.
    fn solve(&self, mask: u8) -> Option<[f64; 3]> {
        let mut matrix = [[0.0; 4]; 3];
        for (i, row) in matrix.iter_mut().enumerate() {
            if mask & (1 << i) == 0 {
                row[i] = 1.0;
                continue;
            }
            for (j, value) in row[..3].iter_mut().enumerate() {
                if mask & (1 << j) != 0 {
                    *value = self.gram[i][j];
                }
            }
            row[3] = self.rhs[i];
        }
        for col in 0..3 {
            let pivot = (col..3).max_by(|&a, &b| matrix[a][col].abs().total_cmp(&matrix[b][col].abs()))?;
            matrix.swap(col, pivot);
            let divisor = matrix[col][col];
            if divisor.abs() < 1e-9 {
                return None;
            }
            for value in &mut matrix[col][col..] {
                *value /= divisor;
            }
            let pivot_row = matrix[col];
            for (r, row) in matrix.iter_mut().enumerate() {
                if r != col {
                    let multiplier = row[col];
                    for j in col..4 {
                        row[j] -= multiplier * pivot_row[j];
                    }
                }
            }
        }
        let solution = matrix.map(|row| row[3]);
        solution.iter().all(|v| v.is_finite()).then_some(solution)
    }
}

fn coefficients(data: &[Observation], omit_day: Option<i64>) -> Option<[f64; 3]> {
    let mut system = NormalEquations::default();
    for sample in data.iter().filter(|s| Some(s.day) != omit_day) {
        system.observe(sample.x, sample.kw);
    }
    let scale: [f64; 3] = std::array::from_fn(|i| system.gram[i][i].sqrt());
    if scale[0] == 0.0 || scale[1] == 0.0 {
        return None;
    }
    for i in 0..3 {
        let denominator = scale[i].max(f64::EPSILON);
        system.rhs[i] /= denominator;
        for j in 0..3 {
            system.gram[i][j] /= denominator * scale[j].max(f64::EPSILON);
        }
    }
    // After accounting for buffer change, both circuit signals must still vary independently.
    let gram = &system.gram;
    let first = 1.0 - gram[0][2].powi(2);
    let second = 1.0 - gram[1][2].powi(2);
    let cross = gram[0][1] - gram[0][2] * gram[1][2];
    if first * second - cross * cross < 1e-4 {
        return None;
    }
    let mut best = None;
    let mut best_error = f64::INFINITY;
    for mask in 1..8 {
        let Some(weights) = system.solve(mask) else { continue };
        if weights.iter().any(|&weight| weight < 0.0) {
            continue;
        }
        let error = dot(weights, gram.map(|row| dot(row, weights))) - 2.0 * dot(weights, system.rhs);
        if error < best_error {
            best_error = error;
            best = Some(std::array::from_fn(|i| weights[i] / scale[i].max(f64::EPSILON)));
        }
    }
    best
}

fn fraction(weights: [f64; 3], quarter: &Quarter) -> Option<f64> {
    let first = weights[0] * quarter.demand[0];
    let total = first + weights[1] * quarter.demand[1];
    (total > 0.0).then(|| first / total)
}

fn average_share(weights: [f64; 3], data: &BTreeMap<i64, Quarter>) -> Option<f64> {
    let mut first = 0.0;
    let mut total = 0.0;
    for quarter in data.values() {
        if let Some(share) = fraction(weights, quarter) {
            first += share * quarter.heating_kwh;
            total += quarter.heating_kwh;
        }
    }
    (total > 0.0).then(|| first / total)
}

fn weather_comparison(data: &[Observation], days: &BTreeSet<i64>) -> Option<f64> {
    let features = |s: &Observation| s.outdoor.map(|t| [1.0, t, s.x[2]]);
    let mut squared_error = 0.0;
    for &day in days {
        let mut system = NormalEquations::default();
        for sample in data.iter().filter(|s| s.day != day) {
            system.observe(features(sample)?, sample.kw);
        }
        let weights = system.solve(7)?;
        for sample in data.iter().filter(|s| s.day == day) {
            squared_error += (dot(weights, features(sample)?) - sample.kw).powi(2);
        }
    }
    Some((squared_error / data.len() as f64).sqrt())
}

/// Align circuit observations with electricity from the same quarters. Only complete heater
/// windows without hot water or other positive loads can determine the fit. The fitted shares
/// are applied exclusively to the heating component of a quarter with both circuits active.
pub fn fit(
    rows: &[EnergyRow], samples: &Samples, circuits: [(Consumer, u32); 2],
    timings: &Timings, from: i64, to: i64, now: i64,
) -> Option<CircuitModel> {
    if circuits[0].0 == circuits[1].0 || from >= to {
        return None;
    }
    let mask = circuits.iter().try_fold(0_u8, |mask, (consumer, _)| {
        Consumer::CIRCUITS.iter().position(|c| c == consumer).map(|i| mask | (1 << i))
    })?;
    let sources = |(consumer, target): (Consumer, u32)| {
        let unit = consumer.circuit()?;
        Some((
            reference(samples, unit, target, from, to)?,
            whole_buckets(samples, unit, 1001, from, to, timings, now)?,
            whole_buckets(samples, unit, 5003, from, to, timings, now)?,
        ))
    };
    let (ref_a, flows_a, states_a) = sources(circuits[0])?;
    let (ref_b, flows_b, states_b) = sources(circuits[1])?;
    let buffer = samples.get("2/1/1001")?;
    let outdoor = whole_buckets(samples, Unit::Controller, 1115, from, to, timings, now).unwrap_or_default();
    let mut data = BTreeMap::new();
    for (time, flow_a) in flows_a {
        let Some(flow_b) = flows_b.get(&time) else { continue };
        let heating = [&states_a, &states_b].into_iter().all(|states| {
            states.get(&time).is_some_and(|state| state.min == Some(1.0) && state.max == Some(1.0))
        });
        if heating {
            let demand = [(flow_a.avg? - ref_a.celsius).max(0.0), (flow_b.avg? - ref_b.celsius).max(0.0)];
            data.insert(time, Quarter {
                demand,
                outdoor: outdoor.get(&time).and_then(|bucket| bucket.avg),
                ..Default::default()
            });
        }
    }
    for row in rows {
        let Some(quarter) = data.get_mut(&row.bucket) else { continue };
        if row.consumer.heater() {
            if row.consumer == Consumer::HeaterBuffer && row.amount > 0.0 {
                quarter.other_use = true;
            }
            continue;
        }
        quarter.complete |= row.covered == QUARTER;
        if row.consumer == Consumer::Heating && row.candidates.is_none_or(|bits| bits == mask) {
            quarter.heating_kwh += row.amount;
        } else if row.amount > 0.0 {
            quarter.other_use = true;
        }
    }

    let hourly = observations(&data, buffer, timings, now, 3600);
    let days: BTreeSet<_> = hourly.iter().map(|s| s.day).collect();
    if hourly.len() < 24 || days.len() < 3 {
        return None;
    }
    let weights = coefficients(&hourly, None)?;
    if weights[0] <= 0.0 || weights[1] <= 0.0 {
        return None;
    }
    let mean_share = average_share(weights, &data)?;
    let mut low = mean_share;
    let mut high = mean_share;
    let mut error = 0.0;
    let mut baseline = 0.0;
    for &day in &days {
        let held_out_weights = coefficients(&hourly, Some(day))?;
        let training = hourly.iter().filter(|s| s.day != day);
        let average = training.clone().map(|s| s.kw).sum::<f64>() / training.count() as f64;
        for sample in hourly.iter().filter(|s| s.day == day) {
            error += (dot(sample.x, held_out_weights) - sample.kw).powi(2);
            baseline += (average - sample.kw).powi(2);
        }
        let share = average_share(held_out_weights, &data)?;
        low = low.min(share);
        high = high.max(share);
    }
    if error >= baseline || !error.is_finite() {
        return None;
    }
    for length in [1800, 7200] {
        let blocks = observations(&data, buffer, timings, now, length);
        if blocks.len() < 12 || blocks.iter().map(|s| s.day).collect::<BTreeSet<_>>().len() < 3 {
            continue;
        }
        if let Some(share) = coefficients(&blocks, None).and_then(|weights| average_share(weights, &data)) {
            low = low.min(share);
            high = high.max(share);
        }
    }

    let [a, b] = circuits.map(|(consumer, _)| consumer.code().to_owned());
    let info = CircuitModelInfo {
        block_start: from,
        block_end: to,
        calibration_from: from,
        calibration_until: to,
        provisional: false,
        hours: hourly.len(),
        days: days.len(),
        validation_kw: (error / hourly.len() as f64).sqrt(),
        comparison_kw: weather_comparison(&hourly, &days),
        sensitivity: BTreeMap::from([
            (a.clone(), [low * 100.0, high * 100.0]),
            (b.clone(), [(1.0 - high) * 100.0, (1.0 - low) * 100.0]),
        ]),
        references: BTreeMap::from([(a, ref_a), (b, ref_b)]),
    };
    let shares = data.iter().filter_map(|(&time, q)| fraction(weights, q).map(|share| (time, share))).collect();
    Some(CircuitModel { info, circuits: circuits.map(|(consumer, _)| consumer), targets: circuits.map(|(_, target)| target), weights, mask, shares })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::energy::{EnergySettings, FeeAllocation, Step};
    use crate::graphs::Timing;

    /// Vary the two demands independently. Recharge the buffer in alternating hours.
    fn readings(collinear: bool) -> (Samples, Vec<EnergyRow>, Timings, [(Consumer, u32); 2]) {
        let circuits = [(Consumer::Circuit1, 5801), (Consumer::Circuit2, 5201)];
        let mut samples = Samples::new();
        let mut rows = Vec::new();
        for q in 0..=8*96 {
            let t=q*QUARTER;
            let h=q/4;
            let pool=5.+(h%5) as f64;
            let home=if collinear { pool*2. } else { 6.+(h%7) as f64 };
            let delta=if h%2==0 {1.} else {-1.};
            let buffer=40.+(h%2) as f64 + (q%4) as f64 * delta/4.;
            for (key,v) in [("1/1/1001",30.+pool),("1/2/1001",20.+home),("1/1/5003",1.),("1/2/5003",1.),
                ("1/1/5801",30.),("1/2/5201",20.),("2/1/1001",buffer),("controller/1115",12.-(h%3) as f64)] {
                samples.entry(key.to_owned()).or_default().push((t,Some(v)));
            }
            rows.push(EnergyRow { bucket:t, consumer:Consumer::Heating, candidates:Some(3), covered:QUARTER,
                amount:(0.3*pool+0.5*home+0.2*delta)/4. });
        }
        (samples,rows,Timings::new(vec![],Timing{interval:900,keepalive:900}),circuits)
    }

    #[test]
    fn independently_varying_flows_recover_synthetic_electricity_shares() {
        let (data,rows,timing,circuits)=readings(false);
        let end=8*86400;
        let model=fit(&rows,&data,circuits,&timing,0,end,end).unwrap();
        let pairs=model.shares(0,Some(3)).unwrap();
        assert!((pairs[0].1-1.5/4.5).abs()<1e-8);
        assert!((pairs[0].1+pairs[1].1-1.).abs()<1e-12);
        assert!(model.shares(0,Some(5)).is_none());
        assert!(model.shares(end+900,Some(3)).is_none());
        assert!(model.info.validation_kw<1e-8);
        let context=crate::energy::Context { circuit_model:Some(std::sync::Arc::new(model)),
            circuits:vec![Unit::sub(1,1),Unit::sub(1,2)], ..Default::default() };
        let settings=EnergySettings {fee_allocation:FeeAllocation::None,..Default::default()};
        let result=crate::energy::report_projected(&rows,&settings,1,2,Step::Day,end,&context);
        let selected = zurich::midnight(1)..zurich::midnight(3);
        let expected: f64 = rows.iter().filter(|r| selected.contains(&r.bucket)).map(|r| r.amount).sum();
        assert!((result.total.kwh-expected).abs()<1e-7, "only the two selected local days count");
        let split:f64=result.total.consumers.values().filter_map(|v|v.modelled_kwh).sum();
        assert!((split-result.total.shared_kwh).abs()<1e-7);
        assert!((result.total.kwh-split).abs()<1e-7);
        assert!(result.total.consumers.values().all(|v|v.modelled_chf.is_none()));
    }

    #[test]
    fn a_fitted_zero_keeps_its_comparison_flag_and_never_borrows_a_different_blocks_calibration() {
        let (samples, rows, timing, circuits) = readings(false);
        let end = 8 * zurich::DAY;
        let mut model = fit(&rows, &samples, circuits, &timing, 0, end, end).unwrap();
        let time = zurich::DAY;
        model.info.validation_kw = 0.4;
        model.info.comparison_kw = Some(0.6);
        model.shares.insert(time, 0.0);
        let context = crate::energy::Context {
            circuit_models: BTreeMap::from([(0, std::sync::Arc::new(model))]),
            circuits: vec![Unit::sub(1,1), Unit::sub(1,2)], ..Default::default()
        };
        let settings = EnergySettings::default();
        let row = EnergyRow { bucket: time, consumer: Consumer::Heating, candidates: Some(3), amount: 7., covered: QUARTER };
        let day = zurich::local_day(time);
        let report = crate::energy::report_projected(&[row], &settings, day, day, Step::Day, end, &context);
        let first = &report.total.consumers["circuit_1_1"];
        assert_eq!(first.modelled_kwh, Some(0.));
        assert!(!first.modelled_rough && first.scenario_kwh.is_none());
        assert_eq!(report.circuit_models.len(), 1);
        assert!(context.circuit_model_at(time+BLOCK).is_none());
    }

    #[test]
    fn weather_that_explains_the_same_load_leaves_circuit_amounts_as_scenarios() {
        use crate::energy::{Context, report_window};
        let (mut samples, rows, timing, circuits) = readings(false);
        // The cooling weather carries exactly the same total-load information as the
        // two flows, but supplies no observation of the individual shares.
        for (time, temperature) in samples.get_mut("controller/1115").unwrap() {
            let hour = *time / 3600;
            *temperature = Some(15. - 0.3 * (5. + (hour%5) as f64) - 0.5 * (6. + (hour%7) as f64));
        }
        let now = 8 * zurich::DAY;
        let model = fit(&rows, &samples, circuits, &timing, 0, now, now).unwrap();
        assert!(model.info.validation_kw < 1e-8 && model.info.comparison_kw.unwrap() < 1e-8);
        let settings = EnergySettings { periods: vec![serde_json::from_value(serde_json::json!({
            "valid_from":"1970-01-01","components":[{"name":"Energie","price":25.}],
            "vat_included":true,"vat_percent":0.
        })).unwrap()], ..Default::default() };
        for comparison in [model.info.comparison_kw, Some(0.), None] {
            let mut m = model.clone();
            m.info.comparison_kw = comparison;
            let context = Context { circuit_model: Some(std::sync::Arc::new(m)), ..Default::default() };
            let measurements = [
                EnergyRow { bucket: 0, consumer: Consumer::Heating, candidates: Some(3), amount: 8., covered: QUARTER },
                EnergyRow { bucket: QUARTER, consumer: Consumer::Circuit1, candidates: None, amount: 2., covered: QUARTER },
            ];
            let report = report_window(&measurements, &settings, 0, 2*QUARTER, now, &context);
            assert_eq!(report.circuit_models.len(), 1);
            let (first, second) = (&report.total.consumers["circuit_1_1"], &report.total.consumers["circuit_1_2"]);
            assert_eq!((report.total.kwh, report.total.chf, report.total.shared_kwh), (10.,2.5,8.));
            assert_eq!((first.kwh, first.energy_chf, first.possible_kwh, second.possible_kwh), (2.,0.5,8.,8.));
            assert!(first.modelled_kwh.is_none() && first.modelled_chf.is_none() && second.modelled_kwh.is_none() && second.modelled_chf.is_none());
            assert!((first.scenario_kwh.unwrap()+second.scenario_kwh.unwrap()-8.).abs()<1e-8);
            assert!((first.scenario_chf.unwrap()+second.scenario_chf.unwrap()-2.).abs()<1e-8);
        }
    }

    #[test]
    fn a_cut_quarter_uses_only_its_observed_flow_and_heating_seconds() {
        use crate::energy::{Context, report_window};
        let (mut samples, training, timing, circuits) = readings(false);
        let until = 7 * zurich::DAY;
        let model = fit(&training, &samples, circuits, &timing, 0, until, until).unwrap();
        let base = Context { circuit_model: Some(std::sync::Arc::new(model)), ..Default::default() };
        // The archived quarter changes from a high to a low flow and back again. The
        // current, unfinished quarter contains only the low flow in the measured stretch.
        for bucket in [until - QUARTER, until] {
            let end = bucket + 489;
            let start = bucket + 152;
            samples.insert("1/1/1001".into(), vec![(bucket, Some(70.)), (start, Some(35.)), (end, Some(65.))]);
            samples.insert("1/2/1001".into(), vec![(bucket, Some(29.))]);
            let basis = 0.3 * 5. / (0.3 * 5. + 0.5 * 9.);
            let row = EnergyRow { consumer: Consumer::Heating, candidates: Some(3), bucket, amount: 3., covered: end-start };
            let result = |data: &Samples, rows: &[EnergyRow]| {
                let mut context = base.clone();
                context.observe_partial_circuit_interval(rows, data, &timing, start, end, end);
                report_window(rows, &EnergySettings::default(), start, end, end, &context).total
            };
            let r = result(&samples, std::slice::from_ref(&row));
            assert_eq!(r.kwh, 3.);
            assert!((r.consumers["circuit_1_1"].modelled_kwh.unwrap() - basis * 3.).abs() < 1e-8);
            assert!((r.consumers["circuit_1_2"].modelled_kwh.unwrap() - (1.-basis) * 3.).abs() < 1e-8);
            let mut holes = samples.clone();
            holes.insert("1/2/1001".into(), vec![(bucket, Some(29.)), (start+60, None), (start+70, Some(29.))]);
            assert!(result(&holes, std::slice::from_ref(&row)).consumers["circuit_1_1"].modelled_kwh.is_none());
            let shorter = EnergyRow { covered: row.covered-1, ..row.clone() };
            assert!(result(&samples, &[shorter]).consumers["circuit_1_1"].modelled_kwh.is_none());
            let mut changed = samples.clone();
            changed.insert("1/1/5801".into(), vec![(bucket, Some(30.)), (start+60, Some(31.))]);
            assert!(result(&changed, std::slice::from_ref(&row)).consumers["circuit_1_1"].modelled_kwh.is_none());
            changed = samples.clone();
            changed.insert("1/2/5003".into(), vec![(bucket, Some(1.)), (start+60, Some(2.))]);
            assert!(result(&changed, std::slice::from_ref(&row)).consumers["circuit_1_1"].modelled_kwh.is_none());
            let water = EnergyRow { consumer: Consumer::HotWater, candidates: None, amount: 0.1, ..row.clone() };
            assert!(result(&samples, &[row, water]).consumers["circuit_1_1"].modelled_kwh.is_none());
        }
    }

    #[test]
    fn report_prices_each_modelled_quarter_and_preserves_unpriced_and_uncovered_electricity() {
        use crate::energy::{Context, TariffPeriod, report_window};

        let (mut samples, calibration, timing, circuits) = readings(false);
        let change = zurich::midnight(2);
        let missing = change + QUARTER;
        let flow = samples.get_mut("1/1/1001").unwrap();
        flow.iter_mut().find(|(time, _)| *time == missing).unwrap().1 = None;
        let now = 8 * 86400;
        let model = fit(&calibration, &samples, circuits, &timing, 0, now, now).unwrap();
        assert!(model.shares(missing, Some(3)).is_none());

        let start = zurich::midnight(1) - QUARTER;
        let readings = [(start, 3.), (change - QUARTER, 5.), (change, 7.), (missing, 11.)];
        let rows: Vec<_> = readings.iter().map(|&(bucket, amount)| EnergyRow {
            bucket, amount, consumer: Consumer::Heating, candidates: Some(3), covered: QUARTER,
        }).collect();
        let tariff = |date: &str, price: f64| -> TariffPeriod {
            serde_json::from_value(serde_json::json!({
                "valid_from": date, "components": [{"name": "Energie", "price": price}],
                "vat_included": true, "vat_percent": 0.
            })).unwrap()
        };
        let settings = EnergySettings {
            periods: vec![tariff("1970-01-02", 20.), tariff("1970-01-03", -10.)],
            ..Default::default()
        };
        let context = Context {
            circuit_model: Some(std::sync::Arc::new(model)),
            circuits: vec![Unit::sub(1, 1), Unit::sub(1, 2)], ..Default::default()
        };
        let report = report_window(&rows, &settings, start, missing + QUARTER, now, &context);
        let total = report.total;
        let near = |actual: f64, expected: f64| assert!((actual - expected).abs() < 1e-8, "{actual} vs {expected}");
        near(total.kwh, 26.);
        near(total.shared_kwh, 26.);
        near(total.shared_chf, 8. * 0.2 - 18. * 0.1);

        let first_share = |time: i64| {
            let hour = time / 3600;
            let pool = 0.3 * (5. + (hour % 5) as f64);
            pool / (pool + 0.5 * (6. + (hour % 7) as f64))
        };
        let mut allocated_kwh = 0.;
        let mut allocated_chf = 0.;
        for (index, (circuit, _)) in circuits.iter().enumerate() {
            let share = |time| if index == 0 { first_share(time) } else { 1. - first_share(time) };
            let cost = &total.consumers[circuit.code()];
            let kwh = cost.modelled_kwh.unwrap();
            let chf = cost.modelled_chf.unwrap();
            near(kwh, 3. * share(start) + 5. * share(change - QUARTER) + 7. * share(change));
            near(chf, 3. * 0.2 * share(start) + 5. * 0.2 * share(change - QUARTER) - 7. * 0.1 * share(change));
            allocated_kwh += kwh;
            allocated_chf += chf;
        }
        near(allocated_kwh, 15.);
        near(allocated_chf, 0.9);
        near(total.shared_kwh - allocated_kwh, 11.);
        near(total.shared_chf - allocated_chf, -1.1);
        let unpriced = report_window(&rows, &EnergySettings::default(), start, missing + QUARTER, now, &context).total;
        near(unpriced.untariffed_kwh, 26.);
        near(unpriced.consumers.values().filter_map(|c| c.modelled_kwh).sum(), 15.);
        assert!(unpriced.consumers.values().all(|c| c.modelled_chf.is_none()));
    }

    #[test]
    fn proportional_signals_or_missing_measurements_cannot_identify_two_demands() {
        let shifts=(0..24).map(|i| {
            let first=4.+(i%5) as f64;
            let second=3.+(i%7) as f64;
            Observation {day:i/8,x:[first,second,first-second],kw:first+second,outdoor:None}
        }).collect::<Vec<_>>();
        assert!(coefficients(&shifts,None).is_none(),"buffer changes can also make the loads inseparable");
        let (mut samples,rows,timing,circuits)=readings(true);
        assert!(fit(&rows,&samples,circuits,&timing,0,8*86400,8*86400).is_none());
        samples.remove("1/2/1001");
        assert!(fit(&rows,&samples,circuits,&timing,0,8*86400,8*86400).is_none());
    }
}
