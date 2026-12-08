//! Electrical energy shares for circuits supplied at the same time.
use super::*;

type Readings<'a> = &'a [(i64, Option<f64>)];
const CIRCUITS: [Consumer; 3] = [Consumer::Circuit1, Consumer::Circuit2, Consumer::Circuit3];
const HISTORY: usize = 20;
const HALF_LIFE: f64 = 3.0;
const MIN_PAUSE: i64 = 10 * 60;

/// Use a documented, read-only volume flow for the branch. Ignore limits,
/// settings and meters on the heat pump side of the hydraulic separator.
pub(super) fn flow_meter(unit: Unit) -> Option<(u32, f64)> {
    Catalogue::embedded().datapoints_of(unit).find_map(|d| {
        if d.writable() || !["Volumenstrom", "Volumenstrom IST", "Durchfluss", "Durchfluss IST"]
            .iter().any(|name| d.name.eq_ignore_ascii_case(name)) { return None; }
        let factor = match d.unit.as_deref()? {
            "m³/h" | "m3/h" => 1.0,
            "l/h" | "L/h" => 0.001,
            "l/min" | "L/min" => 0.06,
            "l/s" | "L/s" => 3.6,
            _ => return None,
        };
        Some((d.id, factor))
    })
}

fn reading(series: Option<Readings>, t: i64, plan: &Plan) -> Option<f64> {
    sample_at(series?, t, plan).map(|(_, v)| v).filter(|v| v.is_finite())
}

fn normalise(weights: &mut [f64; 3]) -> Option<()> {
    let total = weights.iter().sum::<f64>();
    if !total.is_finite() || total <= 0.0 { return None; }
    for weight in weights { *weight /= total; }
    Some(())
}

fn hydraulic(purpose: Consumer, mask: u8, circuits: &[Circuit], t: i64, plan: &Plan) -> Option<[f64; 3]> {
    let mut spreads = [0.; 3];
    let mut heat_flow = [0.; 3];
    let mut all_flows = true;
    for c in circuits {
        let consumer = Consumer::of_circuit(c.unit)?;
        let bit = circuit_bit(consumer);
        if bit & mask == 0 { continue; }
        let index = bit.trailing_zeros() as usize;
        let supply = reading(c.supply, t, plan).filter(|v| *v > -273.0)?;
        let returning = reading(c.returning, t, plan).filter(|v| *v > -273.0)?;
        let spread = if purpose == Consumer::Cooling { returning - supply } else { supply - returning };
        if spread < 0.0 { return None; }
        spreads[index] = spread;
        match c.volume_flow.and_then(|(s, factor)| reading(Some(s), t, plan).map(|v| factor * v)).filter(|v| *v >= 0.0) {
            Some(flow) => heat_flow[index] = spread * flow,
            None => all_flows = false,
        }
    }
    let mut result = if all_flows { heat_flow } else { spreads };
    normalise(&mut result)?;
    Some(result)
}

#[derive(Default)]
pub(super) struct Pauses(pub(super) Vec<PauseRate>);

/// Check continuous valid observations, including the held sample at each end.
fn continuous(series: Readings, start: i64, end: i64, plan: &Plan, valid: impl Fn(f64) -> bool) -> bool {
    let Some(index) = series.partition_point(|s| s.0 <= start).checked_sub(1) else { return false };
    let limit = series.partition_point(|s| s.0 < end);
    (index..limit).all(|i| {
        let next = series.get(i + 1).map(|s| s.0);
        series[i].1.is_some_and(&valid) && plan.timings.held_until(series[i].0, next, plan.now) >= next.unwrap_or(end).min(end)
    })
}

/// Slopes between pairs of actual samples near opposite ends of one pause.
/// A median limits the effect of an isolated sensor spike. An unchanging
/// sampled circuit may contribute zero, a circuit without a second sample cannot.
fn cooling_rate(c: &Circuit, start: i64, end: i64, plan: &Plan) -> Option<f64> {
    if !continuous(c.state?, start, end, plan, |v| v == 1.0) { return None; }
    let s = c.supply?;
    if !continuous(s, start, end, plan, |v| v.is_finite() && v > -273.0) { return None; }
    let data = &s[s.partition_point(|p| p.0 < start)..s.partition_point(|p| p.0 < end)];
    if data.len() < 2 { return None; }
    let span = end - start;
    let mut slopes = Vec::new();
    // Equal elapsed-time bounds keep a long burst of change samples from
    // outweighing a quieter part of the pause.
    for percent in [0, 10, 20] {
        let left = data.partition_point(|p| p.0 < start + span * percent / 100);
        let right = data.partition_point(|p| p.0 <= end - span * percent / 100);
        let Some(a) = data.get(left) else { continue };
        if let Some(b) = right.checked_sub(1).and_then(|i| data.get(i)) {
            if b.0 > a.0 && 2 * (b.0 - a.0) >= span {
                slopes.push((a.1? - b.1?) * HOUR as f64 / (b.0 - a.0) as f64);
            }
        }
    }
    slopes.sort_by(f64::total_cmp);
    let middle = slopes.len() / 2;
    let upper = *slopes.get(middle)?;
    let median = if slopes.len() % 2 == 0 { (slopes[middle - 1] + upper) / 2.0 } else { upper };
    (median >= 0.0).then_some(median)
}

impl Pauses {
    pub(super) fn read(pumps: &[Pump], circuits: &[Circuit], plan: &Plan, tank: Option<Readings>) -> Self {
        let mut history = Self::default();
        if pumps.is_empty() || circuits.len() < 2 { return history; }
        let mut times = BTreeSet::new();
        for pump in pumps {
            for s in [Some(pump.power), pump.heat, pump.status].into_iter().flatten() {
                for (i, (t, _)) in s.iter().enumerate() {
                    times.insert(*t);
                    times.insert(plan.timings.held_until(*t, s.get(i + 1).map(|p| p.0), plan.now));
                }
            }
        }
        let mut heating = false;
        let mut pause = None;
        for t in times {
            let mut running = false;
            let mut known = true;
            for pump in pumps {
                let watts = reading(Some(pump.power), t, plan);
                let heat = pump.heat.map(|s| reading(Some(s), t, plan)).unwrap_or(Some(0.0));
                let status = pump.status.map(|s| reading(Some(s), t, plan)).unwrap_or(Some(2.0));
                match (watts, heat, status) {
                    (Some(0.0), Some(0.0), Some(0.0 | 1.0 | 2.0)) => {}
                    (Some(w), Some(h), Some(2.0)) if w >= 0.0 && h >= 0.0 => running = true,
                    _ => known = false,
                }
            }
            if !known { heating = false; pause = None; continue; }
            if running {
                if let Some(start) = pause.take() {
                    let water = tank.or_else(|| pumps.iter().find_map(|p| p.hot_water));
                    let rising = water.and_then(|s| {
                        Some((reading(Some(s), t - 1, plan)? - reading(Some(s), start, plan)?) * HOUR as f64 / (t - start) as f64 >= plan.rise)
                    });
                    if t - start >= MIN_PAUSE && rising != Some(true) {
                        let mut rates = [None; 3];
                        for c in circuits {
                            if let Some(consumer) = Consumer::of_circuit(c.unit) {
                                rates[circuit_bit(consumer).trailing_zeros() as usize] = cooling_rate(c, start, t, plan);
                            }
                        }
                        if rates.iter().flatten().count() >= 2 { history.0.push((t, rates)); }
                    }
                }
                heating = true;
            } else if heating { pause.get_or_insert(t); }
        }
        history
    }

    pub(super) fn ends(&self) -> impl Iterator<Item = i64> + '_ { self.0.iter().map(|p| p.0) }

    fn recent(&self, mask: u8, t: i64) -> impl Iterator<Item = [f64; 3]> + '_ {
        let end = self.0.partition_point(|p| p.0 <= t);
        self.0[..end].iter().rev().filter_map(move |(_, rates)| {
            let mut shares = [0.; 3];
            for (i, value) in shares.iter_mut().enumerate() {
                if mask & (1 << i) != 0 { *value = rates[i]?; }
            }
            normalise(&mut shares)?;
            Some(shares)
        }).take(HISTORY)
    }

    fn shares(&self, mask: u8, t: i64) -> Option<[f64; 3]> {
        let mut result = [0.; 3];
        for (age, rates) in self.recent(mask, t).enumerate() {
            let weight = (-((age as f64) / HALF_LIFE)).exp2();
            for i in 0..3 { result[i] += rates[i] * weight; }
        }
        normalise(&mut result)?;
        Some(result)
    }
}

pub(super) fn weights(purpose: Consumer, mask: u8, circuits: &[Circuit], pauses: &Pauses, time: i64, plan: &Plan) -> Vec<(Consumer, f64)> {
    let mut mask = mask;
    for circuit in circuits {
        if let Some((flow, _)) = circuit.volume_flow {
            if reading(Some(flow), time, plan) == Some(0.0) {
                if let Some(consumer) = Consumer::of_circuit(circuit.unit) { mask &= !circuit_bit(consumer); }
            }
        }
    }
    if mask == 0 { return vec![(Consumer::Other, 1.0)]; }
    if mask.count_ones() == 1 { return vec![(CIRCUITS[mask.trailing_zeros() as usize], 1.0)]; }
    let measured = hydraulic(purpose, mask, circuits, time, plan);
    let fractions = measured.or_else(|| (purpose == Consumer::Heating).then(|| pauses.shares(mask, time)).flatten());
    CIRCUITS.into_iter().enumerate().filter(|(i, _)| mask & (1 << i) != 0)
        .map(|(i, consumer)| (consumer, fractions.map_or(1.0 / f64::from(mask.count_ones()), |v| v[i]))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graphs::Timing;

    #[test]
    fn flow_and_spread_share_the_electrical_input_in_proportion_to_the_heat_transferred() {
        let plan = Plan::new(&Assignment::default(), Timings::single(Timing { interval: 60, keepalive: 900 }), 180);
        let supply = [(0, Some(40.0))];
        let return1 = [(0, Some(35.0))];
        let return2 = [(0, Some(37.0))];
        let flow1 = [(0, Some(1.0))]; // m³/h
        let flow2 = [(0, Some(50.0))]; // l/min, i.e. 3 m³/h
        let mut circuits = [
            Circuit { unit: Unit::sub(1, 1), state: None, supply: Some(&supply), returning: Some(&return1), volume_flow: Some((&flow1, 1.0)) },
            Circuit { unit: Unit::sub(1, 2), state: None, supply: Some(&supply), returning: Some(&return2), volume_flow: Some((&flow2, 0.06)) },
        ];
        assert_eq!(hydraulic(Consumer::Heating, 3, &circuits, 0, &plan).unwrap(), [5.0 / 14.0, 9.0 / 14.0, 0.0]);
        circuits[1].volume_flow = None;
        assert_eq!(hydraulic(Consumer::Heating, 3, &circuits, 0, &plan).unwrap(), [5.0 / 8.0, 3.0 / 8.0, 0.0]);
        assert!(hydraulic(Consumer::Cooling, 3, &circuits, 0, &plan).is_none());
        let no_flow = [(0, Some(0.0))];
        circuits[0].volume_flow = Some((&no_flow, 1.0));
        for purpose in [Consumer::Heating, Consumer::Cooling] {
            assert_eq!(weights(purpose, 3, &circuits, &Pauses::default(), 0, &plan), [(Consumer::Circuit2, 1.0)]);
        }
        circuits[0].returning = None;
        circuits[1].returning = None;
        assert_eq!(weights(Consumer::Heating, 3, &circuits, &Pauses::default(), 0, &plan), [(Consumer::Circuit2, 1.0)]);
        circuits[1].volume_flow = Some((&no_flow, 1.0));
        assert_eq!(weights(Consumer::Heating, 3, &circuits, &Pauses::default(), 0, &plan), [(Consumer::Other, 1.0)]);
    }

    #[test]
    fn only_the_last_twenty_comparable_pauses_before_the_interval_count_with_a_half_life_of_three() {
        let rates = (0..25).map(|t| {
            let first = if t < 5 || t == 24 { 1.0 } else { 0.0 };
            (t, [Some(first), Some(1.0 - first), None])
        });
        let mut pauses = Pauses(rates.collect());
        pauses.0.extend([(25, [None, Some(1.0), Some(1.0)]), (26, [Some(0.0), Some(0.0), None]), (30, [Some(0.0), Some(1.0), None])]);
        assert!(pauses.shares(3, -1).is_none());
        let share = pauses.shares(3, 29).unwrap();
        let total: f64 = (0..20).map(|age| 2f64.powf(-f64::from(age) / 3.0)).sum();
        assert!((share[0] - 1.0 / total).abs() < 1e-9);
        assert!((share[1] - (1.0 - 1.0 / total)).abs() < 1e-9);
    }
}
