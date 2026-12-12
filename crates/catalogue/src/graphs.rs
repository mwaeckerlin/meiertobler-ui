//! Which datapoints the graphs show and the recorder samples.

use crate::{Catalogue, Unit};

/// One recorded datapoint of one unit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Series {
    pub unit: Unit,
    pub id: u32,
}

impl Series {
    pub const fn new(unit: Unit, id: u32) -> Series {
        Series { unit, id }
    }

    /// `<unit key>/<id>`, for example `controller/1115` or `1/2/1001`.
    pub fn key(&self) -> String {
        format!("{}/{}", self.unit.key(), self.id)
    }

    pub fn parse(key: &str) -> Option<Series> {
        let (unit, id) = key.rsplit_once('/')?;
        Some(Series { unit: Unit::parse(unit)?, id: id.parse().ok()? })
    }
}

/// A quantity calculated from readings of a single installed part.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum DerivedSeries {
    EffectiveHeatingTarget(Unit),
    Cop(Unit),
    Meter(Unit, Counter),
}

impl DerivedSeries {
    pub fn of_unit(unit: Unit) -> impl Iterator<Item = Self> {
        match unit.kind() {
            crate::UnitKind::Circuit => [Some(Self::EffectiveHeatingTarget(unit)), None, None],
            crate::UnitKind::HeatPump => [Some(Self::Cop(unit)), Some(Self::Meter(unit, Counter::CompressorHours)), Some(Self::Meter(unit, Counter::CompressorCycles))],
            _ => [None; 3],
        }.into_iter().flatten()
    }

    pub fn parse(key: &str) -> Option<Self> {
        let (unit, _) = key.rsplit_once('/')?;
        Self::of_unit(Unit::parse(unit)?).find(|series| series.key() == key)
    }

    pub fn unit(self) -> Unit {
        match self { Self::EffectiveHeatingTarget(unit) | Self::Cop(unit) | Self::Meter(unit, _) => unit }
    }

    pub fn key(self) -> String {
        let suffix = match self {
            Self::EffectiveHeatingTarget(_) => "effective_heating_target", Self::Cop(_) => "cop",
            Self::Meter(_, Counter::CompressorHours) => "hours", Self::Meter(_, Counter::CompressorCycles) => "cycles",
        };
        format!("{}/{suffix}", self.unit().key())
    }

    pub fn parts(self) -> Vec<Series> {
        let ids = match self {
            Self::EffectiveHeatingTarget(_) => [CIRCUIT_SETPOINTS[0], crate::shift::HEATING],
            Self::Cop(_) => [POWER_HEATING, POWER_ELECTRICAL],
            Self::Meter(unit, counter) => return counter_parts(Catalogue::embedded(), unit, counter)
                .into_iter().map(|(id, _)| Series::new(unit, id)).collect(),
        };
        ids.into_iter().map(|id| Series::new(self.unit(), id)).collect()
    }
}

/// An energy report amount used as a source in a saved dashboard card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReportSeries<'a> {
    pub money: bool,
    pub consumer: &'a str,
}

impl<'a> ReportSeries<'a> {
    pub fn parse(key: &'a str) -> Option<Self> {
        let (unit, consumer) = key.strip_prefix("report/")?.split_once('/')?;
        let money = match unit {
            "chf" => true,
            "kwh" => false,
            _ => return None,
        };
        match consumer {
            "total" | "tariff_high" | "tariff_low" | "tariff_flat" => (),
            "fees" if money => (),
            code => {
                let consumer = crate::energy::Consumer::parse(code)?;
                if !consumer.individual_pump_use() && !consumer.heater() { return None; }
            }
        }
        Some(Self { money, consumer })
    }

    pub fn key(self) -> String {
        let unit = if self.money { "chf" } else { "kwh" };
        format!("report/{unit}/{}", self.consumer)
    }
}

/// How the recorder stores a series, in seconds: it reads every `interval` and stores a value
/// when it differs from the last stored one, and at least every `keepalive`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timing {
    pub interval: i64,
    pub keepalive: i64,
}

impl Timing {
    /// The longest a stored value holds until the next stored sample: the keepalive plus one
    /// interval, since a round may come up to one interval late.
    pub fn hold(&self) -> i64 {
        self.keepalive.max(1) + self.interval.max(1)
    }

    /// Whether the recorder stores `value` read at `t`, after the last stored sample `last` of its
    /// series: a new series, a changed value (`None` is a value too), or an unchanged value whose
    /// next reading could come later than the keepalive after the last stored sample. With the
    /// rounds `spacing` apart, at least an interval, the next one is expected that much later; a
    /// round may take up to twice as long as the one before, so the margin is the spacing beyond the
    /// interval, and the gap stays within `hold`.
    pub fn stores(&self, last: Option<(i64, Option<f64>)>, t: i64, value: Option<f64>, spacing: i64) -> bool {
        let spacing = spacing.max(self.interval);
        match last {
            None => true,
            Some((at, stored)) => stored != value || t + 2 * spacing - self.interval - at > self.keepalive,
        }
    }

    /// The end of the stretch a stored sample at `t` holds: until the next sample `next` when
    /// that comes within `hold`; without a next sample, up to `hold` while `now` is within it,
    /// since the recorder may still store the next one; otherwise one interval, and the rest
    /// is a gap.
    pub fn held_until(&self, t: i64, next: Option<i64>, now: i64) -> i64 {
        match next {
            Some(next) if next - t <= self.hold() => next,
            None if now.saturating_sub(t) <= self.hold() => t + self.hold(),
            _ => t + self.interval.max(1),
        }
    }
}

/// The timings the samples were stored with, each from its time on; the first one also before
/// it, and `fallback` where none is recorded. A sample holds by the timing in effect at its time,
/// so a changed setting does not change how the samples before it read.
#[derive(Clone, Debug, PartialEq)]
pub struct Timings {
    periods: Vec<(i64, Timing)>,
}

impl Timings {
    pub fn new(mut periods: Vec<(i64, Timing)>, fallback: Timing) -> Timings {
        periods.sort_by_key(|p| p.0);
        if periods.is_empty() {
            periods.push((i64::MIN, fallback));
        }
        Timings { periods }
    }

    /// One timing for every sample.
    pub fn single(timing: Timing) -> Timings {
        Timings::new(Vec::new(), timing)
    }

    /// The timing in effect at `t`.
    pub fn at(&self, t: i64) -> Timing {
        let index = self.periods.partition_point(|p| p.0 <= t);
        self.periods[index.saturating_sub(1)].1
    }

    /// `Timing::held_until` with the timing in effect at `t`.
    pub fn held_until(&self, t: i64, next: Option<i64>, now: i64) -> i64 {
        self.at(t).held_until(t, next, now)
    }

    /// The longest hold of any timing: how far before a time a sample may hold into it.
    pub fn longest_hold(&self) -> i64 {
        self.periods.iter().map(|p| p.1.hold()).max().unwrap_or(1)
    }

    /// The earliest time of a sample that may still hold on at `now`: a sample stored later, or
    /// the lack of one, can still change how long it holds.
    pub fn open_from(&self, now: i64) -> i64 {
        let mut open = now;
        for (i, (since, timing)) in self.periods.iter().enumerate() {
            let until = self.periods.get(i + 1).map_or(i64::MAX, |p| p.0);
            let candidate = (*since).max(now.saturating_sub(timing.hold()));
            if candidate < until {
                open = open.min(candidate);
            }
        }
        open
    }
}

/// Minimum, time-weighted average and maximum of one series in one bucket, and the number of
/// stored values in it.
#[derive(Clone, Debug, PartialEq)]
pub struct Bucket {
    pub bucket: i64,
    pub min: Option<f64>,
    pub avg: Option<f64>,
    pub max: Option<f64>,
    pub n: i64,
    pub runs: Vec<CoveredRun>,
}

/// A continuously covered part of a bucket, from start (inclusive) to end (exclusive).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CoveredRun {
    pub start: i64,
    pub end: i64,
    pub min: f64,
    pub avg: f64,
    pub max: f64,
}

#[derive(Default)]
struct BucketValues {
    min: Option<f64>,
    max: Option<f64>,
    weighted: f64,
    seconds: i64,
    count: i64,
    runs: Vec<CoveredRun>,
}

/// The buckets of `length` seconds within `[from, to)` of one series, in time order. Every stored
/// value holds as `Timings::held_until` says, so a bucket without a stored sample gets the value
/// held into it. A bucket exists where a sample is stored or a value holds; one with only missing
/// values has no minimum, average or maximum. `samples` reach back the longest hold before `from`
/// and up to `now` or the longest hold after `to`, so every value holding into the range is known.
pub fn buckets(samples: &[(i64, Option<f64>)], timings: &Timings, length: i64, from: i64, to: i64, now: i64) -> Vec<Bucket> {
    let start = |t: i64| t - t.rem_euclid(length);
    let mut folded: std::collections::BTreeMap<i64, BucketValues> = std::collections::BTreeMap::new();
    for (i, (t, value)) in samples.iter().enumerate() {
        if *t >= to {
            break;
        }
        if *t >= from {
            let entry = folded.entry(start(*t)).or_default();
            entry.count += i64::from(value.is_some());
        }
        let Some(v) = value else { continue };
        // a value still holding counts up to the present, at least its own interval
        let own = *t + timings.at(*t).interval.max(1);
        let end = timings.held_until(*t, samples.get(i + 1).map(|s| s.0), now).min(to).min(now.max(own));
        let mut at = (*t).max(from);
        while at < end {
            let bucket = start(at);
            let until = (bucket + length).min(end);
            let entry = folded.entry(bucket).or_default();
            entry.min = Some(entry.min.map_or(*v, |m| m.min(*v)));
            entry.max = Some(entry.max.map_or(*v, |m| m.max(*v)));
            entry.weighted += v * (until - at) as f64;
            entry.seconds += until - at;
            if let Some(run) = entry.runs.last_mut().filter(|run| run.end == at) {
                run.min = run.min.min(*v);
                run.max = run.max.max(*v);
                run.avg += (*v - run.avg) * ((until - at) as f64 / (until - run.start) as f64);
                run.end = until;
            } else {
                entry.runs.push(CoveredRun { start: at, end: until, min: *v, avg: *v, max: *v });
            }
            at = until;
        }
    }
    folded
        .into_iter()
        .map(|(bucket, b)| Bucket { bucket, min: b.min, avg: (b.seconds > 0).then(|| b.weighted / b.seconds as f64), max: b.max, n: b.count, runs: b.runs })
        .collect()
}

/// The points of one series within `[from, to]` for a chart, the same as when every reading was
/// stored: each stored value once per interval from its sample on, for as long as it holds and
/// up to the present; a missing value is one point without value. `samples` reach back the
/// longest hold before `from` and the longest hold after `to`.
pub fn held_points(samples: &[(i64, Option<f64>)], timings: &Timings, from: i64, to: i64, now: i64) -> Vec<(i64, Option<f64>)> {
    let mut points: Vec<(i64, Option<f64>)> = Vec::new();
    for (i, (t, value)) in samples.iter().enumerate() {
        if *t > to {
            break;
        }
        let interval = timings.at(*t).interval.max(1);
        let end = match value {
            Some(_) => timings.held_until(*t, samples.get(i + 1).map(|s| s.0), now).min(now.saturating_add(1)).max(*t + 1),
            None => *t + 1,
        };
        // the first reading time of this sample at or after `from`
        let mut at = if *t >= from { *t } else { *t + (from - *t + interval - 1) / interval * interval };
        while at < end && at <= to {
            points.push((at, *value));
            at += interval;
        }
        // A silent recorder has no stored null. Mark where the last valid reading expired,
        // before the next observation, even when the display later reduces the point count.
        if value.is_some() && end >= from && end <= to && samples.get(i + 1).is_some_and(|s| end < s.0) {
            points.push((end, None));
        }
    }
    points
}

/// Outdoor temperature on the controller.
pub const OUTDOOR: u32 = 1115;
/// Controller states shown on the state timeline.
pub const CONTROLLER_STATES: [u32; 3] = [1106, 2053, 2703];
/// Controller fault inputs shown as the current alarm.
pub const CONTROLLER_FAULTS: [u32; 3] = [1004, 1005, 1006];
/// Circuit flow and return temperature.
pub const FLOW: u32 = 1001;
pub const RETURN: u32 = 1002;
/// Circuit room setpoints and flow temperature limits drawn with the circuit temperatures.
pub const CIRCUIT_SETPOINTS: [u32; 2] = [5201, 5202];
pub const CIRCUIT_LIMITS: [u32; 4] = [5222, 5223, 5224, 5225];
/// Circuit states shown on the state timeline.
pub const CIRCUIT_STATES: [u32; 3] = [5003, 5004, 5009];
/// What the tile of each circuit shows: the current state, the operating mode status and the
/// shift of the room setpoint for heating.
pub const CIRCUIT_STATUS: [u32; 3] = [5003, 5005, crate::shift::HEATING];
/// Buffer and hot water temperatures (subsystems 2, 3, 4).
pub const TANK_TEMPERATURE: u32 = 1001;
/// Heat pump condenser inlet and outlet, hot water, hot water setpoint.
pub const CONDENSER_IN: u32 = 1008;
pub const CONDENSER_OUT: u32 = 1009;
pub const HEAT_PUMP_HOT_WATER: u32 = 1021;
pub const HOT_WATER_SETPOINT: u32 = 1131;
/// Heat pump electrical and heating power in whole kW.
pub const POWER_ELECTRICAL: u32 = 1049;
pub const POWER_HEATING: u32 = 1050;
/// Heat pump alarm.
pub const ALARM: u32 = 1168;
/// Heat pump status of the models 1004 and 1008: heating, pool, hot water, cooling, defrosting.
pub const HEAT_PUMP_STATUS: u32 = 1154;
/// Panasonic 1007 operating mode; the catalogue does not define its numeric codes.
pub const HEAT_PUMP_MODE: u32 = 1114;
/// Current state of a circuit: standby, heating, cooling.
pub const CIRCUIT_STATE: u32 = 5003;
/// «Schwimmbad-Temperatursensor vorhanden» of a circuit: the energy costs detect the pool circuit by it.
pub const POOL_SENSOR: u32 = 5804;
/// State of the immersion heater of the heating buffer and of the hot water tank.
pub const HEATER_BUFFER: (Unit, u32) = (Unit::sub(2, 1), 3191);
pub const HEATER_HOT_WATER: (Unit, u32) = (Unit::sub(3, 1), 4191);

/// A counter the device splits into several datapoints: `value = Σ datapoint × factor`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Counter {
    CompressorHours,
    CompressorCycles,
}

/// The datapoints and factors that make up a counter on one heat pump model; the factor is the
/// scale the catalogue derives from the unit label (h*1000, n*10’000), 1 where it has none.
pub fn counter_parts(catalogue: &Catalogue, unit: Unit, counter: Counter) -> Vec<(u32, f64)> {
    let (single, split): (u32, &[u32]) = match counter {
        Counter::CompressorHours => (1033, &[1034, 1035, 1036]),
        Counter::CompressorCycles => (1038, &[1039, 1040]),
    };
    if catalogue.find(unit, single).is_some() {
        return vec![(single, 1.0)];
    }
    split
        .iter()
        .filter_map(|id| catalogue.find(unit, *id).map(|dp| (*id, dp.scale.unwrap_or(1.0))))
        .collect()
}

/// Combines the parts of a counter; `None` unless every part has a value.
pub fn counter_value(parts: &[(u32, f64)], value_of: impl Fn(u32) -> Option<f64>) -> Option<f64> {
    if parts.is_empty() {
        return None;
    }
    parts.iter().map(|(id, factor)| value_of(*id).map(|v| v * factor)).sum()
}

/// Every readable catalogue datapoint of the controller and enabled units.
pub fn recorded_series(catalogue: &Catalogue, enabled: &[Unit]) -> Vec<Series> {
    let mut seen = std::collections::BTreeSet::new();
    std::iter::once(Unit::Controller)
        .chain(enabled.iter().copied())
        .flat_map(|unit| catalogue.datapoints_of(unit).map(move |point| Series::new(unit, point.id)))
        .filter(|series| seen.insert(*series))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_round_trip() {
        let s = Series::new(Unit::sub(1, 2), 1001);
        assert_eq!(s.key(), "1/2/1001");
        assert_eq!(Series::parse("1/2/1001"), Some(s));
        assert_eq!(Series::parse("controller/1115"), Some(Series::new(Unit::Controller, 1115)));
        assert_eq!(Series::parse("1/x/1"), None);
    }

    #[test]
    fn counters_per_model() {
        let c = Catalogue::embedded();
        let aggregate = DerivedSeries::parse("1002/1/hours").unwrap();
        assert_eq!(aggregate.parts().iter().map(Series::key).collect::<Vec<_>>(), ["1002/1/1034", "1002/1/1036"]);
        assert_eq!(aggregate.key(), "1002/1/hours");
        assert!(DerivedSeries::parse("1/1/hours").is_none());
        assert_eq!(counter_parts(c, Unit::sub(1007, 1), Counter::CompressorHours), vec![(1033, 1.0)]);
        assert_eq!(counter_parts(c, Unit::sub(1002, 1), Counter::CompressorHours), vec![(1034, 1.0), (1036, 1000.0)]);
        assert_eq!(counter_parts(c, Unit::sub(1005, 1), Counter::CompressorHours), vec![(1034, 1.0), (1035, 100.0)]);
        assert_eq!(counter_parts(c, Unit::sub(1009, 1), Counter::CompressorCycles), vec![(1039, 1.0), (1040, 10000.0)]);
        assert_eq!(counter_parts(c, Unit::sub(1005, 1), Counter::CompressorCycles), vec![]);
        let parts = counter_parts(c, Unit::sub(1002, 1), Counter::CompressorHours);
        assert_eq!(counter_value(&parts, |id| Some(if id == 1034 { 254.0 } else { 1.0 })), Some(1254.0));
        assert_eq!(counter_value(&parts, |id| (id == 1034).then_some(1.0)), None);
    }

    #[test]
    fn recorded_series_follow_enabled_units() {
        let c = Catalogue::embedded();
        let series = recorded_series(c, &[Unit::sub(1, 1), Unit::sub(1007, 1), Unit::sub(3, 1)]);
        let keys: Vec<String> = series.iter().map(Series::key).collect();
        assert!(keys.contains(&"controller/1115".into()));
        assert!(keys.contains(&"1/1/5224".into()));
        for id in ["1001", "1002", "5003", "5804"] {
            assert!(keys.contains(&format!("1/1/{id}")), "the energy costs read 1/1/{id}");
        }
        assert!(keys.contains(&"1007/1/1033".into()));
        assert!(keys.contains(&"1007/1/1114".into()), "the documented Panasonic operating mode is recorded as its numeric code");
        assert!(keys.contains(&"3/1/1001".into()));
        assert!(keys.contains(&"3/1/4191".into()), "the hot water heater feeds the energy costs");
        assert!(!keys.contains(&"1007/1/1154".into()), "model 1007 has no status 1154");
        assert!(recorded_series(c, &[Unit::sub(1004, 2)]).contains(&Series::new(Unit::sub(1004, 2), HEAT_PUMP_STATUS)));
        assert!(!recorded_series(c, &[Unit::sub(1004, 2)]).contains(&Series::new(Unit::sub(1004, 2), HEAT_PUMP_MODE)), "the recorder reads only the modes documented for that model");
        assert!(!keys.iter().any(|k| k.starts_with("1/2/")));
        assert!(!keys.contains(&"1007/1/1002".into()));
        assert!(keys.contains(&"1007/1/1026".into()), "the heat pump setpoint is recorded");
        assert!(keys.contains(&"1/1/5005".into()), "the circuit operating-mode status is recorded");
        assert!(keys.contains(&"1/1/5203".into()), "the writable room-temperature shift is read and recorded");
        let mut extended = c.clone();
        let mut additional = c.find(Unit::sub(1007, 1), HEAT_PUMP_MODE).expect("documented operating mode").clone();
        additional.id = 64999;
        extended.datapoints.push(additional);
        let all = recorded_series(&extended, &[Unit::Controller, Unit::sub(1007, 1), Unit::sub(1007, 1)]);
        assert_eq!(all.iter().filter(|s| **s == Series::new(Unit::sub(1007, 1), 64999)).count(), 1, "an added catalogue point is recorded once without a separate selection change");
    }

    #[test]
    fn a_stored_value_holds_until_the_next_one_within_keepalive_and_one_interval() {
        let timing = Timing { interval: 60, keepalive: 900 };
        assert_eq!(timing.hold(), 960);
        assert_eq!(timing.held_until(0, Some(960), i64::MAX), 960, "the next sample within the hold");
        assert_eq!(timing.held_until(0, Some(961), i64::MAX), 60, "a longer silence is a gap after one interval");
        assert_eq!(timing.held_until(0, None, 500), 960, "the recorder may still store the next sample");
        assert_eq!(timing.held_until(0, None, 961), 60, "the recorder stopped");
        let stored = Some((0, Some(1.0)));
        assert!(timing.stores(None, 0, Some(1.0), 60), "a new series");
        assert!(!timing.stores(stored, 840, Some(1.0), 60), "the next reading at 900 is within the keepalive");
        assert!(timing.stores(stored, 900, Some(1.0), 60), "the keepalive");
        assert!(timing.stores(stored, 600, Some(1.0), 400), "rounds 400 s apart: the next one would come too late");
        assert!(timing.stores(stored, 60, None, 60), "a missing value is a change");
        // 1 from 0, 3 from 900 on, the present at 1500; buckets of five minutes
        let timings = Timings::single(timing);
        let samples = [(0, Some(1.0)), (900, Some(3.0))];
        let b = buckets(&samples, &timings, 300, 0, 1800, 1500);
        let found: Vec<(i64, Option<f64>, i64)> = b.iter().map(|b| (b.bucket, b.avg, b.n)).collect();
        assert_eq!(found, vec![(0, Some(1.0), 1), (300, Some(1.0), 0), (600, Some(1.0), 0), (900, Some(3.0), 1), (1200, Some(3.0), 0)], "held values fill the buckets up to the present");
        // the chart gets a point every interval, as when every reading was stored
        let points = held_points(&samples, &timings, 600, 1800, 1500);
        let expected: Vec<(i64, Option<f64>)> = (600..=1500).step_by(60).map(|t| (t, Some(if t < 900 { 1.0 } else { 3.0 }))).collect();
        assert_eq!(points, expected);
        assert_eq!(held_points(&[(0, Some(1.0)), (2000, Some(3.0))], &timings, 0, 2000, 5000), vec![(0, Some(1.0)), (60, None), (2000, Some(3.0))], "a gap after one interval");
        // a changed keepalive applies to the samples stored after it
        let changed = Timings::new(vec![(0, timing), (1000, Timing { interval: 60, keepalive: 60 })], timing);
        assert_eq!((changed.at(999).hold(), changed.at(1000).hold(), changed.longest_hold()), (960, 120, 960));
        assert_eq!(changed.held_until(500, Some(1400), i64::MAX), 1400, "a sample before the change holds by the timing of its time");
        assert_eq!(changed.held_until(1100, Some(1400), i64::MAX), 1160);
        assert_eq!(changed.open_from(1050), 90, "the samples before the change may still hold on for 960 s");
        assert_eq!(changed.open_from(1500), 540);
        assert_eq!(changed.open_from(2000), 1880, "once the old hold has passed, the samples of the last 120 s");
    }

    #[test]
    fn a_faster_recording_preserves_the_old_cadence_and_the_real_gaps() {
        let old = Timing { interval: 300, keepalive: 300 };
        let fast = Timing { interval: 3, keepalive: 3 };
        let timings = Timings::new(vec![(0, old), (600, fast)], old);
        let samples = [(0, Some(1.0)), (300, Some(2.0)), (600, Some(3.0)), (603, Some(3.0)), (620, Some(4.0)), (623, None), (626, Some(5.0))];
        let points = held_points(&samples, &timings, 0, 626, 626);
        assert_eq!(points.iter().filter_map(|(t, v)| v.is_none().then_some(*t)).collect::<Vec<_>>(), [606, 623]);
        let bucket = &buckets(&samples, &timings, 900, 0, 629, 629)[0];
        assert_eq!(bucket.runs.iter().map(|r| (r.start, r.end, r.min, r.max)).collect::<Vec<_>>(),
                   [(0, 606, 1.0, 3.0), (620, 623, 4.0, 4.0), (626, 629, 5.0, 5.0)]);
        assert!((bucket.runs[0].avg - (300.0 + 600.0 + 18.0) / 606.0).abs() < 1e-9);
    }
}
