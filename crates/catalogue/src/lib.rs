//! The SmartGuard 2.0 datapoint catalogue, its addressing, the validation of
//! a value before it is written and the interpretation of a value read back.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::OnceLock;

pub mod circuit_model;
pub mod climate;
pub mod energy;
pub mod circuit_label;
pub mod graphs;
pub mod levels;
pub mod network_operator;
pub mod projection;
pub mod shift;
pub mod tariffs;

/// The file as copied from the manufacturer document; see README.md beside it.
pub const SOURCE: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/datapoints.json"));

/// The value a temperature sensor reports when it is not connected.
pub const SENSOR_MISSING: f64 = -273.15;

/// The device type of every SmartGuard 2.0 controller, the first path segment after `/api/v1/`.
pub const DEVICE_TYPE: u32 = 1001;

/// Controller datapoint that names the heat pump subsystem of the installation.
pub const HEAT_PUMP_IDENTIFICATION: u32 = 1101;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DataType {
    Integer,
    Decimal,
    Boolean,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Access {
    R,
    RW,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Datapoint {
    pub scope: String,
    pub subsystem: Option<u32>,
    pub instances: String,
    pub path: String,
    pub id: u32,
    pub name: String,
    #[serde(rename = "type")]
    pub data_type: DataType,
    pub unit: Option<String>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub scale: Option<f64>,
    pub values_raw: Option<String>,
    #[serde(rename = "enum")]
    pub labels: Option<BTreeMap<String, String>>,
    pub access: Access,
    pub page: u32,
    pub remarks: Option<String>,
}

impl Datapoint {
    pub fn writable(&self) -> bool {
        self.access == Access::RW
    }

    /// The label of an enum value, `None` for a datapoint without labels or an unknown value.
    pub fn label(&self, value: i64) -> Option<&str> {
        self.labels.as_ref()?.get(&value.to_string()).map(String::as_str)
    }

    /// The enum values in ascending numeric order.
    pub fn options(&self) -> Vec<(i64, &str)> {
        let mut options: Vec<(i64, &str)> = self
            .labels
            .iter()
            .flatten()
            .filter_map(|(key, label)| key.parse().ok().map(|k| (k, label.as_str())))
            .collect();
        options.sort_by_key(|(key, _)| *key);
        options
    }

    /// The instance range the document gives, `1..=1` for a single instance and the controller.
    pub fn instance_range(&self) -> std::ops::RangeInclusive<u32> {
        match self.instances.split_once("..") {
            Some((low, high)) => low.trim().parse().unwrap_or(1)..=high.trim().parse().unwrap_or(1),
            None => 1..=self.instances.trim().parse().unwrap_or(1),
        }
    }

    pub fn belongs_to(&self, unit: Unit) -> bool {
        match unit {
            Unit::Controller => self.subsystem.is_none(),
            Unit::Sub { subsystem, instance } => {
                self.subsystem == Some(subsystem) && self.instance_range().contains(&instance)
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Endpoint {
    pub name: String,
    pub method: String,
    pub path: String,
    pub page: u32,
    pub request: Option<Value>,
    pub response: Option<Value>,
    pub note: Option<String>,
}

/// What a unit is, independent of its number.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnitKind {
    Controller,
    Circuit,
    HeatingBuffer,
    HotWater,
    CoolingBuffer,
    Circulation,
    HeatPump,
}

/// The controller or one instance of a subsystem, the base of every device path.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Unit {
    Controller,
    Sub { subsystem: u32, instance: u32 },
}

impl Unit {
    pub const fn sub(subsystem: u32, instance: u32) -> Unit {
        Unit::Sub { subsystem, instance }
    }

    /// `controller` or `<subsystem>/<instance>`, used in the paths of this service.
    pub fn key(&self) -> String {
        match self {
            Unit::Controller => "controller".into(),
            Unit::Sub { subsystem, instance } => format!("{subsystem}/{instance}"),
        }
    }

    pub fn parse(key: &str) -> Option<Unit> {
        if key == "controller" {
            return Some(Unit::Controller);
        }
        let (subsystem, instance) = key.split_once('/')?;
        Some(Unit::sub(subsystem.parse().ok()?, instance.parse().ok()?))
    }

    pub fn kind(&self) -> UnitKind {
        match self {
            Unit::Controller => UnitKind::Controller,
            Unit::Sub { subsystem: 1, .. } => UnitKind::Circuit,
            Unit::Sub { subsystem: 2, .. } => UnitKind::HeatingBuffer,
            Unit::Sub { subsystem: 3, .. } => UnitKind::HotWater,
            Unit::Sub { subsystem: 4, .. } => UnitKind::CoolingBuffer,
            Unit::Sub { subsystem: 5, .. } => UnitKind::Circulation,
            Unit::Sub { .. } => UnitKind::HeatPump,
        }
    }

    /// The numbered heating and cooling circuits in the manufacturer's subsystem 1 table.
    pub fn circuit_number(&self) -> Option<u32> {
        match self {
            Unit::Sub { subsystem: 1, instance: instance @ 1..=3 } => Some(40 + 10 * instance),
            _ => None,
        }
    }

    /// The device path below which the datapoints and the configuration of the unit lie.
    pub fn device_base(&self, serial: u64) -> String {
        match self {
            Unit::Controller => format!("/api/v1/{DEVICE_TYPE}/{serial}"),
            Unit::Sub { subsystem, instance } => format!("/api/v1/{DEVICE_TYPE}/{serial}/{subsystem}/{instance}"),
        }
    }

    pub fn datapoint_path(&self, serial: u64, id: u32) -> String {
        format!("{}/datapoints/{id}", self.device_base(serial))
    }

    pub fn config_path(&self, serial: u64) -> String {
        format!("{}/config", self.device_base(serial))
    }
}

/// The units whose number does not depend on the installed heat pump, in the order of the document.
pub const FIXED_UNITS: [Unit; 7] = [
    Unit::sub(1, 1),
    Unit::sub(1, 2),
    Unit::sub(1, 3),
    Unit::sub(2, 1),
    Unit::sub(3, 1),
    Unit::sub(4, 1),
    Unit::sub(5, 1),
];

/// The heat pump cascade instances the document names.
pub const HEAT_PUMP_INSTANCES: std::ops::RangeInclusive<u32> = 1..=9;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Catalogue {
    pub datapoints: Vec<Datapoint>,
    pub endpoints: Vec<Endpoint>,
}

impl Catalogue {
    pub fn from_json(source: &str) -> Result<Catalogue, String> {
        let entries: Vec<Value> = serde_json::from_str(source).map_err(|e| format!("catalogue is no JSON list: {e}"))?;
        let mut catalogue = Catalogue { datapoints: Vec::new(), endpoints: Vec::new() };
        for (position, entry) in entries.into_iter().enumerate() {
            let kind = entry.get("kind").and_then(Value::as_str).unwrap_or_default().to_owned();
            match kind.as_str() {
                "datapoint" => catalogue.datapoints.push(
                    serde_json::from_value(entry).map_err(|e| format!("catalogue entry {position}: {e}"))?,
                ),
                "endpoint" => catalogue.endpoints.push(
                    serde_json::from_value(entry).map_err(|e| format!("catalogue entry {position}: {e}"))?,
                ),
                other => return Err(format!("catalogue entry {position} has the unknown kind «{other}»")),
            }
        }
        Ok(catalogue)
    }

    /// The catalogue built into the program.
    pub fn embedded() -> &'static Catalogue {
        static CATALOGUE: OnceLock<Catalogue> = OnceLock::new();
        CATALOGUE.get_or_init(|| Catalogue::from_json(SOURCE).expect("the embedded catalogue is valid"))
    }

    pub fn datapoints_of(&self, unit: Unit) -> impl Iterator<Item = &Datapoint> {
        self.datapoints.iter().filter(move |dp| dp.belongs_to(unit))
    }

    pub fn find(&self, unit: Unit, id: u32) -> Option<&Datapoint> {
        self.datapoints_of(unit).find(|dp| dp.id == id)
    }

    /// Every heat pump subsystem the document describes, ascending.
    pub fn heat_pump_subsystems(&self) -> Vec<u32> {
        let mut subsystems: Vec<u32> = self.datapoints.iter().filter_map(|dp| dp.subsystem).filter(|s| *s >= 1000).collect();
        subsystems.sort_unstable();
        subsystems.dedup();
        subsystems
    }

    /// The scope name of the document for a subsystem, or of the controller for `None`.
    pub fn scope(&self, subsystem: Option<u32>) -> Option<&str> {
        self.datapoints.iter().find(|dp| dp.subsystem == subsystem).map(|dp| dp.scope.as_str())
    }

    /// Whether the catalogue describes a unit at all.
    pub fn knows(&self, unit: Unit) -> bool {
        self.datapoints_of(unit).next().is_some()
    }
}

/// Why a value is not sent to the device.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum Refusal {
    ReadOnly,
    WrongType { expected: DataType },
    NotFinite,
    BelowMinimum { min: f64 },
    AboveMaximum { max: f64 },
    NotAnOption,
}

/// Checks a value against type, range and enum of the datapoint and returns the JSON value to send.
pub fn validate(dp: &Datapoint, value: &Value) -> Result<Value, Refusal> {
    if !dp.writable() {
        return Err(Refusal::ReadOnly);
    }
    let wrong = Refusal::WrongType { expected: dp.data_type };
    let number = match dp.data_type {
        DataType::Boolean => return value.as_bool().map(Value::Bool).ok_or(wrong),
        DataType::Integer => {
            let integer = value
                .as_i64()
                .or_else(|| value.as_f64().filter(|f| f.fract() == 0.0 && f.abs() < 2f64.powi(53)).map(|f| f as i64))
                .filter(|i| i32::try_from(*i).is_ok())
                .ok_or(wrong)?;
            if dp.labels.is_some() && dp.label(integer).is_none() {
                return Err(Refusal::NotAnOption);
            }
            integer as f64
        }
        DataType::Decimal => {
            let decimal = value.as_f64().ok_or(wrong)?;
            if !decimal.is_finite() {
                return Err(Refusal::NotFinite);
            }
            decimal
        }
    };
    if let Some(min) = dp.min.filter(|min| number < *min) {
        return Err(Refusal::BelowMinimum { min });
    }
    if let Some(max) = dp.max.filter(|max| number > *max) {
        return Err(Refusal::AboveMaximum { max });
    }
    Ok(match dp.data_type {
        DataType::Integer => Value::from(number as i64),
        _ => Value::from(number),
    })
}

/// What the interface has to say about a value beside the value itself: only what the user needs
/// to read the value correctly. A JSON type of the device that differs from the document is read
/// without a note and recorded in the `remarks` of the datapoint and in ARCHITECTURE.md.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "note", rename_all = "snake_case")]
pub enum Note {
    OutOfRange,
    UnknownOption,
}

/// A value read from the device, interpreted against its datapoint.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Reading {
    Value { value: Value, notes: Vec<Note> },
    /// The sensor is not connected (-273.15 °C) or the device sent no value.
    Missing { raw: Value },
    /// The device sent something that cannot stand for this datapoint.
    Invalid { raw: Value },
}

impl Reading {
    pub fn unconnected_sensor(&self) -> bool {
        matches!(self, Self::Missing { raw } if raw.as_f64().is_some_and(is_sensor_missing))
    }

    pub fn number(&self) -> Option<f64> {
        match self {
            Reading::Value { value, .. } => value.as_f64().or_else(|| value.as_bool().map(|b| b as u8 as f64)),
            _ => None,
        }
    }
}

pub fn is_sensor_missing(value: f64) -> bool {
    (value - SENSOR_MISSING).abs() < 0.005
}

/// Interprets the `value` of a device answer; never fails, every case is a state.
pub fn interpret(dp: &Datapoint, raw: &Value) -> Reading {
    let missing = || Reading::Missing { raw: raw.clone() };
    let invalid = || Reading::Invalid { raw: raw.clone() };
    if raw.is_null() {
        return missing();
    }
    if raw.as_f64().is_some_and(is_sensor_missing) {
        return missing();
    }
    let mut notes = Vec::new();
    let value = match dp.data_type {
        DataType::Boolean => match raw {
            Value::Bool(_) => raw.clone(),
            Value::Number(n) if n.as_f64() == Some(0.0) || n.as_f64() == Some(1.0) => Value::Bool(n.as_f64() == Some(1.0)),
            _ => return invalid(),
        },
        // an integer datapoint that the device answers with true or false keeps the boolean, which the
        // interface shows as yes and no, or as the option label of the datapoint
        DataType::Integer => match raw {
            Value::Bool(_) => raw.clone(),
            Value::Number(n) => match n.as_i64() {
                Some(i) => Value::from(i),
                None => match n.as_f64() {
                    Some(f) if f.fract() == 0.0 => Value::from(f as i64),
                    Some(_) => raw.clone(),
                    None => return invalid(),
                },
            },
            _ => return invalid(),
        },
        DataType::Decimal => match raw.as_f64() {
            Some(f) if f.is_finite() => Value::from(f),
            _ => return invalid(),
        },
    };
    if let Some(number) = value.as_f64() {
        if dp.labels.is_some() {
            if dp.label(number as i64).is_none() || number.fract() != 0.0 {
                notes.push(Note::UnknownOption);
            }
        } else if dp.min.is_some_and(|min| number < min) || dp.max.is_some_and(|max| number > max) {
            notes.push(Note::OutOfRange);
        }
    }
    Reading::Value { value, notes }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn catalogue() -> &'static Catalogue {
        Catalogue::embedded()
    }

    fn dp(unit: Unit, id: u32) -> &'static Datapoint {
        catalogue().find(unit, id).unwrap_or_else(|| panic!("{} {id} in the catalogue", unit.key()))
    }

    #[test]
    fn catalogue_holds_the_document() {
        let c = catalogue();
        assert_eq!(c.datapoints.len(), 184);
        assert_eq!(c.endpoints.len(), 14);
        assert_eq!(c.datapoints.iter().filter(|d| d.writable()).count(), 32);
        assert_eq!(c.datapoints.iter().filter(|d| !d.writable()).count(), 152);
        assert_eq!(c.heat_pump_subsystems(), vec![1002, 1003, 1004, 1005, 1007, 1008, 1009]);
        assert_eq!(c.datapoints_of(Unit::Controller).count(), 13);
        assert_eq!(c.datapoints_of(Unit::sub(1, 3)).count(), 29);
        assert_eq!(c.datapoints_of(Unit::sub(1007, 9)).count(), 15);
        assert!(!c.knows(Unit::sub(1007, 10)));
        assert!(!c.knows(Unit::sub(1006, 1)));
    }

    #[test]
    fn unit_paths() {
        assert_eq!(Unit::Controller.datapoint_path(42424242, 1101), "/api/v1/1001/42424242/datapoints/1101");
        assert_eq!(Unit::sub(1007, 1).config_path(51), "/api/v1/1001/51/1007/1/config");
        assert_eq!(Unit::parse("1/2"), Some(Unit::sub(1, 2)));
        assert_eq!(Unit::parse("controller"), Some(Unit::Controller));
        assert_eq!(Unit::parse("1/x"), None);
        assert_eq!(Unit::sub(1007, 1).kind(), UnitKind::HeatPump);
    }

    #[test]
    fn validation_of_each_type() {
        let mode = dp(Unit::sub(1, 1), 5004);
        assert_eq!(validate(mode, &json!(4)), Ok(json!(4)));
        assert_eq!(validate(mode, &json!(6)), Err(Refusal::NotAnOption));
        assert_eq!(validate(mode, &json!(1.5)), Err(Refusal::WrongType { expected: DataType::Integer }));
        assert_eq!(validate(mode, &json!("4")), Err(Refusal::WrongType { expected: DataType::Integer }));
        let room = dp(Unit::sub(1, 1), 5201);
        assert_eq!(validate(room, &json!(21.5)), Ok(json!(21.5)));
        assert_eq!(validate(room, &json!(5)), Ok(json!(5.0)));
        assert_eq!(validate(room, &json!(30)), Ok(json!(30.0)));
        assert_eq!(validate(room, &json!(4.9)), Err(Refusal::BelowMinimum { min: 5.0 }));
        assert_eq!(validate(room, &json!(30.1)), Err(Refusal::AboveMaximum { max: 30.0 }));
        assert_eq!(validate(room, &json!(true)), Err(Refusal::WrongType { expected: DataType::Decimal }));
        let heater = dp(Unit::sub(2, 1), 3106);
        assert_eq!(validate(heater, &json!(true)), Ok(json!(true)));
        assert_eq!(validate(heater, &json!(1)), Err(Refusal::WrongType { expected: DataType::Boolean }));
        assert_eq!(validate(dp(Unit::Controller, 1115), &json!(1)), Err(Refusal::ReadOnly));
        // the document's examples write 2052 as a boolean
        let evu = dp(Unit::Controller, 2052);
        assert_eq!(validate(evu, &json!(true)), Ok(json!(true)));
        assert_eq!(validate(evu, &json!(1)), Err(Refusal::WrongType { expected: DataType::Boolean }));
    }

    #[test]
    fn interpretation_tolerates_the_device() {
        // a boolean on an integer datapoint stays a boolean and carries no note; the recorder stores it as 0 or 1
        let evu = dp(Unit::Controller, 2053);
        assert_eq!(interpret(evu, &json!(false)), Reading::Value { value: json!(false), notes: vec![] });
        assert_eq!(interpret(evu, &json!(true)).number(), Some(1.0));
        assert_eq!(interpret(evu, &json!(false)).number(), Some(0.0));
        let count = dp(Unit::sub(1007, 1), 1114);
        assert_eq!(interpret(count, &json!(true)), Reading::Value { value: json!(true), notes: vec![] });
        assert_eq!(interpret(count, &json!(2)), Reading::Value { value: json!(2), notes: vec![] });
        let fault = dp(Unit::Controller, 1004);
        assert_eq!(interpret(fault, &json!(1)), Reading::Value { value: json!(true), notes: vec![] });
        let ret = dp(Unit::sub(1, 2), 1002);
        assert_eq!(interpret(ret, &json!(-273.15)), Reading::Missing { raw: json!(-273.15) });
        assert_eq!(interpret(ret, &Value::Null), Reading::Missing { raw: Value::Null });
        assert_eq!(interpret(ret, &json!("x")), Reading::Invalid { raw: json!("x") });
        assert_eq!(interpret(ret, &json!(31.2)), Reading::Value { value: json!(31.2), notes: vec![] });
        assert_eq!(interpret(ret, &json!(126)), Reading::Value { value: json!(126.0), notes: vec![Note::OutOfRange] });
        let mode = dp(Unit::Controller, 1106);
        assert_eq!(interpret(mode, &json!(7)), Reading::Value { value: json!(7), notes: vec![Note::UnknownOption] });
        let power = dp(Unit::sub(1007, 1), 1049);
        assert_eq!(interpret(power, &json!(11)), Reading::Value { value: json!(11), notes: vec![] });
        assert_eq!(interpret(power, &json!(11)).number(), Some(11.0));
    }
}
