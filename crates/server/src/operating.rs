//! The operating settings an operator may change while the service runs. Each has its variable
//! and its default; the settings dialog stores values in the database that take precedence over
//! the variables. Every value passes the same validation, wherever it comes from, and stays within
//! bounds that keep the service usable: no value locks the users out or stops the device requests.

use crate::settings::{SettingsError, parse_duration};
use catalogue::graphs::Timing;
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
    /// A time limit: empty sets none, a value stays within its bounds.
    Limit(Bounds),
    /// A whole number within the range.
    Count { min: u64, max: u64 },
    /// A number with decimals within the range, written with a point or a comma.
    Decimal { min: &'static str, max: &'static str },
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Field {
    pub name: &'static str,
    pub kind: Kind,
    /// The default; empty for a retention or a limit means without limit.
    pub default: &'static str,
}

/// An interval of the recorder: at least a second, at most a day.
const INTERVAL: Bounds = Bounds { min_ms: SECOND, max_ms: DAY, min: "1s", max: "1d" };
/// The longest time between two stored samples of an unchanged value: at least a minute, at most a day.
const KEEPALIVE: Bounds = Bounds { min_ms: MINUTE, max_ms: DAY, min: "1m", max: "1d" };
/// A retention that is set keeps at least a day, so no setting erases the history or the log.
const RETENTION: Bounds = Bounds { min_ms: DAY, max_ms: FOREVER, min: "1d", max: "1000y" };
/// The gap between two device requests: at most a minute, so the device stays reachable.
const GAP: Bounds = Bounds { min_ms: 0, max_ms: MINUTE, min: "0s", max: "60s" };
/// The timeout of a device request: at least a second, at most five minutes.
const TIMEOUT: Bounds = Bounds { min_ms: SECOND, max_ms: 5 * MINUTE, min: "1s", max: "5m" };
/// A session with a time limit lasts at least a minute, so it survives the next request.
const SESSION: Bounds = Bounds { min_ms: MINUTE, max_ms: FOREVER, min: "1m", max: "1000y" };
/// The shortest time limit of a session an environment variable sets: a second, for the tests of the expiry.
const SESSION_VARIABLE_MIN_MS: u64 = SECOND;

pub const FIELDS: [Field; 12] = [
    Field { name: "RECORDER_INTERVAL", kind: Kind::Duration(INTERVAL), default: "60s" },
    Field { name: "RECORDER_KEEPALIVE", kind: Kind::Duration(KEEPALIVE), default: "15m" },
    Field { name: "SETTINGS_INTERVAL", kind: Kind::Duration(INTERVAL), default: "15m" },
    Field { name: "RECORDER_RAW_RETENTION", kind: Kind::Retention(RETENTION), default: "" },
    Field { name: "RECORDER_AGGREGATE_RETENTION", kind: Kind::Retention(RETENTION), default: "" },
    Field { name: "CHANGES_RETENTION", kind: Kind::Retention(RETENTION), default: "" },
    Field { name: "HISTORY_MAX_POINTS", kind: Kind::Count { min: 10, max: 100_000 }, default: "1000" },
    Field { name: "CHART_TOGETHER_THRESHOLD", kind: Kind::Decimal { min: "0", max: "5" }, default: "0.5" },
    Field { name: "SMARTGUARD_MIN_GAP", kind: Kind::Duration(GAP), default: "250ms" },
    Field { name: "SMARTGUARD_TIMEOUT", kind: Kind::Duration(TIMEOUT), default: "10s" },
    Field { name: "SESSION_IDLE_TIMEOUT", kind: Kind::Limit(SESSION), default: "" },
    Field { name: "SESSION_MAX_AGE", kind: Kind::Limit(SESSION), default: "" },
];

pub fn field(name: &str) -> Option<&'static Field> {
    FIELDS.iter().find(|f| f.name == name)
}

/// The values in effect.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Operating {
    pub recorder_interval: Duration,
    /// A series whose value does not change is stored again after this time.
    pub recorder_keepalive: Duration,
    pub settings_interval: Duration,
    pub raw_retention: Option<Duration>,
    pub aggregate_retention: Option<Duration>,
    pub changes_retention: Option<Duration>,
    pub history_max_points: usize,
    /// Two sensors of one quantity whose values stay this close (in kelvin) are drawn as one line.
    pub chart_together_k: f64,
    pub min_gap: Duration,
    pub device_timeout: Duration,
    /// `None`: a session never ends for lack of requests.
    pub session_idle: Option<Duration>,
    /// `None`: a session never ends for its age.
    pub session_max_age: Option<Duration>,
}

impl Operating {
    /// How the recorder stores the samples, in whole seconds.
    pub fn timing(&self) -> Timing {
        let seconds = |d: Duration| i64::try_from(d.as_secs()).unwrap_or(i64::MAX).max(1);
        Timing { interval: seconds(self.recorder_interval), keepalive: seconds(self.recorder_keepalive) }
    }
}

/// A parsed value of one field.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Parsed {
    Duration(Duration),
    Retention(Option<Duration>),
    Limit(Option<Duration>),
    Count(usize),
    Decimal(f64),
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

/// Why one change of a save of the dialog is refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DialogRefusal {
    /// The name is no setting of the dialog.
    Unknown(String),
    Refused(OperatingError),
}

/// The values of the dialog after a save of several changes: `Some` stores a value, `None`
/// removes it so the variable or the default applies again. Every value is checked by itself, then
/// all values together with the variables; a refusal of the order of the session timeouts names
/// each changed timeout it concerns. Either every change applies, or none, and every refused
/// setting is named.
pub fn apply_changes(
    variables: &BTreeMap<String, String>,
    dialog: &BTreeMap<String, String>,
    changes: &BTreeMap<String, Option<String>>,
) -> Result<BTreeMap<String, String>, Vec<DialogRefusal>> {
    let mut refusals = Vec::new();
    let mut next = dialog.clone();
    for (name, value) in changes {
        let Some(field) = field(name) else {
            refusals.push(DialogRefusal::Unknown(name.clone()));
            continue;
        };
        match value.as_deref().map(str::trim) {
            Some(text) => match parse(field, text) {
                Ok(_) => {
                    next.insert(field.name.to_owned(), text.to_owned());
                }
                Err(error) => refusals.push(DialogRefusal::Refused(error)),
            },
            None => {
                next.remove(field.name);
            }
        }
    }
    if !refusals.is_empty() {
        return Err(refusals);
    }
    match resolve(variables, &next) {
        Ok(_) => Ok(next),
        Err(error) => {
            let changed: Vec<&str> = error.concerned().into_iter().filter(|name| changes.contains_key(*name)).collect();
            if changed.is_empty() {
                return Err(vec![DialogRefusal::Refused(error)]);
            }
            Err(changed.into_iter().map(|name| DialogRefusal::Refused(error.clone().for_changed(name))).collect())
        }
    }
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

/// Checks one value of a field as the dialog takes it.
pub fn parse(field: &Field, text: &str) -> Result<Parsed, OperatingError> {
    parse_from(field, text, Source::Dialog)
}

/// Checks one value of a field by the source it comes from. A time limit of a session set by an
/// environment variable may be as short as a second, so a test can produce an expired session in
/// seconds; the dialog keeps its minimum of a minute, so nobody locks himself out by a click.
pub fn parse_from(field: &Field, text: &str, source: Source) -> Result<Parsed, OperatingError> {
    let text = text.trim();
    match &field.kind {
        Kind::Duration(bounds) => Ok(Parsed::Duration(bounded(field, bounds, text)?)),
        Kind::Retention(_) if text.is_empty() => Ok(Parsed::Retention(None)),
        Kind::Retention(bounds) => Ok(Parsed::Retention(Some(bounded(field, bounds, text)?))),
        Kind::Limit(_) if text.is_empty() => Ok(Parsed::Limit(None)),
        Kind::Limit(bounds) => {
            let bounds = if source == Source::Variable { Bounds { min_ms: SESSION_VARIABLE_MIN_MS, min: "1s", ..*bounds } } else { *bounds };
            Ok(Parsed::Limit(Some(bounded(field, &bounds, text)?)))
        }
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
        Kind::Decimal { min, max } => {
            let n: f64 = text.replace(',', ".").parse().ok().filter(|n: &f64| n.is_finite()).ok_or_else(|| refuse(field, Refusal::NotNumber, text, min, max))?;
            let bound = |b: &str| b.parse::<f64>().expect("the bounds of a decimal field are numbers");
            if n < bound(min) {
                return Err(refuse(field, Refusal::BelowMinimum, text, min, max));
            }
            if n > bound(max) {
                return Err(refuse(field, Refusal::AboveMaximum, text, min, max));
            }
            Ok(Parsed::Decimal(n))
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
        let (text, source) = effective(field, variables, dialog);
        parsed.insert(field.name, parse_from(field, text, source)?);
    }
    let duration = |name: &str| match parsed[name] {
        Parsed::Duration(d) => d,
        _ => unreachable!("{name} is a duration"),
    };
    let retention = |name: &str| match parsed[name] {
        Parsed::Retention(r) => r,
        _ => unreachable!("{name} is a retention"),
    };
    let limit = |name: &str| match parsed[name] {
        Parsed::Limit(l) => l,
        _ => unreachable!("{name} is a limit"),
    };
    let history_max_points = match parsed["HISTORY_MAX_POINTS"] {
        Parsed::Count(n) => n,
        _ => unreachable!("HISTORY_MAX_POINTS is a count"),
    };
    let chart_together_k = match parsed["CHART_TOGETHER_THRESHOLD"] {
        Parsed::Decimal(n) => n,
        _ => unreachable!("CHART_TOGETHER_THRESHOLD is a decimal"),
    };
    let operating = Operating {
        recorder_interval: duration("RECORDER_INTERVAL"),
        recorder_keepalive: duration("RECORDER_KEEPALIVE"),
        settings_interval: duration("SETTINGS_INTERVAL"),
        raw_retention: retention("RECORDER_RAW_RETENTION"),
        aggregate_retention: retention("RECORDER_AGGREGATE_RETENTION"),
        changes_retention: retention("CHANGES_RETENTION"),
        history_max_points,
        chart_together_k,
        min_gap: duration("SMARTGUARD_MIN_GAP"),
        device_timeout: duration("SMARTGUARD_TIMEOUT"),
        session_idle: limit("SESSION_IDLE_TIMEOUT"),
        session_max_age: limit("SESSION_MAX_AGE"),
    };
    // a session that ends absolutely before it could idle out ends at its next request; without
    // one of the two limits there is no such order
    let shorter = match (operating.session_idle, operating.session_max_age) {
        (Some(idle), Some(max_age)) => max_age < idle,
        _ => false,
    };
    if shorter {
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
        assert_eq!(o.session_idle, None);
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
    fn a_variable_sets_a_session_limit_down_to_a_second_and_the_dialog_keeps_its_minute() {
        // the environment variable: a second is the shortest, so a test produces an expired session in seconds
        let idle = |text: &str| resolve(&map(&[("SESSION_IDLE_TIMEOUT", text)]), &BTreeMap::new());
        assert_eq!(idle("1s").unwrap().session_idle, Some(Duration::from_secs(1)));
        assert_eq!(idle("3s").unwrap().session_idle, Some(Duration::from_secs(3)));
        assert_eq!(idle("0s").unwrap_err().refusal, Refusal::BelowMinimum);
        assert_eq!(idle("999ms").unwrap_err().refusal, Refusal::BelowMinimum);
        let max_age = resolve(&map(&[("SESSION_MAX_AGE", "2s")]), &BTreeMap::new()).unwrap();
        assert_eq!(max_age.session_max_age, Some(Duration::from_secs(2)));
        // the dialog: a minute, whatever the variable says, so nobody locks himself out by a click
        let dialog = |text: &str| resolve(&map(&[("SESSION_IDLE_TIMEOUT", "3s")]), &map(&[("SESSION_IDLE_TIMEOUT", text)]));
        assert_eq!(dialog("59s").unwrap_err().refusal, Refusal::BelowMinimum);
        assert_eq!(dialog("3s").unwrap_err().refusal, Refusal::BelowMinimum);
        assert_eq!(dialog("1m").unwrap().session_idle, Some(Duration::from_secs(60)));
        assert_eq!(refusal("SESSION_IDLE_TIMEOUT", "3s"), Refusal::BelowMinimum, "parse() checks as the dialog does");
    }

    #[test]
    fn sessions_are_unlimited_by_default_and_empty_means_unlimited() {
        let o = resolve(&BTreeMap::new(), &BTreeMap::new()).unwrap();
        assert_eq!((o.session_idle, o.session_max_age), (None, None));
        for name in ["SESSION_IDLE_TIMEOUT", "SESSION_MAX_AGE"] {
            assert_eq!(field(name).unwrap().default, "");
            assert_eq!(parse(field(name).unwrap(), "").unwrap(), Parsed::Limit(None));
            assert_eq!(parse(field(name).unwrap(), "  ").unwrap(), Parsed::Limit(None));
            assert_eq!(parse(field(name).unwrap(), "2h").unwrap(), Parsed::Limit(Some(Duration::from_secs(7200))));
        }
        // the dialog empties a limit the variable set
        let o = resolve(&map(&[("SESSION_IDLE_TIMEOUT", "30m"), ("SESSION_MAX_AGE", "12h")]), &map(&[("SESSION_IDLE_TIMEOUT", "")])).unwrap();
        assert_eq!((o.session_idle, o.session_max_age), (None, Some(Duration::from_secs(12 * 3600))));
        // with one limit only, there is no order to keep
        assert!(resolve(&map(&[("SESSION_MAX_AGE", "1m")]), &BTreeMap::new()).is_ok());
        assert!(resolve(&map(&[("SESSION_IDLE_TIMEOUT", "1000y")]), &BTreeMap::new()).is_ok());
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
        assert_eq!((o.session_idle, o.session_max_age), (Some(Duration::from_secs(7200)), None));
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
    fn keepalive_between_a_minute_and_a_day() {
        assert_eq!(resolve(&BTreeMap::new(), &BTreeMap::new()).unwrap().recorder_keepalive, Duration::from_secs(900));
        assert_eq!(refusal("RECORDER_KEEPALIVE", "59s"), Refusal::BelowMinimum);
        assert!(parse(field("RECORDER_KEEPALIVE").unwrap(), "1m").is_ok());
        assert!(parse(field("RECORDER_KEEPALIVE").unwrap(), "1d").is_ok());
        assert_eq!(refusal("RECORDER_KEEPALIVE", "25h"), Refusal::AboveMaximum);
        let o = resolve(&map(&[("RECORDER_KEEPALIVE", "5m")]), &BTreeMap::new()).unwrap();
        assert_eq!(o.recorder_keepalive, Duration::from_secs(300));
        let o = resolve(&map(&[("RECORDER_KEEPALIVE", "5m")]), &map(&[("RECORDER_KEEPALIVE", "1h")])).unwrap();
        assert_eq!(o.recorder_keepalive, Duration::from_secs(3600), "the dialog before the variable");
    }

    #[test]
    fn the_threshold_of_lines_that_run_together_is_a_decimal_between_zero_and_five_kelvin() {
        assert_eq!(resolve(&BTreeMap::new(), &BTreeMap::new()).unwrap().chart_together_k, 0.5);
        assert_eq!(parse(field("CHART_TOGETHER_THRESHOLD").unwrap(), "0,3").unwrap(), Parsed::Decimal(0.3));
        assert_eq!(parse(field("CHART_TOGETHER_THRESHOLD").unwrap(), "0").unwrap(), Parsed::Decimal(0.0));
        assert_eq!(refusal("CHART_TOGETHER_THRESHOLD", "-0.1"), Refusal::BelowMinimum);
        assert_eq!(refusal("CHART_TOGETHER_THRESHOLD", "5.1"), Refusal::AboveMaximum);
        assert_eq!(refusal("CHART_TOGETHER_THRESHOLD", "half"), Refusal::NotNumber);
        assert_eq!(refusal("CHART_TOGETHER_THRESHOLD", "NaN"), Refusal::NotNumber);
        let o = resolve(&map(&[("CHART_TOGETHER_THRESHOLD", "1")]), &map(&[("CHART_TOGETHER_THRESHOLD", "0.2")])).unwrap();
        assert_eq!(o.chart_together_k, 0.2, "the dialog before the variable");
    }

    fn changes(pairs: &[(&str, Option<&str>)]) -> BTreeMap<String, Option<String>> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.map(str::to_owned))).collect()
    }

    fn refused_names(refusals: &[DialogRefusal]) -> Vec<String> {
        refusals
            .iter()
            .map(|r| match r {
                DialogRefusal::Unknown(name) => name.clone(),
                DialogRefusal::Refused(error) => error.setting.to_owned(),
            })
            .collect()
    }

    #[test]
    fn a_save_of_several_settings_applies_all_of_them_or_none_and_names_every_refused_one() {
        let dialog = map(&[("RECORDER_INTERVAL", "10s")]);
        let next = apply_changes(&BTreeMap::new(), &dialog, &changes(&[("RECORDER_INTERVAL", None), ("SMARTGUARD_TIMEOUT", Some(" 3s ")), ("CHANGES_RETENTION", Some(""))])).unwrap();
        assert_eq!(next, map(&[("SMARTGUARD_TIMEOUT", "3s"), ("CHANGES_RETENTION", "")]), "a reset removes the value, a value is stored trimmed");
        // one valid, two refused and one unknown: nothing applies, and each refused name stands in the answer
        let refused = apply_changes(
            &BTreeMap::new(),
            &dialog,
            &changes(&[("RECORDER_INTERVAL", Some("20s")), ("SMARTGUARD_TIMEOUT", Some("1ms")), ("HISTORY_MAX_POINTS", Some("many")), ("NO_SUCH", Some("1"))]),
        )
        .unwrap_err();
        assert_eq!(refused_names(&refused), vec!["HISTORY_MAX_POINTS", "NO_SUCH", "SMARTGUARD_TIMEOUT"]);
        assert!(matches!(&refused[0], DialogRefusal::Refused(e) if e.refusal == Refusal::NotNumber));
        assert_eq!(refused[1], DialogRefusal::Unknown("NO_SUCH".into()));
    }

    #[test]
    fn a_save_that_breaks_the_order_of_the_session_timeouts_names_each_changed_timeout() {
        let both = apply_changes(&BTreeMap::new(), &BTreeMap::new(), &changes(&[("SESSION_IDLE_TIMEOUT", Some("2h")), ("SESSION_MAX_AGE", Some("1h"))])).unwrap_err();
        let told: Vec<(&str, Refusal)> = both
            .iter()
            .map(|r| match r {
                DialogRefusal::Refused(e) => (e.setting, e.refusal),
                DialogRefusal::Unknown(_) => unreachable!(),
            })
            .collect();
        assert_eq!(told, vec![("SESSION_MAX_AGE", Refusal::MaxAgeBelowIdle), ("SESSION_IDLE_TIMEOUT", Refusal::IdleAboveMaxAge)]);
        // the variable sets the absolute timeout; only the changed idle timeout is named
        let one = apply_changes(&map(&[("SESSION_MAX_AGE", "1h")]), &BTreeMap::new(), &changes(&[("SESSION_IDLE_TIMEOUT", Some("2h"))])).unwrap_err();
        assert_eq!(refused_names(&one), vec!["SESSION_IDLE_TIMEOUT"]);
        // both together in order pass
        assert!(apply_changes(&BTreeMap::new(), &BTreeMap::new(), &changes(&[("SESSION_IDLE_TIMEOUT", Some("1h")), ("SESSION_MAX_AGE", Some("2h"))])).is_ok());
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
