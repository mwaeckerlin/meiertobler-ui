//! The operating settings an operator may change while the service runs. Each has its variable
//! and its default; the settings dialog stores values in the database that take precedence over
//! the variables. Every value passes the same validation, wherever it comes from, and stays within
//! bounds that keep the service usable: no value locks the users out or stops the device requests.

#[cfg(test)]
use crate::settings::SettingsError;
use catalogue::graphs::Timing;
use live_server::operating::{Bounds, DEVICE_TIMEOUT, check_session_limits, count_of, duration_of, limit_of, parse_fields, parse_from, retention_of};
#[cfg(test)]
use live_server::operating::Source;
pub use live_server::operating::{Field, Kind, OperatingError, Parsed, Refusal, effective, parse};
use live_server::operating::{RECORDER_INTERVAL, RECORDER_KEEPALIVE, RECORDER_RAW_RETENTION, RECORDER_AGGREGATE_RETENTION, CHANGES_RETENTION, HISTORY_MAX_POINTS, SESSION_IDLE_TIMEOUT, SESSION_MAX_AGE, POLL_INTERVAL};
use std::collections::BTreeMap;
use std::time::Duration;

const SECOND: u64 = 1000;
const MINUTE: u64 = 60 * SECOND;
/// The gap between two device requests: at most a minute, so the device stays reachable.
const GAP: Bounds = Bounds { min_ms: 0, max_ms: MINUTE, min: "0s", max: "60s" };

pub const FIELDS: [Field; 12] = [
    RECORDER_INTERVAL,
    RECORDER_KEEPALIVE,
    Field { name: "SETTINGS_INTERVAL", kind: Kind::Duration(POLL_INTERVAL), default: "15m" },
    RECORDER_RAW_RETENTION,
    RECORDER_AGGREGATE_RETENTION,
    CHANGES_RETENTION,
    HISTORY_MAX_POINTS,
    Field { name: "CHART_TOGETHER_THRESHOLD", kind: Kind::Decimal { min: "0", max: "5" }, default: "0.5" },
    Field { name: "SMARTGUARD_MIN_GAP", kind: Kind::Duration(GAP), default: "250ms" },
    Field { name: "SMARTGUARD_TIMEOUT", kind: Kind::Duration(DEVICE_TIMEOUT), default: "10s" },
    SESSION_IDLE_TIMEOUT,
    SESSION_MAX_AGE,
];

pub fn field(name: &str) -> Option<&'static Field> {
    live_server::operating::find_field(&FIELDS, name)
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
        live_server::operating::recording_timing(self.recorder_interval, self.recorder_keepalive)
    }
}

/// The values of the settings dialog that apply with these variables. A stored value that fails
/// its own check, or the check across fields together with the variables (an operator may have
/// changed a variable since), is left out and returned with its reason; the rest applies.
pub fn usable_dialog(variables: &BTreeMap<String, String>, dialog: BTreeMap<String, String>) -> (BTreeMap<String, String>, Vec<(String, String, String)>) {
    live_server::operating::usable_dialog(&FIELDS, dialog, |dialog| resolve(variables, dialog).map(|_| ()))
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



/// The values in effect; the variables are checked at the start, the dialog values when stored.
pub fn resolve(variables: &BTreeMap<String, String>, dialog: &BTreeMap<String, String>) -> Result<Operating, OperatingError> {
    let parsed = parse_fields(&FIELDS, variables, dialog, parse_from)?;
    let chart_together_k = match parsed["CHART_TOGETHER_THRESHOLD"] {
        Parsed::Decimal(n) => n,
        _ => unreachable!("CHART_TOGETHER_THRESHOLD is a decimal"),
    };
    let operating = Operating {
        recorder_interval: duration_of(&parsed, RECORDER_INTERVAL.name),
        recorder_keepalive: duration_of(&parsed, RECORDER_KEEPALIVE.name),
        settings_interval: duration_of(&parsed, "SETTINGS_INTERVAL"),
        raw_retention: retention_of(&parsed, RECORDER_RAW_RETENTION.name),
        aggregate_retention: retention_of(&parsed, RECORDER_AGGREGATE_RETENTION.name),
        changes_retention: retention_of(&parsed, CHANGES_RETENTION.name),
        history_max_points: count_of(&parsed, HISTORY_MAX_POINTS.name),
        chart_together_k,
        min_gap: duration_of(&parsed, "SMARTGUARD_MIN_GAP"),
        device_timeout: duration_of(&parsed, "SMARTGUARD_TIMEOUT"),
        session_idle: limit_of(&parsed, SESSION_IDLE_TIMEOUT.name),
        session_max_age: limit_of(&parsed, SESSION_MAX_AGE.name),
    };
    check_session_limits(operating.session_idle, operating.session_max_age, &FIELDS, variables, dialog)?;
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
