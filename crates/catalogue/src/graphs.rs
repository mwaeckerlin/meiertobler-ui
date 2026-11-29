//! Which datapoints the graphs show and the recorder samples.

use crate::{Catalogue, Unit, UnitKind};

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

/// A counter the device splits into several datapoints: `value = Σ datapoint × factor`.
#[derive(Clone, Copy, Debug, PartialEq)]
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

/// Every series the recorder samples for the given enabled units.
pub fn recorded_series(catalogue: &Catalogue, enabled: &[Unit]) -> Vec<Series> {
    let mut series = vec![Series::new(Unit::Controller, OUTDOOR)];
    series.extend(CONTROLLER_STATES.iter().map(|id| Series::new(Unit::Controller, *id)));
    for unit in enabled {
        let ids: Vec<u32> = match unit.kind() {
            UnitKind::Controller => Vec::new(),
            UnitKind::Circuit => [FLOW, RETURN]
                .into_iter()
                .chain(CIRCUIT_SETPOINTS)
                .chain(CIRCUIT_LIMITS)
                .chain(CIRCUIT_STATES)
                .collect(),
            UnitKind::HeatingBuffer | UnitKind::HotWater | UnitKind::CoolingBuffer => vec![TANK_TEMPERATURE],
            UnitKind::Circulation => Vec::new(),
            UnitKind::HeatPump => {
                let mut ids = vec![CONDENSER_IN, CONDENSER_OUT, HEAT_PUMP_HOT_WATER, HOT_WATER_SETPOINT, POWER_ELECTRICAL, POWER_HEATING, ALARM];
                for counter in [Counter::CompressorHours, Counter::CompressorCycles] {
                    ids.extend(counter_parts(catalogue, *unit, counter).into_iter().map(|(id, _)| id));
                }
                ids
            }
        };
        series.extend(ids.into_iter().filter(|id| catalogue.find(*unit, *id).is_some()).map(|id| Series::new(*unit, id)));
    }
    series.retain(|s| catalogue.find(s.unit, s.id).is_some());
    series.dedup();
    series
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
        assert!(keys.contains(&"1007/1/1033".into()));
        assert!(keys.contains(&"3/1/1001".into()));
        assert!(!keys.iter().any(|k| k.starts_with("1/2/")));
        assert!(!keys.contains(&"1007/1/1002".into()));
    }
}
