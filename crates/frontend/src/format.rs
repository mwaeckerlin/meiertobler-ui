//! Numbers, units, times and the names of units and datapoints in the current language.

use crate::state::{Failure, lang, t, tf};
use catalogue::{Catalogue, DataType, Datapoint, Note, Reading, Unit, UnitKind};
use i18n::Lang;
use serde_json::Value;
use wasm_bindgen::JsValue;

/// A number with a thousands separator (’ in Swiss German) and a decimal point.
pub fn number(value: f64, decimals: usize) -> String {
    let text = format!("{:.*}", decimals, value.abs());
    let (whole, fraction) = text.split_once('.').map_or((text.as_str(), None), |(w, f)| (w, Some(f)));
    let separator = if lang() == Lang::De { '’' } else { ',' };
    let mut grouped = String::new();
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i) % 3 == 0 {
            grouped.push(separator);
        }
        grouped.push(c);
    }
    let sign = if value < 0.0 && value.abs() >= 0.5 * 10f64.powi(-(decimals as i32)) { "−" } else { "" };
    match fraction {
        Some(f) => format!("{sign}{grouped}.{f}"),
        None => format!("{sign}{grouped}"),
    }
}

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

pub fn with_unit(value: f64, unit: Option<&str>) -> String {
    // a whole number without unit is a code or a count, written without separators
    if unit.is_none() && value.fract() == 0.0 {
        return format!("{}", value as i64).replace('-', "−");
    }
    let label = unit_label(unit);
    let text = number(value, decimals(unit, value));
    if label.is_empty() { text } else { format!("{text} {label}") }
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

pub fn note_text(note: &Note) -> String {
    match note {
        Note::TypeMismatch { received } => t(match received {
            catalogue::Received::Boolean => "note.boolean_for_number",
            catalogue::Received::Number => "note.number_for_boolean",
        }),
        Note::OutOfRange => t("note.out_of_range"),
        Note::UnknownOption => t("note.unknown_option"),
    }
}

/// The text of a reading and the state that colours it.
pub fn reading_text(dp: &Datapoint, reading: &Reading) -> (String, &'static str) {
    match reading {
        Reading::Value { value, notes } => {
            let mut text = value_text(dp, value);
            for note in notes {
                text = format!("{text} ({})", note_text(note));
            }
            (text, if notes.is_empty() { "ok" } else { "warning" })
        }
        Reading::Missing { .. } => (t("value.missing"), "warning"),
        Reading::Invalid { raw } => (tf("value.invalid", &[("raw", raw.to_string())]), "error"),
    }
}

/// The sentence for the user about a failed call.
pub fn failure_text(failure: &Failure) -> String {
    let params = failure.params();
    let param = |name: &str| params.get(name).map(|v| v.as_str().map(str::to_owned).unwrap_or_else(|| v.to_string())).unwrap_or_default();
    let code = failure.code();
    let key = format!("error.{code}");
    let known = i18n::table(lang()).contains_key(&key);
    if !known {
        return tf("error.unknown", &[("code", code)]);
    }
    let mut args = vec![
        ("status", param("status")),
        ("seconds", param("seconds")),
        ("detail", param("detail")),
        ("min", param("min")),
        ("max", param("max")),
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
pub fn unit_name(unit: Unit) -> String {
    match unit {
        Unit::Controller => t("unit.controller"),
        Unit::Sub { subsystem, instance } => match unit.kind() {
            UnitKind::Circuit => tf("unit.circuit", &[("number", (40 + 10 * instance).to_string())]),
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

fn date_options(fields: &[(&str, &str)]) -> JsValue {
    let options = js_sys::Object::new();
    for (key, value) in fields {
        let _ = js_sys::Reflect::set(&options, &JsValue::from_str(key), &JsValue::from_str(value));
    }
    options.into()
}

/// A time in seconds as date and time in the current language.
pub fn date_time(seconds: f64) -> String {
    let date = js_sys::Date::new(&JsValue::from_f64(seconds * 1000.0));
    date.to_locale_string(
        lang().locale(),
        &date_options(&[("day", "2-digit"), ("month", "2-digit"), ("year", "numeric"), ("hour", "2-digit"), ("minute", "2-digit")]),
    )
    .into()
}

/// A short tick label: the time for ranges up to two days, else the date.
pub fn tick(seconds: f64, span: f64) -> String {
    let date = js_sys::Date::new(&JsValue::from_f64(seconds * 1000.0));
    let fields: &[(&str, &str)] =
        if span <= 2.0 * 86400.0 { &[("hour", "2-digit"), ("minute", "2-digit")] } else { &[("day", "2-digit"), ("month", "2-digit")] };
    date.to_locale_string(lang().locale(), &date_options(fields)).into()
}

/// The local calendar day of a time, `YYYY-MM-DD`.
pub fn local_day(seconds: f64) -> String {
    let date = js_sys::Date::new(&JsValue::from_f64(seconds * 1000.0));
    format!("{:04}-{:02}-{:02}", date.get_full_year(), date.get_month() + 1, date.get_date())
}

pub fn day_label(day: &str) -> String {
    let parts: Vec<&str> = day.split('-').collect();
    match parts.as_slice() {
        [_, m, d] if lang() == Lang::De => format!("{d}.{m}."),
        [_, m, d] => format!("{d}/{m}"),
        _ => day.to_owned(),
    }
}

pub fn now_seconds() -> f64 {
    js_sys::Date::now() / 1000.0
}
