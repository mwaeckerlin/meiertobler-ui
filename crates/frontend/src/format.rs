//! Numbers, units, times and the names of units and datapoints in the current language.

use crate::state::{Failure, lang, t, tf};
use catalogue::{Catalogue, DataType, Datapoint, Note, Reading, Unit, UnitKind};
use i18n::Lang;
use serde_json::Value;

pub use ui_kit::format::{age_text, date_time, day_label, local_day, now_seconds, number, number_plain, time_of_day};

/// Decimals shown for a unit of the catalogue.
pub fn decimals(unit: Option<&str>, value: f64) -> usize {
    match unit {
        Some("°C") | Some("K") => 1,
        _ if value.fract() == 0.0 => 0,
        _ => 2,
    }
}

/// The unit as the interface writes it: `h*1000` becomes `× 1000 h`, `n*1` disappears.
pub fn unit_label(unit: Option<&str>) -> String {
    match unit {
        None => String::new(),
        Some(u) => match u.split_once('*') {
            Some((base, factor)) => {
                let base = if base == "n" { String::new() } else { format!(" {base}") };
                if factor == "1" { base.trim().to_owned() } else { format!("× {factor}{base}") }
            }
            None => u.to_owned(),
        },
    }
}

/// The number and the unit of a value, each for a column of its own.
pub fn number_parts(value: f64, unit: Option<&str>) -> (String, String) {
    // a whole number without unit is a code or a count, written without separators
    if unit.is_none() && value.fract() == 0.0 {
        return (number_plain(value, 0), String::new());
    }
    (number(value, decimals(unit, value)), unit_label(unit))
}

pub fn with_unit(value: f64, unit: Option<&str>) -> String {
    let (text, label) = number_parts(value, unit);
    if label.is_empty() { text } else { format!("{text} {label}") }
}

/// A value with its sign, as a shift reads: «+1.5 K», «0.0 K», «−2.0 K».
pub fn signed_text(dp: &Datapoint, value: f64) -> String {
    let text = with_unit(value, dp.unit.as_deref());
    // a value that rounds to zero at the decimals of its unit carries no sign
    let shown = (value * 10f64.powi(decimals(dp.unit.as_deref(), value) as i32)).round();
    if shown > 0.0 { format!("+{text}") } else { text }
}

pub fn datapoint_name(dp: &Datapoint) -> String {
    i18n::datapoint(lang(), &dp.name)
}

pub fn option_label(dp: &Datapoint, value: i64) -> String {
    match dp.label(value) {
        Some(label) => i18n::option(lang(), label),
        None => tf("value.unknown_option", &[("value", value.to_string())]),
    }
}

/// Yes or no, or the labels the document gives a boolean (2052: Deaktiviert, Aktiviert).
pub fn boolean_text(dp: &Datapoint, value: bool) -> String {
    match dp.labels {
        Some(_) => option_label(dp, value as i64),
        None => t(if value { "value.true" } else { "value.false" }),
    }
}

/// The text of a value of a datapoint.
pub fn value_text(dp: &Datapoint, value: &Value) -> String {
    if let Some(b) = value.as_bool() {
        return boolean_text(dp, b);
    }
    let Some(n) = value.as_f64() else { return value.to_string() };
    if dp.labels.is_some() && n.fract() == 0.0 {
        return option_label(dp, n as i64);
    }
    with_unit(n, dp.unit.as_deref())
}

/// The documented range of a datapoint, for the column «Bereich».
pub fn range_text(dp: &Datapoint) -> String {
    if dp.data_type == DataType::Boolean {
        return format!("{} / {}", boolean_text(dp, true), boolean_text(dp, false));
    }
    if dp.labels.is_some() {
        return dp.options().iter().map(|(_, l)| i18n::option(lang(), l)).collect::<Vec<_>>().join(", ");
    }
    match (dp.min, dp.max) {
        (Some(min), Some(max)) => format!("{} … {}", with_unit(min, dp.unit.as_deref()), with_unit(max, dp.unit.as_deref())),
        _ => t("value.no_range"),
    }
}

/// The text of a note. Only a value out of its documented range and an option the document does
/// not name carry one: the user needs them to read the value correctly.
pub fn note_text(note: &Note) -> String {
    match note {
        Note::OutOfRange => t("note.out_of_range"),
        Note::UnknownOption => t("note.unknown_option"),
    }
}

/// What the value column shows of a value: number and unit for a column each, or one text.
#[derive(Clone, Debug, PartialEq)]
pub enum Shown {
    Number { number: String, unit: String },
    Text(String),
}

pub fn value_shown(dp: &Datapoint, value: &Value) -> Shown {
    if value.as_bool().is_none() {
        if let Some(n) = value.as_f64() {
            if !(dp.labels.is_some() && n.fract() == 0.0) {
                let (number, unit) = number_parts(n, dp.unit.as_deref());
                return Shown::Number { number, unit };
            }
        }
    }
    Shown::Text(value_text(dp, value))
}

/// A reading split for the value column: the value, the notes below it and the state that colours it.
pub struct ReadingParts {
    pub shown: Shown,
    pub notes: Vec<String>,
    pub state: &'static str,
}

pub fn reading_parts(dp: &Datapoint, reading: &Reading) -> ReadingParts {
    match reading {
        Reading::Value { value, notes } => ReadingParts {
            shown: value_shown(dp, value),
            notes: notes.iter().map(note_text).collect(),
            state: if notes.is_empty() { "ok" } else { "warning" },
        },
        Reading::Missing { .. } => ReadingParts { shown: Shown::Text(t("value.missing")), notes: Vec::new(), state: "warning" },
        Reading::Invalid { raw } => {
            ReadingParts { shown: Shown::Text(tf("value.invalid", &[("raw", raw.to_string())])), notes: Vec::new(), state: "error" }
        }
    }
}

/// The text of a reading and the state that colours it.
pub fn reading_text(dp: &Datapoint, reading: &Reading) -> (String, &'static str) {
    let parts = reading_parts(dp, reading);
    let mut text = match parts.shown {
        Shown::Number { number, unit } if unit.is_empty() => number,
        Shown::Number { number, unit } => format!("{number} {unit}"),
        Shown::Text(text) => text,
    };
    for note in &parts.notes {
        text = format!("{text} ({note})");
    }
    (text, parts.state)
}

/// The figure of a tile, the note below it and the state that colours it. A sentence never stands
/// in the large type of the figure.
pub fn tile_text(dp: &Datapoint, reading: &Reading) -> (String, Option<String>, &'static str) {
    match reading {
        Reading::Value { value, notes } => {
            let note = (!notes.is_empty()).then(|| notes.iter().map(note_text).collect::<Vec<_>>().join(" "));
            let state = if note.is_some() { "warning" } else { "ok" };
            (value_text(dp, value), note, state)
        }
        Reading::Missing { .. } => (t("value.missing_short"), Some(t("value.missing")), "warning"),
        Reading::Invalid { raw } => (t("value.invalid_short"), Some(tf("value.invalid", &[("raw", raw.to_string())])), "error"),
    }
}

/// Whether the device itself refused or does not offer the datapoint: a stable property of the
/// installation, so the datapoint is not available there. Network, timeout and session failures
/// are no such case.
pub fn is_refused(failure: &Failure) -> bool {
    matches!(failure.code().as_str(), "device_not_available" | "device_rejected" | "device_not_found" | "device_forbidden" | "device_not_implemented")
}

/// The sentence for the user about a failed call.
pub fn failure_text(failure: &Failure) -> String {
    let params = failure.params();
    let param = |name: &str| {
        params
            .get(name)
            .map(|v| match (v.as_str(), v.as_f64()) {
                // a date the service names, such as the last day a report may reach, as the language writes it
                (Some(text), _) if name == "max" => catalogue::energy::zurich::parse_date(text).map_or_else(|| text.to_owned(), date_text),
                (Some(text), _) => text.to_owned(),
                (None, Some(n)) => number(n, if n.fract() == 0.0 { 0 } else { 1 }),
                (None, None) => v.to_string(),
            })
            .unwrap_or_default()
    };
    let code = failure.code();
    let key = format!("error.{code}");
    let known = i18n::table(lang()).contains_key(&key);
    if !known {
        return tf("error.unknown", &[("code", code)]);
    }
    let setting = param("setting");
    let mut args = vec![
        ("status", param("status")),
        ("seconds", param("seconds")),
        ("detail", param("detail")),
        ("min", param("min")),
        ("max", param("max")),
        ("value", param("value")),
        // an operating setting is named by its label in the settings dialog
        ("setting", if setting.is_empty() { setting } else { t(&format!("operating.{setting}")) }),
    ];
    if code == "validation" {
        let reason = param("reason");
        args.push(("reason", t(&format!("refusal.{reason}"))));
    }
    tf(&key, &args)
}

pub fn heat_pump_model(subsystem: u32) -> String {
    let scope = Catalogue::embedded().scope(Some(subsystem)).unwrap_or_default();
    scope.splitn(3, ' ').nth(2).unwrap_or(scope).to_owned()
}

/// The name of a unit: its kind, its number and, for a heat pump, the model.
pub fn circuit_number(unit: Unit) -> String {
    match unit {
        Unit::Sub { instance, .. } => tf("unit.circuit", &[("number", (40 + 10 * instance).to_string())]),
        Unit::Controller => t("unit.controller"),
    }
}

#[cfg(test)]
mod circuit_name_tests {
    use super::*;

    #[test]
    fn device_name_follows_the_controller_until_the_user_overrides_it() {
        let number = "Heiz-/Kühlkreis 50";
        assert_eq!(display_name(number, None, None), number);
        assert_eq!(display_name(number, Some("  "), Some("  ")), number);
        assert_eq!(display_name(number, None, Some("50")), number);
        assert_eq!(display_name("Regler", None, Some("3165")), "Regler · 3165");
        assert_eq!(display_name(number, None, Some(" 50: Pool Anforderung extern ")), "50: Pool Anforderung extern");
        assert_eq!(display_name(number, Some(" Schwimmbad "), Some("50: Pool Anforderung extern")), "Schwimmbad");
        assert_eq!(display_name("Warmwassererwärmer", None, Some("Speicher West")), "Speicher West");
    }
}

fn display_name(technical: &str, personal: Option<&str>, configured: Option<&str>) -> String {
    if let Some(alias) = personal.map(str::trim).filter(|s| !s.is_empty()) {
        return alias.to_owned();
    }
    let Some(name) = configured.map(str::trim).filter(|s| !s.is_empty()) else { return technical.to_owned() };
    if name.bytes().all(|b| b.is_ascii_digit()) {
        if technical.split_whitespace().last() == Some(name) { return technical.to_owned(); }
        return format!("{technical} · {name}");
    }
    name.to_owned()
}

pub fn unit_name(unit: Unit) -> String {
    display_name(&technical_unit_name(unit), crate::circuit_preferences::name(unit).as_deref(), crate::state::configured_unit_label(unit).as_deref())
}

pub fn default_unit_name(unit: Unit) -> String {
    display_name(&technical_unit_name(unit), None, crate::state::configured_unit_label(unit).as_deref())
}

pub fn technical_unit_name(unit: Unit) -> String {
    match unit {
        Unit::Controller => t("unit.controller"),
        Unit::Sub { subsystem, instance } => match unit.kind() {
            UnitKind::Circuit => circuit_number(unit),
            UnitKind::HeatingBuffer => t("unit.heating_buffer"),
            UnitKind::HotWater => t("unit.hot_water"),
            UnitKind::CoolingBuffer => t("unit.cooling_buffer"),
            UnitKind::Circulation => t("unit.circulation"),
            UnitKind::HeatPump | UnitKind::Controller => tf(
                "unit.heat_pump",
                &[("number", instance.to_string()), ("model", heat_pump_model(subsystem))],
            ),
        },
    }
}

/// The address of a unit page, below the base path.
pub fn unit_href(unit: Unit) -> String {
    match unit {
        Unit::Controller => crate::state::url("controller"),
        Unit::Sub { subsystem, instance } => crate::state::url(&format!("unit/{subsystem}/{instance}")),
    }
}

/// A date, in days since 1970-01-01, as the language writes it.
pub fn date_text(days: i64) -> String {
    let (y, m, d) = catalogue::energy::zurich::civil_from_days(days);
    match lang() {
        Lang::De | Lang::Fr => format!("{d:02}.{m:02}.{y}"),
        _ => format!("{d:02}/{m:02}/{y}"),
    }
}
