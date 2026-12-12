//! Energy costs: the tariffs of the household, the electrical energy of the heat pumps split by
//! consumer from the recorded history, and the costs per hour, day, month, year or range.
//!
//! The SmartGuard reports no energy counter, only the electrical power 1049 in whole kilowatts.
//! The energy is that power integrated over time: the recorder stores a value when it changes and
//! at least every keepalive, and every stored value holds as `Timings::held_until` says; a longer
//! silence is a gap. Each stretch is split where the assignment may change, and each part goes to
//! the consumer the heat pump served at its start, by the rules of `assign`.

use crate::graphs::{
    CIRCUIT_STATE, CONDENSER_IN, CONDENSER_OUT, FLOW, RETURN, HEATER_BUFFER, HEATER_HOT_WATER, HEAT_PUMP_HOT_WATER, HEAT_PUMP_STATUS, POWER_ELECTRICAL, POWER_HEATING, TANK_TEMPERATURE,
    Timings,
};
pub use crate::projection::{Context, Method, Projection};
pub use crate::tariffs::{Part, TemplateChoice};
use crate::{Catalogue, FIXED_UNITS, HEAT_PUMP_INSTANCES, Unit, UnitKind};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
mod circuit_weights;

/// End of a completed compressor pause and the circuit supply cooling rates in K/h.
pub type PauseRate = (i64, [Option<f64>; 3]);

/// Length of one stored energy bucket in seconds, the same as the history aggregates.
pub const QUARTER: i64 = 900;
const HOUR: i64 = 3600;
/// Half the window over which the rise of the hot water temperature is measured.
const RISE_HALF_WINDOW: i64 = 300;
/// How far back defrosting looks for the state it interrupts.
const DEFROST_LOOKBACK: i64 = 3600;
/// The value of the status 1154 that means defrosting.
const DEFROSTING: i64 = 10;
/// Most rows of one report; a longer report is refused with its reason.
pub const MAX_REPORT_ROWS: usize = 200_000;
/// Days after now a report may reach: its projection walks every quarter hour up to its end, about
/// 3.5 million for a hundred years; a report ending later is refused with its reason.
pub const MAX_FORECAST_DAYS: i64 = 36_525;
/// Largest stored text of one tariff period; MySQL keeps at most 65535 bytes in a TEXT column.
pub const MAX_PERIOD_BYTES: usize = 60_000;

/// Civil time of Europe/Zurich: CET (UTC+1), and CEST (UTC+2) from the last Sunday of March
/// 01:00 UTC to the last Sunday of October 01:00 UTC, the rule in force since 1996.
pub mod zurich {
    pub const DAY: i64 = 86400;

    /// Days since 1970-01-01 of a date of the Gregorian calendar.
    pub fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
        let y = if month <= 2 { year - 1 } else { year };
        let era = (if y >= 0 { y } else { y - 399 }) / 400;
        let yoe = y - era * 400;
        let m = i64::from(month);
        let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(day) - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146_097 + doe - 719_468
    }

    /// The date of a number of days since 1970-01-01: year, month 1 to 12, day 1 to 31.
    pub fn civil_from_days(days: i64) -> (i64, u32, u32) {
        let z = days + 719_468;
        let era = (if z >= 0 { z } else { z - 146_096 }) / 146_097;
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let y = yoe + era * 400;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
        let month = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
        (if month <= 2 { y + 1 } else { y }, month, day)
    }

    /// 1 for Monday to 7 for Sunday; 1970-01-01 was a Thursday.
    pub fn weekday(days: i64) -> u32 {
        ((days + 3).rem_euclid(7) + 1) as u32
    }

    /// The last Sunday of a month with 31 days, in days since 1970-01-01.
    fn last_sunday(year: i64, month: u32) -> i64 {
        let last = days_from_civil(year, month, 31);
        last - i64::from(weekday(last) % 7)
    }

    /// Seconds east of UTC at a UTC time.
    pub fn offset(utc: i64) -> i64 {
        let (year, _, _) = civil_from_days(utc.div_euclid(DAY));
        let start = last_sunday(year, 3) * DAY + 3600;
        let end = last_sunday(year, 10) * DAY + 3600;
        if utc >= start && utc < end { 7200 } else { 3600 }
    }

    /// The local time of a UTC time, as seconds since 1970-01-01 of the local clock.
    pub fn local(utc: i64) -> i64 {
        utc + offset(utc)
    }

    /// The local date of a UTC time, in days since 1970-01-01.
    pub fn local_day(utc: i64) -> i64 {
        local(utc).div_euclid(DAY)
    }

    /// The UTC time of the local midnight that starts a day; a change of the clock happens at 02:00
    /// or 03:00, so midnight always exists once.
    pub fn midnight(days: i64) -> i64 {
        let winter = days * DAY - 3600;
        if offset(winter) == 3600 { winter } else { days * DAY - 7200 }
    }

    /// How often a local clock time occurs on its day.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Clock {
        Once,
        /// The clock skips it: from 02:00 to 03:00 on the last Sunday of March.
        Missing,
        /// The clock shows it twice: from 03:00 back to 02:00 on the last Sunday of October.
        Twice,
    }

    /// The UTC time at which the local clock of day `days` shows `seconds` after midnight. A time
    /// the clock skips gives the end of the skip (03:00 summer time); a time it shows twice gives
    /// the first of the two.
    pub fn at_clock(days: i64, seconds: i64) -> (i64, Clock) {
        let wall = days * DAY + seconds;
        let (summer, winter) = (wall - 7200, wall - 3600);
        match (local(summer) == wall, local(winter) == wall) {
            (true, true) => (summer, Clock::Twice),
            (true, false) => (summer, Clock::Once),
            (false, true) => (winter, Clock::Once),
            // the skip starts at 01:00 UTC, when the clock jumps from 02:00 to 03:00
            (false, false) => (days * DAY + 3600, Clock::Missing),
        }
    }

    /// Yesterday at the clock time of `now`: the comparison point of «Gestern bis ‹Uhrzeit›».
    pub fn yesterday_at_clock(now: i64) -> (i64, Clock) {
        let wall = local(now);
        at_clock(wall.div_euclid(DAY) - 1, wall.rem_euclid(DAY))
    }

    pub fn days_in_month(year: i64, month: u32) -> i64 {
        let (next_year, next_month) = if month == 12 { (year + 1, 1) } else { (year, month + 1) };
        days_from_civil(next_year, next_month, 1) - days_from_civil(year, month, 1)
    }

    pub fn days_in_year(year: i64) -> i64 {
        days_from_civil(year + 1, 1, 1) - days_from_civil(year, 1, 1)
    }

    /// `YYYY-MM-DD` of the years 1970 to 9999, in days since 1970-01-01.
    pub fn parse_date(text: &str) -> Option<i64> {
        let bytes = text.as_bytes();
        let digits = bytes.iter().enumerate().all(|(i, b)| if i == 4 || i == 7 { *b == b'-' } else { b.is_ascii_digit() });
        if bytes.len() != 10 || !digits {
            return None;
        }
        let year: i64 = text[0..4].parse().ok()?;
        let month: u32 = text[5..7].parse().ok()?;
        let day: u32 = text[8..10].parse().ok()?;
        if !(1970..=9999).contains(&year) || !(1..=12).contains(&month) || day == 0 || i64::from(day) > days_in_month(year, month) {
            return None;
        }
        Some(days_from_civil(year, month, day))
    }

    pub fn format_date(days: i64) -> String {
        let (y, m, d) = civil_from_days(days);
        format!("{y:04}-{m:02}-{d:02}")
    }
}

/// What the electricity is used for. The heat pump serves the heating and cooling circuits, the
/// hot water; `Pool` decodes historical rows, and `Other` is unassigned energy. `Heating` and `Cooling` hold the
/// energy whose circuit is unknown, and the buckets stored before the circuits were consumers.
/// The two immersion heaters are consumers of their own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Consumer {
    /// Heiz-/Kühlkreis 1/1 (50), its heating and its cooling.
    #[serde(rename = "circuit_1_1")]
    Circuit1,
    #[serde(rename = "circuit_1_2")]
    Circuit2,
    #[serde(rename = "circuit_1_3")]
    Circuit3,
    Heating,
    Pool,
    HotWater,
    Cooling,
    /// Additive electricity in older archives without a recipient.
    Other,
    /// Measured system electricity where the pump's recipient was not fully determined.
    PumpTotal,
    HeaterBuffer,
    HeaterHotWater,
}

impl Consumer {
    pub const ALL: [Consumer; 10] = [
        Consumer::Circuit1,
        Consumer::Circuit2,
        Consumer::Circuit3,
        Consumer::Heating,
        Consumer::Pool,
        Consumer::HotWater,
        Consumer::Cooling,
        Consumer::Other,
        Consumer::HeaterBuffer,
        Consumer::HeaterHotWater,
    ];
    pub const HEAT_PUMP: [Consumer; 8] =
        [Consumer::Circuit1, Consumer::Circuit2, Consumer::Circuit3, Consumer::Heating, Consumer::Pool, Consumer::HotWater, Consumer::Cooling, Consumer::PumpTotal];
    /// Concrete recipients whose assigned energy can supply comparisons.
    pub const MEASURED_RECIPIENTS: [Consumer; 4] = [Consumer::Circuit1, Consumer::Circuit2, Consumer::Circuit3, Consumer::HotWater];
    pub(crate) const CIRCUITS: [Consumer; 3] = [Consumer::Circuit1, Consumer::Circuit2, Consumer::Circuit3];

    /// The consumer of a circuit unit `1/1` to `1/3`.
    pub fn of_circuit(unit: Unit) -> Option<Consumer> {
        Consumer::CIRCUITS.into_iter().find(|c| c.circuit() == Some(unit))
    }

    /// The circuit unit of a circuit consumer.
    pub fn circuit(self) -> Option<Unit> {
        match self {
            Consumer::Circuit1 => Some(Unit::sub(1, 1)),
            Consumer::Circuit2 => Some(Unit::sub(1, 2)),
            Consumer::Circuit3 => Some(Unit::sub(1, 3)),
            _ => None,
        }
    }

    /// A destination that could have received heat while the pump's operating mode was unknown.
    pub fn individual_pump_use(self) -> bool {
        self == Self::HotWater || self.circuit().is_some()
    }

    pub fn code(self) -> &'static str {
        match self {
            Consumer::Circuit1 => "circuit_1_1",
            Consumer::Circuit2 => "circuit_1_2",
            Consumer::Circuit3 => "circuit_1_3",
            Consumer::Heating => "heating",
            Consumer::Pool => "pool",
            Consumer::HotWater => "hot_water",
            Consumer::Cooling => "cooling",
            Consumer::Other => EnergyRow::LEGACY_UNASSIGNED_CODE,
            Consumer::PumpTotal => EnergyRow::PUMP_TOTAL_CODE,
            Consumer::HeaterBuffer => "heater_buffer",
            Consumer::HeaterHotWater => "heater_hot_water",
        }
    }

    pub fn parse(code: &str) -> Option<Consumer> {
        Consumer::ALL.into_iter().find(|c| c.code() == code)
    }

    /// An immersion heater: its stored amount is hours switched on, its energy that time its power.
    pub fn heater(self) -> bool {
        matches!(self, Consumer::HeaterBuffer | Consumer::HeaterHotWater)
    }

}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Component {
    pub name: String,
    /// Rp./kWh of a single tariff, or of the high tariff.
    pub price: f64,
    /// Rp./kWh of the low tariff; used only with `time_of_use`.
    #[serde(default)]
    pub price_low: f64,
    /// Whether VAT applies to this component: `Some(true)` with VAT (also where the field is
    /// absent, as for a component entered by hand), `Some(false)` free of VAT, `None` not published
    /// by the utility; it then counts with VAT until the user decides, and the report says so.
    #[serde(default = "with_vat")]
    pub vat: Option<bool>,
    /// The option of the tariff template this line belongs to, by the option's original name: the
    /// option adds this line once and removes it again, whatever the user renamed the line to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub option: Option<String>,
    /// The price the template leaves for the user that this line enters, by its original name: the
    /// energy of a dynamic product or a grid price that changes during the day.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by_hand: Option<String>,
}

fn with_vat() -> Option<bool> {
    Some(true)
}

impl Default for Component {
    /// An empty line entered by hand: with VAT, no price yet.
    fn default() -> Component {
        Component { name: String::new(), price: 0.0, price_low: 0.0, vat: with_vat(), option: None, by_hand: None }
    }
}

/// A stretch of the high tariff: on the weekdays (1 Monday … 7 Sunday), from `from` to `to`, local time.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Window {
    pub days: Vec<u32>,
    pub from: String,
    pub to: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Interval {
    Month,
    Year,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Fee {
    pub name: String,
    /// CHF per month or per year.
    pub amount: f64,
    pub interval: Interval,
}

/// One tariff from its date of validity until the next period starts.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TariffPeriod {
    pub valid_from: String,
    #[serde(default)]
    pub name: String,
    /// High and low tariff by time windows; without it one price applies at every time.
    #[serde(default)]
    pub time_of_use: bool,
    pub components: Vec<Component>,
    #[serde(default)]
    pub high_windows: Vec<Window>,
    /// Dates on which the low tariff applies all day, such as public holidays.
    #[serde(default)]
    pub low_dates: Vec<String>,
    #[serde(default)]
    pub fees: Vec<Fee>,
    pub vat_included: bool,
    pub vat_percent: f64,
    /// The published tariff the period was filled from; without it the user entered it by hand.
    #[serde(default)]
    pub template: Option<TemplateChoice>,
    /// How the period records its lines: `PERIOD_FORMAT` marks every line of an option by `option`,
    /// so a line without it is the user's own whatever its name. A period stored before (absent, 0)
    /// knows the line of a chosen option only by the name the option gave it; `tariffs::upgrade`
    /// marks that line once.
    #[serde(default)]
    pub format: u32,
    /// Only in the editor: the period was just added and still has the date the editor proposed;
    /// never stored or sent.
    #[serde(skip)]
    pub date_proposed: bool,
}

/// The current `TariffPeriod::format`.
pub const PERIOD_FORMAT: u32 = 2;

/// How the fixed fees reach the consumers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum FeeAllocation {
    /// The fees stand in a line of their own and count in the total only.
    None,
    /// Each consumer carries the share of the fees that is its share of the energy.
    Energy,
    /// Each consumer carries a fixed share in percent; the shares add up to 100.
    Fixed { shares: BTreeMap<String, f64> },
}

/// Historical automatic-assignment value, retained for change-log text.
pub const POOL_AUTO: &str = "auto";
/// Historical disabled-assignment value, retained for change-log text.
pub const POOL_NONE: &str = "none";

/// What decides the consumer of the heat pump's energy, where the device does not say it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Assignment {
    /// Outdoor temperatures at which the circuit projection switches to heating or cooling.
    #[serde(default = "default_heat_limit")]
    pub heat_limit: f64,
    #[serde(default = "default_cool_limit")]
    pub cool_limit: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub climate_station: Option<String>,
    /// Retained only to read and preserve older settings; unused by the calculation.
    #[serde(default)]
    pub pool_circuit: Option<String>,
    /// Kelvin per hour the hot water temperature rises at the least while the heat pump heats hot water.
    pub hot_water_rise: f64,
    /// Electrical power in kW of the immersion heater of the heating buffer; without it its energy is not counted.
    #[serde(default)]
    pub heater_buffer_kw: Option<f64>,
    /// Electrical power in kW of the immersion heater of the hot water tank.
    #[serde(default)]
    pub heater_hot_water_kw: Option<f64>,
}

fn default_heat_limit() -> f64 { crate::projection::CircuitInputs::default().heat_limit }
fn default_cool_limit() -> f64 { crate::projection::CircuitInputs::default().cool_limit }

impl Assignment {
    pub fn forecast_inputs(&self) -> crate::projection::CircuitInputs {
        crate::projection::CircuitInputs { heat_limit: self.heat_limit, cool_limit: self.cool_limit, ..Default::default() }
    }
}

impl Default for Assignment {
    fn default() -> Assignment {
        Assignment { heat_limit: default_heat_limit(), cool_limit: default_cool_limit(), climate_station: None, pool_circuit: None, hot_water_rise: 3.0, heater_buffer_kw: None, heater_hot_water_kw: None }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EnergySettings {
    pub periods: Vec<TariffPeriod>,
    pub fee_allocation: FeeAllocation,
    pub assignment: Assignment,
}

impl Default for EnergySettings {
    fn default() -> EnergySettings {
        EnergySettings { periods: Vec::new(), fee_allocation: FeeAllocation::Energy, assignment: Assignment::default() }
    }
}

/// Why a value of the energy settings is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    UnknownClimateStation,
    LimitOrder,
    NotDate,
    OutOfRange,
    NotQuarterHour,
    WindowEmpty,
    Empty,
    TooMany,
    DuplicateDate,
    Shares,
    UnknownConsumer,
    NotCircuit,
    TooLong,
    NoWeekday,
    /// The stored text of one tariff period would exceed `MAX_PERIOD_BYTES`.
    PeriodTooLarge,
}

impl Reason {
    /// The error code the interface sends; the frontend shows the text `error.<code>`.
    pub fn code(self) -> &'static str {
        match self {
            Reason::UnknownClimateStation => "energy_unknown_climate_station",
            Reason::LimitOrder => "energy_limit_order",
            Reason::NotDate => "energy_not_date",
            Reason::OutOfRange => "energy_out_of_range",
            Reason::NotQuarterHour => "energy_not_quarter_hour",
            Reason::WindowEmpty => "energy_window_empty",
            Reason::Empty => "energy_empty",
            Reason::TooMany => "energy_too_many",
            Reason::DuplicateDate => "energy_duplicate_date",
            Reason::Shares => "energy_shares",
            Reason::UnknownConsumer => "energy_unknown_consumer",
            Reason::NotCircuit => "energy_not_circuit",
            Reason::TooLong => "energy_too_long",
            Reason::NoWeekday => "energy_no_weekday",
            Reason::PeriodTooLarge => "energy_period_too_large",
        }
    }
}

/// A refused value: where it stands, why, and the bounds the message names.
#[derive(Clone, Debug, PartialEq)]
pub struct Invalid {
    pub reason: Reason,
    /// The place in the settings, in the form of the change log: `period/2026-01-01/component/1/price`.
    pub field: String,
    pub value: String,
    pub min: String,
    pub max: String,
}

impl std::fmt::Display for Invalid {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {:?} for «{}» (allowed {} to {})", self.field, self.reason, self.value, self.min, self.max)
    }
}

fn invalid(reason: Reason, field: impl Into<String>, value: impl ToString) -> Invalid {
    Invalid { reason, field: field.into(), value: value.to_string(), min: String::new(), max: String::new() }
}

fn number_in(field: String, value: f64, min: f64, max: f64) -> Result<(), Invalid> {
    if value.is_finite() && value >= min && value <= max {
        Ok(())
    } else {
        Err(Invalid { reason: Reason::OutOfRange, field, value: value.to_string(), min: min.to_string(), max: max.to_string() })
    }
}

fn count_at_most(field: String, count: usize, max: usize) -> Result<(), Invalid> {
    if count <= max {
        Ok(())
    } else {
        Err(Invalid { reason: Reason::TooMany, field, value: count.to_string(), min: "0".into(), max: max.to_string() })
    }
}

fn text(field: String, value: &str, required: bool) -> Result<String, Invalid> {
    let value = value.trim().to_owned();
    if required && value.is_empty() {
        return Err(invalid(Reason::Empty, field, ""));
    }
    if value.chars().count() > 100 {
        return Err(Invalid { reason: Reason::TooLong, field, value: value.chars().take(20).collect(), min: "0".into(), max: "100".into() });
    }
    Ok(value)
}

/// Minutes after midnight of `HH:MM` on a quarter hour; `24:00` only as an end.
fn quarter_hour(field: String, value: &str, end: bool) -> Result<u32, Invalid> {
    let b = value.as_bytes();
    let digits = b.len() == 5 && b[2] == b':' && [0, 1, 3, 4].iter().all(|i| b[*i].is_ascii_digit());
    let two = |i: usize| u32::from(b[i] - b'0') * 10 + u32::from(b[i + 1] - b'0');
    match digits.then(|| (two(0), two(3))) {
        Some((h, m)) if m < 60 && m % 15 == 0 && (h < 24 || (end && h == 24 && m == 0)) => Ok(h * 60 + m),
        _ => Err(Invalid { reason: Reason::NotQuarterHour, field, value: value.to_owned(), min: "00:00".into(), max: "24:00".into() }),
    }
}

/// The place of a period in messages and in the change log: its date, or its position where the
/// date is no date.
fn period_key(index: usize, period: &TariffPeriod) -> String {
    match zurich::parse_date(&period.valid_from) {
        Some(_) => format!("period/{}", period.valid_from),
        None => format!("period/#{}", index + 1),
    }
}

/// Checks every value and returns the settings with trimmed texts, the periods in date order and
/// the dates of each period sorted; the first refused value where any is refused.
pub fn validate(settings: EnergySettings) -> Result<EnergySettings, Invalid> {
    validate_all(settings).map_err(|mut refused| refused.remove(0))
}

/// The value of a check, or none with its refusal noted, so the checks go on.
fn noted<T>(refused: &mut Vec<Invalid>, result: Result<T, Invalid>) -> Option<T> {
    result.map_err(|invalid| refused.push(invalid)).ok()
}

/// Checks every value as `validate` does and names every refused one, in the order of the form.
pub fn validate_all(mut settings: EnergySettings) -> Result<EnergySettings, Vec<Invalid>> {
    let mut refused = Vec::new();
    noted(&mut refused, count_at_most("periods".into(), settings.periods.len(), 1000));
    let mut seen = BTreeSet::new();
    for (index, period) in settings.periods.iter_mut().enumerate() {
        let key = period_key(index, period);
        if zurich::parse_date(&period.valid_from).is_none() {
            refused.push(invalid(Reason::NotDate, format!("{key}/valid_from"), &period.valid_from));
        } else if !seen.insert(period.valid_from.clone()) {
            refused.push(invalid(Reason::DuplicateDate, format!("{key}/valid_from"), &period.valid_from));
        }
        if let Some(name) = noted(&mut refused, text(format!("{key}/name"), &period.name, false)) {
            period.name = name;
        }
        // a period stored before option lines carried their option is stored marked from now on
        crate::tariffs::upgrade(period);
        if period.components.is_empty() {
            refused.push(invalid(Reason::Empty, format!("{key}/component"), ""));
        }
        noted(&mut refused, count_at_most(format!("{key}/component"), period.components.len(), 50));
        for (i, component) in period.components.iter_mut().enumerate() {
            let at = format!("{key}/component/{}", i + 1);
            if let Some(name) = noted(&mut refused, text(format!("{at}/name"), &component.name, true)) {
                component.name = name;
            }
            noted(&mut refused, number_in(format!("{at}/price"), component.price, -100.0, 1000.0));
            noted(&mut refused, number_in(format!("{at}/price_low"), component.price_low, -100.0, 1000.0));
            // the original names a line belongs to; an empty one means none
            for identity in [&mut component.option, &mut component.by_hand] {
                *identity = identity.as_deref().map(|text| text.trim().chars().take(200).collect::<String>()).filter(|text| !text.is_empty());
            }
        }
        noted(&mut refused, count_at_most(format!("{key}/window"), period.high_windows.len(), 50));
        if period.time_of_use && period.high_windows.is_empty() {
            refused.push(invalid(Reason::Empty, format!("{key}/window"), ""));
        }
        for (i, window) in period.high_windows.iter_mut().enumerate() {
            let at = format!("{key}/window/{}", i + 1);
            if window.days.is_empty() {
                refused.push(invalid(Reason::NoWeekday, format!("{at}/days"), ""));
            } else if let Some(day) = window.days.iter().find(|d| !(1..=7).contains(*d)) {
                refused.push(Invalid { reason: Reason::OutOfRange, field: format!("{at}/days"), value: day.to_string(), min: "1".into(), max: "7".into() });
            }
            window.days.sort_unstable();
            window.days.dedup();
            let from = noted(&mut refused, quarter_hour(format!("{at}/from"), &window.from, false));
            let to = noted(&mut refused, quarter_hour(format!("{at}/to"), &window.to, true));
            // the order is checked where both times are times
            if let (Some(from), Some(to)) = (from, to) {
                if from >= to {
                    refused.push(Invalid { reason: Reason::WindowEmpty, field: format!("{at}/to"), value: window.to.clone(), min: window.from.clone(), max: "24:00".into() });
                }
            }
        }
        noted(&mut refused, count_at_most(format!("{key}/low_dates"), period.low_dates.len(), 1000));
        for date in &mut period.low_dates {
            *date = date.trim().to_owned();
            if zurich::parse_date(date).is_none() {
                refused.push(invalid(Reason::NotDate, format!("{key}/low_dates"), date.as_str()));
            }
        }
        period.low_dates.sort();
        period.low_dates.dedup();
        noted(&mut refused, count_at_most(format!("{key}/fee"), period.fees.len(), 50));
        for (i, fee) in period.fees.iter_mut().enumerate() {
            let at = format!("{key}/fee/{}", i + 1);
            if let Some(name) = noted(&mut refused, text(format!("{at}/name"), &fee.name, true)) {
                fee.name = name;
            }
            noted(&mut refused, number_in(format!("{at}/amount"), fee.amount, 0.0, 100_000.0));
        }
        noted(&mut refused, number_in(format!("{key}/vat_percent"), period.vat_percent, 0.0, 100.0));
        if let Some(choice) = &mut period.template {
            let at = format!("{key}/template");
            for (field, value, required) in [
                ("data", &mut choice.data, true),
                ("city", &mut choice.city, true),
                ("utility", &mut choice.utility, false),
                ("tariff", &mut choice.tariff, false),
                ("product", &mut choice.product, false),
            ] {
                if let Some(checked) = noted(&mut refused, text(format!("{at}/{field}"), value, required)) {
                    *value = checked;
                }
            }
            noted(&mut refused, count_at_most(format!("{at}/option"), choice.options.len(), 10));
            for (i, option) in choice.options.iter_mut().enumerate() {
                *option = option.trim().chars().take(200).collect::<String>();
                if option.is_empty() {
                    refused.push(invalid(Reason::Empty, format!("{at}/option/{}", i + 1), ""));
                }
            }
            if choice.source.chars().count() > 1000 {
                refused.push(Invalid { reason: Reason::TooLong, field: format!("{at}/source"), value: choice.source.chars().take(20).collect(), min: "0".into(), max: "1000".into() });
            }
        }
        let bytes = serde_json::to_string(&*period).map(|s| s.len()).unwrap_or(usize::MAX);
        if bytes > MAX_PERIOD_BYTES {
            refused.push(Invalid { reason: Reason::PeriodTooLarge, field: key, value: bytes.to_string(), min: "0".into(), max: MAX_PERIOD_BYTES.to_string() });
        }
    }
    settings.periods.sort_by(|a, b| a.valid_from.cmp(&b.valid_from));
    if let FeeAllocation::Fixed { shares } = &settings.fee_allocation {
        for (code, share) in shares {
            if Consumer::parse(code).is_none() {
                refused.push(invalid(Reason::UnknownConsumer, format!("fee_share/{code}"), code));
            } else {
                noted(&mut refused, number_in(format!("fee_share/{code}"), *share, 0.0, 100.0));
            }
        }
        let sum: f64 = shares.values().sum();
        if (sum - 100.0).abs() > 0.01 {
            refused.push(Invalid { reason: Reason::Shares, field: "fee_allocation".into(), value: format!("{sum}"), min: "100".into(), max: "100".into() });
        }
    }
    let assignment = &mut settings.assignment;
    noted(&mut refused, number_in("assignment/heat_limit".into(), assignment.heat_limit, -50.0, 60.0));
    noted(&mut refused, number_in("assignment/cool_limit".into(), assignment.cool_limit, -50.0, 60.0));
    if assignment.heat_limit >= assignment.cool_limit {
        refused.push(invalid(Reason::LimitOrder, "assignment/cool_limit", assignment.cool_limit));
    }
    if let Some(name) = &assignment.climate_station && crate::climate::normals(name).is_none() {
        refused.push(Invalid { reason: Reason::UnknownClimateStation, field: "assignment/climate_station".into(), value: name.clone(), min: String::new(), max: String::new() });
    }
    noted(&mut refused, number_in("assignment/hot_water_rise".into(), assignment.hot_water_rise, 0.5, 100.0));
    for (field, power) in [("assignment/heater_buffer_kw", assignment.heater_buffer_kw), ("assignment/heater_hot_water_kw", assignment.heater_hot_water_kw)] {
        if let Some(kw) = power {
            noted(&mut refused, number_in(field.into(), kw, 0.1, 100.0));
        }
    }
    if refused.is_empty() { Ok(settings) } else { Err(refused) }
}

/// A value of a draft that another save changed as well: its place in the form of the change log
/// (`period/2026-01-01/fee/1/amount`), the value of the draft and the stored value, which the
/// merged settings hold; null where that side removed it.
#[derive(Clone, Debug, PartialEq)]
pub struct MergeConflict {
    pub field: String,
    pub mine: Value,
    pub theirs: Value,
}

/// The values both sides changed differently, and the places among them where the user chose
/// his own value.
struct Conflicts<'a> {
    list: Vec<MergeConflict>,
    mine_wins: &'a BTreeSet<String>,
}

/// Carries a draft (`mine`) over to settings another save stored meanwhile (`theirs`), both made
/// from `base`: a value only one side changed takes that side, a value both changed alike stays,
/// and a value both changed differently is named and takes the value of the user where its place
/// stands in `mine_wins`, else `theirs`; nothing is decided for the user without his choice. Periods are matched by their
/// date, so an added, removed or re-dated period stays what it is; the other lists match by
/// position, and an entry one side appended or removed stays appended or removed where the other
/// side left the rest of the list as it was.
pub fn merge(base: &EnergySettings, mine: &EnergySettings, theirs: &EnergySettings, mine_wins: &BTreeSet<String>) -> (Value, Vec<MergeConflict>) {
    let json = |s: &EnergySettings| serde_json::to_value(s).unwrap_or(Value::Null);
    let mut conflicts = Conflicts { list: Vec::new(), mine_wins };
    let merged = merge_values(&json(base), &json(mine), &json(theirs), &mut Vec::new(), &mut conflicts);
    (merged, conflicts.list)
}

/// The place of a path of the JSON of the settings as the change log names it.
fn place(path: &[String]) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut parts = path.iter().peekable();
    while let Some(part) = parts.next() {
        match part.as_str() {
            "components" | "high_windows" | "fees" => {
                let name = match part.as_str() {
                    "components" => "component",
                    "high_windows" => "window",
                    _ => "fee",
                };
                match parts.next().and_then(|n| n.parse::<usize>().ok()) {
                    Some(index) => out.push(format!("{name}/{}", index + 1)),
                    None => out.push(name.to_owned()),
                }
            }
            "fee_allocation" => {
                // the shares by consumer are their own places; the way of the allocation is one
                if parts.next().map(String::as_str) == Some("shares") {
                    if let Some(code) = parts.next() {
                        out.push(format!("fee_share/{code}"));
                        continue;
                    }
                }
                out.push("fee_allocation".to_owned());
                break;
            }
            other => out.push(other.to_owned()),
        }
    }
    out.join("/")
}

fn conflict(path: &[String], mine: &Value, theirs: &Value, conflicts: &mut Conflicts) -> Value {
    let field = place(path);
    let chosen = if conflicts.mine_wins.contains(&field) { mine.clone() } else { theirs.clone() };
    conflicts.list.push(MergeConflict { field, mine: mine.clone(), theirs: theirs.clone() });
    chosen
}

fn merge_values(base: &Value, mine: &Value, theirs: &Value, path: &mut Vec<String>, conflicts: &mut Conflicts) -> Value {
    if mine == base || mine == theirs {
        return theirs.clone();
    }
    if theirs == base {
        return mine.clone();
    }
    match (base, mine, theirs) {
        (Value::Object(b), Value::Object(m), Value::Object(t)) => {
            let keys: BTreeSet<&String> = b.keys().chain(m.keys()).chain(t.keys()).collect();
            let mut out = serde_json::Map::new();
            for key in keys {
                let pick = |v: &serde_json::Map<String, Value>| v.get(key).cloned().unwrap_or(Value::Null);
                let merged = if key.as_str() == "periods" && path.is_empty() {
                    merge_periods(&pick(b), &pick(m), &pick(t), conflicts)
                } else {
                    path.push(key.clone());
                    let merged = merge_values(&pick(b), &pick(m), &pick(t), path, conflicts);
                    path.pop();
                    merged
                };
                // a removed key stays as null, which an optional field reads as none
                out.insert(key.clone(), merged);
            }
            Value::Object(out)
        }
        (Value::Array(b), Value::Array(m), Value::Array(t)) if m.len() >= b.len() && t.len() >= b.len() => {
            // the entries both started from item by item, then what each side appended
            let mut out: Vec<Value> = (0..b.len())
                .map(|i| {
                    path.push(i.to_string());
                    let merged = merge_values(&b[i], &m[i], &t[i], path, conflicts);
                    path.pop();
                    merged
                })
                .collect();
            out.extend(t[b.len()..].iter().cloned());
            out.extend(m[b.len()..].iter().filter(|added| !t[b.len()..].contains(added)).cloned());
            Value::Array(out)
        }
        // one side removed entries and changed nothing else; the other side kept the length
        (Value::Array(b), Value::Array(m), Value::Array(t)) if t.len() == b.len() && m.len() < b.len() && removed_only(b, m) => {
            Value::Array(without_removed(b, m, t, path, conflicts, true))
        }
        (Value::Array(b), Value::Array(m), Value::Array(t)) if m.len() == b.len() && t.len() < b.len() && removed_only(b, t) => {
            Value::Array(without_removed(b, t, m, path, conflicts, false))
        }
        _ => conflict(path, mine, theirs, conflicts),
    }
}

/// The list of `other` (of the length of `base`) without the entries `removing` left out of
/// `base`: an entry `other` left as it was goes, one `other` changed stays and is named.
/// `removing_is_mine` says which side removed, for the value named.
fn without_removed(base: &[Value], removing: &[Value], other: &[Value], path: &mut Vec<String>, conflicts: &mut Conflicts, removing_is_mine: bool) -> Vec<Value> {
    let mut out = Vec::new();
    let mut kept = removing.iter().peekable();
    for (i, (old, new)) in base.iter().zip(other).enumerate() {
        if kept.peek() == Some(&old) {
            kept.next();
            out.push(new.clone());
        } else if new == old {
            // removed by one side, left as it was by the other: it goes
        } else {
            path.push(i.to_string());
            // removed by one side, changed by the other: the choice of the user decides
            let chosen = if removing_is_mine { conflict(path, &Value::Null, new, conflicts) } else { conflict(path, new, &Value::Null, conflicts) };
            if !chosen.is_null() {
                out.push(chosen);
            }
            path.pop();
        }
    }
    out
}

/// Whether `shorter` is `list` with entries left out, in order.
fn removed_only(list: &[Value], shorter: &[Value]) -> bool {
    let mut rest = list.iter();
    shorter.iter().all(|kept| rest.any(|entry| entry == kept))
}

/// The periods by their date: one in all three merges field by field, one only a side added is
/// added, one a side removed goes where the other side left it as it was.
fn merge_periods(base: &Value, mine: &Value, theirs: &Value, conflicts: &mut Conflicts) -> Value {
    let by_date = |list: &Value| -> BTreeMap<String, Value> {
        list.as_array()
            .into_iter()
            .flatten()
            .enumerate()
            .map(|(i, period)| (period.get("valid_from").and_then(Value::as_str).map_or_else(|| format!("#{}", i + 1), str::to_owned), period.clone()))
            .collect()
    };
    let (b, m, t) = (by_date(base), by_date(mine), by_date(theirs));
    let dates: BTreeSet<&String> = b.keys().chain(m.keys()).chain(t.keys()).collect();
    let mut out = Vec::new();
    for date in dates {
        let key = format!("period/{date}");
        let merged = match (b.get(date), m.get(date), t.get(date)) {
            (Some(b), Some(m), Some(t)) => Some(merge_values(b, m, t, &mut vec![key], conflicts)),
            // removed by one side: gone where the other side left it as it was
            (Some(b), Some(m), None) if m == b => None,
            (Some(b), None, Some(t)) if t == b => None,
            (Some(_), Some(m), None) => Some(conflict(&[key], m, &Value::Null, conflicts)).filter(|v| !v.is_null()),
            (Some(_), None, Some(t)) => Some(conflict(&[key], &Value::Null, t, conflicts)).filter(|v| !v.is_null()),
            (Some(_), None, None) => None,
            // added by one side, or by both
            (None, Some(m), None) => Some(m.clone()),
            (None, None, Some(t)) => Some(t.clone()),
            (None, Some(m), Some(t)) if m == t => Some(t.clone()),
            (None, Some(m), Some(t)) => Some(conflict(&[key], m, t, conflicts)),
            (None, None, None) => None,
        };
        out.extend(merged);
    }
    Value::Array(out)
}

/// Every value of the settings by its place, the form the change log names a change by.
pub fn flatten(settings: &EnergySettings) -> BTreeMap<String, Value> {
    let mut out = BTreeMap::new();
    for period in &settings.periods {
        let key = format!("period/{}", period.valid_from);
        out.insert(format!("{key}/name"), json!(period.name));
        out.insert(format!("{key}/time_of_use"), json!(period.time_of_use));
        out.insert(format!("{key}/vat_included"), json!(period.vat_included));
        out.insert(format!("{key}/vat_percent"), json!(period.vat_percent));
        // the published tariff the period was filled from; a period entered by hand has none
        if let Some(choice) = &period.template {
            out.insert(format!("{key}/template/city"), json!(choice.city));
            out.insert(format!("{key}/template/utility"), json!(choice.utility));
            out.insert(format!("{key}/template/source"), json!(choice.source));
            out.insert(format!("{key}/template/tariff"), json!(choice.tariff));
            out.insert(format!("{key}/template/product"), json!(choice.product));
            out.insert(format!("{key}/template/options"), json!(choice.options.join(", ")));
            out.insert(format!("{key}/template/data"), json!(choice.data));
        }
        for (i, c) in period.components.iter().enumerate() {
            let at = format!("{key}/component/{}", i + 1);
            out.insert(format!("{at}/name"), json!(c.name));
            out.insert(format!("{at}/price"), json!(c.price));
            out.insert(format!("{at}/price_low"), json!(c.price_low));
            out.insert(format!("{at}/vat"), json!(c.vat));
            // what a line stands for, so a change of it alone is stored and logged
            if let Some(option) = &c.option {
                out.insert(format!("{at}/option"), json!(option));
            }
            if let Some(by_hand) = &c.by_hand {
                out.insert(format!("{at}/by_hand"), json!(by_hand));
            }
        }
        for (i, w) in period.high_windows.iter().enumerate() {
            let at = format!("{key}/window/{}", i + 1);
            out.insert(format!("{at}/days"), json!(w.days.iter().map(u32::to_string).collect::<Vec<_>>().join(",")));
            out.insert(format!("{at}/from"), json!(w.from));
            out.insert(format!("{at}/to"), json!(w.to));
        }
        out.insert(format!("{key}/low_dates"), json!(period.low_dates.join(", ")));
        for (i, f) in period.fees.iter().enumerate() {
            let at = format!("{key}/fee/{}", i + 1);
            out.insert(format!("{at}/name"), json!(f.name));
            out.insert(format!("{at}/amount"), json!(f.amount));
            out.insert(format!("{at}/interval"), json!(f.interval));
        }
    }
    match &settings.fee_allocation {
        FeeAllocation::None => out.insert("fee_allocation".into(), json!("none")),
        FeeAllocation::Energy => out.insert("fee_allocation".into(), json!("energy")),
        FeeAllocation::Fixed { shares } => {
            for (code, share) in shares {
                out.insert(format!("fee_share/{code}"), json!(share));
            }
            out.insert("fee_allocation".into(), json!("fixed"))
        }
    };
    let a = &settings.assignment;
    out.insert("assignment/hot_water_rise".into(), json!(a.hot_water_rise));
    out.insert("assignment/heat_limit".into(), json!(a.heat_limit));
    out.insert("assignment/cool_limit".into(), json!(a.cool_limit));
    out.insert("assignment/climate_station".into(), json!(a.climate_station.as_deref().unwrap_or(crate::climate::LEGACY_STATION)));
    out.insert("assignment/heater_buffer_kw".into(), json!(a.heater_buffer_kw));
    out.insert("assignment/heater_hot_water_kw".into(), json!(a.heater_hot_water_kw));
    out
}

/// One changed value: its place, the value before and after; `None` where it did not exist.
#[derive(Clone, Debug, PartialEq)]
pub struct SettingChange {
    pub field: String,
    pub old: Option<Value>,
    pub new: Option<Value>,
}

/// The values that differ between two settings, in the order of their places.
pub fn diff(old: &EnergySettings, new: &EnergySettings) -> Vec<SettingChange> {
    let (a, b) = (flatten(old), flatten(new));
    let fields: BTreeSet<&String> = a.keys().chain(b.keys()).collect();
    fields
        .into_iter()
        .filter(|f| a.get(*f) != b.get(*f))
        .map(|f| SettingChange { field: f.clone(), old: a.get(f).cloned(), new: b.get(f).cloned() })
        .collect()
}

/// Samples of the history by series key, in time order; `None` is a missing value.
pub type Samples = BTreeMap<String, Vec<(i64, Option<f64>)>>;

/// Every series the calculation may read: power, status and temperatures of every heat
/// pump instance of the catalogue, the operating state and hydraulic readings of every circuit,
/// the hot water tank and the two immersion heaters.
pub fn candidate_series() -> Vec<String> {
    let catalogue = Catalogue::embedded();
    let mut keys = Vec::new();
    for subsystem in catalogue.heat_pump_subsystems() {
        for instance in HEAT_PUMP_INSTANCES {
            let unit = Unit::sub(subsystem, instance);
            for id in [POWER_ELECTRICAL, POWER_HEATING, HEAT_PUMP_STATUS, HEAT_PUMP_HOT_WATER, CONDENSER_IN, CONDENSER_OUT] {
                if catalogue.find(unit, id).is_some() {
                    keys.push(format!("{}/{id}", unit.key()));
                }
            }
        }
    }
    for unit in FIXED_UNITS.into_iter().filter(|u| u.kind() == UnitKind::Circuit) {
        for id in [CIRCUIT_STATE, FLOW, RETURN].into_iter().chain(circuit_weights::flow_meter(unit).map(|(id, _)| id)) {
            keys.push(format!("{}/{id}", unit.key()));
        }
    }
    keys.push(format!("{}/{TANK_TEMPERATURE}", HOT_WATER_TANK.key()));
    keys.push(format!("{}/{}", HEATER_BUFFER.0.key(), HEATER_BUFFER.1));
    keys.push(format!("{}/{}", HEATER_HOT_WATER.0.key(), HEATER_HOT_WATER.1));
    keys
}

const HOT_WATER_TANK: Unit = Unit::sub(3, 1);

/// One stored bucket of one consumer: kWh for a heat pump consumer, hours switched on for an
/// immersion heater; `covered` the seconds of the bucket with a known value.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct EnergyRow {
    pub bucket: i64,
    pub consumer: Consumer,
    /// Bits 0–2 identify possible circuits. For a pump total bit 3 also allows hot water. The
    /// pump mask describes the union of the measured portions without a direct recipient.
    pub candidates: Option<u8>,
    pub amount: f64,
    pub covered: i64,
}

impl EnergyRow {
    pub const PUMP_TOTAL_CODE: &'static str = "pump_total";
    pub const LEGACY_UNASSIGNED_CODE: &'static str = "other";

    pub fn storage_code(&self) -> String {
        match self.candidates {
            Some(mask) => format!("{}@{mask}", self.consumer.code()),
            None => self.consumer.code().to_owned(),
        }
    }

    pub fn parse_storage_code(code: &str) -> Option<(Consumer, Option<u8>)> {
        if code == Self::PUMP_TOTAL_CODE { return Some((Consumer::PumpTotal, None)); }
        if let Some((name, bits)) = code.split_once('@') {
            let mask = bits.parse::<u8>().ok()?;
            if name == Self::PUMP_TOTAL_CODE {
                return (mask <= ALL_PUMP_RECIPIENTS).then_some((Consumer::PumpTotal, Some(mask)));
            }
            let consumer = Consumer::parse(name)?;
            return (matches!(consumer, Consumer::Heating | Consumer::Cooling) && mask <= 7).then_some((consumer, Some(mask)));
        }
        Consumer::parse(code).map(|c| (c, None))
    }
}

/// Make the archive inputs additive for calculation. New total readings overlap their definite
/// pump recipients, while the retired `other` code already stores only the difference.
pub fn pump_allocation_inputs(rows: &[EnergyRow]) -> std::borrow::Cow<'_, [EnergyRow]> {
    let totals: BTreeSet<_> = rows.iter().filter(|row| row.consumer == Consumer::PumpTotal).map(|row| row.bucket).collect();
    if totals.is_empty() && !rows.iter().any(|row| row.consumer == Consumer::Other) {
        return std::borrow::Cow::Borrowed(rows);
    }
    let mut assigned = BTreeMap::<i64, f64>::new();
    for row in rows.iter().filter(|row| !matches!(row.consumer, Consumer::PumpTotal | Consumer::Other) && !row.consumer.heater() && totals.contains(&row.bucket)) {
        *assigned.entry(row.bucket).or_default() += row.amount;
    }
    std::borrow::Cow::Owned(rows.iter().filter_map(|row| {
        let mut row = row.clone();
        match row.consumer {
            Consumer::PumpTotal => row.amount = (row.amount - assigned.get(&row.bucket).copied().unwrap_or_default()).max(0.0),
            Consumer::Other if totals.contains(&row.bucket) => return None,
            Consumer::Other => row.consumer = Consumer::PumpTotal,
            _ => (),
        }
        Some(row)
    }).collect())
}

fn circuit_bit(c: Consumer) -> u8 {
    match c { Consumer::Circuit1 => 1, Consumer::Circuit2 => 2, Consumer::Circuit3 => 4, _ => 0 }
}

/// Older buckets may only retain the operating purpose and its eligible circuits.
/// Use their historical mask when present, or the known plant topology for the oldest format.
/// A zero mask explicitly records that all circuits were inactive.
pub fn allocate_archived(rows: Vec<EnergyRow>, known: &[Unit]) -> Vec<EnergyRow> {
    if !rows.iter().any(|r| matches!(r.consumer, Consumer::Heating | Consumer::Cooling)) { return rows; }
    let topology = known.iter().filter_map(|&u| Consumer::of_circuit(u)).fold(0, |mask, c| mask | circuit_bit(c));
    allocate_masks(rows, |r| r.candidates.unwrap_or(topology))
}

/// Library callers may supply archive rows directly, and a calibrated model for a given bucket.
pub(crate) fn allocate_recorded_candidates<'a>(rows: &'a [EnergyRow], context: Option<&Context>) -> std::borrow::Cow<'a, [EnergyRow]> {
    let mask = |r: &EnergyRow| match r.consumer {
        Consumer::Heating if context.and_then(|c| c.circuit_model_at(r.bucket)).is_none() => r.candidates.unwrap_or(0),
        Consumer::Cooling => r.candidates.unwrap_or(0),
        _ => 0,
    };
    if rows.iter().any(|r| mask(r) != 0) {
        std::borrow::Cow::Owned(allocate_masks(rows.iter().cloned(), mask))
    } else {
        std::borrow::Cow::Borrowed(rows)
    }
}

fn allocate_masks(rows: impl IntoIterator<Item = EnergyRow>, mask_for: impl Fn(&EnergyRow) -> u8) -> Vec<EnergyRow> {
    let mut result = BTreeMap::<(i64, Consumer, Option<u8>), EnergyRow>::new();
    for row in rows {
        let mask = if matches!(row.consumer, Consumer::Heating | Consumer::Cooling) { mask_for(&row) } else { 0 };
        let mut insert = |consumer, candidates, amount| {
            let entry = result.entry((row.bucket, consumer, candidates)).or_insert(EnergyRow { consumer, amount: 0.0, candidates, ..row });
            entry.amount += amount;
            entry.covered = entry.covered.max(row.covered);
        };
        if mask == 0 { insert(row.consumer, row.candidates, row.amount); continue; }
        let each = row.amount / f64::from(mask.count_ones());
        for consumer in [Consumer::Circuit1, Consumer::Circuit2, Consumer::Circuit3] {
            if mask & circuit_bit(consumer) != 0 { insert(consumer, None, each); }
        }
    }
    result.into_values().collect()
}

/// What the calculation needs besides the samples.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    /// How the recorder stored the samples, and so how long each one holds.
    pub timings: Timings,
    /// The present: a sample without a next one may still hold up to it.
    pub now: i64,
    pub rise: f64,
    /// Known potentially active circuits, including parts without a usable state sample.
    pub circuits: Vec<Unit>,
    /// Enabled heat pumps whose compressor pauses must coincide.
    pub pumps: Vec<Unit>,
}

impl Plan {
    pub fn new(assignment: &Assignment, timings: Timings, now: i64) -> Plan {
        Plan { timings, now, rise: assignment.hot_water_rise, circuits: Vec::new(), pumps: Vec::new() }
    }

    /// How far before and after a stretch of buckets the samples are read: a sample holds into the
    /// stretch from up to the longest hold before it, defrosting looks back to the change into it,
    /// at most `DEFROST_LOOKBACK`, and to the status held up to there, at most that hold earlier,
    /// and the rise and the next sample lie within that after it. Earlier completed heating
    /// pauses are supplied separately as calibration history.
    pub fn margin(&self) -> i64 {
        2 * self.timings.longest_hold() + DEFROST_LOOKBACK.max(RISE_HALF_WINDOW)
    }

    /// The start of the first bucket that a sample still to come can change: a sample that may
    /// still hold on changes the steps up to the rise window before it.
    pub fn settled(&self) -> i64 {
        let settled = self.timings.open_from(self.now) - RISE_HALF_WINDOW;
        settled - settled.rem_euclid(QUARTER)
    }
}

/// The value at `t`: the newest sample at or before `t`, as long as it holds by `Timings::held_until`.
fn sample_at(series: &[(i64, Option<f64>)], t: i64, plan: &Plan) -> Option<(i64, f64)> {
    let index = series.partition_point(|s| s.0 <= t);
    let (time, value) = *series.get(index.checked_sub(1)?)?;
    (t < plan.timings.held_until(time, series.get(index).map(|s| s.0), plan.now)).then_some(())?;
    value.map(|v| (time, v))
}

/// The series of one heat pump the calculation reads.
struct Pump<'a> {
    power: &'a [(i64, Option<f64>)],
    heat: Option<&'a [(i64, Option<f64>)]>,
    status: Option<&'a [(i64, Option<f64>)]>,
    hot_water: Option<&'a [(i64, Option<f64>)]>,
    inlet: Option<&'a [(i64, Option<f64>)]>,
    outlet: Option<&'a [(i64, Option<f64>)]>,
}

/// The series of one circuit the calculation reads.
struct Circuit<'a> {
    unit: Unit,
    /// The current state 5003: 1 heating, 2 cooling.
    state: Option<&'a [(i64, Option<f64>)]>,
    supply: Option<&'a [(i64, Option<f64>)]>,
    returning: Option<&'a [(i64, Option<f64>)]>,
    volume_flow: Option<(&'a [(i64, Option<f64>)], f64)>,
}

fn possible_circuits(purpose: Consumer, circuits: &[Circuit], time: i64, plan: &Plan) -> Option<u8> {
    let mode = match purpose { Consumer::Heating => 1.0, Consumer::Cooling => 2.0, _ => return None };
    if circuits.is_empty() { return None; }
    let mut mask = 0;
    for circuit in circuits {
        let state = circuit.state.and_then(|series| sample_at(series, time, plan)).map(|(_, v)| v);
        if state == Some(mode) || !matches!(state, Some(0.0 | 1.0 | 2.0)) {
            if let Some(c) = Consumer::of_circuit(circuit.unit) { mask |= circuit_bit(c); }
        }
    }
    Some(mask)
}

/// Centre times for which the ten-minute tank-temperature comparison overlaps recorded heater
/// operation. Merge touching stretches so repeated on-samples do not fragment the integration.
fn heater_rise_windows(state: &[(i64, Option<f64>)], plan: &Plan) -> Vec<(i64, i64)> {
    let mut windows: Vec<(i64, i64)> = Vec::new();
    for (i, &(t, value)) in state.iter().enumerate() {
        if !value.is_some_and(|v| v >= 0.5) { continue; }
        let until = plan.timings.held_until(t, state.get(i + 1).map(|sample| sample.0), plan.now);
        let start = t - RISE_HALF_WINDOW;
        let end = until + RISE_HALF_WINDOW;
        if let Some((_, previous_end)) = windows.last_mut().filter(|(_, previous_end)| *previous_end >= start) {
            *previous_end = end.max(*previous_end);
        } else {
            windows.push((start, end));
        }
    }
    windows
}

/// The state 5003 of a circuit that heats.
const CIRCUIT_HEATING: i64 = 1;
/// The state 5003 of a circuit that cools.
const CIRCUIT_COOLING: i64 = 2;

fn recorded_circuit_state(circuit: &Circuit, t: i64, plan: &Plan) -> Option<i64> {
    match sample_at(circuit.state?, t, plan)?.1 {
        0.0 => Some(0),
        1.0 => Some(CIRCUIT_HEATING),
        2.0 => Some(CIRCUIT_COOLING),
        _ => None,
    }
}

/// A stored heating state may miss its next keepalive by one sampling interval. Confirm the
/// state on both sides and require a circuit supply temperature recorded inside that gap.
fn bracketed_heating(circuit: &Circuit, t: i64, plan: &Plan) -> bool {
    let Some(states) = circuit.state else { return false };
    let index = states.partition_point(|sample| sample.0 <= t);
    let Some((&(before, Some(1.0)), &(after, Some(1.0)))) = index.checked_sub(1)
        .and_then(|i| states.get(i)).zip(states.get(index)) else { return false };
    let timing = plan.timings.at(before);
    let interval = timing.interval.max(1);
    after - before <= timing.hold() + interval
        && circuit.supply.and_then(|supply| sample_at(supply, t, plan))
            .is_some_and(|(at, _)| at >= before + interval)
}

/// One active circuit identifies the consumer. Simultaneous operation identifies the purpose
/// and the circuits between which the energy will be apportioned.
fn by_active(active: &[(Consumer, i64)]) -> (Consumer, Option<u8>) {
    let consumer = match active {
        [] => Consumer::PumpTotal,
        [(consumer, _)] => *consumer,
        _ if active.iter().all(|(_, mode)| *mode == CIRCUIT_HEATING) => Consumer::Heating,
        _ if active.iter().all(|(_, mode)| *mode == CIRCUIT_COOLING) => Consumer::Cooling,
        _ => Consumer::PumpTotal,
    };
    let mask = matches!(consumer, Consumer::Heating | Consumer::Cooling)
        .then(|| active.iter().fold(0, |mask, (c, _)| mask | circuit_bit(*c)));
    (consumer, mask)
}

/// Assigns integrated electrical power using the recorded operating states.
/// A single matching circuit receives the energy. When multiple circuits match, the caller
/// calculates their shares separately from the hydraulic readings or recent heating pauses.
/// Status 1154 identifies heating, hot water or cooling; its pool state names no circuit.
/// Defrosting retains the interrupted state for at most `DEFROST_LOOKBACK`.
/// Without that status, the configured hot-water temperature rise is an estimate.
fn assign(
    plan: &Plan, pump: &Pump, tank: Option<&[(i64, Option<f64>)]>, circuits: &[Circuit],
    heater: &[(i64, Option<f64>)], heater_windows: &[(i64, i64)], t: i64,
) -> (Consumer, Option<u8>) {
    let read = |series: Option<&[(i64, Option<f64>)]>| series.and_then(|series| sample_at(series, t, plan)).map(|(_, v)| v);
    let outlet = read(pump.outlet);
    let pump_heating = read(pump.heat).is_some_and(|heat| heat > 0.0)
        || outlet.zip(read(pump.inlet)).is_some_and(|(outlet, inlet)| outlet > inlet);
    let recorded_state = |circuit: &Circuit| recorded_circuit_state(circuit, t, plan);
    let state = |circuit: &Circuit| recorded_state(circuit).or_else(|| {
        (pump_heating && bracketed_heating(circuit, t, plan)).then_some(CIRCUIT_HEATING)
    });
    let complete = circuits.iter().all(|circuit| state(circuit).is_some());
    let active = |state: &dyn Fn(&Circuit) -> Option<i64>| circuits.iter()
        .filter_map(|circuit| Some((Consumer::of_circuit(circuit.unit)?, state(circuit)?)))
        .filter(|(_, mode)| matches!(*mode, CIRCUIT_HEATING | CIRCUIT_COOLING))
        .collect::<Vec<_>>();
    // the circuits in the state the status names; without one the circuit is unknown
    let circuits_in = |wanted: i64, unknown: Consumer| {
        if !complete { return (unknown, None); }
        let mut active = active(&state);
        active.retain(|(_, mode)| *mode == wanted);
        if active.is_empty() { (unknown, None) } else { by_active(&active) }
    };
    let of_status = |status: i64| match status {
        2 => circuits_in(CIRCUIT_HEATING, Consumer::Heating),
        3 => (Consumer::Heating, None),
        4 => (Consumer::HotWater, None),
        5 => circuits_in(CIRCUIT_COOLING, Consumer::Cooling),
        _ => (Consumer::PumpTotal, None),
    };
    if let Some(series) = pump.status {
        if let Some((_, status)) = sample_at(series, t, plan) {
            let status = status.round() as i64;
            if status != DEFROSTING {
                return of_status(status);
            }
            // the state defrosting interrupts: the status held up to the start of this run of
            // defrosting, while that run began at most `DEFROST_LOOKBACK` ago; the start of the run
            // is the stored change into defrosting, the same whether every reading or only the
            // changes were stored
            let defrosting = |v: Option<f64>| v.map(|v| v.round() as i64) == Some(DEFROSTING);
            let joined = |i: usize| plan.timings.held_until(series[i].0, Some(series[i + 1].0), plan.now) >= series[i + 1].0;
            let mut first = series.partition_point(|s| s.0 <= t) - 1;
            while first > 0 && defrosting(series[first - 1].1) && joined(first - 1) && t - series[first - 1].0 <= DEFROST_LOOKBACK + plan.timings.longest_hold() {
                first -= 1;
            }
            let interrupted = first
                .checked_sub(1)
                .filter(|i| joined(*i) && t - series[first].0 <= DEFROST_LOOKBACK)
                .and_then(|i| series[i].1)
                .map(|v| v.round() as i64)
                .filter(|v| *v != DEFROSTING);
            return interrupted.map_or((Consumer::PumpTotal, None), of_status);
        }
    }
    if let Some(water) = tank.or(pump.hot_water) {
        // the values held at both ends of the window; an unchanged value is no rise
        let before = sample_at(water, t - RISE_HALF_WINDOW, plan);
        let after = sample_at(water, t + RISE_HALF_WINDOW, plan);
        if let (Some((_, v0)), Some((_, v1))) = (before, after) {
            if (v1 - v0) * HOUR as f64 / (2 * RISE_HALF_WINDOW) as f64 >= plan.rise {
                let next = heater_windows.partition_point(|(_, end)| *end <= t);
                let heater_on_during_rise = heater_windows.get(next).is_some_and(|(start, _)| *start <= t);
                if !heater_on_during_rise { return (Consumer::HotWater, None); }
                // A running immersion heater can warm the tank even while the pump serves a
                // different load. Water cooler than the tank cannot explain the observed rise.
                if read(Some(heater)).is_some_and(|state| state >= 0.5)
                    && outlet.zip(read(tank)).is_some_and(|(outlet, tank)| outlet < tank)
                {
                    return by_active(&active(&recorded_state));
                }
                return (Consumer::PumpTotal, None);
            }
        }
    }
    if !complete { return (Consumer::PumpTotal, None); }
    by_active(&active(&state))
}

/// Calls `add(bucket, seconds)` for every bucket the stretch `[from, to)` touches.
fn per_bucket(from: i64, to: i64, mut add: impl FnMut(i64, i64)) {
    let mut start = from;
    while start < to {
        let bucket = start - start.rem_euclid(QUARTER);
        let end = (bucket + QUARTER).min(to);
        add(bucket, end - start);
        start = end;
    }
}

/// The stretch a sample holds within `[a, b)`, by `Timings::held_until`.
fn held(series: &[(i64, Option<f64>)], i: usize, plan: &Plan, a: i64, b: i64) -> Option<(i64, i64)> {
    let t = series[i].0;
    let end = plan.timings.held_until(t, series.get(i + 1).map(|s| s.0), plan.now);
    let (start, end) = (t.max(a), end.min(b));
    (end > start).then_some((start, end))
}

/// The times at which assignment can change: stored readings and the ends of their holds,
/// hot-water temperatures shifted to the edges of the rise window, and the defrost timeout.
fn assignment_changes(
    plan: &Plan, pump: &Pump, tank: Option<&[(i64, Option<f64>)]>, circuits: &[Circuit],
    heater: &[(i64, Option<f64>)],
) -> BTreeSet<i64> {
    let mut changes = BTreeSet::new();
    let mut add = |series: &[(i64, Option<f64>)], shifts: &[i64]| {
        for (i, (t, _)) in series.iter().enumerate() {
            let end = plan.timings.held_until(*t, series.get(i + 1).map(|s| s.0), plan.now);
            for shift in shifts {
                changes.insert(t + shift);
                changes.insert(end + shift);
            }
        }
    };
    if let Some(status) = pump.status {
        add(status, &[0, DEFROST_LOOKBACK + 1]);
    }
    if let Some(water) = tank.or(pump.hot_water) {
        add(water, &[-RISE_HALF_WINDOW, RISE_HALF_WINDOW]);
    }
    for series in [tank, pump.heat, pump.inlet, pump.outlet, Some(heater)].into_iter().flatten() {
        add(series, &[0]);
    }
    for circuit in circuits {
        for series in [circuit.state, circuit.supply, circuit.returning, circuit.volume_flow.map(|(s, _)| s)].into_iter().flatten() {
            add(series, &[0]);
        }
    }
    changes
}

/// The energy of the buckets of `[a, b)` from the samples, `a` and `b` any time up to `plan.now`;
/// the first and the last bucket may be partial, each keyed by the start of its quarter hour. A held power value is split where the
/// assignment may change, so the result is the same as when every reading was stored, also with
/// rounds further apart than the interval.
pub fn compute(samples: &Samples, plan: &Plan, a: i64, b: i64) -> Vec<EnergyRow> {
    compute_with_pauses(samples, plan, a, b, &[]).0
}

/// Earlier archived pauses provide calibration across raw-retention and report boundaries.
pub fn compute_with_pauses(samples: &Samples, plan: &Plan, a: i64, b: i64, archived: &[PauseRate]) -> (Vec<EnergyRow>, Vec<PauseRate>) {
    let series = |unit: Unit, id: u32| samples.get(&format!("{}/{id}", unit.key())).map(Vec::as_slice);
    let mut pumps: Vec<Pump> = Vec::new();
    let mut expected_pumps: BTreeSet<Unit> = plan.pumps.iter().copied().collect();
    let mut circuit_units: BTreeSet<Unit> = plan.circuits.iter().copied().filter(|unit| unit.kind() == UnitKind::Circuit).collect();
    for key in samples.keys() {
        let Some((unit_key, id)) = key.rsplit_once('/') else { continue };
        let (Some(unit), Ok(id)) = (Unit::parse(unit_key), id.parse::<u32>()) else { continue };
        if unit.kind() == UnitKind::HeatPump { expected_pumps.insert(unit); }
        match (unit.kind(), id) {
            (UnitKind::HeatPump, POWER_ELECTRICAL) => pumps.push(Pump {
                power: samples[key].as_slice(),
                heat: series(unit, POWER_HEATING),
                status: series(unit, HEAT_PUMP_STATUS),
                hot_water: series(unit, HEAT_PUMP_HOT_WATER),
                inlet: series(unit, CONDENSER_IN),
                outlet: series(unit, CONDENSER_OUT),
            }),
            (UnitKind::Circuit, _) => {
                circuit_units.insert(unit);
            }
            _ => {}
        }
    }
    let circuits: Vec<Circuit> = circuit_units
        .into_iter()
        .map(|unit| Circuit {
            unit,
            state: series(unit, CIRCUIT_STATE),
            supply: series(unit, FLOW),
            returning: series(unit, RETURN),
            volume_flow: circuit_weights::flow_meter(unit).and_then(|(id, factor)| Some((series(unit, id)?, factor))),
        })
        .collect();
    let tank = series(HOT_WATER_TANK, TANK_TEMPERATURE);
    let heater = series(HEATER_HOT_WATER.0, HEATER_HOT_WATER.1).unwrap_or_default();
    let heater_windows = heater_rise_windows(heater, plan);
    let observed = if pumps.len() == expected_pumps.len() {
        circuit_weights::Pauses::read(&pumps, &circuits, plan, tank).0
    } else { Vec::new() };
    if a >= b { return (Vec::new(), observed); }
    let mut merged: BTreeMap<i64, [Option<f64>; 3]> = archived.iter().copied().collect();
    merged.extend(observed.iter().copied());
    let pauses = circuit_weights::Pauses(merged.into_iter().collect());
    let mut energy: BTreeMap<(i64, Consumer, Option<u8>), f64> = BTreeMap::new();
    let mut pump_energy: BTreeMap<i64, f64> = BTreeMap::new();
    let mut pump_candidates = BTreeMap::<i64, u8>::new();
    let mut covered: Vec<BTreeMap<i64, i64>> = Vec::new();
    for pump in &pumps {
        let mut seconds: BTreeMap<i64, i64> = BTreeMap::new();
        let mut changes = assignment_changes(plan, pump, tank, &circuits, heater);
        changes.extend(pauses.ends());
        changes.extend(heater_windows.iter().flat_map(|&(start, end)| [start, end]));
        for (i, (t, value)) in pump.power.iter().enumerate() {
            let Some(kw) = value else { continue };
            let Some((start, end)) = held(pump.power, i, plan, a, b) else { continue };
            // with power, the stretch is split where the assignment may change, each part assigned at
            // its start: the sample, or a stored change of a series the assignment reads
            let mut points = vec![*t];
            if *kw > 0.0 {
                points.extend(changes.range(*t + 1..end).copied());
            }
            for (j, point) in points.iter().enumerate() {
                let (from, to) = ((*point).max(start), points.get(j + 1).copied().unwrap_or(end).min(end));
                if to <= from {
                    continue;
                }
                let (shares, candidates) = if *kw > 0.0 {
                    let (purpose, confirmed) = assign(plan, pump, tank, &circuits, heater, &heater_windows, *point);
                    let mask = if purpose.circuit().is_some() { Some(circuit_bit(purpose)) }
                        else { confirmed.or_else(|| possible_circuits(purpose, &circuits, *point, plan)) };
                    let shares = mask.filter(|mask| *mask != 0).map_or_else(|| vec![(purpose, 1.0)], |mask| {
                        circuit_weights::weights(purpose, mask, &circuits, &pauses, *point, plan)
                    });
                    let candidates = if matches!(purpose, Consumer::Heating | Consumer::Cooling) {
                        mask.unwrap_or(0b0111)
                    } else {
                        circuits.iter().filter(|circuit| recorded_circuit_state(circuit, *point, plan) == Some(0))
                            .filter_map(|circuit| Consumer::of_circuit(circuit.unit))
                            .fold(ALL_PUMP_RECIPIENTS, |mask, consumer| mask & !circuit_bit(consumer))
                    };
                    (shares, candidates)
                } else { (Vec::new(), 0) };
                per_bucket(from, to, |bucket, duration| {
                    *seconds.entry(bucket).or_default() += duration;
                    let amount = kw.max(0.0) * duration as f64 / HOUR as f64;
                    *pump_energy.entry(bucket).or_default() += amount;
                    if amount > 0.0 && (shares.is_empty() || shares.iter().any(|(consumer, _)| !Consumer::MEASURED_RECIPIENTS.contains(consumer))) {
                        *pump_candidates.entry(bucket).or_default() |= candidates;
                    }
                    for (consumer, share) in &shares {
                        if Consumer::MEASURED_RECIPIENTS.contains(consumer) {
                            *energy.entry((bucket, *consumer, None)).or_default() += amount * share;
                        }
                    }
                });
            }
        }
        covered.push(seconds);
    }
    let mut rows = Vec::new();
    // a start inside a quarter hour: its bucket holds the part from the start on
    let mut bucket = a - a.rem_euclid(QUARTER);
    while bucket < b {
        // The total is authoritative where the recipient could not be determined or the pump
        // was idle. Otherwise its confirmed recipients alone describe all measured electricity.
        let known = covered.iter().map(|c| c.get(&bucket).copied().unwrap_or(0)).min().unwrap_or(0);
        if known > 0 {
            let before = rows.len();
            for (&(_, consumer, candidates), &amount) in energy.range((bucket, Consumer::Circuit1, None)..(bucket + QUARTER, Consumer::Circuit1, None)) {
                rows.push(EnergyRow { bucket, consumer, candidates, amount, covered: known });
            }
            if rows.len() == before || pump_candidates.contains_key(&bucket) {
                let amount = pump_energy.get(&bucket).copied().unwrap_or_default();
                let candidates = pump_candidates.get(&bucket).copied().filter(|&mask| mask != ALL_PUMP_RECIPIENTS);
                rows.push(EnergyRow { bucket, consumer: Consumer::PumpTotal, candidates, amount, covered: known });
            }
        }
        bucket += QUARTER;
    }
    for (consumer, (unit, id)) in [(Consumer::HeaterBuffer, HEATER_BUFFER), (Consumer::HeaterHotWater, HEATER_HOT_WATER)] {
        let Some(state) = series(unit, id) else { continue };
        let mut on: BTreeMap<i64, (f64, i64)> = BTreeMap::new();
        for (i, (_, value)) in state.iter().enumerate() {
            let Some(v) = value else { continue };
            let Some((start, end)) = held(state, i, plan, a, b) else { continue };
            per_bucket(start, end, |bucket, duration| {
                let entry = on.entry(bucket).or_default();
                entry.1 += duration;
                if *v >= 0.5 {
                    entry.0 += duration as f64 / HOUR as f64;
                }
            });
        }
        rows.extend(on.into_iter().map(|(bucket, (hours, seconds))| EnergyRow { bucket, consumer, candidates: None, amount: hours, covered: seconds }));
    }
    rows.sort_by(|x, y| (x.bucket, x.consumer).cmp(&(y.bucket, y.consumer)));
    (rows, observed)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    Hour,
    Day,
    Month,
    Year,
}

impl Step {
    pub fn parse(code: &str) -> Option<Step> {
        match code {
            "hour" => Some(Step::Hour),
            "day" => Some(Step::Day),
            "month" => Some(Step::Month),
            "year" => Some(Step::Year),
            _ => None,
        }
    }
}

/// Whether some energy or cost of this circuit still has several possible recipients.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Unresolved {
    pub kwh: bool,
    pub chf: bool,
}

/// Energy and cost of one consumer in one row.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ConsumerCost {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unresolved: Option<Unresolved>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub modelled_kwh: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub modelled_chf: Option<f64>,
    /// Contributions under an unconfirmed split. These only describe a scenario and must
    /// not be added to the cost estimate or the system total.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub scenario_kwh: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub scenario_chf: Option<f64>,
    #[serde(default)] pub modelled_rough: bool,
    /// Possible additions from a shared purpose. They are already counted in the system total.
    #[serde(default)] pub possible_kwh: f64,
    #[serde(default)] pub possible_chf: f64,
    #[serde(default)] pub possible_negative_chf: f64,
    #[serde(default)] pub projected_possible_kwh: f64,
    #[serde(default)] pub projected_possible_chf: f64,
    #[serde(default)] pub projected_possible_negative_chf: f64,
    pub kwh: f64,
    /// The cost of the energy.
    pub energy_chf: f64,
    /// The share of the fixed fees this consumer carries.
    pub fee_chf: f64,
    pub chf: f64,
    /// Energy without a tariff period, which therefore has no cost.
    pub untariffed_kwh: f64,
    pub high_kwh: f64,
    pub low_kwh: f64,
    /// Hours an immersion heater was switched on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hours: Option<f64>,
    /// The projected energy of time without recorded values; `kwh` integrates recorded power.
    #[serde(default)]
    pub projected_kwh: f64,
    /// The cost of the projected energy at the tariff of its time, and the share of the fixed fees
    /// of the time after now this consumer carries.
    #[serde(default)]
    pub projected_chf: f64,
    /// Projected energy of a time no tariff gives a price for; `projected_chf` leaves it out.
    #[serde(default)]
    pub projected_untariffed_kwh: f64,
}

impl ConsumerCost {
    fn mark_unresolved(&mut self, kwh: bool, chf: bool) {
        let flags = self.unresolved.get_or_insert_with(Unresolved::default);
        flags.kwh |= kwh;
        flags.chf |= chf;
    }

    fn possible(&mut self, kwh: f64, chf: f64, projected: bool) {
        if projected {
            self.projected_possible_kwh += kwh;
            self.projected_possible_chf += chf.max(0.0);
            self.projected_possible_negative_chf += chf.min(0.0);
        } else {
            self.possible_kwh += kwh;
            self.possible_chf += chf.max(0.0);
            self.possible_negative_chf += chf.min(0.0);
        }
    }
    fn add(&mut self, other: &ConsumerCost) {
        if let Some(flags) = other.unresolved {
            self.mark_unresolved(flags.kwh, flags.chf);
        }
        self.modelled_rough |= other.modelled_rough;
        if let Some(amount) = other.modelled_kwh { *self.modelled_kwh.get_or_insert(0.) += amount; }
        if let Some(amount) = other.modelled_chf { *self.modelled_chf.get_or_insert(0.) += amount; }
        if let Some(amount) = other.scenario_kwh { *self.scenario_kwh.get_or_insert(0.) += amount; }
        if let Some(amount) = other.scenario_chf { *self.scenario_chf.get_or_insert(0.) += amount; }
        self.possible_kwh += other.possible_kwh;
        self.possible_chf += other.possible_chf;
        self.possible_negative_chf += other.possible_negative_chf;
        self.projected_possible_kwh += other.projected_possible_kwh;
        self.projected_possible_chf += other.projected_possible_chf;
        self.projected_possible_negative_chf += other.projected_possible_negative_chf;
        self.projected_kwh += other.projected_kwh;
        self.projected_chf += other.projected_chf;
        self.projected_untariffed_kwh += other.projected_untariffed_kwh;
        self.kwh += other.kwh;
        self.energy_chf += other.energy_chf;
        self.fee_chf += other.fee_chf;
        self.chf += other.chf;
        self.untariffed_kwh += other.untariffed_kwh;
        self.high_kwh += other.high_kwh;
        self.low_kwh += other.low_kwh;
        if let Some(h) = other.hours {
            self.hours = Some(self.hours.unwrap_or(0.0) + h);
        }
    }
}

/// Outdoor temperatures used in one reporting interval, weighted by the projected seconds.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TemperatureSummary {
    pub minimum: f64,
    pub mean: f64,
    pub maximum: f64,
    pub seconds: i64,
}

impl TemperatureSummary {
    fn record(target: &mut Option<Self>, value: f64, seconds: i64) {
        let summary = target.get_or_insert(Self { minimum: value, mean: value, maximum: value, seconds: 0 });
        summary.minimum = summary.minimum.min(value);
        summary.maximum = summary.maximum.max(value);
        summary.seconds += seconds;
        summary.mean += (value - summary.mean) * seconds as f64 / summary.seconds as f64;
    }

    fn merge(target: &mut Option<Self>, part: Option<Self>) {
        if let Some(part) = part {
            Self::record(target, part.mean, part.seconds);
            if let Some(summary) = target {
                summary.minimum = summary.minimum.min(part.minimum);
                summary.maximum = summary.maximum.max(part.maximum);
            }
        }
    }
}

/// Consumption and variable charges within one tariff band. A missing amount is distinct from zero.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TariffAmounts {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kwh: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chf: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projected_kwh: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projected_chf: Option<f64>,
}

impl TariffAmounts {
    fn is_empty(&self) -> bool {
        self.kwh.is_none() && self.chf.is_none() && self.projected_kwh.is_none() && self.projected_chf.is_none()
    }

    fn merge(&mut self, other: Self) {
        for (sum, amount) in [(&mut self.kwh, other.kwh), (&mut self.chf, other.chf),
            (&mut self.projected_kwh, other.projected_kwh), (&mut self.projected_chf, other.projected_chf)] {
            if let Some(amount) = amount { *sum.get_or_insert(0.0) += amount; }
        }
    }
}

/// The tariff bands used across the system. Flat-rate periods have their own band.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TariffBreakdown {
    #[serde(default, skip_serializing_if = "TariffAmounts::is_empty")]
    pub high: TariffAmounts,
    #[serde(default, skip_serializing_if = "TariffAmounts::is_empty")]
    pub low: TariffAmounts,
    #[serde(default, skip_serializing_if = "TariffAmounts::is_empty")]
    pub flat: TariffAmounts,
}

#[derive(Clone, Copy)]
enum TariffBand { High, Low, Flat }

enum TariffAmountKind { Recorded, Projected }

impl TariffBreakdown {
    fn is_empty(&self) -> bool { self.high.is_empty() && self.low.is_empty() && self.flat.is_empty() }

    fn record(&mut self, band: TariffBand, kwh: f64, chf: f64, kind: TariffAmountKind) {
        let amounts = match band {
            TariffBand::High => &mut self.high,
            TariffBand::Low => &mut self.low,
            TariffBand::Flat => &mut self.flat,
        };
        let (energy, charge) = match kind {
            TariffAmountKind::Recorded => (&mut amounts.kwh, &mut amounts.chf),
            TariffAmountKind::Projected => (&mut amounts.projected_kwh, &mut amounts.projected_chf),
        };
        *energy.get_or_insert(0.0) += kwh;
        *charge.get_or_insert(0.0) += chf;
    }

    fn merge(&mut self, other: Self) {
        self.high.merge(other.high);
        self.low.merge(other.low);
        self.flat.merge(other.flat);
    }
}

/// One hour, day, month or year of a report, or its total.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ReportRow {
    #[serde(default, skip_serializing_if = "TariffBreakdown::is_empty")]
    pub tariff_breakdown: TariffBreakdown,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub measured_outdoor: Option<TemperatureSummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub climate_outdoor: Option<TemperatureSummary>,
    #[serde(default)] pub shared_kwh: f64,
    #[serde(default)] pub shared_chf: f64,
    #[serde(default)] pub shared_fee_chf: f64,
    #[serde(default)] pub shared_projected_kwh: f64,
    #[serde(default)] pub shared_projected_chf: f64,
    /// Local start: `2026-03-29 02:00`, `2026-03-29`, `2026-03` or `2026`; `total` for the total.
    pub label: String,
    pub start: i64,
    pub end: i64,
    /// Seconds of the row up to now.
    pub seconds: i64,
    /// Seconds with known heat pump power.
    pub covered: i64,
    pub consumers: BTreeMap<String, ConsumerCost>,
    /// The fixed fees no consumer carries.
    pub fees_unallocated_chf: f64,
    pub fees_chf: f64,
    pub kwh: f64,
    pub chf: f64,
    pub untariffed_kwh: f64,
    /// The costs of the row leave out a price: a tariff in force lacks a price nobody entered, or
    /// energy of the row has no tariff at all.
    #[serde(default)]
    pub partial: bool,
    /// Seconds of the row up to now without recorded values whose energy is projected.
    #[serde(default)]
    pub projected_seconds: i64,
    /// Seconds of the row after now whose energy is projected.
    #[serde(default)]
    pub forecast_seconds: i64,
    #[serde(default)]
    pub projected_kwh: f64,
    /// The projected costs: energy and the fixed fees of the time after now.
    #[serde(default)]
    pub projected_chf: f64,
    #[serde(default)]
    pub projected_untariffed_kwh: f64,
    /// The fixed fees of the time after now no consumer carries.
    #[serde(default)]
    pub projected_fees_unallocated_chf: f64,
    /// The row lies before the first tariff period, whose prices it is priced with.
    #[serde(default)]
    pub assumed: bool,
}

impl ReportRow {
    pub fn has_unknown_pump_use(&self, projected: bool) -> bool {
        let amount = |cost: &ConsumerCost| if projected { cost.projected_kwh } else { cost.kwh };
        let (total, shared) = if projected { (self.projected_kwh, self.shared_projected_kwh) } else { (self.kwh, self.shared_kwh) };
        let consumers: f64 = self.consumers.values().map(amount).sum();
        total - shared - consumers > 1e-9 || self.consumers.get(Consumer::Other.code()).is_some_and(|cost| amount(cost) > 0.0)
    }
}

fn is_shared(consumer: Consumer) -> bool {
    matches!(consumer, Consumer::Heating | Consumer::Cooling | Consumer::Pool)
}

fn possible_for(row: &mut ReportRow, circuits: &[Consumer], candidates: Option<u8>, kwh: f64, charge: Option<f64>, projected: bool, allocated: bool) {
    for circuit in circuits.iter().filter(|c| candidates.is_none_or(|bits| bits & circuit_bit(**c) != 0)) {
        let cost = row.consumers.entry(circuit.code().to_owned()).or_default();
        cost.possible(kwh, charge.unwrap_or_default(), projected);
        if !allocated && kwh != 0.0 {
            cost.mark_unresolved(true, charge != Some(0.0));
        }
    }
}

/// A price the stored tariff selection of a period needs and no line of the period enters.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Missing {
    /// The period, by its first day.
    pub valid_from: String,
    pub part: Part,
    /// The original name of the price in the tariff data.
    pub name: String,
}

/// The prices of the stored selection of a period that the template leaves for the user and that no
/// line of the period enters by `by_hand`. Read from the selection, never from a price: a price of
/// zero or below is a price like any other.
pub fn missing_prices(period: &TariffPeriod) -> Vec<Missing> {
    let Some((sheet, product)) = period.template.as_ref().and_then(TemplateChoice::found) else { return Vec::new() };
    crate::tariffs::by_hand(sheet, product)
        .into_iter()
        .filter(|(_, item)| !period.components.iter().any(|c| c.by_hand.as_deref() == Some(item.name.as_str())))
        .map(|(part, item)| Missing { valid_from: period.valid_from.clone(), part, name: item.name.clone() })
        .collect()
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Report {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub circuit_model: Option<crate::circuit_model::CircuitModelInfo>,
    /// Only calibrations that actually contributed to a recorded amount in this report.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub circuit_models: Vec<crate::circuit_model::CircuitModelInfo>,
    pub from: String,
    pub to: String,
    pub step: Step,
    pub consumers: Vec<Consumer>,
    pub rows: Vec<ReportRow>,
    pub total: ReportRow,
    /// Hours an immersion heater ran whose power is not set, so it has no energy.
    pub heater_hours_without_power: BTreeMap<String, f64>,
    pub tariffs: bool,
    /// A tariff of the range has a component whose VAT treatment is not decided; it counts with VAT.
    #[serde(default)]
    pub vat_unchecked: bool,
    /// The prices the tariffs of the range need and nobody entered: the costs leave them out.
    #[serde(default)]
    pub partial: Vec<Missing>,
    /// How the energy of the time without recorded values is projected.
    #[serde(default)]
    pub projection: Projection,
    /// The first day of the first tariff period, where time of the range lies before it and is
    /// priced with that period's prices.
    #[serde(default)]
    pub assumed_from: Option<String>,
    /// Energy remains unassigned while circuits are known; their actual shares are unknown.
    #[serde(default)]
    pub circuits_unknown: bool,
}

impl Report {
    /// A consumer with no assigned energy may still have received heat during an unresolved interval.
    pub fn allocation_missing(&self, consumer: Consumer) -> bool {
        self.total.consumers.get(consumer.code()).is_none_or(|c| c.kwh == 0.0 && c.projected_kwh == 0.0)
            && (self.row_allocation_missing(&self.total, consumer, false) || self.row_allocation_missing(&self.total, consumer, true))
    }

    /// The same distinction for one chart interval, preserving gaps beside known allocations.
    pub fn row_allocation_missing(&self, row: &ReportRow, consumer: Consumer, projected: bool) -> bool {
        let amount = |cost: &ConsumerCost| if projected { cost.projected_kwh } else { cost.kwh };
        let possible = row.consumers.get(consumer.code()).is_some_and(|cost| {
            (if projected { cost.projected_possible_kwh } else { cost.possible_kwh }) > 0.0
        });
        let unknown = if consumer == Consumer::HotWater {
            row.has_unknown_pump_use(projected)
        } else {
            consumer.circuit().is_some() && (possible || row.has_unknown_pump_use(projected)
                || unassigned_energy(row).any(|cost| amount(cost) != 0.0) || (!projected && row.seconds > 0 && row.covered == 0))
        };
        unknown && row.consumers.get(consumer.code()).is_none_or(|cost| amount(cost) == 0.0)
    }

    /// Known money remains displayable without power coverage, including allocated fixed fees.
    pub fn row_cost(&self, row: &ReportRow, consumer: Consumer, projected: bool) -> Option<f64> {
        let cost = row.consumers.get(consumer.code())?;
        let value = if projected { cost.projected_chf } else { cost.chf };
        let projection = row.projected_seconds > 0 || row.forecast_seconds > 0 || row.projected_kwh != 0.0;
        let known = if projected { projection } else { row.covered > 0 || row.kwh != 0.0 || projection };
        (value != 0.0 || (known && !self.row_allocation_missing(row, consumer, projected))).then_some(value)
    }

    /// Fixed fees without a consumer remain known even without a power-based forecast.
    pub fn row_unallocated_cost(&self, row: &ReportRow, projected: bool) -> Option<f64> {
        let value = if projected { row.projected_fees_unallocated_chf } else { row.fees_unallocated_chf };
        let known = if projected { row.projected_seconds > 0 || row.forecast_seconds > 0 } else { row.seconds > 0 };
        (value != 0.0 || known).then_some(value)
    }
}

fn row_has_unassigned_energy(row: &ReportRow) -> bool {
    row.shared_kwh != 0.0 || row.shared_projected_kwh != 0.0 || unassigned_energy(row).any(|cost| cost.kwh != 0.0 || cost.projected_kwh != 0.0)
}

fn unassigned_energy(row: &ReportRow) -> impl Iterator<Item = &ConsumerCost> {
    [Consumer::Heating, Consumer::Cooling, Consumer::Other, Consumer::Pool].into_iter()
        .filter_map(move |consumer| row.consumers.get(consumer.code()))
}

/// A tariff period prepared for the calculation.
struct Tariff<'a> {
    from_day: i64,
    period: &'a TariffPeriod,
    /// Weekday mask (bit 1 Monday … bit 7 Sunday), first and last minute of the high tariff.
    windows: Vec<(u8, u32, u32)>,
    low_dates: BTreeSet<i64>,
    vat: f64,
}

impl Tariff<'_> {
    fn high(&self, day: i64, minute: u32) -> bool {
        self.period.time_of_use
            && !self.low_dates.contains(&day)
            && self.windows.iter().any(|(mask, from, to)| mask & (1 << zurich::weekday(day)) != 0 && minute >= *from && minute < *to)
    }

    /// CHF per kWh at the given tariff, VAT included: added to each component that carries VAT.
    fn price(&self, high: bool) -> f64 {
        let rappen: f64 = self
            .period
            .components
            .iter()
            .map(|c| if self.period.time_of_use && !high { c.price_low } else { c.price } * if c.vat == Some(false) { 1.0 } else { self.vat })
            .sum();
        rappen / 100.0
    }

    fn rate(&self, day: i64, minute: u32) -> (TariffBand, f64) {
        let high = self.high(day, minute);
        let band = if !self.period.time_of_use { TariffBand::Flat } else if high { TariffBand::High } else { TariffBand::Low };
        (band, self.price(high))
    }

    /// CHF of the fixed fees of one day, VAT included.
    fn fees_of_day(&self, day: i64) -> f64 {
        let (year, month, _) = zurich::civil_from_days(day);
        let per_day: f64 = self
            .period
            .fees
            .iter()
            .map(|f| match f.interval {
                Interval::Month => f.amount / zurich::days_in_month(year, month) as f64,
                Interval::Year => f.amount / zurich::days_in_year(year) as f64,
            })
            .sum();
        per_day * self.vat
    }
}

fn prepare(settings: &EnergySettings) -> Vec<Tariff<'_>> {
    let mut tariffs: Vec<Tariff> = settings
        .periods
        .iter()
        .filter_map(|period| {
            let windows = period
                .high_windows
                .iter()
                .filter_map(|w| {
                    let minutes = |text: &str| text.split_once(':').and_then(|(h, m)| Some(h.parse::<u32>().ok()? * 60 + m.parse::<u32>().ok()?));
                    let mask = w.days.iter().filter(|d| (1..=7).contains(*d)).fold(0u8, |m, d| m | (1 << d));
                    Some((mask, minutes(&w.from)?, minutes(&w.to)?))
                })
                .collect();
            Some(Tariff {
                from_day: zurich::parse_date(&period.valid_from)?,
                period,
                windows,
                low_dates: period.low_dates.iter().filter_map(|d| zurich::parse_date(d)).collect(),
                vat: if period.vat_included { 1.0 } else { 1.0 + period.vat_percent / 100.0 },
            })
        })
        .collect();
    tariffs.sort_by_key(|t| t.from_day);
    tariffs
}

/// The tariff of a day: the period in force, or before the first period the first one, whose
/// prices are then assumed (`true`). `None` without any period.
fn tariff_at<'a, 'b>(tariffs: &'b [Tariff<'a>], day: i64) -> Option<(&'b Tariff<'a>, bool)> {
    match tariffs.iter().rev().find(|t| t.from_day <= day) {
        Some(tariff) => Some((tariff, false)),
        None => tariffs.first().map(|tariff| (tariff, true)),
    }
}

/// Hourly rows of `[start, end)`, cut at the full hours: their UTC bounds and the local start of
/// their hour as the label.
fn hour_bounds(start: i64, end: i64) -> Vec<(i64, i64, String)> {
    let mut rows = Vec::new();
    let mut t = start;
    while t < end {
        let hour = t - t.rem_euclid(HOUR);
        let local = zurich::local(hour);
        let label = format!("{} {:02}:00", zurich::format_date(local.div_euclid(zurich::DAY)), local.rem_euclid(zurich::DAY) / HOUR);
        let next = (hour + HOUR).min(end);
        rows.push((t, next, label));
        t = next;
    }
    rows
}

/// The rows of a report: their UTC bounds and labels.
fn row_bounds(from_day: i64, to_day: i64, step: Step) -> Vec<(i64, i64, String)> {
    let (start, stop) = (zurich::midnight(from_day), zurich::midnight(to_day + 1));
    let mut rows = Vec::new();
    match step {
        Step::Hour => rows = hour_bounds(start, stop),
        Step::Day => {
            for day in from_day..=to_day {
                rows.push((zurich::midnight(day), zurich::midnight(day + 1), zurich::format_date(day)));
            }
        }
        Step::Month | Step::Year => {
            let (mut year, mut month, _) = zurich::civil_from_days(from_day);
            if step == Step::Year {
                month = 1;
            }
            loop {
                let first = zurich::days_from_civil(year, month, 1);
                let (next_year, next_month) = match step {
                    Step::Year => (year + 1, 1),
                    _ if month == 12 => (year + 1, 1),
                    _ => (year, month + 1),
                };
                let next = zurich::days_from_civil(next_year, next_month, 1);
                let label = if step == Step::Year { format!("{year:04}") } else { format!("{year:04}-{month:02}") };
                rows.push((zurich::midnight(first).max(start), zurich::midnight(next).min(stop), label));
                if next > to_day {
                    break;
                }
                (year, month) = (next_year, next_month);
            }
        }
    }
    rows
}

/// The number of rows a report of the range would have.
pub fn row_count(from_day: i64, to_day: i64, step: Step) -> usize {
    let days = (to_day - from_day + 1).max(0) as usize;
    match step {
        Step::Hour => days * 25,
        Step::Day => days,
        Step::Month => days / 28 + 2,
        Step::Year => days / 365 + 2,
    }
}

/// The costs of the range `from_day` to `to_day` (local dates, both included) from the stored
/// buckets, per `step`, as far as `now`; nothing is projected.
pub fn report(rows: &[EnergyRow], settings: &EnergySettings, from_day: i64, to_day: i64, step: Step, now: i64) -> Report {
    costs(rows, settings, &Range::days(from_day, to_day, step), now, None)
}

/// `report` with the energy of the time without recorded values projected by the models
/// `projection::models` fits to `context`, and every enabled circuit of `context` listed.
///
/// Each quarter hour of the range gets the power of each heat pump consumer's model at its hour
/// times its seconds without recorded values: the past seconds without values, and every second
/// after now up to the end of the range. The projected energy costs the tariff of its quarter hour,
/// high or low, with VAT as the measured energy; energy of a time no tariff prices stays without a
/// price and marks the costs incomplete. The fixed fees up to now are costs, those after now are
/// projected costs, both allocated by the measured and projected energy of their day. The 95 %
/// range of measured and projected energy is ± 1.96 × √(Σ σ² × projected hours) over the
/// consumers, with σ the standard deviation of the hourly residuals of each model; it exists
/// where every projecting model has `projection::MIN_FIT_HOURS` covered hours.
pub fn report_projected(rows: &[EnergyRow], settings: &EnergySettings, from_day: i64, to_day: i64, step: Step, now: i64, context: &Context) -> Report {
    costs(rows, settings, &Range::days(from_day, to_day, step), now, Some(context))
}

/// `report_projected` of the time from `start` to `end` per hour, such as the 24 hours up to now:
/// the rows are cut at the full hours, so a start or an end inside an hour gives a partial first or
/// last row. `rows` holds the quarter hours from the one of `start` on, as `clip` gives them.
pub fn report_window(rows: &[EnergyRow], settings: &EnergySettings, start: i64, end: i64, now: i64, context: &Context) -> Report {
    report_interval(rows, settings, start..end, Step::Hour, now, context)
}

/// Report an exact interval, clipping the first and last local hour, day, month or year.
/// Hourly 24-hour reports prefer recorded local-hour comparisons for elapsed gaps. Future hours
/// keep the fitted forecast. Both use the tariff of the time for which energy is reported.
pub fn report_interval(rows: &[EnergyRow], settings: &EnergySettings, interval: std::ops::Range<i64>, step: Step, now: i64, context: &Context) -> Report {
    costs(rows, settings, &Range::window(interval.start, interval.end, step), now, Some(context))
}

/// The quarter hour cut by the start or the end of a stretch.
#[derive(Clone, Debug, PartialEq)]
pub enum Edge {
    /// Its rows as far as the stretch reaches, computed from the raw samples; none where nothing
    /// was measured in that part.
    Measured(i64, Vec<EnergyRow>),
    /// Its raw samples are gone, so its part inside the stretch cannot be told apart: nothing of it
    /// counts as measured, and the projection covers that time.
    Unavailable(i64),
}

/// The quarter hour `bucket` cut by the start or the end of a stretch: `part` its rows computed
/// from the raw samples over the part inside the stretch, `whole` those over the whole quarter hour
/// as far as now, `stored` whether stored rows hold it. A stored quarter hour without any raw
/// samples cannot be measured; otherwise the part counts as computed, also with no rows.
pub fn edge(bucket: i64, stored: bool, whole: &[EnergyRow], part: Vec<EnergyRow>) -> Edge {
    if part.is_empty() && whole.is_empty() && stored { Edge::Unavailable(bucket) } else { Edge::Measured(bucket, part) }
}

/// The buckets of a stretch that starts or ends inside a quarter hour: `rows` holds whole quarter
/// hours from the one of its start on, and each edge replaces the rows of its quarter hour, also
/// with none. No bucket from `end` on stays.
pub fn clip(mut rows: Vec<EnergyRow>, edges: Vec<Edge>, end: i64) -> Vec<EnergyRow> {
    for edge in edges {
        let (bucket, measured) = match edge {
            Edge::Measured(bucket, measured) => (bucket, measured),
            Edge::Unavailable(bucket) => (bucket, Vec::new()),
        };
        rows.retain(|r| r.bucket != bucket);
        rows.extend(measured);
    }
    rows.retain(|r| r.bucket < end);
    rows.sort_by(|x, y| (x.bucket, x.consumer).cmp(&(y.bucket, y.consumer)));
    rows
}

/// The time of a report: its UTC bounds, its local days, its step and the bounds of its rows.
struct Range {
    start: i64,
    end: i64,
    from_day: i64,
    to_day: i64,
    step: Step,
    bounds: Vec<(i64, i64, String)>,
    rolling_day: bool,
}

impl Range {
    fn days(from_day: i64, to_day: i64, step: Step) -> Range {
        Range { start: zurich::midnight(from_day), end: zurich::midnight(to_day + 1), from_day, to_day, step, bounds: row_bounds(from_day, to_day, step), rolling_day: false }
    }

    fn window(start: i64, end: i64, step: Step) -> Range {
        let end = end.max(start);
        let last = if end > start { end - 1 } else { start };
        let (from_day, to_day) = (zurich::local_day(start), zurich::local_day(last));
        let bounds = if start == end {
            Vec::new()
        } else if step == Step::Hour {
            hour_bounds(start, end)
        } else {
            let mut bounds = row_bounds(from_day, to_day, step);
            if let Some(first) = bounds.first_mut() { first.0 = start; }
            if let Some(last) = bounds.last_mut() { last.1 = end; }
            bounds
        };
        let rolling_day = step == Step::Hour && end.saturating_sub(start) == zurich::DAY;
        Range { start, end, from_day, to_day, step, bounds, rolling_day }
    }
}

/// Comparisons contain only confirmed assignments. Inferred recipients never become observations
/// for the next quarter or training inputs for the projection.
struct AllocationEvidence {
    quarter: BTreeMap<i64, [f64; 4]>,
    total: [f64; 4],
    installed: [f64; 4],
    profile: crate::projection::GapProfile,
    comparable: BTreeMap<(i64, u8), [f64; 4]>,
}

impl AllocationEvidence {
    fn new(rows: &[EnergyRow], context: Option<&Context>, now: i64) -> Option<Self> {
        let actual_buckets: BTreeSet<i64> = rows.iter().map(|row| row.bucket).collect();
        let history = context.into_iter().flat_map(|context| context.fit.iter().chain(&context.assignment_history))
            .filter(|row| !actual_buckets.contains(&row.bucket));
        let mut quarter = BTreeMap::<i64, [f64; 4]>::new();
        let mut total = [0.0; 4];
        let mut recorded = Vec::new();
        for row in rows.iter().chain(history).filter(|row| row.bucket < now && row.amount.is_finite() && row.amount > 0.0 && row.covered > 0) {
            let Some(consumer) = Consumer::MEASURED_RECIPIENTS.iter().position(|&consumer| consumer == row.consumer) else { continue };
            quarter.entry(row.bucket).or_default()[consumer] += row.amount;
            total[consumer] += row.amount;
            recorded.push(row.clone());
        }
        let installed = Consumer::MEASURED_RECIPIENTS.map(|consumer|
            if context.is_some_and(|context| context.installed_recipients.contains(&consumer)) { 1.0 } else { 0.0 });
        (!recorded.is_empty() || installed.iter().any(|&weight| weight > 0.0)).then(|| Self {
            quarter, total, installed, profile: crate::projection::GapProfile::for_allocation(&recorded), comparable: BTreeMap::new(),
        })
    }

    fn split(&mut self, bucket: i64, energy: f64, consumer: Consumer, mask: u8) -> Option<[Option<(Consumer, f64)>; 4]> {
        self.split_with_recipients(bucket, energy, mask).or_else(|| {
            // If no known recipient could have been on, recorded power can still include
            // charging or standby consumption. Use the complete plant's evidence in that case.
            (consumer == Consumer::PumpTotal && mask != ALL_PUMP_RECIPIENTS)
                .then(|| self.split_with_recipients(bucket, energy, ALL_PUMP_RECIPIENTS)).flatten()
        })
    }

    fn split_with_recipients(&mut self, bucket: i64, energy: f64, mask: u8) -> Option<[Option<(Consumer, f64)>; 4]> {
        if mask == 0 { return None; }
        let consumers = Consumer::MEASURED_RECIPIENTS;
        let has_weight = |weights: &[f64; 4]| weights.iter().enumerate()
            .any(|(index, &weight)| mask & (1 << index) != 0 && weight > 0.0);
        let weights = self.quarter.get(&bucket).copied().filter(has_weight).unwrap_or_else(|| {
            let hour = bucket - bucket.rem_euclid(HOUR);
            *self.comparable.entry((hour, mask)).or_insert_with(|| self.profile.for_unassigned_with_recipients(hour, mask)
                .map_or_else(|| if has_weight(&self.total) { self.total } else { self.installed },
                    |observed| consumers.map(|consumer| observed.energy(consumer, HOUR))))
        });
        let weights: [f64; 4] = std::array::from_fn(|index| if mask & (1 << index) != 0 { weights[index] } else { 0.0 });
        let sum: f64 = weights.iter().sum();
        if sum <= 0.0 { return None; }
        let mut recipients = weights.iter().filter(|&&weight| weight > 0.0).count();
        let mut remainder = energy;
        Some(std::array::from_fn(|index| {
            let weight = weights[index];
            if weight <= 0.0 { return None; }
            recipients -= 1;
            let amount = if recipients == 0 { remainder } else { energy * (weight / sum) };
            remainder -= amount;
            Some((consumers[index], amount))
        }))
    }
}

const ALL_PUMP_RECIPIENTS: u8 = (1 << Consumer::MEASURED_RECIPIENTS.len()) - 1;

/// Limit historical purpose-only readings to recipients capable of that purpose.
fn comparable_recipients(consumer: Consumer, candidates: Option<u8>, context: Option<&Context>) -> u8 {
    let installed_circuits = || context.into_iter().flat_map(|context| &context.installed_recipients)
        .fold(0, |mask, &c| mask | circuit_bit(c));
    match consumer {
        Consumer::PumpTotal => candidates.unwrap_or(ALL_PUMP_RECIPIENTS),
        Consumer::Heating | Consumer::Cooling => candidates.unwrap_or_else(installed_circuits),
        Consumer::Pool => {
            let pools = context.into_iter().flat_map(|context| &context.pool_circuits)
                .copied().filter_map(Consumer::of_circuit).fold(0, |mask, c| mask | circuit_bit(c));
            if pools == 0 { installed_circuits() } else { pools }
        }
        _ => 0,
    }
}

fn assign_unknown_recorded<'a>(
    rows: &'a [EnergyRow], evidence: Option<&mut AllocationEvidence>, context: Option<&Context>, range: &Range, now: i64,
) -> std::borrow::Cow<'a, [EnergyRow]> {
    let mask = |row: &EnergyRow| {
        if row.amount <= 0.0 || row.bucket >= range.end.min(now) || row.bucket.saturating_add(QUARTER) <= range.start
            || (row.consumer == Consumer::Heating && context.is_some_and(|context| context.circuit_model_at(row.bucket).is_some())) {
            return None;
        }
        let mask = comparable_recipients(row.consumer, row.candidates, context);
        (mask != 0 || row.consumer == Consumer::PumpTotal).then_some(mask)
    };
    let Some(evidence) = evidence.filter(|_| rows.iter().any(|row| mask(row).is_some())) else {
        return std::borrow::Cow::Borrowed(rows);
    };
    let mut assigned = Vec::with_capacity(rows.len());
    for row in rows {
        let split = mask(row).and_then(|mask| evidence.split(row.bucket, row.amount, row.consumer, mask));
        if let Some(split) = split {
            for (consumer, amount) in split.into_iter().flatten() {
                assigned.push(EnergyRow { consumer, amount, candidates: None, ..row.clone() });
            }
        } else {
            assigned.push(row.clone());
        }
    }
    std::borrow::Cow::Owned(assigned)
}

fn costs(rows: &[EnergyRow], settings: &EnergySettings, range: &Range, now: i64, context: Option<&Context>) -> Report {
    let tariffs = prepare(settings);
    let a = &settings.assignment;
    let mut out: Vec<ReportRow> = range
        .bounds
        .iter()
        .cloned()
        .map(|(start, end, label)| ReportRow { label, start, end, seconds: (end.min(now) - start).max(0), ..ReportRow::default() })
        .collect();
    let mut without_power: BTreeMap<String, f64> = BTreeMap::new();
    let mut present: BTreeSet<Consumer> = [Consumer::HotWater].into_iter().collect();
    let mut used_models = BTreeMap::new();
    let mut circuits: BTreeSet<Consumer> = context.iter().flat_map(|c| c.circuits.iter().filter_map(|u| Consumer::of_circuit(*u))).collect();
    let recorded_rows = rows;
    let has_unassigned = recorded_rows.iter().chain(context.into_iter().flat_map(|context| &context.fit))
        .any(|row| (matches!(row.consumer, Consumer::Other | Consumer::PumpTotal) || is_shared(row.consumer)) && row.amount > 0.0);
    let mut evidence = has_unassigned.then(|| AllocationEvidence::new(recorded_rows, context, now)).flatten();
    let measured = pump_allocation_inputs(recorded_rows);
    let assigned = assign_unknown_recorded(&measured, evidence.as_mut(), context, range, now);
    let assigned = match context {
        Some(context) => context.with_legacy_circuit_allocations(assigned),
        None => assigned,
    };
    let rows = allocate_recorded_candidates(&assigned, context);
    let selected = rows.iter().filter(|row| row.bucket < range.end && row.bucket.saturating_add(QUARTER) > range.start);
    for row in selected.clone() {
        if row.consumer.circuit().is_some() { circuits.insert(row.consumer); }
        if is_shared(row.consumer) && let Some(mask) = row.candidates {
            circuits.extend(Consumer::CIRCUITS.into_iter().filter(|c| mask & circuit_bit(*c) != 0));
        }
    }
    let circuits: Vec<_> = circuits.into_iter().collect();
    present.extend(circuits.iter().copied());
    if a.heater_buffer_kw.is_some() {
        present.insert(Consumer::HeaterBuffer);
    }
    if a.heater_hot_water_kw.is_some() {
        present.insert(Consumer::HeaterHotWater);
    }
    let mut bucket_covered: BTreeMap<i64, i64> = BTreeMap::new();
    let mut day_energy: BTreeMap<i64, BTreeMap<String, f64>> = BTreeMap::new();
    let mut possible_day_energy: BTreeMap<(i64, Consumer, Consumer), f64> = BTreeMap::new();
    // the report row that holds a time, found by its start
    let row_of = |out: &[ReportRow], t: i64| out.partition_point(|r| r.start <= t).checked_sub(1).filter(|i| t < out[*i].end);
    // a bucket that begins before a start inside its quarter hour holds the energy from the start on
    // (`clip`) and belongs to the first row
    let first = |bucket: i64| bucket.max(range.start);
    for row in selected {
        let Some(index) = row_of(&out, first(row.bucket)) else { continue };
        let target = &mut out[index];
        let local = zurich::local(first(row.bucket));
        let (day, minute) = (local.div_euclid(zurich::DAY), (local.rem_euclid(zurich::DAY) / 60) as u32);
        let power = match row.consumer {
            Consumer::HeaterBuffer => a.heater_buffer_kw,
            Consumer::HeaterHotWater => a.heater_hot_water_kw,
            _ => Some(1.0),
        };
        let cost = target.consumers.entry(row.consumer.code().to_owned()).or_default();
        if row.consumer.heater() {
            cost.hours = Some(cost.hours.unwrap_or(0.0) + row.amount);
            if power.is_none() && row.amount > 0.0 {
                *without_power.entry(row.consumer.code().to_owned()).or_default() += row.amount;
                present.insert(row.consumer);
            }
        } else {
            let entry = bucket_covered.entry(row.bucket).or_default();
            *entry = (*entry).max(row.covered);
        }
        let kwh = row.amount * power.unwrap_or(0.0);
        if kwh != 0.0 && row.consumer != Consumer::PumpTotal {
            present.insert(row.consumer);
        }
        cost.kwh += kwh;
        *day_energy.entry(day).or_default().entry(row.consumer.code().to_owned()).or_default() += kwh;
        let charge = tariff_at(&tariffs, day).map(|(tariff, _)| {
            let (band, price) = tariff.rate(day, minute);
            (band, kwh * price)
        });
        match charge {
            Some((band, chf)) => {
                if matches!(band, TariffBand::High) {
                    cost.high_kwh += kwh;
                } else {
                    cost.low_kwh += kwh;
                }
                cost.energy_chf += chf;
                if power.is_some() && (row.covered > 0 || kwh != 0.0) {
                    target.tariff_breakdown.record(band, kwh, chf, TariffAmountKind::Recorded);
                }
            }
            None => cost.untariffed_kwh += kwh,
        }
        if is_shared(row.consumer) {
            let charge = charge.map(|(_, chf)| chf);
            let mut allocated = false;
            let period = (first(row.bucket), (row.bucket + QUARTER).min(range.end).min(now));
            if row.consumer == Consumer::Heating && kwh > 0.
                && let Some(context) = context
                && let Some(model) = context.circuit_model_at(row.bucket)
                && let Some(shares) = if period.1-period.0 == QUARTER { model.shares(row.bucket, row.candidates) }
                    else { context.partial_circuit_shares.get(&period).copied() }
            {
                used_models.entry(model.info.block_start).or_insert(&model.info);
                let supported = model.info.supports_allocation();
                allocated = supported;
                for (circuit, share) in shares {
                    let value = target.consumers.entry(circuit.code().to_owned()).or_default();
                    let (energy, price) = if supported { (&mut value.modelled_kwh, &mut value.modelled_chf) }
                        else { (&mut value.scenario_kwh, &mut value.scenario_chf) };
                    *energy.get_or_insert(0.) += kwh * share;
                    if let Some(chf) = charge { *price.get_or_insert(0.) += chf * share; }
                }
            }
            possible_for(target, &circuits, row.candidates, kwh, charge, false, allocated);
            for c in circuits.iter().filter(|c| row.candidates.is_none_or(|bits| bits & circuit_bit(**c) != 0)) {
                *possible_day_energy.entry((day, row.consumer, *c)).or_default() += kwh;
            }
        }
    }
    for (bucket, seconds) in &bucket_covered {
        if let Some(index) = row_of(&out, first(*bucket)) {
            out[index].covered += seconds;
        }
    }
    let models = context.map(crate::projection::models);
    let projecting: Vec<(Consumer, &crate::projection::Model)> =
        models.iter().flatten().filter(|(_, m)| m.method != Method::None).map(|(c, m)| (*c, m)).collect();
    let gap_profile = context.filter(|_| range.rolling_day || projecting.is_empty()).and_then(|context| {
        let recorded: &[EnergyRow] = if range.rolling_day { &context.fit } else { recorded_rows };
        crate::projection::GapProfile::new(recorded, Some(context), range.start, range.end, now)
    });
    let mut hourly_gap = (i64::MIN, None);
    let mut gap_method = None;
    let mut gap_seconds = 0;
    // the past seconds without values, the seconds after now, and of both those whose hour has no
    // recorded outdoor temperature
    let (mut projected_seconds, mut forecast_seconds, mut normal_seconds) = (0_i64, 0_i64, 0_i64);
    // the lowest and the highest price per kWh of the quarter hours that carry projected energy and
    // have a tariff; a price may be zero or negative
    let mut prices: Option<(f64, f64)> = None;
    if let (Some(context), Some(models)) = (context, &models)
        && (!projecting.is_empty() || gap_profile.is_some()) {
        // every quarter hour of the range, the first and the last one as far as the range reaches
        let mut bucket = range.start - range.start.rem_euclid(QUARTER);
        while bucket < range.end {
            let (from, stop) = (first(bucket), (bucket + QUARTER).min(range.end));
            let elapsed = (stop.min(now) - from).max(0);
            let hour = bucket - bucket.rem_euclid(HOUR);
            let uncovered = elapsed - bucket_covered.get(&bucket).copied().unwrap_or(0).clamp(0, elapsed);
            if uncovered > 0 && hour != hourly_gap.0 {
                hourly_gap = (hour, gap_profile.as_ref().and_then(|profile| profile.at(hour)));
            }
            let gap = hourly_gap.1.as_ref().filter(|_| uncovered > 0);
            let (empirical, missing) = if gap.is_some() { (uncovered, 0) }
                else if projecting.is_empty() { (0, 0) }
                else { (0, uncovered) };
            let future = if projecting.is_empty() { 0 } else { (stop - from.max(now)).max(0) };
            let restored = empirical + missing;
            if let (true, Some(index)) = (restored + future > 0, row_of(&out, from)) {
                let local = zurich::local(from);
                let (day, minute) = (local.div_euclid(zurich::DAY), (local.rem_euclid(zurich::DAY) / 60) as u32);
                let rate = tariff_at(&tariffs, day).map(|(tariff, _)| tariff.rate(day, minute));
                let target = &mut out[index];
                target.projected_seconds += restored;
                target.forecast_seconds += future;
                projected_seconds += restored;
                forecast_seconds += future;
                if let Some((band, _)) = rate {
                    target.tariff_breakdown.record(band, 0.0, 0.0, TariffAmountKind::Projected);
                }
                if let Some(gap) = gap {
                    gap_seconds += empirical;
                    gap_method = Some(match (gap_method, gap.method) {
                        (Some(Method::Mean), _) | (_, Method::Mean) => Method::Mean,
                        (Some(Method::ProfileDay), _) | (_, Method::ProfileDay) => Method::ProfileDay,
                        _ => Method::ProfileWeek,
                    });
                }
                let temperature = missing > 0 && projecting.iter().any(|(_, model)| model.uses_temperature_at(hour, context, None, false));
                let empirical_temperature = empirical > 0 && projecting.iter().any(|(consumer, model)|
                    context.simulation.contains_key(consumer.code()) && model.uses_temperature_at(hour, context, None, true));
                let future_temperature = future > 0 && projecting.iter().any(|(c, model)| model.uses_temperature_at(hour, context, context.circuit_modes.get(c.code()).copied(), true));
                let duration = (if temperature { missing } else { 0 }) + (if empirical_temperature { empirical } else { 0 })
                    + (if future_temperature { future } else { 0 });
                if duration > 0 {
                    let (value, from_normal) = context.temperature(hour);
                    if from_normal {
                        normal_seconds += duration;
                        TemperatureSummary::record(&mut target.climate_outdoor, value, duration);
                    } else {
                        TemperatureSummary::record(&mut target.measured_outdoor, value, duration);
                    }
                }
                for (consumer, model) in models {
                    let recorded = gap.map_or(0., |gap| model.adjust_gap_energy(gap.energy(*consumer, empirical), hour, empirical, context));
                    let kwh = recorded + model.projected_energy(*consumer, hour, missing, future, context);
                    if kwh == 0.0 {
                        continue;
                    }
                    if let Some((band, price)) = rate {
                        target.tariff_breakdown.record(band, kwh, kwh * price, TariffAmountKind::Projected);
                        prices = Some(prices.map_or((price, price), |(low, high)| (low.min(price), high.max(price))));
                    }
                    let mut recipients = [Some((*consumer, kwh)), None, None, None];
                    let mask = comparable_recipients(*consumer, None, Some(context));
                    if mask != 0 && let Some(evidence) = &mut evidence && let Some(split) = evidence.split(bucket, kwh, *consumer, mask) {
                        recipients = split;
                    }
                    for (recipient, amount) in recipients.into_iter().flatten() {
                        if recipient != Consumer::PumpTotal { present.insert(recipient); }
                        let cost = target.consumers.entry(recipient.code().to_owned()).or_default();
                        cost.projected_kwh += amount;
                        match rate {
                            Some((_, price)) => cost.projected_chf += amount * price,
                            None => cost.projected_untariffed_kwh += amount,
                        }
                        if is_shared(recipient) {
                            possible_for(target, &circuits, None, amount, rate.map(|(_, price)| amount * price), true, false);
                            for c in &circuits {
                                *possible_day_energy.entry((day, recipient, *c)).or_default() += amount;
                            }
                        }
                        *day_energy.entry(day).or_default().entry(recipient.code().to_owned()).or_default() += amount;
                    }
                }
            }
            bucket += QUARTER;
        }
    }
    // the fixed fees of each local day, by the tariff in force that day, allocated by the energy of
    // that whole day and spread over the rows by time, so every step gives the same sums: the time
    // up to now as costs, the time after now as projected costs where the report projects
    for day in range.from_day..=range.to_day {
        let (day_start, day_end) = (zurich::midnight(day), zurich::midnight(day + 1));
        let (from, to) = (day_start.max(range.start), day_end.min(range.end));
        let Some((tariff, _)) = tariff_at(&tariffs, day) else { continue };
        let per_second = tariff.fees_of_day(day) / (day_end - day_start) as f64;
        if to <= from || per_second == 0.0 {
            continue;
        }
        let energy = day_energy.get(&day);
        let total_kwh: f64 = energy.map_or(0.0, |e| e.values().sum());
        // the consumer that carries each fraction; `None` is the fraction no consumer carries
        let mut parts: Vec<(Option<String>, f64)> = Vec::new();
        match &settings.fee_allocation {
            FeeAllocation::Energy if total_kwh > 0.0 => {
                parts.extend(energy.into_iter().flatten().map(|(code, kwh)| {
                    ((code != Consumer::PumpTotal.code()).then(|| code.clone()), kwh / total_kwh)
                }));
            }
            FeeAllocation::Fixed { shares } => {
                let mut allocated = 0.0;
                for (code, share) in shares.iter().filter(|(_, share)| **share > 0.0) {
                    let system_only = matches!(code.as_str(), EnergyRow::LEGACY_UNASSIGNED_CODE | EnergyRow::PUMP_TOTAL_CODE);
                    parts.push(((!system_only).then(|| code.clone()), share / 100.0));
                    allocated += share;
                    if !system_only && let Some(consumer) = Consumer::parse(code) {
                        present.insert(consumer);
                    }
                }
                if allocated < 100.0 {
                    parts.push((None, (100.0 - allocated) / 100.0));
                }
            }
            _ => parts.push((None, 1.0)),
        }
        for (lo, hi, projected) in [(from, to.min(now), false), (from.max(now), to, true)] {
            if hi <= lo || (projected && context.is_none()) {
                continue;
            }
            for target in out.iter_mut().filter(|r| r.start < hi && r.end > lo) {
                let fees = per_second * (target.end.min(hi) - target.start.max(lo)) as f64;
                if !projected {
                    target.fees_chf += fees;
                }
                for (code, fraction) in &parts {
                    let amount = fees * fraction;
                    if let Some(shared) = code.as_deref().and_then(Consumer::parse).filter(|c| is_shared(*c)) {
                        for c in &circuits {
                            let fraction = if settings.fee_allocation == FeeAllocation::Energy {
                                let total = energy.and_then(|e| e.get(shared.code())).copied().unwrap_or(0.0);
                                if total <= 0.0 { continue; }
                                possible_day_energy.get(&(day, shared, *c)).copied().unwrap_or(0.0) / total
                            } else { 1.0 };
                            let possible_fee = amount * fraction;
                            let cost = target.consumers.entry(c.code().to_owned()).or_default();
                            cost.possible(0.0, possible_fee, projected);
                            cost.mark_unresolved(false, possible_fee != 0.0);
                        }
                    }
                    match (code, projected) {
                        (Some(code), false) => target.consumers.entry(code.clone()).or_default().fee_chf += amount,
                        (Some(code), true) => target.consumers.entry(code.clone()).or_default().projected_chf += amount,
                        (None, false) => target.fees_unallocated_chf += amount,
                        (None, true) => target.projected_fees_unallocated_chf += amount,
                    }
                }
            }
        }
    }
    for target in &mut out {
        // the share of a row with values never exceeds the row; the last sample may hold past now
        target.covered = target.covered.min(target.seconds);
        for cost in target.consumers.values_mut() {
            cost.chf = cost.energy_chf + cost.fee_chf;
        }
        target.kwh = target.consumers.values().fold(0.0, |sum, cost| sum + cost.kwh);
        target.untariffed_kwh = target.consumers.values().fold(0.0, |sum, cost| sum + cost.untariffed_kwh);
        target.chf = target.consumers.values().map(|c| c.chf).sum::<f64>() + target.fees_unallocated_chf;
        target.projected_kwh = target.consumers.values().fold(0.0, |sum, cost| sum + cost.projected_kwh);
        target.projected_untariffed_kwh = target.consumers.values().fold(0.0, |sum, cost| sum + cost.projected_untariffed_kwh);
        target.projected_chf = target.consumers.values().map(|c| c.projected_chf).sum::<f64>() + target.projected_fees_unallocated_chf;
        // The pump's total-only amount contributes to the system totals, not to the list of consumers.
        target.consumers.remove(Consumer::PumpTotal.code());
        for shared in [Consumer::Heating, Consumer::Cooling, Consumer::Pool] {
            if let Some(cost) = target.consumers.remove(shared.code()) {
                target.shared_kwh += cost.kwh;
                target.shared_chf += cost.chf;
                target.shared_fee_chf += cost.fee_chf;
                target.shared_projected_kwh += cost.projected_kwh;
                target.shared_projected_chf += cost.projected_chf;
            }
        }
    }
    // energy went to the heating or cooling whose circuit is unknown while circuits are known: the page
    // says why; that shared energy keeps its own row beside the circuits
    let circuits_unknown = !circuits.is_empty() && out.iter().any(row_has_unassigned_energy);
    // every listed consumer stands in every row, also with nothing in it
    for row in &mut out {
        for consumer in present.iter().filter(|c| !is_shared(**c)) {
            let cost = row.consumers.entry(consumer.code().to_owned()).or_default();
            if consumer.circuit().is_some() {
                cost.unresolved.get_or_insert_with(Unresolved::default);
            }
        }
    }
    // the rows before the first tariff period with energy or costs are priced with its prices
    let first = tariffs.first();
    for row in &mut out {
        let before = first.is_some_and(|f| row.start < zurich::midnight(f.from_day));
        row.assumed = before && (row.kwh != 0.0 || row.projected_kwh != 0.0 || row.chf != 0.0 || row.projected_chf != 0.0);
    }
    let assumed_from = first.filter(|_| out.iter().any(|r| r.assumed)).map(|f| f.period.valid_from.clone());
    // the periods of the range whose stored selection lacks a price nobody entered, and the rows
    // they are in force during; the first period is in force before its date too
    let mut partial: Vec<Missing> = Vec::new();
    for (i, t) in tariffs.iter().enumerate() {
        let until = tariffs.get(i + 1).map(|next| next.from_day);
        if (i > 0 && t.from_day > range.to_day) || until.is_some_and(|until| until <= range.from_day) {
            continue;
        }
        let missing = missing_prices(t.period);
        if missing.is_empty() {
            continue;
        }
        let start = if i == 0 { i64::MIN } else { zurich::midnight(t.from_day) };
        let end = until.map_or(i64::MAX, zurich::midnight);
        for row in out.iter_mut().filter(|r| r.start < end && r.end > start) {
            row.partial = true;
        }
        partial.extend(missing);
    }
    // energy without any tariff leaves its costs out too
    for row in &mut out {
        row.partial |= row.untariffed_kwh != 0.0 || row.projected_untariffed_kwh != 0.0;
    }
    let mut total = ReportRow {
        label: "total".into(),
        start: range.start,
        end: range.end,
        partial: !partial.is_empty() || out.iter().any(|r| r.partial),
        assumed: assumed_from.is_some(),
        ..ReportRow::default()
    };
    for row in &out {
        total.tariff_breakdown.merge(row.tariff_breakdown);
        TemperatureSummary::merge(&mut total.measured_outdoor, row.measured_outdoor);
        TemperatureSummary::merge(&mut total.climate_outdoor, row.climate_outdoor);
        total.shared_kwh += row.shared_kwh;
        total.shared_chf += row.shared_chf;
        total.shared_fee_chf += row.shared_fee_chf;
        total.shared_projected_kwh += row.shared_projected_kwh;
        total.shared_projected_chf += row.shared_projected_chf;
        total.seconds += row.seconds;
        total.covered += row.covered;
        total.fees_unallocated_chf += row.fees_unallocated_chf;
        total.fees_chf += row.fees_chf;
        total.kwh += row.kwh;
        total.chf += row.chf;
        total.untariffed_kwh += row.untariffed_kwh;
        total.projected_seconds += row.projected_seconds;
        total.forecast_seconds += row.forecast_seconds;
        total.projected_kwh += row.projected_kwh;
        total.projected_chf += row.projected_chf;
        total.projected_untariffed_kwh += row.projected_untariffed_kwh;
        total.projected_fees_unallocated_chf += row.projected_fees_unallocated_chf;
        for (code, cost) in &row.consumers {
            total.consumers.entry(code.clone()).or_default().add(cost);
        }
    }
    let mut projection = Projection::default();
    if let Some(context) = context {
        projection.circuit_inputs.clone_from(&context.circuit_inputs);
        projection.pool_inputs.clone_from(&context.pool_inputs);
        projection.hot_water_inputs.clone_from(&context.hot_water_inputs);
        projection.circuit_modes.clone_from(&context.circuit_modes);
    }
    if let Some(models) = &models {
        for (code, pool) in &mut projection.pool_inputs {
            pool.kw_per_degree = Consumer::parse(code).and_then(|c| models.get(&c)).and_then(|model| model.pool_kw_per_degree);
        }
        let share = |part: i64, whole: i64| if whole > 0 { part as f64 / whole as f64 } else { 0.0 };
        projection.share = share(total.projected_seconds, total.seconds);
        projection.normals_share = share(normal_seconds, projected_seconds + forecast_seconds);
        if normal_seconds > 0 {
            projection.climate_station = Some(settings.assignment.climate_station.as_deref().unwrap_or(crate::climate::LEGACY_STATION).to_owned());
        }
        projection.methods = present
            .iter()
            .filter(|c| !c.heater() && **c != Consumer::Pool)
            .map(|c| {
                let fitted = models.get(c).map_or(Method::None, |m| m.method);
                let method = if gap_seconds == projected_seconds && forecast_seconds == 0 { gap_method.unwrap_or(fitted) } else { fitted };
                (c.code().to_owned(), method)
            })
            .collect();
        // every projecting model needs its residuals for the range; each projects the same hours
        let hours = (projected_seconds + forecast_seconds) as f64 / HOUR as f64;
        let variance: Option<f64> = projecting.iter().map(|(_, m)| m.sigma.map(|s| s * s * hours)).sum();
        if let (Some(variance), true) = (variance, gap_seconds == 0 && projected_seconds + forecast_seconds > 0) {
            let margin = 1.96 * variance.sqrt();
            let (measured, projected) = (total.kwh, total.projected_kwh);
            let estimate = measured + projected;
            projection.range_kwh = Some([(estimate - margin).max(measured), estimate + margin]);
            // the projected energy may lie below its estimate by at most the margin or the estimate
            // itself, and above it by the margin; each kWh of the difference costs a price between
            // the lowest and the highest of the projected quarter hours with a tariff, which may be
            // zero or negative. The range holds the extremes of these products, so its lower bound
            // never exceeds its upper bound. Without any priced projected quarter hour it has none.
            if let Some((price_low, price_high)) = prices {
                let (down, up) = (margin.min(projected.max(0.0)), margin);
                let deviations = [-down * price_low, -down * price_high, up * price_low, up * price_high];
                let lowest = deviations.iter().copied().fold(f64::INFINITY, f64::min);
                let highest = deviations.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                let chf = total.chf + total.projected_chf;
                projection.range_chf = Some([chf + lowest, chf + highest]);
            }
        }
    }
    let circuit_models: Vec<_> = used_models.into_values().cloned().collect();
    Report {
        circuit_model: if let [only] = circuit_models.as_slice() { Some(only.clone()) } else { None },
        circuit_models,
        from: zurich::format_date(range.from_day),
        to: zurich::format_date(range.to_day),
        step: range.step,
        consumers: present.into_iter().filter(|c| !is_shared(*c)).collect(),
        rows: out,
        total,
        heater_hours_without_power: without_power,
        tariffs: !settings.periods.is_empty(),
        vat_unchecked: vat_unchecked(settings, range.from_day, range.to_day),
        partial,
        projection,
        assumed_from,
        circuits_unknown,
    }
}

/// Whether a tariff period in effect on a day of the range adds VAT and has a component whose VAT
/// treatment is not decided; the first period is in effect before its date too.
fn vat_unchecked(settings: &EnergySettings, from_day: i64, to_day: i64) -> bool {
    let tariffs = prepare(settings);
    tariffs.iter().enumerate().any(|(i, t)| {
        let until = tariffs.get(i + 1).map_or(i64::MAX, |next| next.from_day);
        (i == 0 || t.from_day <= to_day) && until > from_day && !t.period.vat_included && t.period.components.iter().any(|c| c.vat.is_none())
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn persisted_forecast_limits_default_for_older_documents_and_validate_together() {
        let old: Assignment = serde_json::from_value(serde_json::json!({"hot_water_rise":3.0})).unwrap();
        assert_eq!((old.heat_limit, old.cool_limit), (15.0, 24.0));
        let mut settings = EnergySettings::default();
        settings.assignment.heat_limit = 13.0;
        settings.assignment.cool_limit = 21.5;
        let saved = serde_json::to_string(&validate(settings.clone()).unwrap()).unwrap();
        let restored: EnergySettings = serde_json::from_str(&saved).unwrap();
        let baseline = restored.assignment.forecast_inputs();
        assert_eq!((baseline.heat_limit, baseline.cool_limit), (13.0, 21.5));
        settings.assignment.cool_limit = 13.0;
        assert_eq!(validate(settings.clone()).unwrap_err().reason, Reason::LimitOrder);
        settings.assignment.heat_limit = -51.0;
        assert_eq!(validate(settings).unwrap_err().reason, Reason::OutOfRange);
    }
    use super::zurich::*;
    use super::*;
    use crate::graphs::Timing;

    /// The JSON of settings with periods of these dates, each with one price and one fee.
    fn periods(list: &[(&str, f64, f64)]) -> Value {
        json!({
            "periods": list.iter().map(|(date, price, fee)| json!({ "valid_from": date, "components": [{ "price": price }], "fees": [{ "amount": fee }] })).collect::<Vec<_>>(),
            "assignment": { "hot_water_rise": 3.0 },
        })
    }

    fn merged(base: &Value, mine: &Value, theirs: &Value) -> (Value, Vec<MergeConflict>) {
        merged_choosing(base, mine, theirs, &[])
    }

    fn merged_choosing(base: &Value, mine: &Value, theirs: &Value, mine_wins: &[&str]) -> (Value, Vec<MergeConflict>) {
        let wins: BTreeSet<String> = mine_wins.iter().map(|s| s.to_string()).collect();
        let mut conflicts = Conflicts { list: Vec::new(), mine_wins: &wins };
        let value = merge_values(base, mine, theirs, &mut Vec::new(), &mut conflicts);
        (value, conflicts.list)
    }

    #[test]
    fn a_value_both_changed_takes_the_value_of_the_user_only_where_he_chose_it() {
        let base = periods(&[("2026-01-01", 30.0, 10.0)]);
        let (mine, theirs) = (periods(&[("2026-01-01", 20.0, 12.0)]), periods(&[("2026-01-01", 30.0, 15.0)]));
        // without a choice the stored value stands and the place is named
        let (value, conflicts) = merged_choosing(&base, &mine, &theirs, &[]);
        assert_eq!((value, conflicts.len()), (periods(&[("2026-01-01", 20.0, 15.0)]), 1));
        // with his choice his value stands, and the place is still named
        let (value, conflicts) = merged_choosing(&base, &mine, &theirs, &["period/2026-01-01/fee/1/amount"]);
        assert_eq!((value, conflicts.len()), (periods(&[("2026-01-01", 20.0, 12.0)]), 1));
        // a period the other save removed while the user changed it stays where he chose it
        let (value, _) = merged_choosing(&base, &mine, &periods(&[]), &["period/2026-01-01"]);
        assert_eq!(value, periods(&[("2026-01-01", 20.0, 12.0)]));
        // a line the user removed while the other save changed it goes where he chose it
        let line = |price: f64| json!({ "price": price });
        let (value, _) = merged_choosing(&json!({ "components": [line(1.0), line(2.0)] }), &json!({ "components": [line(2.0)] }), &json!({ "components": [line(1.5), line(2.0)] }), &["component/1"]);
        assert_eq!(value, json!({ "components": [line(2.0)] }));
    }

    #[test]
    fn a_list_one_side_shortened_and_changed_while_the_other_appended_is_one_choice_for_the_whole_list() {
        let line = |price: f64| json!({ "price": price });
        let base = json!({ "components": [line(1.0), line(2.0)] });
        // this user removed the first line and changed the second; the other save appended a line
        let mine = json!({ "components": [line(2.2)] });
        let theirs = json!({ "components": [line(1.0), line(2.0), line(3.0)] });
        let (value, conflicts) = merged(&base, &mine, &theirs);
        assert_eq!(value, theirs, "without a choice the stored list stands");
        assert_eq!(conflicts, vec![MergeConflict { field: "component".into(), mine: json!([line(2.2)]), theirs: json!([line(1.0), line(2.0), line(3.0)]) }]);
        // his choice takes his whole list, the line the other save appended included
        let (value, conflicts) = merged_choosing(&base, &mine, &theirs, &["component"]);
        assert_eq!((value, conflicts.len()), (mine, 1));
    }

    #[test]
    fn a_merge_takes_the_side_that_changed_a_value_and_names_a_value_both_changed() {
        let base = periods(&[("2026-01-01", 30.0, 10.0)]);
        // one side unchanged, both alike
        assert_eq!(merged(&base, &base, &periods(&[("2026-01-01", 31.0, 10.0)])).0, periods(&[("2026-01-01", 31.0, 10.0)]));
        assert_eq!(merged(&base, &periods(&[("2026-01-01", 32.0, 10.0)]), &base).0, periods(&[("2026-01-01", 32.0, 10.0)]));
        assert_eq!(merged(&base, &periods(&[("2026-01-01", 33.0, 10.0)]), &periods(&[("2026-01-01", 33.0, 10.0)])), (periods(&[("2026-01-01", 33.0, 10.0)]), vec![]));
        // different values of different fields both apply; the same field both changed keeps theirs and is named
        let (value, conflicts) = merged(&base, &periods(&[("2026-01-01", 20.0, 12.0)]), &periods(&[("2026-01-01", 30.0, 15.0)]));
        assert_eq!(value, periods(&[("2026-01-01", 20.0, 15.0)]));
        assert_eq!(conflicts, vec![MergeConflict { field: "period/2026-01-01/fee/1/amount".into(), mine: json!(12.0), theirs: json!(15.0) }]);
    }

    #[test]
    fn a_merge_keeps_a_key_one_side_removed_where_the_other_left_it() {
        let base = json!({ "template": { "city": "Winterthur" }, "name": "a" });
        assert_eq!(merged(&base, &json!({ "name": "a" }), &json!({ "template": { "city": "Winterthur" }, "name": "b" })).0, json!({ "template": null, "name": "b" }));
        // removed by one side, changed by the other: the stored value stays and the removal is named
        let (value, conflicts) = merged(&base, &json!({ "name": "a" }), &json!({ "template": { "city": "Bern" }, "name": "a" }));
        assert_eq!(value, json!({ "template": { "city": "Bern" }, "name": "a" }));
        assert_eq!(conflicts[0].field, "template");
    }

    #[test]
    fn a_merge_matches_periods_by_their_date() {
        let base = periods(&[("2026-01-01", 30.0, 10.0)]);
        // an added period of this user and a price of the other save: both
        let (value, conflicts) = merged(&base, &periods(&[("2026-01-01", 30.0, 10.0), ("2027-01-01", 25.0, 10.0)]), &periods(&[("2026-01-01", 31.0, 10.0)]));
        assert_eq!((value, conflicts), (periods(&[("2026-01-01", 31.0, 10.0), ("2027-01-01", 25.0, 10.0)]), vec![]));
        // the other save added an earlier period: this user's price still reaches his period
        let (value, conflicts) = merged(&base, &periods(&[("2026-01-01", 20.0, 10.0)]), &periods(&[("2025-01-01", 40.0, 10.0), ("2026-01-01", 30.0, 10.0)]));
        assert_eq!((value, conflicts), (periods(&[("2025-01-01", 40.0, 10.0), ("2026-01-01", 20.0, 10.0)]), vec![]));
        // re-dated by this user while the other save left it: the new date
        let (value, conflicts) = merged(&base, &periods(&[("2026-02-01", 30.0, 10.0)]), &base);
        assert_eq!((value, conflicts), (periods(&[("2026-02-01", 30.0, 10.0)]), vec![]));
        // re-dated by this user while the other save changed it: the stored period stays, the new one is added, the old date is named
        let (value, conflicts) = merged(&base, &periods(&[("2026-02-01", 30.0, 10.0)]), &periods(&[("2026-01-01", 35.0, 10.0)]));
        assert_eq!(value, periods(&[("2026-01-01", 35.0, 10.0), ("2026-02-01", 30.0, 10.0)]));
        assert_eq!(conflicts.iter().map(|c| c.field.as_str()).collect::<Vec<_>>(), vec!["period/2026-01-01"]);
        // removed by the other save while this user changed it: removed, his change named
        let (value, conflicts) = merged(&base, &periods(&[("2026-01-01", 20.0, 10.0)]), &periods(&[]));
        assert_eq!(value, periods(&[]));
        assert_eq!((conflicts[0].field.as_str(), conflicts[0].theirs.clone()), ("period/2026-01-01", Value::Null), "the other save removed it");
    }

    #[test]
    fn a_merge_keeps_entries_either_side_appended_or_removed() {
        let line = |price: f64| json!({ "price": price });
        let base = json!({ "components": [line(1.0), line(2.0)] });
        // appended by this user, a price changed by the other save: both
        assert_eq!(merged(&base, &json!({ "components": [line(1.0), line(2.0), line(3.0)] }), &json!({ "components": [line(1.5), line(2.0)] })).0, json!({ "components": [line(1.5), line(2.0), line(3.0)] }));
        // appended by both: both, the same one once
        assert_eq!(merged(&base, &json!({ "components": [line(1.0), line(2.0), line(3.0)] }), &json!({ "components": [line(1.0), line(2.0), line(4.0)] })).0, json!({ "components": [line(1.0), line(2.0), line(4.0), line(3.0)] }));
        // removed by this user, another entry changed by the other save: removed and changed
        assert_eq!(merged(&base, &json!({ "components": [line(2.0)] }), &json!({ "components": [line(1.0), line(2.5)] })).0, json!({ "components": [line(2.5)] }));
        // removed by this user, the same entry changed by the other save: it stays and is named
        let (value, conflicts) = merged(&base, &json!({ "components": [line(2.0)] }), &json!({ "components": [line(1.5), line(2.0)] }));
        assert_eq!(value, json!({ "components": [line(1.5), line(2.0)] }));
        assert_eq!(conflicts[0].field, "component/1");
    }

    #[test]
    fn a_merge_of_typed_settings_names_the_places_of_the_change_log() {
        let settings = |vat: f64, fee: f64| -> EnergySettings {
            let mut s = EnergySettings::default();
            s.periods.push(serde_json::from_value(json!({ "valid_from": "2026-01-01", "components": [{ "name": "Energie", "price": 30.0, "price_low": 30.0 }], "fees": [{ "name": "Grundpreis", "amount": fee, "interval": "month" }], "vat_included": true, "vat_percent": vat })).unwrap());
            s
        };
        let (value, conflicts) = merge(&settings(8.1, 10.0), &settings(8.1, 12.0), &settings(7.7, 15.0), &BTreeSet::new());
        let result: EnergySettings = serde_json::from_value(value).unwrap();
        assert_eq!((result.periods[0].vat_percent, result.periods[0].fees[0].amount), (7.7, 15.0));
        assert_eq!(conflicts, vec![MergeConflict { field: "period/2026-01-01/fee/1/amount".into(), mine: json!(12.0), theirs: json!(15.0) }]);
    }

    fn day(text: &str) -> i64 {
        parse_date(text).unwrap()
    }

    /// The UTC time of a local date and time in Zurich.
    fn at(date: &str, hour: i64, minute: i64) -> i64 {
        let t = midnight(day(date)) + hour * HOUR + minute * 60;
        // across a change of the clock the hours after it shift by the change
        t + offset(midnight(day(date))) - offset(t)
    }

    fn period(from: &str, price: f64) -> TariffPeriod {
        TariffPeriod {
            valid_from: from.into(),
            name: String::new(),
            time_of_use: false,
            components: vec![Component { name: "Energie".into(), price, price_low: price, vat: Some(true), ..Component::default() }],
            high_windows: Vec::new(),
            low_dates: Vec::new(),
            fees: Vec::new(),
            vat_included: true,
            vat_percent: 8.1,
            template: None,
            format: PERIOD_FORMAT,
            date_proposed: false,
        }
    }

    fn settings(periods: Vec<TariffPeriod>) -> EnergySettings {
        EnergySettings { periods, fee_allocation: FeeAllocation::None, assignment: Assignment::default() }
    }

    fn heating(bucket: i64, kwh: f64) -> EnergyRow {
        EnergyRow { bucket, consumer: Consumer::Heating, candidates: None, amount: kwh, covered: QUARTER }
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn the_clock_of_zurich_changes_on_the_last_sundays_of_march_and_october() {
        assert_eq!(format_date(day("2026-03-29")), "2026-03-29");
        assert_eq!(weekday(day("2026-03-29")), 7);
        assert_eq!(weekday(day("2026-01-01")), 4);
        assert_eq!(offset(at("2026-01-15", 12, 0)), 3600);
        assert_eq!(offset(at("2026-07-15", 12, 0)), 7200);
        // 2026-03-29 has 23 hours, 2026-10-25 has 25
        assert_eq!(midnight(day("2026-03-30")) - midnight(day("2026-03-29")), 23 * HOUR);
        assert_eq!(midnight(day("2026-10-26")) - midnight(day("2026-10-25")), 25 * HOUR);
        assert_eq!(midnight(day("2026-03-28")), day("2026-03-28") * DAY - 3600);
        assert_eq!(midnight(day("2026-07-01")), day("2026-07-01") * DAY - 7200);
        // 01:00 UTC is the instant of each change
        let spring = day("2026-03-29") * DAY + 3600;
        assert_eq!((offset(spring - 1), offset(spring)), (3600, 7200));
        let autumn = day("2026-10-25") * DAY + 3600;
        assert_eq!((offset(autumn - 1), offset(autumn)), (7200, 3600));
        assert_eq!(parse_date("2026-02-29"), None);
        assert_eq!(parse_date("2028-02-29"), Some(days_from_civil(2028, 2, 29)));
        assert_eq!(parse_date("26-01-01"), None);
        assert_eq!(parse_date("2026-+1-01"), None, "only digits");
        assert_eq!(days_in_month(2026, 2), 28);
        assert_eq!(days_in_year(2028), 366);
    }

    #[test]
    fn high_and_low_tariff_change_at_the_window_boundaries() {
        let mut p = period("2026-01-01", 30.0);
        p.time_of_use = true;
        p.components = vec![Component { name: "Energie".into(), price: 30.0, price_low: 10.0, vat: Some(true), ..Component::default() }];
        p.high_windows = vec![Window { days: vec![1, 2, 3, 4, 5], from: "07:00".into(), to: "20:00".into() }];
        p.low_dates = vec!["2026-12-25".into()];
        let s = settings(vec![p]);
        let cost_at = |date: &str, h: i64, m: i64| {
            let bucket = at(date, h, m);
            report(&[heating(bucket, 1.0)], &s, day(date), day(date), Step::Day, i64::MAX).total.chf
        };
        // Wednesday 2026-01-07 in winter, Wednesday 2026-07-08 in summer
        for date in ["2026-01-07", "2026-07-08"] {
            assert!(close(cost_at(date, 6, 45), 0.10), "{date} 06:45 is low tariff");
            assert!(close(cost_at(date, 7, 0), 0.30), "{date} 07:00 is high tariff");
            assert!(close(cost_at(date, 19, 45), 0.30), "{date} 19:45 is high tariff");
            assert!(close(cost_at(date, 20, 0), 0.10), "{date} 20:00 is low tariff");
        }
        assert!(close(cost_at("2026-01-10", 12, 0), 0.10), "Saturday is low tariff");
        assert!(close(cost_at("2026-12-25", 12, 0), 0.10), "a low tariff date is low tariff all day");
        let mut rows = [heating(at("2026-01-07", 12, 0), 2.0), heating(at("2026-01-07", 22, 0), 1.0)];
        for row in &mut rows { row.consumer = Consumer::Circuit1; }
        let r = report(&rows, &s, day("2026-01-07"), day("2026-01-07"), Step::Day, i64::MAX);
        let c = &r.total.consumers["circuit_1_1"];
        assert!(close(c.high_kwh, 2.0) && close(c.low_kwh, 1.0), "{c:?}");
        let holiday = report(&[heating(at("2026-12-25", 12, 0), 1.0)], &s,
            day("2026-12-25"), day("2026-12-25"), Step::Day, i64::MAX);
        assert_eq!(holiday.total.tariff_breakdown.high.kwh, None);
        assert_eq!(holiday.total.tariff_breakdown.low.kwh, Some(1.0));
    }

    #[test]
    fn a_full_day_splits_equal_consumption_at_its_distinct_rates_without_the_fixed_fee() {
        let date = "2026-01-07";
        let mut tariff = period("2026-01-01", 40.0);
        tariff.time_of_use = true;
        tariff.components[0].price_low = 10.0;
        tariff.high_windows = vec![Window { days: vec![3], from: "07:00".into(), to: "20:00".into() }];
        tariff.fees.push(Fee { name: "Grundpreis".into(), amount: 31.0, interval: Interval::Month });
        let settings = settings(vec![tariff]);
        let mut rows: Vec<_> = [0, 6, 12, 18].map(|hour| heating(at(date, hour, 0), 2.5)).to_vec();
        rows.push(heating(at(date, 1, 0), 0.0));
        let answer = report(&rows, &settings, day(date), day(date), Step::Hour, i64::MAX);
        let breakdown = answer.total.tariff_breakdown;
        assert_eq!(breakdown.high, TariffAmounts { kwh: Some(5.0), chf: Some(2.0), ..TariffAmounts::default() });
        assert_eq!(breakdown.low, TariffAmounts { kwh: Some(5.0), chf: Some(0.5), ..TariffAmounts::default() });
        assert!(breakdown.flat.is_empty());
        assert!(close(answer.total.kwh, 10.0) && close(answer.total.fees_chf, 1.0) && close(answer.total.chf, 3.5));
        assert_eq!(answer.rows[1].tariff_breakdown.low.kwh, Some(0.0));
        assert_eq!(answer.rows[1].tariff_breakdown.low.chf, Some(0.0));
        assert!(answer.rows[2].tariff_breakdown.is_empty() && answer.rows[2].chf > 0.0);
        assert_eq!(answer.rows[12].tariff_breakdown.high.kwh, Some(2.5));
        let mut json = serde_json::to_value(&answer.total).unwrap();
        assert_eq!(json["tariff_breakdown"]["low"]["chf"], 0.5);
        json.as_object_mut().unwrap().remove("tariff_breakdown");
        assert!(serde_json::from_value::<ReportRow>(json).unwrap().tariff_breakdown.is_empty());
    }

    #[test]
    fn the_days_of_the_clock_change_have_23_and_25_hours() {
        let mut p = period("2026-01-01", 30.0);
        p.time_of_use = true;
        p.components = vec![Component { name: "Energie".into(), price: 30.0, price_low: 10.0, vat: Some(true), ..Component::default() }];
        // every day, high tariff from 02:00 to 03:00 local time
        p.high_windows = vec![Window { days: vec![1, 2, 3, 4, 5, 6, 7], from: "02:00".into(), to: "03:00".into() }];
        let s = settings(vec![p]);
        let spring = report(&[], &s, day("2026-03-29"), day("2026-03-29"), Step::Hour, i64::MAX);
        assert_eq!(spring.rows.len(), 23);
        assert_eq!(spring.rows[2].label, "2026-03-29 03:00", "02:00 does not exist on that day");
        let autumn = report(&[], &s, day("2026-10-25"), day("2026-10-25"), Step::Hour, i64::MAX);
        assert_eq!(autumn.rows.len(), 25);
        let labels: Vec<&str> = autumn.rows.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(&labels[2..4], ["2026-10-25 02:00", "2026-10-25 02:00"], "02:00 happens twice");
        // both hours 02:00 of the autumn day are high tariff, 01:00 and 03:00 low
        let start = midnight(day("2026-10-25"));
        let rows: Vec<EnergyRow> = (0..5).map(|h| heating(start + h * HOUR, 1.0)).collect();
        let r = report(&rows, &s, day("2026-10-25"), day("2026-10-25"), Step::Hour, i64::MAX);
        let costs: Vec<f64> = r.rows[..5].iter().map(|row| (row.chf * 100.0).round() / 100.0).collect();
        assert_eq!(costs, vec![0.10, 0.10, 0.30, 0.30, 0.10]);
        assert_eq!(r.rows[2].tariff_breakdown.high.kwh, Some(1.0));
        assert_eq!(r.rows[3].tariff_breakdown.high.kwh, Some(1.0));
        assert_eq!(r.total.tariff_breakdown.high.kwh, Some(2.0));
        assert_eq!(r.total.tariff_breakdown.low.kwh, Some(3.0));
        let daily = report(&[], &s, day("2026-10-24"), day("2026-10-26"), Step::Day, i64::MAX);
        assert_eq!(daily.rows.iter().map(|r| r.seconds).collect::<Vec<_>>(), vec![24 * HOUR, 25 * HOUR, 24 * HOUR]);
    }

    #[test]
    fn a_new_tariff_period_applies_from_its_date_in_the_middle_of_a_range() {
        let s = settings(vec![period("2026-04-01", 20.0), period("2026-01-01", 10.0)]);
        let rows = vec![heating(at("2026-03-31", 23, 45), 1.0), heating(at("2026-04-01", 0, 0), 1.0)];
        let r = report(&rows, &s, day("2026-03-31"), day("2026-04-01"), Step::Day, i64::MAX);
        assert!(close(r.rows[0].chf, 0.10) && close(r.rows[1].chf, 0.20), "{:?}", r.rows);
        assert!(close(r.total.chf, 0.30));
        // before the first period its prices are assumed, and the report says so
        let before = report(&[heating(at("2025-12-31", 12, 0), 1.0)], &s, day("2025-12-31"), day("2025-12-31"), Step::Day, i64::MAX);
        assert!(close(before.total.untariffed_kwh, 0.0) && close(before.total.chf, 0.10), "{:?}", before.total);
        assert_eq!((before.assumed_from.as_deref(), before.rows[0].assumed, before.total.partial), (Some("2026-01-01"), true, false));
        assert!(r.assumed_from.is_none() && !r.rows.iter().any(|row| row.assumed), "a range inside the periods assumes nothing");
        // without any period the energy has no price: the costs are incomplete, never free
        let none = report(&[heating(at("2026-02-02", 12, 0), 1.0)], &settings(vec![]), day("2026-02-02"), day("2026-02-02"), Step::Day, i64::MAX);
        assert!(close(none.total.untariffed_kwh, 1.0) && close(none.total.chf, 0.0) && none.total.partial && none.rows[0].partial, "{:?}", none.total);
        assert!(!none.tariffs && none.assumed_from.is_none());
        assert_eq!(r.total.tariff_breakdown.flat.kwh, Some(2.0));
        assert!(r.total.tariff_breakdown.low.kwh.is_none());
        assert!(none.total.tariff_breakdown.is_empty());
    }

    #[test]
    fn vat_is_added_only_to_prices_that_do_not_include_it() {
        let mut net = period("2026-01-01", 10.0);
        net.vat_included = false;
        let r = report(&[heating(at("2026-02-02", 12, 0), 10.0)], &settings(vec![net]), day("2026-02-02"), day("2026-02-02"), Step::Day, i64::MAX);
        assert!(close(r.total.chf, 1.081), "{}", r.total.chf);
        let gross = report(&[heating(at("2026-02-02", 12, 0), 10.0)], &settings(vec![period("2026-01-01", 10.0)]), day("2026-02-02"), day("2026-02-02"), Step::Day, i64::MAX);
        assert!(close(gross.total.chf, 1.0));
        // VAT per component: 10 Rp. with VAT and a levy of 5 Rp. free of it
        let mut mixed = period("2026-01-01", 10.0);
        mixed.vat_included = false;
        mixed.components.push(Component { name: "Abgabe".into(), price: 5.0, price_low: 5.0, vat: Some(false), ..Component::default() });
        let r = report(&[heating(at("2026-02-02", 12, 0), 10.0)], &settings(vec![mixed]), day("2026-02-02"), day("2026-02-02"), Step::Day, i64::MAX);
        assert!(close(r.total.chf, 10.0 * (0.10 * 1.081 + 0.05)), "{}", r.total.chf);
        assert!(!r.vat_unchecked);
        // a component whose VAT treatment is not published counts with VAT and is named in the report
        let mut unknown = period("2026-01-01", 10.0);
        unknown.vat_included = false;
        unknown.components.push(Component { name: "Abgabe".into(), price: 5.0, price_low: 5.0, vat: None, ..Component::default() });
        let r = report(&[heating(at("2026-02-02", 12, 0), 10.0)], &settings(vec![unknown]), day("2026-02-02"), day("2026-02-02"), Step::Day, i64::MAX);
        assert!(close(r.total.chf, 10.0 * 0.15 * 1.081) && r.vat_unchecked, "{}", r.total.chf);
    }

    #[test]
    fn costs_without_a_price_the_template_leaves_for_the_user_are_partial_until_it_is_entered() {
        use crate::tariffs::{self, Part};
        let template = |city: &str, dynamic_sheet: bool, product: Option<&str>| {
            let sheet = tariffs::sheets().iter().find(|s| s.city == city && s.dynamic() == dynamic_sheet).unwrap();
            let product = product.map_or(&sheet.products[0], |name| sheet.products().find(|p| p.name == name).unwrap());
            let mut p = period("2026-01-01", 0.0);
            p.components.clear();
            tariffs::apply_sheet(&mut p, sheet, product, &[]).unwrap();
            p.valid_from = "2026-01-01".into();
            (sheet, product, p)
        };
        let rows = [heating(at("2026-02-02", 12, 0), 10.0)];
        let range = |p: &TariffPeriod| report(&rows, &settings(vec![p.clone(), period("2026-03-01", 10.0)]), day("2026-02-01"), day("2026-03-31"), Step::Month, i64::MAX);
        // AIL dynamic: neither the energy nor the grid price has a fixed value
        let (sheet, product, mut ail) = template("Lugano", true, Some("Casa & PMI dinamica (base)"));
        assert!(crate::energy::validate(settings(vec![ail.clone()])).is_ok(), "the period itself is valid without windows");
        let r = range(&ail);
        let parts: Vec<Part> = r.partial.iter().map(|m| m.part).collect();
        assert_eq!(parts, vec![Part::Energy, Part::Grid], "{:?}", r.partial);
        assert!(r.partial.iter().all(|m| m.valid_from == "2026-01-01"));
        assert_eq!((r.rows[0].partial, r.rows[1].partial, r.total.partial), (true, false, true), "March has a tariff of its own");
        // a manual line for each, also at a price of zero, completes the basis
        for (_, item) in tariffs::by_hand(sheet, product) {
            ail.components.push(tariffs::by_hand_line(item));
        }
        let r = range(&ail);
        assert!(r.partial.is_empty() && !r.total.partial && r.rows.iter().all(|row| !row.partial), "{:?}", r.partial);
        // the user may rename the line; it still enters the price
        ail.components.last_mut().unwrap().name = "Netz AIL".into();
        assert!(range(&ail).partial.is_empty());
        // what a line enters is part of the stored and logged settings
        let flat = flatten(&settings(vec![ail.clone()]));
        assert_eq!(flat.iter().filter(|(k, _)| k.ends_with("/by_hand")).count(), 2, "{flat:?}");
        // CKW Netz E, ES and Home dynamic: the concession levy of the municipality is not published;
        // Home dynamic also leaves the grid price
        let concession = "Konzessionsabgabe an Gemeinde";
        let ckw: Vec<&tariffs::Sheet> = tariffs::sheets().iter().filter(|s| s.utility.starts_with("CKW")).collect();
        assert_eq!(ckw.len(), 3);
        for sheet in ckw {
            let mut p = period("2026-01-01", 0.0);
            tariffs::apply_sheet(&mut p, sheet, &sheet.products[0], &[]).unwrap();
            let missing = |p: &TariffPeriod| range(p).partial.iter().map(|m| (m.part, m.name.clone())).collect::<Vec<_>>();
            let mut expected = Vec::new();
            if sheet.dynamic() {
                expected.push((Part::Grid, "Netznutzung Dynamischer Tarif (CKW Netz Home dynamic)".to_owned()));
            }
            expected.push((Part::Levy, concession.to_owned()));
            assert_eq!(missing(&p), expected, "{}", sheet.tariff_profile);
            // the grid alone leaves the levy missing
            for (_, item) in tariffs::by_hand(sheet, &sheet.products[0]).into_iter().filter(|(part, _)| *part == Part::Grid) {
                p.components.push(tariffs::by_hand_line(item));
            }
            assert_eq!(missing(&p), vec![(Part::Levy, concession.to_owned())], "{}", sheet.tariff_profile);
            // the levy entered at zero, renamed, completes it; a price below zero too
            let (_, item) = tariffs::by_hand(sheet, &sheet.products[0]).into_iter().find(|(part, _)| *part == Part::Levy).unwrap();
            p.components.push(tariffs::by_hand_line(item));
            assert!(missing(&p).is_empty(), "{}", sheet.tariff_profile);
            let line = p.components.last_mut().unwrap();
            line.name = "Konzession Stadt Luzern".into();
            line.price = -0.1;
            line.price_low = -0.1;
            assert!(missing(&p).is_empty(), "{}", sheet.tariff_profile);
        }
        // the SIG system services have no price of their own: part of another line, never missing
        for sheet in tariffs::sheets().iter().filter(|s| s.city == "Genève") {
            let mut p = period("2026-01-01", 0.0);
            tariffs::apply_sheet(&mut p, sheet, &sheet.products[0], &[]).unwrap();
            assert!(tariffs::unpublished(sheet).any(|c| c.name.starts_with("Swissgrid SDL")));
            assert!(range(&p).partial.is_empty(), "{}", sheet.tariff_profile);
        }
        // a published tariff and a tariff entered by hand are never partial, also with a price of zero or below
        let (_, _, klima) = template("Winterthur", false, Some("KlimaBronze"));
        assert!(range(&klima).partial.is_empty());
        let mut free = period("2026-01-01", 0.0);
        free.components.push(Component { name: "Gutschrift".into(), price: -5.0, price_low: -5.0, ..Component::default() });
        assert!(range(&free).partial.is_empty());
        // a stored report of an earlier version reads as complete
        let mut old = serde_json::to_value(range(&ail)).unwrap();
        old.as_object_mut().unwrap().remove("partial");
        let old: Report = serde_json::from_value(old).unwrap();
        assert!(old.partial.is_empty());
    }

    #[test]
    fn fixed_fees_are_spread_over_the_days_and_allocated_as_set() {
        let mut p = period("2026-01-01", 10.0);
        p.fees = vec![Fee { name: "Grundpreis".into(), amount: 30.0, interval: Interval::Month }, Fee { name: "Jahr".into(), amount: 365.0, interval: Interval::Year }];
        let rows = vec![heating(at("2026-04-10", 12, 0), 3.0), EnergyRow { bucket: at("2026-04-10", 12, 0), consumer: Consumer::HotWater, candidates: None, amount: 1.0, covered: QUARTER }];
        let date = day("2026-04-10");
        let mut s = settings(vec![p]);
        // April has 30 days: 1 CHF a day for the month, 1 CHF a day for the year
        let none = report(&rows, &s, date, date, Step::Day, i64::MAX);
        assert!(close(none.total.fees_unallocated_chf, 2.0) && close(none.total.fees_chf, 2.0));
        assert!(close(none.total.chf, 0.40 + 2.0));
        s.fee_allocation = FeeAllocation::Energy;
        let energy = report(&rows, &s, date, date, Step::Day, i64::MAX);
        assert!(close(energy.total.shared_fee_chf, 1.5) && close(energy.total.consumers["hot_water"].fee_chf, 0.5));
        assert!(close(energy.total.fees_unallocated_chf, 0.0) && close(energy.total.chf, 2.40));
        // the energy of the whole day decides, so the hours of the day give the same sums
        let hourly = report(&rows, &s, date, date, Step::Hour, i64::MAX);
        assert!(close(hourly.total.shared_fee_chf, 1.5) && close(hourly.total.fees_unallocated_chf, 0.0), "{:?}", hourly.total);
        assert!(close(hourly.rows[0].shared_fee_chf, 1.5 / 24.0), "a fee spreads over the hours by time");
        s.fee_allocation = FeeAllocation::Fixed { shares: [("heating".to_owned(), 25.0), ("pool".to_owned(), 75.0)].into_iter().collect() };
        let fixed = report(&rows, &s, date, date, Step::Day, i64::MAX);
        assert!(close(fixed.total.shared_fee_chf, 2.0) && close(fixed.total.shared_chf, 2.30));
        assert!(!fixed.consumers.contains(&Consumer::Pool));
        // a row up to now carries the fees up to now
        let half = report(&rows, &settings(vec![period("2026-01-01", 10.0)]), date, date, Step::Day, at("2026-04-10", 12, 0));
        assert_eq!(half.rows[0].seconds, 12 * HOUR);
    }

    fn samples(list: &[(&str, Vec<(i64, Option<f64>)>)]) -> Samples {
        list.iter().map(|(k, v)| ((*k).to_owned(), v.clone())).collect()
    }

    fn every_minute(from: i64, to: i64, value: impl Fn(i64) -> Option<f64>) -> Vec<(i64, Option<f64>)> {
        (from..to).step_by(60).map(|t| (t, value(t))).collect()
    }

    /// A reading a minute, stored on change and at least every 15 minutes.
    const TIMING: Timing = Timing { interval: 60, keepalive: 900 };

    fn plan(pool: Option<&str>) -> Plan {
        Plan::new(&Assignment { pool_circuit: pool.map(str::to_owned), ..Assignment::default() }, Timings::single(TIMING), i64::MAX)
    }

    /// The samples the recorder stores of readings taken every minute.
    fn stored(readings: &[(i64, Option<f64>)]) -> Vec<(i64, Option<f64>)> {
        let mut kept: Vec<(i64, Option<f64>)> = Vec::new();
        for (t, value) in readings {
            if TIMING.stores(kept.last().copied(), *t, *value, 60) {
                kept.push((*t, *value));
            }
        }
        kept
    }

    fn sum(rows: &[EnergyRow], consumer: Consumer) -> f64 {
        pump_allocation_inputs(rows).iter().filter(|r| r.consumer == consumer).map(|r| r.amount).sum()
    }

    #[test]
    fn only_completed_heating_pauses_of_ten_minutes_supply_weights_even_after_raw_retention() {
        let start = 3000 * QUARTER;
        let off = start + 300;
        for (minutes, expected) in [(9, 0.5), (10, 2.0 / 3.0)] {
            let on = off + minutes * 60;
            let end = on + 600;
            let supply = |rate: f64| every_minute(start, end, |t| Some(40.0 - rate * (t - off).clamp(0, on - off) as f64 / 60.0));
            let power = |kw| every_minute(start, end, |t| Some(if (off..on).contains(&t) { 0.0 } else { kw }));
            let heating = every_minute(start, end, |_| Some(1.0));
            let mut s = samples(&[
                ("1007/1/1049", power(4.5)), ("1007/1/1050", power(13.5)),
                ("1/1/5003", heating.clone()), ("1/2/5003", heating),
                ("1/1/1001", supply(0.2)), ("1/2/1001", supply(0.1)),
            ]);
            let profile = plan(None);
            let (before, _) = compute_with_pauses(&s, &profile, start, off, &[]);
            assert!(close(sum(&before, Consumer::Circuit1), 0.1875));
            let (after, history) = compute_with_pauses(&s, &profile, on, end, &[]);
            assert!(close(sum(&after, Consumer::Circuit1), 0.75 * expected));
            assert!(close(sum(&after, Consumer::Circuit2), 0.75 * (1.0 - expected)));
            assert_eq!(history.len(), usize::from(minutes == 10));
            if let Some((time, rates)) = history.first() {
                assert_eq!(*time, on);
                assert!(close(rates[0].unwrap(), 12.0));
                assert!(close(rates[1].unwrap(), 6.0));
                let mut second_pump = profile.clone();
                second_pump.pumps.push(Unit::sub(1007, 2));
                let mut other_observations = s.clone();
                other_observations.insert("1007/2/1050".into(), power(10.0));
                for (data, inventory) in [(&s, &second_pump), (&other_observations, &profile)] {
                    let (rows, pauses) = compute_with_pauses(data, inventory, on, end, &[]);
                    assert!(pauses.is_empty());
                    assert!(close(sum(&rows, Consumer::Circuit1), 0.375));
                    assert!(close(sum(&rows, Consumer::Circuit2), 0.375));
                }
            }
            for values in s.values_mut() { values.retain(|(t, _)| *t >= on); }
            let archived = compute_with_pauses(&s, &profile, on, end, &history).0;
            assert_eq!(after, archived);
        }
    }

    #[test]
    fn standby_power_before_a_pause_does_not_establish_a_heating_cycle() {
        let start = 3000 * QUARTER;
        let off = start + 300;
        let on = off + 600;
        let end = on + 300;
        let profile = plan(None);
        for prior_status in [0.0, 1.0, 2.0] {
            let s = samples(&[
                ("1004/1/1049", every_minute(start, end, |t| Some(if (off..on).contains(&t) { 0.0 } else { 0.3 }))),
                ("1004/1/1154", every_minute(start, end, |t| Some(if t < off { prior_status } else if t < on { 0.0 } else { 2.0 }))),
                ("1/1/5003", constant(start, end, 1.0)), ("1/2/5003", constant(start, end, 1.0)),
                ("1/1/1001", every_minute(start, end, |t| Some(45.0 - (t - off).clamp(0, 600) as f64 / 600.0))),
                ("1/2/1001", every_minute(start, end, |t| Some(30.0 - (t - off).clamp(0, 600) as f64 / 600.0))),
            ]);
            let (_, pauses) = compute_with_pauses(&s, &profile, on, end, &[]);
            assert_eq!(pauses.len(), usize::from(prior_status == 2.0));
        }
    }

    #[test]
    fn gaps_stay_gaps_and_missing_values_count_nothing() {
        let start = 1000 * QUARTER;
        // 4 kW for an hour, then nothing recorded for an hour, then a missing value for a quarter
        let mut power = every_minute(start, start + HOUR, |_| Some(4.0));
        power.extend(every_minute(start + 2 * HOUR, start + 2 * HOUR + QUARTER, |_| None));
        let s = samples(&[("1007/1/1049", power), ("1/1/5003", every_minute(start, start + 3 * HOUR, |_| Some(1.0)))]);
        let rows = compute(&s, &plan(None), start, start + 3 * HOUR);
        assert!(close(sum(&rows, Consumer::Circuit1), 4.0), "{}", sum(&rows, Consumer::Circuit1));
        let covered: i64 = rows.iter().filter(|r| r.consumer == Consumer::Circuit1).map(|r| r.covered).sum();
        // the last sample before the gap holds one recorder interval
        assert_eq!(covered, HOUR);
        assert!(rows.iter().all(|r| r.bucket < start + HOUR), "no bucket of the gap has a row");
        let r = report(&rows, &settings(vec![period("1970-01-01", 10.0)]), local_day(start), local_day(start + 3 * HOUR - 1), Step::Day, i64::MAX);
        assert!(r.total.covered < r.total.seconds, "the report names the gap as missing coverage");
    }

    #[test]
    fn assignment_uses_circuit_states_and_hot_water_temperature_rise() {
        let start = 2000 * QUARTER;
        let end = start + 4 * HOUR;
        let power = every_minute(start, end, |_| Some(6.0));
        // One circuit, then two simultaneous circuits, hot water and finally no active consumer.
        let circuit50 = every_minute(start, end, |t| Some(if t < start + 2 * HOUR { 1.0 } else { 0.0 }));
        let circuit60 = every_minute(start, end, |t| Some(if t >= start + HOUR && t < start + 2 * HOUR { 1.0 } else { 0.0 }));
        let tank = every_minute(start, end + 600, |t| Some(if t >= start + 2 * HOUR && t < start + 3 * HOUR { 40.0 + (t - start - 2 * HOUR) as f64 / 300.0 } else { 45.0 }));
        // Known temperatures do not establish the flow rate or an energy share.
        let spread = |flow: f64| every_minute(start, end, move |_| Some(flow));
        let s = samples(&[
            ("1007/1/1049", power),
            ("1/1/5003", circuit50),
            ("1/2/5003", circuit60),
            ("3/1/1001", tank),
            ("1/1/1001", spread(35.0)),
            ("1/1/1002", spread(32.0)),
            ("1/2/1001", spread(33.0)),
            ("1/2/1002", spread(30.0)),
        ]);
        let rows = compute(&s, &plan(Some("1/2")), start, end);
        assert!(close(sum(&rows, Consumer::Circuit1), 9.0));
        assert!(close(sum(&rows, Consumer::Circuit2), 3.0));
        // The temperature window does not determine a recipient for every part of the tank charge.
        let (hot_water, remaining) = (sum(&rows, Consumer::HotWater), sum(&rows, Consumer::PumpTotal));
        assert!((4.5..=6.0).contains(&hot_water), "{hot_water}");
        assert!((6.0..=7.5).contains(&remaining), "{remaining}");
        let all: f64 = Consumer::HEAT_PUMP.iter().map(|c| sum(&rows, *c)).sum();
        assert!(close(all, 24.0), "the full measured amount counts once: {all}");
    }

    #[test]
    fn the_documented_status_of_the_heat_pump_decides_first() {
        let start = 3000 * QUARTER;
        let end = start + HOUR;
        // Status 3 has no circuit identity; defrosting retains that assignment, then hot water.
        let status = every_minute(start, end, |t| Some(if t < start + 1200 { 3.0 } else if t < start + 1800 { 10.0 } else { 4.0 }));
        let s = samples(&[("1004/1/1049", every_minute(start, end, |_| Some(3.0))), ("1004/1/1154", status), ("1/1/5003", every_minute(start, end, |_| Some(1.0)))]);
        let rows = compute(&s, &plan(None), start, end);
        assert!(close(sum(&rows, Consumer::Circuit1), 1.5));
        assert!(close(sum(&rows, Consumer::HotWater), 1.5));
        assert!(close(sum(&rows, Consumer::Heating), 0.0));
    }

    #[test]
    fn the_same_samples_give_the_same_energy_in_one_stretch_or_in_two() {
        let start = 3100 * QUARTER;
        let end = start + 2 * HOUR;
        // Schwimmbad, then defrosting from a quarter hour boundary on, then Heizen
        let defrost = start + 2 * QUARTER;
        let status = every_minute(start, end, |t| Some(if t < defrost { 3.0 } else if t < defrost + 1200 { 10.0 } else { 2.0 }));
        let water = every_minute(start, end, |t| Some(45.0 + (t - start) as f64 / 3600.0));
        let s = samples(&[
            ("1004/1/1049", every_minute(start, end, |_| Some(4.0))),
            ("1004/1/1154", status),
            ("3/1/1001", water),
            ("1/1/5003", every_minute(start, end, |_| Some(1.0))),
            ("3/1/4191", every_minute(start, end, |t| Some(if t < defrost + 600 { 1.0 } else { 0.0 }))),
        ]);
        let p = plan(Some("1/1"));
        let whole = compute(&s, &p, start, end);
        let mut split = compute(&s, &p, start, defrost);
        split.extend(compute(&s, &p, defrost, end));
        for consumer in Consumer::ALL {
            assert!(close(sum(&whole, consumer), sum(&split, consumer)), "{consumer:?}: {} against {}", sum(&whole, consumer), sum(&split, consumer));
        }
        assert_eq!(whole, split, "every bucket alike");
        // Defrosting retains the previous heating assignment across the bucket boundary.
        let second = compute(&s, &p, defrost, defrost + 1200);
        assert!(close(sum(&second, Consumer::Circuit1), 4.0 * 1200.0 / 3600.0));
        assert!(close(sum(&second, Consumer::PumpTotal), 0.0));
    }

    #[test]
    fn samples_stored_on_change_give_the_energy_of_every_reading() {
        let start = 3200 * QUARTER;
        let end = start + 2 * HOUR;
        let defrost = start + 40 * 60;
        let readings = [
            // with the status: hot water, defrosting, then heating, at changing power
            ("1004/1/1049", every_minute(start, end, |t| Some(if t < start + 30 * 60 { 4.0 } else { 3.0 }))),
            ("1004/1/1154", every_minute(start, end, |t| Some(if t < defrost { 4.0 } else if t < defrost + 600 { 10.0 } else { 2.0 }))),
            // without the status: a tank charge rising 1 K every five minutes, else the circuit
            ("1007/1/1049", every_minute(start, end, |_| Some(5.0))),
            ("3/1/1001", every_minute(start, end, |t| Some(if t >= start + HOUR && t < start + HOUR + 1800 { 40.0 + ((t - start - HOUR) / 300) as f64 } else { 45.0 }))),
            ("1/1/5003", every_minute(start, end, |_| Some(1.0))),
            ("3/1/4191", every_minute(start, end, |t| Some(if t < start + HOUR { 1.0 } else { 0.0 }))),
        ];
        let every = samples(&readings);
        let held: Samples = readings.iter().map(|(k, v)| ((*k).to_owned(), stored(v))).collect();
        let count = |s: &Samples| s.values().map(Vec::len).sum::<usize>();
        assert!(count(&held) * 4 < count(&every), "{} of {} readings stored", count(&held), count(&every));
        // the recorder still runs at the end
        let p = Plan { now: end, ..plan(None) };
        let a = compute(&every, &p, start, end);
        let b = compute(&held, &p, start, end);
        assert!(sum(&a, Consumer::HotWater) > 0.0 && sum(&a, Consumer::Circuit1) > 0.0, "{a:?}");
        assert_eq!(a.len(), b.len(), "{a:?}\n{b:?}");
        for (x, y) in a.iter().zip(&b) {
            assert_eq!((x.bucket, x.consumer, x.covered), (y.bucket, y.consumer, y.covered));
            assert!(close(x.amount, y.amount), "{x:?} against {y:?}");
        }
    }

    #[test]
    fn a_long_defrost_keeps_its_consumer_the_same_in_compressed_and_every_reading_storage() {
        // readings every 70 s with an interval of 60 s: 4 kW throughout, status heating at 0 and
        // 70 s, defrosting from 140 s on, the present at 5000 s
        let start = 3400 * QUARTER;
        let end = start + 5000;
        let times: Vec<i64> = (start..end).step_by(70).collect();
        let power: Vec<(i64, Option<f64>)> = times.iter().map(|t| (*t, Some(4.0))).collect();
        let status: Vec<(i64, Option<f64>)> = times.iter().map(|t| (*t, Some(if *t < start + 140 { 2.0 } else { 10.0 }))).collect();
        // what the recorder stores of rounds 70 s apart
        let compress = |readings: &[(i64, Option<f64>)]| {
            let mut kept: Vec<(i64, Option<f64>)> = Vec::new();
            for (t, value) in readings {
                if TIMING.stores(kept.last().copied(), *t, *value, 70) {
                    kept.push((*t, *value));
                }
            }
            kept
        };
        let heating_state: Vec<_> = times.iter().map(|&t| (t, Some(1.0))).collect();
        let every = samples(&[("1004/1/1049", power.clone()), ("1004/1/1154", status.clone()), ("1/1/5003", heating_state.clone())]);
        let stored = samples(&[("1004/1/1049", compress(&power)), ("1004/1/1154", compress(&status)), ("1/1/5003", compress(&heating_state))]);
        assert_eq!(stored["1004/1/1154"][..2], [(start, Some(2.0)), (start + 140, Some(10.0))], "the change into defrosting is stored");
        let p = Plan { now: end, ..plan(None) };
        let (a, b) = (compute(&every, &p, start, end), compute(&stored, &p, start, end));
        for consumer in Consumer::HEAT_PUMP {
            assert!(close(sum(&a, consumer), sum(&b, consumer)), "{consumer:?}: {} against {}", sum(&a, consumer), sum(&b, consumer));
        }
        // The circuit keeps its last confirmed heating through the defrost lookback.
        let heating = 140 + DEFROST_LOOKBACK + 1;
        assert!(close(sum(&b, Consumer::Circuit1), 4.0 * heating as f64 / 3600.0), "{}", sum(&b, Consumer::Circuit1));
        assert!(close(sum(&b, Consumer::PumpTotal), 4.0 * (5000 - heating) as f64 / 3600.0), "{}", sum(&b, Consumer::PumpTotal));
    }

    #[test]
    fn rounds_further_apart_than_the_interval_keep_the_consumer_of_every_reading() {
        // readings at 0, 70 and 140 s with an interval of 60 s: 4 kW throughout, status heating,
        // heating, hot water; stored on change, the power has one sample and the status two
        let start = 3300 * QUARTER;
        let every = samples(&[
            ("1004/1/1049", vec![(start, Some(4.0)), (start + 70, Some(4.0)), (start + 140, Some(4.0))]),
            ("1004/1/1154", vec![(start, Some(2.0)), (start + 70, Some(2.0)), (start + 140, Some(4.0))]),
            ("1/1/5003", vec![(start, Some(1.0)), (start + 70, Some(1.0)), (start + 140, Some(0.0))]),
        ]);
        let stored = samples(&[("1004/1/1049", vec![(start, Some(4.0))]), ("1004/1/1154", vec![(start, Some(2.0)), (start + 140, Some(4.0))]),
            ("1/1/5003", vec![(start, Some(1.0)), (start + 140, Some(0.0))])]);
        let p = Plan { now: start + 210, ..plan(None) };
        let (a, b) = (compute(&every, &p, start, start + 210), compute(&stored, &p, start, start + 210));
        for consumer in Consumer::HEAT_PUMP {
            assert!(close(sum(&a, consumer), sum(&b, consumer)), "{consumer:?}: {} against {}", sum(&a, consumer), sum(&b, consumer));
        }
        assert!(close(sum(&b, Consumer::Circuit1), 4.0 * 140.0 / 3600.0), "{}", sum(&b, Consumer::Circuit1));
        assert!(close(sum(&b, Consumer::HotWater), 4.0 * 70.0 / 3600.0), "{}", sum(&b, Consumer::HotWater));
    }

    #[test]
    fn an_immersion_heater_counts_its_hours_and_its_power_as_set() {
        let start = 4000 * QUARTER;
        let end = start + HOUR;
        let s = samples(&[("3/1/4191", every_minute(start, end, |t| Some(if t < start + 1800 { 1.0 } else { 0.0 })))]);
        let rows = compute(&s, &plan(None), start, end);
        assert!(close(sum(&rows, Consumer::HeaterHotWater), 0.5));
        let mut settings = settings(vec![period("1970-01-01", 20.0)]);
        let d = local_day(start);
        let without = report(&rows, &settings, d, d, Step::Day, i64::MAX);
        assert!(close(without.heater_hours_without_power["heater_hot_water"], 0.5) && close(without.total.kwh, 0.0));
        settings.assignment.heater_hot_water_kw = Some(3.0);
        let with = report(&rows, &settings, d, d, Step::Day, i64::MAX);
        assert!(close(with.total.consumers["heater_hot_water"].kwh, 1.5) && close(with.total.chf, 0.30));
    }

    #[test]
    fn invalid_settings_are_refused_with_their_place() {
        let reason = |s: EnergySettings| validate(s).unwrap_err();
        let mut p = period("2026-01-01", 10.0);
        p.time_of_use = true;
        p.high_windows = vec![Window { days: vec![1], from: "07:10".into(), to: "20:00".into() }];
        let e = reason(settings(vec![p.clone()]));
        assert_eq!((e.reason, e.field.as_str()), (Reason::NotQuarterHour, "period/2026-01-01/window/1/from"));
        p.high_windows = vec![Window { days: vec![1], from: "07:60".into(), to: "20:00".into() }];
        assert_eq!(reason(settings(vec![p.clone()])).reason, Reason::NotQuarterHour, "a minute is below 60");
        p.high_windows = vec![Window { days: vec![1], from: "20:00".into(), to: "07:00".into() }];
        assert_eq!(reason(settings(vec![p.clone()])).reason, Reason::WindowEmpty);
        p.high_windows = vec![Window { days: vec![1], from: "20:00".into(), to: "24:00".into() }];
        assert!(validate(settings(vec![p.clone()])).is_ok(), "24:00 ends a window at midnight");
        p.high_windows = vec![Window { days: vec![], from: "07:00".into(), to: "20:00".into() }];
        assert_eq!(reason(settings(vec![p.clone()])).reason, Reason::NoWeekday);
        p.high_windows.clear();
        assert_eq!(reason(settings(vec![p])).reason, Reason::Empty, "high and low tariff need a window");
        assert_eq!(reason(settings(vec![period("2026-13-01", 1.0)])).reason, Reason::NotDate);
        assert_eq!(reason(settings(vec![period("2026-01-01", 1.0), period("2026-01-01", 2.0)])).reason, Reason::DuplicateDate);
        let e = reason(settings(vec![period("2026-01-01", 5000.0)]));
        assert_eq!((e.reason, e.field.as_str(), e.max.as_str()), (Reason::OutOfRange, "period/2026-01-01/component/1/price", "1000"));
        let mut s = settings(vec![]);
        s.fee_allocation = FeeAllocation::Fixed { shares: [("heating".to_owned(), 60.0)].into_iter().collect() };
        assert_eq!(reason(s.clone()).reason, Reason::Shares);
        s.fee_allocation = FeeAllocation::Fixed { shares: [("garage".to_owned(), 100.0)].into_iter().collect() };
        assert_eq!(reason(s.clone()).reason, Reason::UnknownConsumer);
        s.fee_allocation = FeeAllocation::Energy;
        s.assignment.hot_water_rise = 0.0;
        assert_eq!(reason(s.clone()).reason, Reason::OutOfRange);
        s.assignment.hot_water_rise = 3.0;
        let ok = validate(EnergySettings { periods: vec![period("2026-04-01", 1.0), period("2026-01-01", 2.0)], ..s }).unwrap();
        assert_eq!(ok.periods[0].valid_from, "2026-01-01", "the periods are kept in date order");
    }

    #[test]
    fn the_templates_hold_the_published_sums() {
        use crate::tariffs::{TemplateChoice, apply, sheets};
        let total = |city: &str, product: &str| {
            let sheet = sheets().iter().find(|s| s.city == city && !s.single()).unwrap();
            let mut p = period("2026-01-01", 0.0);
            apply(&mut p, &TemplateChoice { tariff: sheet.tariff_profile.clone(), product: product.into(), ..TemplateChoice::city(city) }).unwrap();
            (p.components.iter().map(|c| c.price).sum::<f64>(), p.components.iter().map(|c| c.price_low).sum::<f64>())
        };
        // as ewz publishes them: natur 26.25 / 15.90, pronatur 27.65 / 17.30 with its refund as a line of its own
        let close = |(a, b): (f64, f64), (x, y): (f64, f64)| (a - x).abs() < 1e-9 && (b - y).abs() < 1e-9;
        assert!(close(total("Zürich", "ewz.natur"), (26.25, 15.90)), "{:?}", total("Zürich", "ewz.natur"));
        assert!(close(total("Zürich", "ewz.pronatur"), (27.65, 17.30)), "{:?}", total("Zürich", "ewz.pronatur"));
        // Winterthur KlimaSilber from its components: 29.79 / 26.24
        assert!(close(total("Winterthur", "KlimaSilber (Standardprodukt)"), (29.79, 26.24)), "{:?}", total("Winterthur", "KlimaSilber (Standardprodukt)"));
    }

    #[test]
    fn a_change_of_one_price_is_one_entry_of_the_change_log() {
        let old = settings(vec![period("2026-01-01", 10.0)]);
        let mut new = old.clone();
        new.periods[0].components[0].price = 12.5;
        let changes = diff(&old, &new);
        assert_eq!(changes, vec![SettingChange { field: "period/2026-01-01/component/1/price".into(), old: Some(json!(10.0)), new: Some(json!(12.5)) }]);
        let added = diff(&EnergySettings::default(), &old);
        assert!(added.iter().all(|c| c.old.is_none() || c.field.starts_with("fee_allocation") || c.field.starts_with("assignment")) && !added.is_empty());
        assert!(diff(&old, &old).is_empty());
    }

    /// One value every minute of `[from, to)`.
    fn constant(from: i64, to: i64, value: f64) -> Vec<(i64, Option<f64>)> {
        every_minute(from, to, |_| Some(value))
    }

    #[test]
    fn simultaneous_circuits_share_electrical_energy_by_their_measured_temperature_differences() {
        let start = 5000 * QUARTER;
        let end = start + HOUR;
        let c = |v| constant(start, end, v);
        let mut list = vec![("1007/1/1049", c(6.0)), ("1/1/5003", c(1.0)), ("1/2/5003", c(1.0)),
            ("1/1/1001", c(35.0)), ("1/1/1002", c(30.0)), ("1/2/1001", c(33.0)), ("1/2/1002", c(30.0))];
        list.push(("1007/1/1114", c(73.0)));
        for cooling in [false, true] {
            list[1].1 = c(if cooling { 2.0 } else { 1.0 });
            list[2].1 = list[1].1.clone();
            list[4].1 = c(if cooling { 40.0 } else { 30.0 });
            list[6].1 = c(if cooling { 36.0 } else { 30.0 });
            let rows = compute(&samples(&list), &plan(None), start, end);
            assert!(close(sum(&rows, Consumer::Circuit1), 3.75));
            assert!(close(sum(&rows, Consumer::Circuit2), 2.25));
            assert!(close(rows.iter().map(|r| r.amount).sum(), 6.0));
        }
        list[1].1 = c(1.0);
        list[2].1 = c(0.0);
        let rows = compute(&samples(&list), &plan(None), start, end);
        assert!(close(sum(&rows, Consumer::Circuit1), 6.0));
        assert!(close(rows.iter().map(|r| r.amount).sum(), 6.0));
    }

    #[test]
    fn a_brief_tank_heater_pulse_inside_the_temperature_window_leaves_pump_energy_unassigned() {
        let start = 5000 * QUARTER;
        let end = start + 1800;
        let tank = every_minute(start - 600, end + 600, |t| Some(42.0 + (t - start) as f64 / 300.0));
        let power = constant(start, end, 6.0);
        let pulse = vec![(start + 900, Some(0.0)), (start + 917, Some(1.0)), (start + 929, Some(0.0))];
        let run = |heater: Option<Vec<(i64, Option<f64>)>>, status: Option<f64>| {
            let key = if status.is_some() { "1004/1/1049" } else { "1007/1/1049" };
            let mut series = vec![(key, power.clone()), ("3/1/1001", tank.clone()), ("1/1/5003", constant(start, end, 1.0))];
            if let Some(values) = heater { series.push(("3/1/4191", values)); }
            if let Some(value) = status { series.push(("1004/1/1154", constant(start, end, value))); }
            compute(&samples(&series), &plan(None), start, end)
        };
        let rows = run(Some(pulse.clone()), None);
        // The 12-second pulse changes the inference for [start+617,start+1229).
        let uncertain = 6.0 * 612.0 / 3600.0;
        assert!(close(sum(&rows, Consumer::PumpTotal), uncertain));
        assert!(close(sum(&rows, Consumer::HotWater), 3.0 - uncertain));
        assert!(close(sum(&rows, Consumer::HeaterHotWater), 12.0 / 3600.0));
        for heater in [None, Some(vec![(start, None)]), Some(constant(start, end, 0.0)), Some(vec![(start - HOUR, Some(1.0))])] {
            assert!(close(sum(&run(heater, None), Consumer::HotWater), 3.0));
        }
        for (status, consumer) in [(4.0, Consumer::HotWater), (2.0, Consumer::Circuit1)] {
            let rows = run(Some(pulse.clone()), Some(status));
            assert!(close(sum(&rows, consumer), 3.0));
            assert!(close(sum(&rows, Consumer::PumpTotal), 0.0));
        }
    }

    #[test]
    fn active_tank_heater_and_cooler_pump_outlet_leave_pump_energy_with_confirmed_circuits() {
        let start = 5000 * QUARTER;
        let end = start + HOUR;
        let c = |v| constant(start, end, v);
        let tank = every_minute(start - 600, end + 600, |t| Some(48.0 + (t - start) as f64 / 300.0));
        let mut readings = samples(&[
            ("1007/1/1049", c(8.0)), ("3/1/1001", tank), ("3/1/4191", c(1.0)),
            ("1/1/5003", c(1.0)), ("1/1/1001", c(35.0)), ("1/1/1002", c(30.0)),
            ("1/2/5003", c(1.0)), ("1/2/1001", c(33.0)), ("1/2/1002", c(30.0)),
        ]);
        let mut plan = plan(None);
        plan.circuits.push(Unit::sub(1, 3));
        for (outlet, first, second, other) in [(Some(40.0), 5.0, 3.0, 0.0), (Some(65.0), 0.0, 0.0, 8.0), (None, 0.0, 0.0, 8.0)] {
            readings.insert("1007/1/1009".into(), every_minute(start, end, |_| outlet));
            let rows = compute(&readings, &plan, start, end);
            assert!(close(sum(&rows, Consumer::Circuit1), first));
            assert!(close(sum(&rows, Consumer::Circuit2), second));
            assert!(close(sum(&rows, Consumer::Circuit3), 0.0));
            assert!(close(sum(&rows, Consumer::PumpTotal), other));
            assert!(close(sum(&rows, Consumer::HotWater), 0.0));
            assert!(close(sum(&rows, Consumer::HeaterHotWater), 1.0));
        }

        readings.insert("1007/1/1009".into(), c(40.0));
        readings.remove("1/2/5003");
        let rows = compute(&readings, &plan, start, end);
        assert!(close(sum(&rows, Consumer::Circuit1), 8.0));
        assert!(close(sum(&rows, Consumer::HeaterHotWater), 1.0));

        readings.remove("1/1/5003");
        let rows = compute(&readings, &plan, start, end);
        assert!(close(sum(&rows, Consumer::PumpTotal), 8.0));
    }

    #[test]
    fn short_bracketed_heating_status_gap_requires_independent_heating_evidence() {
        let start = 5000 * QUARTER;
        let end = start + 2 * QUARTER;
        let next = start + TIMING.hold() + 22;
        let mut readings = samples(&[
            ("1007/1/1049", constant(start, end, 6.0)),
            ("1007/1/1050", constant(start, start + 300, 27.0)),
            ("1007/1/1008", constant(start + 300, start + 600, 40.0)),
            ("1007/1/1009", constant(start + 300, start + 600, 48.0)),
            ("1/1/1001", constant(start, end, 30.0)),
            ("1/1/5003", vec![(start, Some(1.0)), (next, Some(1.0)), (end, Some(1.0))]),
        ]);
        let run = |readings: &Samples| compute(readings, &plan(None), start + 60, next);
        let rows = run(&readings);
        assert!(close(sum(&rows, Consumer::Circuit1), 6.0 * 540.0 / 3600.0));
        assert!(close(sum(&rows, Consumer::PumpTotal), 6.0 * (next - start - 600) as f64 / 3600.0));

        let unassigned = 6.0 * (next - start - 60) as f64 / 3600.0;
        let supply = readings.insert("1/1/1001".into(), vec![(start, Some(30.0)), (next, Some(30.0))]).unwrap();
        let rows = run(&readings);
        assert!(close(sum(&rows, Consumer::Circuit1), 0.0));
        assert!(close(sum(&rows, Consumer::PumpTotal), unassigned));
        readings.insert("1/1/1001".into(), supply);
        for state in [vec![(start, Some(1.0)), (end, Some(1.0))], vec![(start, Some(1.0)), (next, Some(0.0))],
            vec![(start, Some(1.0))], vec![(start, Some(1.0)), (start + 60, None), (next, Some(1.0))]] {
            readings.insert("1/1/5003".into(), state);
            let rows = run(&readings);
            assert!(close(sum(&rows, Consumer::Circuit1), 0.0));
            assert!(close(sum(&rows, Consumer::PumpTotal), unassigned));
        }
    }

    #[test]
    fn missing_branch_measurements_share_energy_only_among_running_circuits_regardless_of_setpoints() {
        let start = 3200 * QUARTER;
        let end = start + HOUR;
        for count in 1..=3 {
            for only in 1..=count {
                for simultaneous in [false, true] {
                    let mut readings = samples(&[
                        ("1004/1/1049", constant(start, end, 8.)),
                        ("1004/1/1154", constant(start, end, 2.)),
                    ]);
                    let mut plan = plan(None);
                    for index in (1..=count).rev() {
                        let unit = Unit::sub(1,index);
                        plan.circuits.push(unit);
                        let active = index == only || simultaneous;
                        readings.insert(format!("{}/5003",unit.key()), constant(start,end,if active {1.} else {0.}));
                        // A forward temperature and either type of setpoint carry no electrical share.
                        for id in [1001, 5201, 5801] {
                            readings.insert(format!("{}/{id}",unit.key()), constant(start, end, 10.*f64::from(index)));
                        }
                    }
                    let rows = compute(&readings, &plan, start, end);
                    let context = Context { circuits: plan.circuits, ..Default::default() };
                    let result = report_window(&rows, &settings(vec![period("1970-01-01",25.)]), start, end, end, &context);
                    assert!(close(result.total.kwh, 8.) && close(result.total.chf, 2.));
                    assert!(close(result.total.shared_kwh, 0.));
                    for &unit in &context.circuits {
                        let cost = &result.total.consumers[Consumer::of_circuit(unit).unwrap().code()];
                        let kwh = if simultaneous { 8. / f64::from(count) } else if unit == Unit::sub(1,only) { 8. } else { 0. };
                        assert!(close(cost.kwh, kwh) && close(cost.chf, 0.25 * kwh));
                        assert_eq!(serde_json::to_value(cost).unwrap()["unresolved"],json!({"kwh":false,"chf":false}));
                    }
                    let json = serde_json::to_value(result).unwrap();
                    assert!(json.get("circuit_models").is_none() && json.get("circuit_model").is_none());
                    assert!(json["total"]["consumers"].as_object().unwrap().values().all(|c|
                        c.get("modelled_kwh").is_none() && c.get("scenario_chf").is_none()));
                }
            }
        }
    }

    #[test]
    fn archived_heating_uses_only_its_eligible_circuits_and_its_signed_tariff() {
        let start = at("2026-03-05",0,0);
        let end = start + 2 * QUARTER;
        let mut t = period("1970-01-01",0.);
        t.time_of_use = true;
        t.high_windows = vec![Window { days: vec![4], from: "00:15".into(), to: "01:00".into() }];
        let rows = [
            EnergyRow { bucket: start, consumer: Consumer::Heating, amount: 2., covered: QUARTER, candidates: Some(3) },
            EnergyRow { bucket: start+QUARTER, consumer: Consumer::Heating, amount: 3., covered: QUARTER, candidates: Some(6) },
        ];
        for price in [20.,-20.] {
            t.components[0].price = price;
            let report = report_window(&rows,&settings(vec![t.clone()]),start,end,end,&Context::default());
            assert!(close(report.total.chf,0.03*price) && close(report.total.shared_chf,0.));
            for (name, kwh, chf) in [("circuit_1_1",1.,0.),("circuit_1_2",2.5,0.015*price),("circuit_1_3",1.5,0.015*price)] {
                let cost = &report.total.consumers[name];
                assert!(close(cost.kwh,kwh) && close(cost.energy_chf,chf));
                assert_eq!(cost.unresolved.unwrap_or_default(), Unresolved::default());
            }
        }
        let unpriced = report_window(&rows,&EnergySettings::default(),start,end,end,&Context::default());
        assert_eq!(unpriced.total.untariffed_kwh,5.);
        assert_eq!(unpriced.total.consumers["circuit_1_1"].untariffed_kwh,1.);
    }

    #[test]
    fn archived_and_live_circuit_costs_agree_when_the_active_set_changes_inside_a_quarter() {
        let day = local_day(1_700_000_000);
        let start = midnight(day);
        let end = start + 1800;
        let power = constant(start, end, 12.0);
        let switched = |first| every_minute(start, end, |t| Some(if (t < start + 600) == first { 1.0 } else { 0.0 }));
        let series = samples(&[
            ("1007/1/1049", power), ("1/1/5003", constant(start, end, 1.0)),
            ("1/2/5003", switched(true)), ("1/3/5003", switched(false)),
        ]);
        let rows = compute(&series, &plan(None), start, end);
        assert!(close(sum(&rows, Consumer::Circuit1), 3.));
        assert!(close(sum(&rows, Consumer::Circuit2), 1.));
        assert!(close(sum(&rows, Consumer::Circuit3), 2.));
        // Older persisted rows retain the recorded candidate set and signed costs.
        let rows = [
            EnergyRow { bucket: start, consumer: Consumer::Heating, candidates: Some(3), amount: 2., covered: QUARTER },
            EnergyRow { bucket: start, consumer: Consumer::Heating, candidates: Some(5), amount: 1., covered: QUARTER },
            EnergyRow { bucket: start + QUARTER, consumer: Consumer::Heating, candidates: Some(5), amount: 3., covered: QUARTER },
        ];
        let shared: Vec<_> = rows.iter().filter(|r| r.consumer == Consumer::Heating).collect();
        assert!(shared.iter().any(|r| r.storage_code() == "heating@3"));
        assert!(shared.iter().any(|r| r.storage_code() == "heating@5"));
        for row in shared { assert_eq!(EnergyRow::parse_storage_code(&row.storage_code()), Some((row.consumer, row.candidates))); }
        assert_eq!(EnergyRow::parse_storage_code("heating"), Some((Consumer::Heating, None)));
        assert!(EnergyRow::parse_storage_code("hot_water@3").is_none());
        let context = Context { circuits: vec![Unit::sub(1,1), Unit::sub(1,2), Unit::sub(1,3)], ..Context::default() };
        let priced = settings(vec![period("1970-01-01", 10.0)]);
        let result = report_window(&rows, &priced, start, end, end, &context);
        assert!(close(result.total.kwh, 6.0) && close(result.total.shared_kwh, 0.0));
        assert!(close(result.total.chf, 0.6) && close(result.total.shared_chf, 0.0));
        assert!(!result.consumers.contains(&Consumer::Heating) && !result.total.consumers.contains_key("heating"));
        for (key, kwh) in [("circuit_1_1", 3.0), ("circuit_1_2", 1.0), ("circuit_1_3", 2.0)] {
            let cost = &result.total.consumers[key];
            assert!(close(cost.kwh, kwh) && close(cost.possible_kwh, 0.));
            assert!(close(cost.energy_chf, 0.1 * kwh));
        }
        let negative = report_window(&rows, &settings(vec![period("1970-01-01", -10.0)]), start, end, end, &context);
        let second = &negative.total.consumers["circuit_1_2"];
        assert!(close(second.energy_chf, -0.10) && close(second.possible_negative_chf, 0.0));
        assert!(close(negative.total.chf, -0.60));
    }

    #[test]
    fn mixed_circuit_modes_keep_the_pump_measurement_for_report_assignment() {
        let start = 5000 * QUARTER;
        let end = start + HOUR;
        let c = |v| constant(start, end, v);
        for (first, second) in [(1.0, 2.0), (2.0, 1.0)] {
            let series = samples(&[("1007/1/1049", c(6.0)), ("1/1/5003", c(first)), ("1/2/5003", c(second))]);
            let rows = compute(&series, &plan(None), start, end);
            assert!(close(sum(&rows, Consumer::PumpTotal), 6.0));
            assert!(close(rows.iter().map(|row| row.amount).sum(), 6.0));
        }
    }

    #[test]
    fn exclusive_circuit_assignment_requires_every_relevant_state_to_be_current_and_documented() {
        let start = 5050 * QUARTER;
        let end = start + HOUR;
        let c = |value| constant(start, end, value);
        for status in [false, true] {
            let pump = if status { "1004/1/1049" } else { "1007/1/1049" };
            for second in [None, Some(vec![(start, None)]), Some(vec![(start - 10000, Some(0.0))]), Some(c(73.0)), Some(c(0.5))] {
                let mut rows = vec![(pump, c(6.0)), ("1/1/5003", c(1.0))];
                if let Some(second) = second { rows.push(("1/2/5003", second)); }
                if status { rows.push(("1004/1/1154", c(2.0))); }
                let mut plan = plan(None);
                plan.circuits = vec![Unit::sub(1, 1), Unit::sub(1, 2)];
                let energy = compute(&samples(&rows), &plan, start, end);
                for c in [Consumer::Circuit1, Consumer::Circuit2] {
                    assert!(close(sum(&energy, c), if status { 3.0 } else { 0.0 }));
                }
                assert!(close(sum(&energy, Consumer::PumpTotal), if status { 0.0 } else { 6.0 }));
                assert!(close(energy.iter().map(|row| row.amount).sum(), 6.0));
            }
        }
        let mut plan = plan(None);
        plan.circuits = vec![Unit::sub(1, 1), Unit::sub(1, 2)];
        let energy = compute(&samples(&[("1007/1/1049", c(6.0)), ("1/1/5003", c(1.0)), ("1/2/5003", c(0.0))]), &plan, start, end);
        assert!(close(sum(&energy, Consumer::Circuit1), 6.0), "a known inactive second circuit allows the existing estimate");
    }

    #[test]
    fn the_status_heating_and_cooling_goes_to_the_circuits_in_that_state() {
        let start = 5100 * QUARTER;
        let end = start + HOUR;
        let c = |v: f64| constant(start, end, v);
        // heating for half an hour, then cooling, at 4 kW
        let status = every_minute(start, end, |t| Some(if t < start + 1800 { 2.0 } else { 5.0 }));
        // circuit 1/1 heats, 1/2 cools, 1/3 heats
        let s = samples(&[("1004/1/1049", c(4.0)), ("1004/1/1154", status.clone()), ("1/1/5003", c(1.0)), ("1/2/5003", c(2.0)), ("1/3/5003", c(1.0))]);
        let energy = |s: &Samples, p: &Plan| {
            let rows = compute(s, p, start, end);
            [Consumer::Circuit1, Consumer::Circuit2, Consumer::Circuit3, Consumer::Pool, Consumer::Heating, Consumer::Cooling].map(|consumer| sum(&rows, consumer))
        };
        let near = |a: [f64; 6], b: [f64; 6]| a.iter().zip(b).all(|(x, y)| close(*x, y));
        // An old pool setting does not remove an active circuit from the shared energy.
        let pool = energy(&s, &plan(Some("1/3")));
        assert!(near(pool, [1.0, 2.0, 1.0, 0.0, 0.0, 0.0]), "{pool:?}");
        // The result is the same without a historical pool setting.
        let shared = energy(&s, &plan(None));
        assert!(near(shared, [1.0, 2.0, 1.0, 0.0, 0.0, 0.0]), "{shared:?}");
        // A single matching circuit receives its energy under its actual circuit identifier.
        let alone = samples(&[("1004/1/1049", c(4.0)), ("1004/1/1154", status.clone()), ("1/1/5003", c(0.0)), ("1/2/5003", c(2.0)), ("1/3/5003", c(1.0))]);
        let pool_alone = energy(&alone, &plan(Some("1/3")));
        assert!(near(pool_alone, [0.0, 2.0, 2.0, 0.0, 0.0, 0.0]), "{pool_alone:?}");
        // no circuit reports the state of the status: its circuit is unknown
        let unknown = compute(&samples(&[("1004/1/1049", c(4.0)), ("1004/1/1154", status)]), &plan(None), start, end);
        assert!(close(sum(&unknown, Consumer::PumpTotal), 4.0));
        assert!(unknown.iter().all(|row| row.consumer == Consumer::PumpTotal));
    }

    #[test]
    fn old_assignment_settings_and_sensor_samples_preserve_the_circuit_energy_without_reclassification() {
        let start = 5200 * QUARTER;
        let end = start + HOUR;
        let c = |v| constant(start, end, v);
        let samples = samples(&[("1007/1/1049", c(6.0)), ("1/1/5003", c(1.0)), ("1/2/5003", c(0.0)), ("1/1/5804", c(1.0))]);
        for old in [None, Some("auto"), Some("1/1"), Some("none")] {
            let assignment: Assignment = serde_json::from_value(json!({"pool_circuit": old, "hot_water_rise": 3.0})).unwrap();
            assert_eq!(serde_json::to_value(&assignment).unwrap()["pool_circuit"], json!(old));
            let rows = compute(&samples, &Plan::new(&assignment, Timings::single(TIMING), i64::MAX), start, end);
            assert!(close(sum(&rows, Consumer::Circuit1), 6.0));
            assert!(close(rows.iter().map(|r| r.amount).sum(), 6.0));
        }
    }

    #[test]
    fn buckets_stored_as_heating_and_cooling_are_still_reported() {
        let d = day("2026-02-02");
        let bucket = at("2026-02-02", 12, 0);
        let rows = vec![
            EnergyRow { bucket, consumer: Consumer::Circuit1, candidates: None, amount: 3.0, covered: QUARTER },
            heating(bucket, 1.0),
            EnergyRow { bucket, consumer: Consumer::Cooling, candidates: None, amount: 2.0, covered: QUARTER },
        ];
        let context = Context { circuits: vec![Unit::sub(1, 1), Unit::sub(1, 2)], ..Context::default() };
        let s = settings(vec![period("2026-01-01", 10.0)]);
        let r = report_projected(&rows, &s, d, d, Step::Day, at("2026-02-02", 12, 15), &context);
        // Historical shared amounts appear once in the total and bound both circuits.
        assert_eq!(r.consumers, vec![Consumer::Circuit1, Consumer::Circuit2, Consumer::HotWater], "the circuits and hot water");
        assert!(r.circuits_unknown);
        let kwh = |code: &str| r.total.consumers[code].kwh;
        assert!(close(kwh("circuit_1_1"), 3.0) && close(r.total.shared_kwh, 3.0));
        assert!(close(r.total.consumers["circuit_1_2"].possible_kwh, 3.0));
        assert!(close(r.total.chf, 0.60), "{}", r.total.chf);
        // Enabled circuits remain listed while all available energy has a specific assignment.
        let measured = report_projected(&rows[..1], &s, d, d, Step::Day, at("2026-02-02", 12, 15), &context);
        assert_eq!(measured.consumers, vec![Consumer::Circuit1, Consumer::Circuit2, Consumer::HotWater]);
        assert!(!measured.circuits_unknown);
        for (consumer, code) in [(Consumer::Heating, "heating"), (Consumer::Cooling, "cooling"), (Consumer::Circuit2, "circuit_1_2")] {
            assert_eq!((Consumer::parse(code), serde_json::to_value(consumer).unwrap()), (Some(consumer), json!(code)));
        }
        assert_eq!((Consumer::of_circuit(Unit::sub(1, 3)), Consumer::Circuit3.circuit(), Consumer::of_circuit(Unit::sub(2, 1))), (Some(Consumer::Circuit3), Some(Unit::sub(1, 3)), None));
        // Without a known circuit the report does not invent one.
        let plain = report(&[], &settings(vec![]), d, d, Step::Day, i64::MAX);
        assert_eq!(plain.consumers, vec![Consumer::HotWater]);
        assert_eq!(plain.projection, Projection::default(), "report projects nothing");
    }

    /// A recorded winter day in the pattern of a real installation, numbers only: 13 hours from
    /// 2026-12-01 12:00 local time, the heat pump cycling 15 minutes off and 10 minutes on at 3 to
    /// 12 kW, circuits 1/1 and 1/2 heating with a flow temperature each and a return temperature
    /// reported empty, 1 to 5 °C outdoors, stored on change and every 15 minutes; one tariff of
    /// 27.47 Rp./kWh plus 8.1 % VAT from 2026-12-01, the day the recording started.
    struct WinterDay {
        rows: Vec<EnergyRow>,
        context: Context,
        settings: EnergySettings,
        start: i64,
        now: i64,
        /// The kW of every recorded minute.
        minutes: Vec<f64>,
        samples: Samples,
        plan: Plan,
    }

    fn winter_day() -> WinterDay {
        let start = at("2026-12-01", 12, 0);
        let now = start + 13 * HOUR;
        let cycle = |t: i64| {
            let minute = (t - start) / 60 % 25;
            match minute {
                0..15 => 0.0,
                15..20 => [3.0, 5.0, 7.0, 9.0, 11.0][(minute - 15) as usize],
                _ => 12.0,
            }
        };
        let outdoor = |t: i64| 1.0 + ((t - start) / HOUR % 5) as f64;
        let list = [
            ("1007/1/1049", stored(&every_minute(start, now, |t| Some(cycle(t))))),
            ("1/1/5003", stored(&every_minute(start, now, |_| Some(1.0)))),
            ("1/2/5003", stored(&every_minute(start, now, |_| Some(1.0)))),
            ("1/1/1001", stored(&every_minute(start, now, |t| Some(33.0 + ((t - start) / 600 % 17) as f64)))),
            ("1/1/1002", stored(&every_minute(start, now, |_| None))),
            ("1/2/1001", stored(&every_minute(start, now, |t| Some(26.0 + ((t - start) / 900 % 3) as f64)))),
            ("1/2/1002", stored(&every_minute(start, now, |_| None))),
            ("1/1/5804", stored(&every_minute(start, now, |_| Some(0.0)))),
            ("1/2/5804", stored(&every_minute(start, now, |_| Some(0.0)))),
            ("3/1/1001", stored(&every_minute(start, now, |_| Some(51.0)))),
            ("controller/1115", stored(&every_minute(start, now, |t| Some(outdoor(t))))),
        ];
        let assignment = Assignment { pool_circuit: None, ..Assignment::default() };
        let samples = samples(&list);
        let plan = Plan::new(&assignment, Timings::single(TIMING), now);
        let rows = compute(&samples, &plan, start, now);
        let hours = (start..now).step_by(HOUR as usize).map(|h| (h, outdoor(h))).collect();
        let context = Context { fit: rows.clone(), outdoor: hours, circuits: vec![Unit::sub(1, 1), Unit::sub(1, 2)], ..Context::default() };
        let components = [13.87, 9.67, 0.27, 0.41, 0.05, 0.9, 2.3]
            .iter()
            .map(|price| Component { name: format!("{price}"), price: *price, price_low: *price, vat: Some(true), ..Component::default() })
            .collect();
        let period = TariffPeriod { components, vat_included: false, vat_percent: 8.1, ..period("2026-12-01", 0.0) };
        let settings = EnergySettings { periods: vec![period], fee_allocation: FeeAllocation::Energy, assignment };
        let minutes = (start..now).step_by(60).map(cycle).collect();
        WinterDay { rows, context, settings, start, now, minutes, samples, plan }
    }

    /// CHF per kWh of the winter day's tariff.
    const WINTER_PRICE: f64 = 27.47 * 1.081 / 100.0;

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() <= 1e-6 * b.abs().max(1.0)
    }

    #[test]
    fn a_forecast_prices_each_hour_at_its_own_tariff_without_the_future_fixed_fee() {
        let w = winter_day();
        let mut tariff = period("2026-12-01", 40.0);
        tariff.time_of_use = true;
        tariff.components[0].price_low = 10.0;
        tariff.high_windows = vec![Window { days: vec![3], from: "01:00".into(), to: "02:00".into() }];
        tariff.fees.push(Fee { name: "Grundpreis".into(), amount: 31.0, interval: Interval::Month });
        let settings = EnergySettings { periods: vec![tariff], ..w.settings };
        let answer = report_window(&w.rows, &settings, w.now, w.now + 2 * HOUR, w.now, &w.context);
        let (high, low) = (&answer.rows[0].tariff_breakdown.high, &answer.rows[1].tariff_breakdown.low);
        let (high_kwh, low_kwh) = (high.projected_kwh.unwrap(), low.projected_kwh.unwrap());
        let (high_chf, low_chf) = (high.projected_chf.unwrap(), low.projected_chf.unwrap());
        assert!(high_kwh > 0.0 && low_kwh > 0.0);
        assert!(near(high_chf, high_kwh * 0.4) && near(low_chf, low_kwh * 0.1));
        assert!(near(answer.total.projected_kwh, high_kwh + low_kwh));
        assert!(near(answer.total.projected_chf, high_chf + low_chf + 2.0 / 24.0));
        assert_eq!(answer.total.tariff_breakdown.high, *high);
        assert_eq!(answer.total.tariff_breakdown.low, *low);
        assert!(high.kwh.is_none() && low.kwh.is_none());
    }

    #[test]
    fn a_day_crossing_now_combines_interpolation_and_forecast_for_each_tariff() {
        let w = winter_day();
        let mut tariff = period("2026-12-01", 40.0);
        tariff.time_of_use = true;
        tariff.components[0].price_low = 10.0;
        tariff.high_windows = vec![Window { days: vec![3], from: "01:00".into(), to: "02:00".into() }];
        let settings = EnergySettings { periods: vec![tariff], ..w.settings };
        let (start, now, end) = (w.now - HOUR, w.now + QUARTER + 7 * 60, w.now + 2 * HOUR);
        let rows: Vec<_> = w.rows.iter().filter(|row| row.bucket < start).cloned().collect();
        let entire = report_interval(&rows, &settings, start..end, Step::Day, now, &w.context);
        let elapsed = report_interval(&rows, &settings, start..now, Step::Day, now, &w.context);
        assert_eq!(entire.rows.len(), 1);
        assert!(entire.total.projected_seconds > 0 && entire.total.forecast_seconds > 0);
        let full = entire.rows[0].tariff_breakdown;
        let past = elapsed.rows[0].tariff_breakdown;
        for (full, past, price) in [(full.high, past.high, 0.4), (full.low, past.low, 0.1)] {
            let kwh = full.projected_kwh.unwrap();
            let past_kwh = past.projected_kwh.unwrap();
            assert!(kwh > past_kwh && past_kwh > 0.0);
            assert!(near(full.projected_chf.unwrap(), kwh * price));
            assert!(near(past.projected_chf.unwrap(), past_kwh * price));
        }
        assert!(near(entire.total.projected_kwh, full.high.projected_kwh.unwrap() + full.low.projected_kwh.unwrap()));
        assert_eq!(entire.total.tariff_breakdown, full);
    }

    #[test]
    fn quarters_outside_the_report_do_not_change_recorded_energy_fees_or_projection() {
        let mut w = winter_day();
        w.settings.periods[0].fees.push(Fee { name: "Grundpreis".into(), amount: 31., interval: Interval::Month });
        let (start, end) = (w.start + 5 * HOUR, w.now + 2 * HOUR);
        let selected: Vec<_> = w.rows.iter().filter(|r| (start..end).contains(&r.bucket)).cloned().collect();
        let expected = report_window(&selected, &w.settings, start, end, w.now, &w.context);
        let recorded: f64 = selected.iter().filter(|r| !r.consumer.heater()).map(|r| r.amount).sum();
        assert!(recorded > 0. && near(expected.total.kwh, recorded));
        assert!(expected.total.fees_chf > 0. && expected.total.projected_kwh > 0. && expected.total.projected_chf > 0.);
        w.rows.push(EnergyRow { bucket: end, consumer: Consumer::HotWater, candidates: None, amount: 300., covered: QUARTER });
        let actual = report_window(&w.rows, &w.settings, start, end, w.now, &w.context);
        assert_eq!(actual.rows, expected.rows);
        assert_eq!(actual.total, expected.total);
    }

    #[test]
    fn a_recorded_winter_day_without_return_temperatures_projects_its_year_by_degree_hours_at_its_tariff() {
        let w = winter_day();
        let recorded: f64 = w.minutes.iter().sum::<f64>() / 60.0;
        let circuit1 = sum(&w.rows, Consumer::Circuit1);
        let circuit2 = sum(&w.rows, Consumer::Circuit2);
        assert!(circuit1 > 0.0 && circuit2 > 0.0 && near(circuit1 + circuit2, recorded));
        assert_eq!(sum(&w.rows, Consumer::Heating), 0.0);
        // the factor of the heating degree hours through the origin, from the recorded hours alone
        let degree = |t: f64| if t <= 15.0 { 18.0 - t } else { 0.0 };
        let per_hour: Vec<(f64, f64)> = (0..13)
            .map(|h| (w.minutes[h * 60..(h + 1) * 60].iter().sum::<f64>() / 60.0, degree(w.context.outdoor[&(w.start + h as i64 * HOUR)])))
            .collect();
        let factor = per_hour.iter().map(|(e, _)| e).sum::<f64>() / per_hour.iter().map(|(_, d)| d).sum::<f64>();
        let year = report_projected(&w.rows, &w.settings, day("2026-01-01"), day("2026-12-31"), Step::Month, w.now, &w.context);
        for (name, kwh) in [("circuit_1_1", circuit1), ("circuit_1_2", circuit2)] {
            assert_eq!(year.projection.methods[name], Method::DegreeHoursHeating);
            assert!(near(year.total.consumers[name].kwh, kwh));
        }
        assert!(near(year.total.kwh, recorded), "{}", year.total.kwh);
        // every month: the hours without a recording at the climate normal of its month; December
        // also after now, up to the end of the year
        for (index, row) in year.rows.iter().enumerate() {
            let month = index as u32 + 1;
            let first = zurich::days_from_civil(2026, month, 1);
            let hours = (midnight(first + zurich::days_in_month(2026, month)) - midnight(first)) as f64 / HOUR as f64;
            let projected_hours = if month == 12 { hours - 13.0 } else { hours };
            let expected = factor * degree(crate::projection::NORMALS[index]) * projected_hours;
            assert!(near(row.projected_kwh, expected), "{}: {} against {expected}", row.label, row.projected_kwh);
            assert_eq!(row.shared_projected_kwh, 0.0);
            // the projected energy costs the tariff: before its first period at that period's prices
            assert!(near(row.projected_chf, row.projected_kwh * WINTER_PRICE), "{}: {} CHF for {} kWh", row.label, row.projected_chf, row.projected_kwh);
            assert!(near(row.chf, row.kwh * WINTER_PRICE), "{}", row.label);
        }
        assert!(close(year.rows[6].projected_kwh, 0.0), "July has no heating degree hours: {}", year.rows[6].projected_kwh);
        // the rows add up to the total, so table and charts agree
        let rows_kwh: f64 = year.rows.iter().map(|r| r.projected_kwh).sum();
        let rows_chf: f64 = year.rows.iter().map(|r| r.projected_chf).sum();
        assert!(near(rows_kwh, year.total.projected_kwh) && near(rows_chf, year.total.projected_chf));
        assert!(near(year.total.projected_chf, year.total.projected_kwh * WINTER_PRICE), "{} CHF for {} kWh", year.total.projected_chf, year.total.projected_kwh);
        // December alone, per day, gives December of the year
        let december = report_projected(&w.rows, &w.settings, day("2026-12-01"), day("2026-12-31"), Step::Day, w.now, &w.context);
        assert!(near(december.total.projected_kwh, year.rows[11].projected_kwh) && near(december.total.projected_chf, year.rows[11].projected_chf));
        assert!(december.rows[30].projected_kwh > 0.0, "the last day of the month is projected");
    }

    #[test]
    fn the_report_marks_prices_assumed_before_the_first_period_and_allocates_heating_to_both_circuits() {
        let w = winter_day();
        let year = report_projected(&w.rows, &w.settings, day("2026-01-01"), day("2026-12-31"), Step::Month, w.now, &w.context);
        assert_eq!(year.assumed_from.as_deref(), Some("2026-12-01"));
        // January to November are priced with the period's prices, apart from the summer months without any energy or cost
        assert!(year.rows[..11].iter().all(|r| r.assumed == (r.projected_kwh != 0.0)) && year.rows[0].assumed && !year.rows[11].assumed, "{:?}", year.rows.iter().map(|r| r.assumed).collect::<Vec<_>>());
        assert!(!year.total.partial && close(year.total.projected_untariffed_kwh, 0.0), "assumed prices are prices");
        assert!(!year.circuits_unknown);
        // the time after now is projected, apart from the past time without a recording
        let december = &year.rows[11];
        assert_eq!(december.forecast_seconds, midnight(day("2027-01-01")) - w.now);
        assert_eq!(december.projected_seconds, w.start - midnight(day("2026-12-01")));
        // without any period nothing has a price: the costs are incomplete, the energy stays
        let none = EnergySettings { periods: Vec::new(), ..w.settings.clone() };
        let bare = report_projected(&w.rows, &none, day("2026-01-01"), day("2026-12-31"), Step::Month, w.now, &w.context);
        assert!(near(bare.total.projected_untariffed_kwh, year.total.projected_kwh) && close(bare.total.projected_chf, 0.0) && bare.total.partial);
        assert!(bare.rows.iter().all(|r| r.partial == (r.kwh != 0.0 || r.projected_kwh != 0.0)), "every row with energy is incomplete");
        // a price of zero is a price: complete, at zero
        let mut free = w.settings.clone();
        for component in &mut free.periods[0].components {
            (component.price, component.price_low) = (0.0, 0.0);
        }
        let zero = report_projected(&w.rows, &free, day("2026-01-01"), day("2026-12-31"), Step::Month, w.now, &w.context);
        assert!(!zero.total.partial && close(zero.total.projected_chf, 0.0) && close(zero.total.projected_untariffed_kwh, 0.0));
    }

    #[test]
    fn the_last_24_hours_run_across_midnight_per_clock_hour() {
        let w = winter_day();
        let window = report_window(&w.rows, &w.settings, w.now - 24 * HOUR, w.now, w.now, &w.context);
        let labels: Vec<&str> = window.rows.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(labels.len(), 24);
        assert_eq!((labels[0], labels[11], labels[12], labels[23]), ("2026-12-01 01:00", "2026-12-01 12:00", "2026-12-01 13:00", "2026-12-02 00:00"), "{labels:?}");
        assert_eq!((window.from.as_str(), window.to.as_str(), window.step), ("2026-12-01", "2026-12-02", Step::Hour));
        assert_eq!((window.total.start, window.total.end), (w.now - 24 * HOUR, w.now));
        // the 13 recorded hours measured, the 11 before them projected, nothing after now
        assert!(near(window.total.kwh, w.minutes.iter().sum::<f64>() / 60.0));
        assert_eq!((window.total.covered, window.total.projected_seconds, window.total.forecast_seconds), (13 * HOUR, 11 * HOUR, 0));
    }

    /// The buckets of the stretch from `start` to `end` as the service assembles them: the stored
    /// whole quarter hours, computed once from `history`, and the edge quarter hours from the raw
    /// samples still kept, `raw`.
    fn window_rows(history: &Samples, raw: &Samples, plan: &Plan, start: i64, end: i64) -> Vec<EnergyRow> {
        let now = plan.now;
        let (first, last) = (start - start.rem_euclid(QUARTER), end - end.rem_euclid(QUARTER));
        let stored: Vec<EnergyRow> = compute(history, plan, first, (last + QUARTER).min(now)).into_iter().filter(|r| r.bucket < end.min(now)).collect();
        let has = |bucket: i64| stored.iter().any(|r| r.bucket == bucket);
        let mut edges = Vec::new();
        if start > first && start < now {
            let whole = compute(raw, plan, first, (first + QUARTER).min(now));
            edges.push(edge(first, has(first), &whole, compute(raw, plan, start, (first + QUARTER).min(end).min(now))));
        }
        if end > last && end < now && last >= start {
            let whole = compute(raw, plan, last, (last + QUARTER).min(now));
            edges.push(edge(last, has(last), &whole, compute(raw, plan, last.max(start), end)));
        }
        clip(stored, edges, end)
    }

    #[test]
    fn a_start_inside_a_quarter_hour_counts_each_heat_pump_from_the_start_on() {
        // pump 1007/1 4 kW for the whole quarter hour; pump 1007/2 reports 0 kW only from 10:07 on,
        // so the quarter hour is covered only from 10:07; circuit 1/1 heats
        let s = at("2026-02-02", 10, 0);
        let (start, end, now) = (s + 7 * 60, s + HOUR, s + 2 * HOUR);
        let history = samples(&[
            ("1007/1/1049", stored(&every_minute(s, now, |_| Some(4.0)))),
            ("1007/2/1049", stored(&every_minute(start, now, |_| Some(0.0)))),
            ("1/1/5003", stored(&every_minute(s, now, |_| Some(1.0)))),
        ]);
        let plan = Plan { now, ..plan(None) };
        let rows = window_rows(&history, &history, &plan, start, end);
        let first: Vec<&EnergyRow> = rows.iter().filter(|r| r.bucket == s).collect();
        let kwh: f64 = first.iter().map(|r| r.amount).sum();
        // 4 kW over the 8 minutes from 10:07, and 8 minutes covered on every row of the quarter hour
        assert!(near(kwh, 4.0 * 8.0 / 60.0), "{kwh} against {}", 4.0 * 8.0 / 60.0);
        assert!(first.iter().all(|r| r.covered == 8 * 60), "{first:?}");
        let r = report_window(&rows, &settings(vec![period("2026-01-01", 10.0)]), start, end, now, &Context::default());
        assert!(inside(&r));
        assert_eq!(r.total.covered, end - start);
        assert!(near(r.total.kwh, 4.0 * (end - start) as f64 / 3600.0), "{}", r.total.kwh);
        // computed from 10:07 on, the bucket of 10:00 holds that part alone, keyed by the start of its quarter hour
        let part = compute(&history, &plan, start, s + QUARTER);
        assert!(part.iter().all(|r| r.bucket == s) && near(part.iter().map(|r| r.amount).sum(), 4.0 * 8.0 / 60.0), "{part:?}");
    }

    /// The window of 24 hours from `start` of the winter day.
    fn day_of(w: &WinterDay, start: i64) -> Report {
        let end = start + 24 * HOUR;
        report_window(&window_rows(&w.samples, &w.samples, &w.plan, start, end), &w.settings, start, end, w.now, &w.context)
    }

    #[test]
    fn a_dashboard_interval_keeps_both_partial_days_across_the_clock_change() {
        let sunday = zurich::parse_date("2026-10-25").unwrap();
        let sunday_start = zurich::midnight(sunday);
        let monday_start = zurich::midnight(sunday + 1);
        let start = zurich::midnight(sunday - 1) + 13 * HOUR + 123;
        let end = monday_start + 4 * HOUR + 345;
        let report = report_interval(&[], &EnergySettings::default(), start..end, Step::Day, end, &Context::default());
        let bounds: Vec<_> = report.rows.iter().map(|row| (row.start, row.end)).collect();
        assert_eq!(bounds, [(start, sunday_start), (sunday_start, monday_start), (monday_start, end)]);
        assert_eq!(report.rows[1].seconds, 25 * HOUR);
        assert_eq!(report.total.seconds, end - start);
    }

    /// Every row's coverage stays inside the row.
    fn inside(report: &Report) -> bool {
        report.rows.iter().chain([&report.total]).all(|r| r.covered <= r.seconds && r.covered >= 0)
    }

    #[test]
    fn a_change_of_the_consumer_at_a_start_inside_a_quarter_hour_counts_only_the_part_after_it() {
        // 4 kW throughout; hot water until 10:07, heating after it; circuit 1/1 heats
        let s = at("2026-02-02", 10, 0);
        let (start, end, now) = (s + 7 * 60, s + 2 * HOUR + 5 * 60, s + 3 * HOUR);
        let history = samples(&[
            ("1004/1/1049", stored(&every_minute(s, now, |_| Some(4.0)))),
            ("1004/1/1154", stored(&every_minute(s, now, |t| Some(if t < start { 4.0 } else { 2.0 })))),
            ("1/1/5003", stored(&every_minute(s, now, |_| Some(1.0)))),
        ]);
        let plan = Plan { now, ..plan(None) };
        let rows = window_rows(&history, &history, &plan, start, end);
        let context = Context { fit: rows.clone(), circuits: vec![Unit::sub(1, 1)], ..Context::default() };
        let r = report_window(&rows, &settings(vec![period("2026-01-01", 10.0)]), start, end, now, &context);
        assert!(inside(&r), "{:?}", r.rows.iter().map(|row| (row.covered, row.seconds)).collect::<Vec<_>>());
        assert_eq!((r.total.covered, r.total.projected_seconds), (end - start, 0), "every second of the stretch is measured once");
        let kwh = |code: &str| r.total.consumers.get(code).map_or(0.0, |c| c.kwh);
        assert!(close(kwh("hot_water"), 0.0) && near(kwh("circuit_1_1"), 4.0 * (end - start) as f64 / 3600.0), "{:?}", r.total.consumers);
        assert_eq!((r.rows[0].covered, r.rows[r.rows.len() - 1].covered), (53 * 60, 5 * 60));
    }

    #[test]
    fn an_end_inside_a_quarter_hour_counts_nothing_recorded_after_it() {
        // power is recorded only from 10:10 on; the stretch ends at 10:10
        let s = at("2026-02-02", 10, 0);
        let (end, now) = (s + 10 * 60, s + HOUR);
        let history = samples(&[("1007/1/1049", stored(&every_minute(end, now, |_| Some(6.0)))), ("1/1/5003", stored(&every_minute(end, now, |_| Some(1.0))))]);
        let plan = Plan { now, ..plan(None) };
        let rows = window_rows(&history, &history, &plan, s - HOUR, end);
        assert!(rows.iter().all(|r| r.bucket < s), "{rows:?}");
        let r = report_window(&rows, &settings(vec![period("2026-01-01", 10.0)]), s - HOUR, end, now, &Context::default());
        assert!(inside(&r));
        assert_eq!((r.total.covered, r.total.kwh), (0, 0.0));
    }

    #[test]
    fn a_report_keeps_shared_energy_unassigned_at_its_actual_tariff() {
        let d = day("2026-02-02");
        let bucket = at("2026-02-02", 12, 0);
        let context = Context { circuits: vec![Unit::sub(1, 1), Unit::sub(1, 2)], ..Context::default() };
        for consumer in [Consumer::Heating, Consumer::Cooling, Consumer::Other, Consumer::Pool] {
            let rows = vec![EnergyRow { bucket, consumer, candidates: None, amount: 10.0, covered: QUARTER }];
            let r = report_projected(&rows, &settings(vec![period("2026-01-01", 10.0)]), d, d, Step::Day, bucket + QUARTER, &context);
            if consumer == Consumer::Other {
                assert!(r.total.has_unknown_pump_use(false));
                assert!(!r.total.consumers.contains_key("other") && !r.total.consumers.contains_key("pump_total"));
            } else {
                assert!(close(r.total.shared_kwh, 10.0) && close(r.total.shared_chf, 1.0));
                assert!(!r.total.consumers.contains_key(consumer.code()));
            }
            assert!(close(r.total.kwh, 10.0) && close(r.total.chf, 1.0));
            assert!(r.allocation_missing(Consumer::Circuit1) && r.allocation_missing(Consumer::Circuit2));
            assert!(!r.allocation_missing(consumer));
            assert_eq!(r.allocation_missing(Consumer::HotWater), consumer == Consumer::Other);
            assert!(!r.allocation_missing(Consumer::HeaterHotWater));
        }
        let priced = settings(vec![period("2026-01-01", 10.0)]);
        let zero = report_projected(&[heating(bucket, 0.0)], &priced, d, d, Step::Day, bucket + QUARTER, &context);
        let standby = [EnergyRow { bucket, consumer: Consumer::Other, candidates: None, amount: 0.0, covered: QUARTER }];
        let idle = report_projected(&standby, &priced, d, d, Step::Day, bucket + QUARTER, &context);
        assert!(!idle.allocation_missing(Consumer::HotWater));
        assert!(!zero.allocation_missing(Consumer::Circuit1) && !zero.allocation_missing(Consumer::Circuit2), "known zero power has no unassigned energy");
        let mixed = vec![heating(bucket, 10.0), EnergyRow { bucket, consumer: Consumer::Circuit1, candidates: None, amount: 2.0, covered: QUARTER }];
        let r = report_projected(&mixed, &priced, d, d, Step::Day, bucket + QUARTER, &context);
        assert!(!r.allocation_missing(Consumer::Circuit1) && r.allocation_missing(Consumer::Circuit2));
        assert!(close(r.total.kwh, 12.0) && close(r.total.chf, 1.2));
        let separate = vec![EnergyRow { bucket, consumer: Consumer::Circuit1, candidates: None, amount: 2.0, covered: QUARTER }, heating(bucket + HOUR, 10.0)];
        let r = report_projected(&separate, &priced, d, d, Step::Hour, bucket + HOUR + QUARTER, &context);
        let assigned = r.rows.iter().find(|row| row.start == bucket).unwrap();
        let shared = r.rows.iter().find(|row| row.start == bucket + HOUR).unwrap();
        assert!(!r.row_allocation_missing(assigned, Consumer::Circuit1, false));
        assert!(r.row_allocation_missing(shared, Consumer::Circuit1, false), "a later unknown interval remains a chart gap despite the known total");
        assert!(!r.allocation_missing(Consumer::Circuit1));
    }

    #[test]
    fn unassigned_measured_power_uses_observed_consumers_in_evidence_order_at_its_own_tariff() {
        let target = at("2026-12-07", 15, 30);
        let settings = settings(vec![period("2025-01-01", 10.0), period("2026-12-01", 30.0)]);
        let row = |bucket, consumer, amount| EnergyRow { bucket, consumer, amount, covered: QUARTER, candidates: None };
        let unassigned = row(target, Consumer::Other, 4.0);
        let week = target - 7 * zurich::DAY;
        let year = at("2025-12-07", 15, 30);
        let distant = at("2026-02-02", 4, 0);
        let weaker = [row(week, Consumer::Circuit1, 1.), row(week, Consumer::Circuit2, 3.),
            row(year, Consumer::HotWater, 5.), row(distant, Consumer::Circuit3, 6.)];
        let current = [unassigned.clone(), row(target, Consumer::Circuit1, 3.), row(target, Consumer::Circuit2, 1.)];
        let run = |rows: &[EnergyRow], fit: &[EnergyRow]| report_interval(rows, &settings, target..target + QUARTER,
            Step::Hour, target + QUARTER, &Context { fit: fit.to_vec(), ..Context::default() });
        let cases: [(&[EnergyRow], &[EnergyRow], [f64; 5]); 5] = [
            (&current, &weaker, [6., 2., 0., 0., 0.]),
            (std::slice::from_ref(&unassigned), &weaker, [1., 3., 0., 0., 0.]),
            (std::slice::from_ref(&unassigned), &weaker[2..], [0., 0., 0., 4., 0.]),
            (std::slice::from_ref(&unassigned), &weaker[3..], [0., 0., 4., 0., 0.]),
            (std::slice::from_ref(&unassigned), &[], [0., 0., 0., 0., 0.]),
        ];
        for (rows, observed, expected) in cases {
            let report = run(rows, observed);
            for (consumer, amount) in [Consumer::Circuit1, Consumer::Circuit2, Consumer::Circuit3, Consumer::HotWater, Consumer::Other].into_iter().zip(expected) {
                let cost = report.total.consumers.get(consumer.code()).cloned().unwrap_or_default();
                assert!(close(cost.kwh, amount), "{consumer:?}: {} != {amount}", cost.kwh);
                assert!(close(cost.chf, amount * 0.30));
            }
            let total = rows.iter().map(|row| row.amount).sum::<f64>();
            assert!(close(report.total.kwh, total));
            assert!(close(report.total.chf, total * 0.30));
            assert_eq!(report.total.covered, QUARTER);
            assert_eq!(report.total.projected_seconds, 0);
            assert!(!report.total.consumers.contains_key("other") && !report.total.consumers.contains_key("pump_total"));
        }
    }

    #[test]
    fn pump_total_carries_coverage_and_is_allocated_only_once_without_a_consumer_series() {
        let start = at("2026-12-07", 15, 30);
        let end = start + 2 * QUARTER;
        let readings = samples(&[
            ("1007/1/1049", vec![(start, Some(6.0)), (start + QUARTER, Some(0.0)), (end, Some(0.0))]),
            ("1/1/5003", vec![(start, Some(1.0)), (start + 300, None), (start + QUARTER, Some(0.0)), (end, Some(0.0))]),
        ]);
        let rows = compute(&readings, &plan(None), start, end);
        assert!(!rows.iter().any(|r| r.consumer == Consumer::Other));
        let pump = |bucket| rows.iter().find(|r| r.consumer == Consumer::PumpTotal && r.bucket == bucket).unwrap();
        assert!(close(pump(start).amount, 1.5));
        assert!(close(pump(start + QUARTER).amount, 0.0));
        assert_eq!(pump(start + QUARTER).covered, QUARTER);
        assert_eq!(EnergyRow::parse_storage_code(&pump(start).storage_code()), Some((Consumer::PumpTotal, None)));
        assert_eq!(EnergyRow::parse_storage_code("other"), Some((Consumer::Other, None)));
        let priced = settings(vec![period("2026-01-01", 20.0)]);
        let context = Context { installed_recipients: [Consumer::Circuit1, Consumer::HotWater].into(), ..Context::default() };
        let report = report_window(&rows, &priced, start, end, end, &context);
        assert!(close(report.total.consumers["circuit_1_1"].kwh, 1.5));
        assert!(close(report.total.kwh, 1.5));
        assert!(close(report.total.chf, 0.30));
        assert_eq!(report.total.covered, 2 * QUARTER);
        assert!(!report.total.consumers.contains_key("pump_total") && !report.total.consumers.contains_key("other"));

        let old = [EnergyRow { consumer: Consumer::Other, amount: 1.5, ..pump(start).clone() }];
        let inferred = report_window(&old, &priced, start, start + QUARTER, end, &context);
        for code in ["circuit_1_1", "hot_water"] {
            assert!(close(inferred.total.consumers[code].kwh, 0.75));
        }
        let system = report_window(&old, &priced, start, start + QUARTER, end, &Context::default());
        assert!(close(system.total.kwh, 1.5));
        assert!(close(system.total.chf, 0.30));
        assert!(!system.total.consumers.contains_key("pump_total") && !system.total.consumers.contains_key("other"));
        assert!(system.allocation_missing(Consumer::HotWater));
    }

    #[test]
    fn pump_recipients_exclude_standby_until_a_later_unresolved_part_can_use_them() {
        let start = at("2026-12-07", 15, 30);
        let end = start + QUARTER;
        let mut readings = samples(&[
            ("1007/1/1049", vec![(start, Some(6.0)), (end, Some(6.0))]),
            ("1/1/5003", vec![(start, Some(1.0)), (end, Some(1.0))]),
            ("1/2/5003", vec![(start, None), (end, None)]),
            ("1/3/5003", vec![(start, Some(0.0)), (end, Some(0.0))]),
        ]);
        let rows = compute(&readings, &plan(None), start, end);
        assert_eq!(rows[0].storage_code(), "pump_total@11");
        assert_eq!(EnergyRow::parse_storage_code("pump_total@11"), Some((Consumer::PumpTotal, Some(11))));
        assert_eq!(EnergyRow::parse_storage_code("pump_total@16"), None);
        let context = Context { installed_recipients: Consumer::CIRCUITS.into_iter().collect(), ..Context::default() };
        let report = report_window(&rows, &settings(vec![]), start, end, end, &context);
        for code in ["circuit_1_1", "circuit_1_2"] { assert!(close(report.total.consumers[code].kwh, 0.75)); }
        assert!(report.total.consumers.get("circuit_1_3").is_none_or(|cost| cost.kwh == 0.0));

        readings.insert("1/1/5003".into(), vec![(start, Some(1.0)), (start + 450, Some(0.0)), (end, Some(0.0))]);
        readings.insert("1/3/5003".into(), vec![(start, Some(0.0)), (start + 450, Some(1.0)), (end, Some(1.0))]);
        let union = compute(&readings, &plan(None), start, end);
        assert_eq!(union[0].storage_code(), EnergyRow::PUMP_TOTAL_CODE);
        assert!(close(union[0].amount, rows[0].amount));
    }

    #[test]
    fn pump_total_falls_back_to_installed_recipients_if_its_preferred_mask_is_empty() {
        let start = at("2026-12-07", 15, 30);
        let end = start + QUARTER;
        let readings = samples(&[
            ("1007/1/1049", vec![(start, Some(6.0)), (end, Some(6.0))]),
            ("1/1/5003", vec![(start, Some(0.0)), (end, Some(0.0))]),
            ("1/2/5003", vec![(start, Some(0.0)), (end, Some(0.0))]),
        ]);
        let rows = compute(&readings, &plan(None), start, end);
        let mut context = Context { installed_recipients: [Consumer::Circuit1, Consumer::Circuit2].into(), ..Context::default() };
        let priced = settings(vec![period("2026-01-01", 20.0)]);
        let run = |rows: &[EnergyRow], context: &Context| report_window(rows, &priced, start, end, end, context);
        let installed = run(&rows, &context);
        for code in ["circuit_1_1", "circuit_1_2"] { assert!(close(installed.total.consumers[code].kwh, 0.75)); }
        assert!(!installed.total.has_unknown_pump_use(false));
        assert!(close(installed.total.chf, 0.30));

        context.fit.push(EnergyRow { bucket: start - 7 * zurich::DAY, consumer: Consumer::Circuit2, candidates: None, amount: 4.0, covered: QUARTER });
        let comparable = run(&rows, &context);
        assert!(close(comparable.total.consumers["circuit_1_2"].kwh, 1.5));

        let old_pool = [EnergyRow { consumer: Consumer::Pool, candidates: None, ..rows[0].clone() }];
        let legacy = run(&old_pool, &context);
        assert!(close(legacy.total.consumers["circuit_1_2"].kwh, 1.5));
        assert!(close(legacy.total.shared_kwh, 0.0) && close(legacy.total.chf, 0.30));
    }

    #[test]
    fn historical_consumer_rows_and_unallocated_fees_retain_every_amount_in_the_total() {
        let d = day("2026-02-02");
        let bucket = at("2026-02-02", 12, 0);
        let rows = vec![EnergyRow { bucket, consumer: Consumer::Pool, candidates: None, amount: 2.0, covered: QUARTER },
            EnergyRow { bucket, consumer: Consumer::Circuit1, candidates: None, amount: 3.0, covered: QUARTER }, heating(bucket, 4.0)];
        let fit = vec![EnergyRow { bucket: bucket - DAY, consumer: Consumer::Circuit1, candidates: None, amount: 3.0, covered: QUARTER }, heating(bucket - DAY, 4.0)];
        let context = Context { fit, circuits: vec![Unit::sub(1, 1), Unit::sub(1, 2)], ..Context::default() };
        for price in [10.0, 0.0, -5.0] {
            for allocation in [FeeAllocation::None, FeeAllocation::Energy,
                FeeAllocation::Fixed { shares: [("cooling".into(), 40.0), ("pool".into(), 30.0)].into_iter().collect() },
                FeeAllocation::Fixed { shares: [("pool".into(), 100.0)].into_iter().collect() }] {
                let mut settings = settings(vec![period("2026-01-01", price)]);
                settings.periods[0].fees.push(Fee { name: "meter".into(), amount: 14.0, interval: Interval::Month });
                settings.fee_allocation = allocation;
                let r = report_projected(&rows, &settings, d, d, Step::Day, bucket + QUARTER, &context);
                assert!(close(r.total.kwh, 9.0));
                assert!(close(r.total.shared_kwh, 6.0) && !r.total.consumers.contains_key("pool"));
                assert!(r.total.projected_kwh > 0.0);
                for (sum, fees, total) in [
                    (r.total.consumers.values().map(|c| c.kwh).sum::<f64>(), r.total.shared_kwh, r.total.kwh),
                    (r.total.consumers.values().map(|c| c.projected_kwh).sum::<f64>(), r.total.shared_projected_kwh, r.total.projected_kwh),
                    (r.total.consumers.values().map(|c| c.chf).sum::<f64>(), r.total.fees_unallocated_chf + r.total.shared_chf, r.total.chf),
                    (r.total.consumers.values().map(|c| c.projected_chf).sum::<f64>(), r.total.projected_fees_unallocated_chf + r.total.shared_projected_chf, r.total.projected_chf),
                ] { assert!(close(sum + fees, total), "{price}: {sum} + {fees} != {total}"); }
                assert_eq!(Consumer::parse("pool"), Some(Consumer::Pool));
            }
        }
    }

    #[test]
    fn known_fixed_fees_are_displayed_without_power_data_or_a_projection_model() {
        let d = day("2026-02-02");
        let mut s = settings(vec![period("2026-01-01", 10.0)]);
        s.periods[0].fees.push(Fee { name: "meter".into(), amount: 28.0, interval: Interval::Month });
        let context = Context { circuits: vec![Unit::sub(1, 1)], ..Context::default() };
        for allocation in [FeeAllocation::None, FeeAllocation::Energy, FeeAllocation::Fixed { shares: [("circuit_1_1".into(), 100.0)].into_iter().collect() }] {
            s.fee_allocation = allocation;
            let r = report_projected(&[], &s, d, d, Step::Hour, at("2026-02-02", 12, 0), &context);
            assert!(r.allocation_missing(Consumer::Circuit1));
            assert_eq!((r.total.covered, r.total.projected_seconds, r.total.forecast_seconds), (0, 0, 0));
            for projected in [false, true] {
                let chart: f64 = r.rows.iter().map(|row| r.row_cost(row, Consumer::Circuit1, projected).unwrap_or(0.0) + r.row_unallocated_cost(row, projected).unwrap_or(0.0)).sum();
                let table = if projected { r.total.projected_chf } else { r.total.chf };
                assert!(close(chart, 0.5) && close(chart, table), "known assigned and unassigned fees survive in both table and chart");
            }
            assert!(close(r.total.kwh + r.total.projected_kwh, 0.0));
        }
    }

    #[test]
    fn an_edge_quarter_hour_whose_raw_samples_are_gone_is_projected_and_not_measured() {
        // 4 kW of heating from 10:00; the stored quarter hours were computed from every sample, the raw
        // samples before 10:15 are gone; the stretch starts at 10:07
        let s = at("2026-02-02", 10, 0);
        let (start, end, now) = (s + 7 * 60, s + 2 * HOUR, s + 3 * HOUR);
        let series = |from: i64| samples(&[("1007/1/1049", stored(&every_minute(from, now, |_| Some(4.0)))), ("1/1/5003", stored(&every_minute(from, now, |_| Some(1.0))))]);
        let (history, raw) = (series(s), series(s + QUARTER));
        let plan = Plan { now, ..plan(None) };
        let rows = window_rows(&history, &raw, &plan, start, end);
        assert!(rows.iter().all(|r| r.bucket >= s + QUARTER), "the quarter hour of 10:00 is not counted as measured: {rows:?}");
        let context = Context { fit: compute(&history, &plan, s, now), circuits: vec![Unit::sub(1, 1)], ..Context::default() };
        let r = report_window(&rows, &settings(vec![period("2026-01-01", 10.0)]), start, end, now, &context);
        assert!(inside(&r));
        assert_eq!((r.rows[0].covered, r.rows[0].projected_seconds), (45 * 60, 8 * 60));
        assert!(near(r.total.kwh, 4.0 * (end - s - QUARTER) as f64 / 3600.0), "{}", r.total.kwh);
        // with the raw samples kept, the same stretch measures its 8 minutes of 10:07 to 10:15
        let kept = report_window(&window_rows(&history, &history, &plan, start, end), &settings(vec![period("2026-01-01", 10.0)]), start, end, now, &context);
        assert_eq!((kept.rows[0].covered, kept.rows[0].projected_seconds), (53 * 60, 0));
        assert!(near(kept.total.kwh, 4.0 * (end - start) as f64 / 3600.0));
    }

    #[test]
    fn a_day_starting_and_ending_inside_an_hour_keeps_exactly_24_hours_with_partial_edge_hours() {
        let w = winter_day();
        let kwh = |from: usize, to: usize| w.minutes[from..to].iter().sum::<f64>() / 60.0;
        // ending at 00:53, seven minutes before now: the first hour is 00:53 to 01:00 a day earlier, before the recording
        let end = w.now - 7 * 60;
        let ended = day_of(&w, end - 24 * HOUR);
        assert_eq!((ended.total.end - ended.total.start, ended.rows.len()), (24 * HOUR, 25));
        let (head, tail) = (&ended.rows[0], &ended.rows[24]);
        assert_eq!((head.start, head.end, head.label.as_str()), (end - 24 * HOUR, end - 24 * HOUR + 7 * 60, "2026-12-01 00:00"));
        assert_eq!((tail.start, tail.end, tail.label.as_str()), (end - 53 * 60, end, "2026-12-02 00:00"));
        assert!(ended.rows.windows(2).all(|p| p[0].end == p[1].start), "the rows follow each other");
        // the recorded minutes up to 00:53, the last hour 00:00 to 00:53 alone, the 11 hours 7 minutes before 12:00 projected
        let recorded = 12 * 60 + 53;
        assert!(near(ended.total.kwh, kwh(0, recorded)), "{} against {}", ended.total.kwh, kwh(0, recorded));
        assert!(near(tail.kwh, kwh(12 * 60, recorded)), "{} against {}", tail.kwh, kwh(12 * 60, recorded));
        assert_eq!((ended.total.covered, ended.total.projected_seconds, ended.total.forecast_seconds), (recorded as i64 * 60, 24 * HOUR - recorded as i64 * 60, 0));
        assert_eq!((head.covered, head.projected_seconds, tail.covered, tail.projected_seconds), (0, 7 * 60, 53 * 60, 0));
        let rows: f64 = ended.rows.iter().map(|r| r.kwh).sum();
        assert!(near(rows, ended.total.kwh));
        // starting at 12:07, seven minutes into the recording: the first hour holds 12:07 to 13:00 alone, the time after now is projected
        let start = w.start + 7 * 60;
        let started = day_of(&w, start);
        assert_eq!((started.total.end - started.total.start, started.rows.len()), (24 * HOUR, 25));
        let first = &started.rows[0];
        assert_eq!((first.start, first.end, first.covered, first.projected_seconds), (start, w.start + HOUR, 53 * 60, 0));
        assert!(near(first.kwh, kwh(7, 60)), "{} against {}", first.kwh, kwh(7, 60));
        assert!(near(started.total.kwh, kwh(7, w.minutes.len())), "{}", started.total.kwh);
        assert_eq!((started.total.covered, started.total.forecast_seconds), ((w.minutes.len() as i64 - 7) * 60, start + 24 * HOUR - w.now));
        let last = &started.rows[24];
        assert_eq!((last.end - last.start, last.forecast_seconds), (7 * 60, 7 * 60));
        assert!(last.projected_kwh > 0.0);
    }
}
