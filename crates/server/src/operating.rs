//! The operating settings an operator may change while the service runs. Each has its variable
//! and its default; the settings dialog stores values in the database that take precedence over
//! the variables. Every value passes the same validation, wherever it comes from, and stays within
//! bounds that keep the service usable: no value locks the users out or stops the device requests.

use crate::settings::{SettingsError, parse_duration};
use serde::Serialize;
use std::collections::BTreeMap;
use std::time::Duration;

const SECOND: u64 = 1000;
const MINUTE: u64 = 60 * SECOND;
const DAY: u64 = 24 * 60 * MINUTE;
/// The longest duration any setting takes: 1000 years, as `parse_duration` allows.
const FOREVER: u64 = 1000 * 365 * DAY;

/// The range of a duration, in milliseconds, with the texts the messages name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Bounds {
    pub min_ms: u64,
    pub max_ms: u64,
    pub min: &'static str,
    pub max: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// A duration within its bounds.
    Duration(Bounds),
    /// How long data is kept: empty keeps it without limit, a value stays within its bounds.
    Retention(Bounds),
    /// A whole number within the range.
    Count { min: u64, max: u64 },
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Field {
    pub name: &'static str,
    pub kind: Kind,
    /// The default; empty for a retention means without limit.
    pub default: &'static str,
}

/// An interval of the recorder: at least a second, at most a day.
const INTERVAL: Bounds = Bounds { min_ms: SECOND, max_ms: DAY, min: "1s", max: "1d" };
/// A retention that is set keeps at least a day, so no setting erases the history or the log.
const RETENTION: Bounds = Bounds { min_ms: DAY, max_ms: FOREVER, min: "1d", max: "1000y" };
/// The gap between two device requests: at most a minute, so the device stays reachable.
const GAP: Bounds = Bounds { min_ms: 0, max_ms: MINUTE, min: "0s", max: "60s" };
/// The timeout of a device request: at least a second, at most five minutes.
const TIMEOUT: Bounds = Bounds { min_ms: SECOND, max_ms: 5 * MINUTE, min: "1s", max: "5m" };
/// A session lasts at least a minute, so it survives the next request.
const SESSION: Bounds = Bounds { min_ms: MINUTE, max_ms: FOREVER, min: "1m", max: "1000y" };

pub const FIELDS: [Field; 10] = [
    Field { name: "RECORDER_INTERVAL", kind: Kind::Duration(INTERVAL), default: "60s" },
    Field { name: "SETTINGS_INTERVAL", kind: Kind::Duration(INTERVAL), default: "15m" },
    Field { name: "RECORDER_RAW_RETENTION", kind: Kind::Retention(RETENTION), default: "" },
    Field { name: "RECORDER_AGGREGATE_RETENTION", kind: Kind::Retention(RETENTION), default: "" },
    Field { name: "CHANGES_RETENTION", kind: Kind::Retention(RETENTION), default: "" },
    Field { name: "HISTORY_MAX_POINTS", kind: Kind::Count { min: 10, max: 100_000 }, default: "1000" },
    Field { name: "SMARTGUARD_MIN_GAP", kind: Kind::Duration(GAP), default: "250ms" },
    Field { name: "SMARTGUARD_TIMEOUT", kind: Kind::Duration(TIMEOUT), default: "10s" },
    Field { name: "SESSION_IDLE_TIMEOUT", kind: Kind::Duration(SESSION), default: "30m" },
    Field { name: "SESSION_MAX_AGE", kind: Kind::Duration(SESSION), default: "12h" },
];

pub fn field(name: &str) -> Option<&'static Field> {
    FIELDS.iter().find(|f| f.name == name)
}

/// The values in effect.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Operating {
    pub recorder_interval: Duration,
    pub settings_interval: Duration,
    pub raw_retention: Option<Duration>,
    pub aggregate_retention: Option<Duration>,
    pub changes_retention: Option<Duration>,
    pub history_max_points: usize,
    pub min_gap: Duration,
    pub device_timeout: Duration,
    pub session_idle: Duration,
    pub session_max_age: Duration,
}

/// A parsed value of one field.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Parsed {
    Duration(Duration),
    Retention(Option<Duration>),
    Count(usize),
}

/// Why a value of an operating setting is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Not written like 250ms, 10s, 30m, 12h, 30d or 10y.
    NotDuration,
    /// No whole number.
    NotNumber,
    BelowMinimum,
    AboveMaximum,
    /// The absolute session timeout is shorter than the idle timeout.
    MaxAgeBelowIdle,
    /// The idle timeout is longer than the absolute session timeout.
    IdleAboveMaxAge,
}

/// A refused value: the setting, the reason, and the bounds the message names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OperatingError {
    pub setting: &'static str,
    pub refusal: Refusal,
    pub value: String,
    pub min: String,
    pub max: String,
}

impl std::fmt::Display for OperatingError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let OperatingError { setting, value, min, max, .. } = self;
        match self.refusal {
            Refusal::NotDuration => write!(f, "{setting}={value} is no duration; write it like 250ms, 10s, 30m, 12h, 30d or 10y"),
            Refusal::NotNumber => write!(f, "{setting}={value} is no number between {min} and {max}"),
            Refusal::BelowMinimum => write!(f, "{setting}={value} is below its minimum {min}"),
            Refusal::AboveMaximum => write!(f, "{setting}={value} is above its maximum {max}"),
            Refusal::MaxAgeBelowIdle => write!(f, "{setting}={value} is shorter than SESSION_IDLE_TIMEOUT={min}"),
            Refusal::IdleAboveMaxAge => write!(f, "{setting}={value} is longer than SESSION_MAX_AGE={max}"),
        }
    }
}

impl OperatingError {
    /// The settings the refusal concerns: one, or both session timeouts for their order.
    pub fn concerned(&self) -> Vec<&'static str> {
        match self.refusal {
            Refusal::MaxAgeBelowIdle | Refusal::IdleAboveMaxAge => vec!["SESSION_MAX_AGE", "SESSION_IDLE_TIMEOUT"],
            _ => vec![self.setting],
        }
    }

    /// The refusal told from the side of the setting the user just changed: a raised idle
    /// timeout names the idle timeout, not the absolute timeout it now exceeds.
    pub fn for_changed(self, changed: &str) -> OperatingError {
        match self.refusal {
            Refusal::MaxAgeBelowIdle if changed == "SESSION_IDLE_TIMEOUT" => OperatingError {
                setting: "SESSION_IDLE_TIMEOUT",
                refusal: Refusal::IdleAboveMaxAge,
                value: self.min,
                min: SESSION.min.to_owned(),
                max: self.value,
            },
            _ => self,
        }
    }
}

/// The values of the settings dialog that apply with these variables. A stored value that fails
/// its own check, or the check across fields together with the variables (an operator may have
/// changed a variable since), is left out and returned with its reason; the rest applies.
pub fn usable_dialog(
    variables: &BTreeMap<String, String>,
    mut dialog: BTreeMap<String, String>,
) -> (BTreeMap<String, String>, Vec<(String, String, String)>) {
    let mut dropped = Vec::new();
    dialog.retain(|name, value| match field(name).map(|f| parse(f, value)) {
        Some(Ok(_)) => true,
        Some(Err(error)) => {
            dropped.push((name.clone(), value.clone(), error.to_string()));
            false
        }
        None => {
            dropped.push((name.clone(), value.clone(), format!("{name} is no setting of the dialog")));
            false
        }
    });
    while let Err(error) = resolve(variables, &dialog) {
        let names: Vec<&str> = error.concerned().into_iter().filter(|n| dialog.contains_key(*n)).collect();
        // the variables alone passed this check at the start, so a dialog value is always concerned
        if names.is_empty() {
            break;
        }
        for name in names {
            let value = dialog.remove(name).unwrap_or_default();
            dropped.push((name.to_owned(), value, error.to_string()));
        }
    }
    (dialog, dropped)
}

impl From<OperatingError> for SettingsError {
    fn from(e: OperatingError) -> SettingsError {
        SettingsError(e.to_string())
    }
}

fn refuse(field: &Field, refusal: Refusal, value: &str, min: &str, max: &str) -> OperatingError {
    OperatingError { setting: field.name, refusal, value: value.to_owned(), min: min.to_owned(), max: max.to_owned() }
}

fn bounded(field: &Field, bounds: &Bounds, text: &str) -> Result<Duration, OperatingError> {
    let value = parse_duration(text).ok_or_else(|| refuse(field, Refusal::NotDuration, text, bounds.min, bounds.max))?;
    if value < Duration::from_millis(bounds.min_ms) {
        return Err(refuse(field, Refusal::BelowMinimum, text, bounds.min, bounds.max));
    }
    if value > Duration::from_millis(bounds.max_ms) {
        return Err(refuse(field, Refusal::AboveMaximum, text, bounds.min, bounds.max));
    }
    Ok(value)
}

/// Checks one value of a field; the start checks the variables with it, the dialog its values.
pub fn parse(field: &Field, text: &str) -> Result<Parsed, OperatingError> {
    let text = text.trim();
    match &field.kind {
        Kind::Duration(bounds) => Ok(Parsed::Duration(bounded(field, bounds, text)?)),
        Kind::Retention(_) if text.is_empty() => Ok(Parsed::Retention(None)),
        Kind::Retention(bounds) => Ok(Parsed::Retention(Some(bounded(field, bounds, text)?))),
        Kind::Count { min, max } => {
            let (min_text, max_text) = (min.to_string(), max.to_string());
            let n: u64 = text.parse().map_err(|_| refuse(field, Refusal::NotNumber, text, &min_text, &max_text))?;
            if n < *min {
                return Err(refuse(field, Refusal::BelowMinimum, text, &min_text, &max_text));
            }
            if n > *max {
                return Err(refuse(field, Refusal::AboveMaximum, text, &min_text, &max_text));
            }
            Ok(Parsed::Count(n as usize))
        }
    }
}

/// Where the value in effect comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Dialog,
    Variable,
    Default,
}

/// The text in effect for a field and its source: the dialog, then the variable, then the default.
pub fn effective<'a>(field: &'a Field, variables: &'a BTreeMap<String, String>, dialog: &'a BTreeMap<String, String>) -> (&'a str, Source) {
    if let Some(value) = dialog.get(field.name) {
        (value.as_str(), Source::Dialog)
    } else if let Some(value) = variables.get(field.name) {
        (value.as_str(), Source::Variable)
    } else {
        (field.default, Source::Default)
    }
}

/// The values in effect; the variables are checked at the start, the dialog values when stored.
pub fn resolve(variables: &BTreeMap<String, String>, dialog: &BTreeMap<String, String>) -> Result<Operating, OperatingError> {
    let mut parsed = BTreeMap::new();
    for field in &FIELDS {
        let (text, _) = effective(field, variables, dialog);
        parsed.insert(field.name, parse(field, text)?);
    }
    let duration = |name: &str| match parsed[name] {
        Parsed::Duration(d) => d,
        _ => unreachable!("{name} is a duration"),
    };
    let retention = |name: &str| match parsed[name] {
        Parsed::Retention(r) => r,
        _ => unreachable!("{name} is a retention"),
    };
    let history_max_points = match parsed["HISTORY_MAX_POINTS"] {
        Parsed::Count(n) => n,
        _ => unreachable!("HISTORY_MAX_POINTS is a count"),
    };
    let operating = Operating {
        recorder_interval: duration("RECORDER_INTERVAL"),
        settings_interval: duration("SETTINGS_INTERVAL"),
        raw_retention: retention("RECORDER_RAW_RETENTION"),
        aggregate_retention: retention("RECORDER_AGGREGATE_RETENTION"),
        changes_retention: retention("CHANGES_RETENTION"),
        history_max_points,
        min_gap: duration("SMARTGUARD_MIN_GAP"),
        device_timeout: duration("SMARTGUARD_TIMEOUT"),
        session_idle: duration("SESSION_IDLE_TIMEOUT"),
        session_max_age: duration("SESSION_MAX_AGE"),
    };
    // a session that ends absolutely before it could idle out ends at its next request
    if operating.session_max_age < operating.session_idle {
        let max_age = field("SESSION_MAX_AGE").expect("SESSION_MAX_AGE is a field");
        let idle = effective(field("SESSION_IDLE_TIMEOUT").expect("SESSION_IDLE_TIMEOUT is a field"), variables, dialog).0;
        let value = effective(max_age, variables, dialog).0;
        return Err(refuse(max_age, Refusal::MaxAgeBelowIdle, value, idle, "1000y"));
    }
    Ok(operating)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    fn refusal(name: &str, text: &str) -> Refusal {
        parse(field(name).unwrap(), text).unwrap_err().refusal
    }

    #[test]
    fn dialog_before_variable_before_default() {
        let variables = map(&[("RECORDER_INTERVAL", "30s"), ("SETTINGS_INTERVAL", "5m")]);
        let dialog = map(&[("RECORDER_INTERVAL", "10s")]);
        let o = resolve(&variables, &dialog).unwrap();
        assert_eq!(o.recorder_interval, Duration::from_secs(10));
        assert_eq!(o.settings_interval, Duration::from_secs(300));
        assert_eq!(o.session_idle, Duration::from_secs(1800));
        let f = field("RECORDER_INTERVAL").unwrap();
        assert_eq!(effective(f, &variables, &dialog), ("10s", Source::Dialog));
        assert_eq!(effective(f, &variables, &BTreeMap::new()), ("30s", Source::Variable));
        assert_eq!(effective(f, &BTreeMap::new(), &BTreeMap::new()), ("60s", Source::Default));
    }

    #[test]
    fn every_retention_is_unlimited_by_default() {
        let o = resolve(&BTreeMap::new(), &BTreeMap::new()).unwrap();
        assert_eq!((o.raw_retention, o.aggregate_retention, o.changes_retention), (None, None, None));
        let o = resolve(&map(&[("RECORDER_RAW_RETENTION", "30d")]), &map(&[("CHANGES_RETENTION", "5y")])).unwrap();
        assert_eq!(o.raw_retention, Some(Duration::from_secs(30 * 86400)));
        assert_eq!(o.changes_retention, Some(Duration::from_secs(5 * 365 * 86400)));
    }

    #[test]
    fn the_dialog_is_checked_like_the_variables() {
        for (name, text) in [("RECORDER_INTERVAL", "0s"), ("SMARTGUARD_TIMEOUT", "0s"), ("HISTORY_MAX_POINTS", "5"), ("CHANGES_RETENTION", "ever"), ("SESSION_MAX_AGE", "1001y")] {
            let error = parse(field(name).unwrap(), text).unwrap_err();
            assert_eq!(error.setting, name);
            assert!(SettingsError::from(error).0.contains(name));
            assert!(resolve(&BTreeMap::new(), &map(&[(name, text)])).is_err());
            assert!(resolve(&map(&[(name, text)]), &BTreeMap::new()).is_err(), "a variable is checked the same way");
        }
        assert_eq!(parse(field("SMARTGUARD_MIN_GAP").unwrap(), "0ms").unwrap(), Parsed::Duration(Duration::ZERO));
        assert_eq!(refusal("CHANGES_RETENTION", "ever"), Refusal::NotDuration);
        assert_eq!(refusal("HISTORY_MAX_POINTS", "many"), Refusal::NotNumber);
    }

    #[test]
    fn sessions_last_at_least_a_minute() {
        assert_eq!(refusal("SESSION_IDLE_TIMEOUT", "0s"), Refusal::BelowMinimum);
        assert_eq!(refusal("SESSION_IDLE_TIMEOUT", "59s"), Refusal::BelowMinimum);
        assert!(parse(field("SESSION_IDLE_TIMEOUT").unwrap(), "1m").is_ok());
        assert_eq!(refusal("SESSION_MAX_AGE", "0s"), Refusal::BelowMinimum);
        let error = resolve(&map(&[("SESSION_IDLE_TIMEOUT", "2h")]), &map(&[("SESSION_MAX_AGE", "1h")])).unwrap_err();
        assert_eq!((error.setting, error.refusal, error.min.as_str()), ("SESSION_MAX_AGE", Refusal::MaxAgeBelowIdle, "2h"));
        assert!(resolve(&map(&[("SESSION_IDLE_TIMEOUT", "1h")]), &map(&[("SESSION_MAX_AGE", "1h")])).is_ok());
    }

    #[test]
    fn a_stored_value_that_no_longer_fits_the_variables_does_not_stop_the_start() {
        // the dialog stored SESSION_MAX_AGE=1h while the idle timeout was 30m; then the variable became 2h
        let variables = map(&[("SESSION_IDLE_TIMEOUT", "2h")]);
        let stored = map(&[("SESSION_MAX_AGE", "1h"), ("RECORDER_INTERVAL", "10s"), ("SETTINGS_INTERVAL", "0s")]);
        assert!(resolve(&variables, &stored).is_err(), "all stored values together stop the start");
        let (usable, dropped) = usable_dialog(&variables, stored);
        assert_eq!(usable, map(&[("RECORDER_INTERVAL", "10s")]), "the rest of the dialog applies");
        let names: Vec<&str> = dropped.iter().map(|(name, _, _)| name.as_str()).collect();
        assert_eq!(names, vec!["SETTINGS_INTERVAL", "SESSION_MAX_AGE"], "the values the errors concern are left out");
        assert!(dropped[1].2.contains("SESSION_IDLE_TIMEOUT"), "{}", dropped[1].2);
        let o = resolve(&variables, &usable).unwrap();
        assert_eq!((o.session_idle, o.session_max_age), (Duration::from_secs(7200), Duration::from_secs(12 * 3600)));
        assert_eq!(o.recorder_interval, Duration::from_secs(10));
    }

    #[test]
    fn a_raised_idle_timeout_names_the_idle_timeout() {
        let error = resolve(&map(&[("SESSION_MAX_AGE", "1h")]), &map(&[("SESSION_IDLE_TIMEOUT", "2h")])).unwrap_err();
        let told = error.clone().for_changed("SESSION_IDLE_TIMEOUT");
        assert_eq!((told.setting, told.refusal, told.value.as_str(), told.max.as_str()), ("SESSION_IDLE_TIMEOUT", Refusal::IdleAboveMaxAge, "2h", "1h"));
        let told = error.for_changed("SESSION_MAX_AGE");
        assert_eq!((told.setting, told.refusal), ("SESSION_MAX_AGE", Refusal::MaxAgeBelowIdle), "a lowered absolute timeout names itself");
    }

    #[test]
    fn device_timeout_between_a_second_and_five_minutes() {
        assert_eq!(refusal("SMARTGUARD_TIMEOUT", "1ms"), Refusal::BelowMinimum);
        assert_eq!(refusal("SMARTGUARD_TIMEOUT", "999ms"), Refusal::BelowMinimum);
        assert!(parse(field("SMARTGUARD_TIMEOUT").unwrap(), "1s").is_ok());
        assert!(parse(field("SMARTGUARD_TIMEOUT").unwrap(), "5m").is_ok());
        assert_eq!(refusal("SMARTGUARD_TIMEOUT", "301s"), Refusal::AboveMaximum);
    }

    #[test]
    fn request_gap_at_most_a_minute() {
        assert!(parse(field("SMARTGUARD_MIN_GAP").unwrap(), "60s").is_ok());
        assert_eq!(refusal("SMARTGUARD_MIN_GAP", "61s"), Refusal::AboveMaximum);
        assert_eq!(refusal("SMARTGUARD_MIN_GAP", "1000y"), Refusal::AboveMaximum);
    }

    #[test]
    fn intervals_between_a_second_and_a_day() {
        for name in ["RECORDER_INTERVAL", "SETTINGS_INTERVAL"] {
            assert_eq!(refusal(name, "999ms"), Refusal::BelowMinimum);
            assert!(parse(field(name).unwrap(), "1s").is_ok());
            assert!(parse(field(name).unwrap(), "1d").is_ok());
            assert_eq!(refusal(name, "25h"), Refusal::AboveMaximum);
        }
    }

    #[test]
    fn a_set_retention_keeps_at_least_a_day() {
        for name in ["RECORDER_RAW_RETENTION", "RECORDER_AGGREGATE_RETENTION", "CHANGES_RETENTION"] {
            assert_eq!(refusal(name, "1s"), Refusal::BelowMinimum);
            assert_eq!(refusal(name, "23h"), Refusal::BelowMinimum);
            assert!(parse(field(name).unwrap(), "1d").is_ok());
            assert_eq!(parse(field(name).unwrap(), "").unwrap(), Parsed::Retention(None));
        }
    }
}
