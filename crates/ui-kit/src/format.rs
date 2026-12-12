//! Numbers, ages and times in the current language, through `Intl` of the browser.

use crate::text::{language, locale};
use js_sys::{Array, Function, Object, Reflect};
use std::cell::RefCell;
use std::collections::HashMap;
use wasm_bindgen::{JsCast, JsValue};

fn set_option(options: &Object, name: &str, value: JsValue) {
    let _ = Reflect::set(options, &JsValue::from_str(name), &value);
}

/// A constructor of the `Intl` object of the browser.
fn intl_constructor(name: &str) -> Option<Function> {
    let intl = Reflect::get(&js_sys::global(), &JsValue::from_str("Intl")).ok()?;
    Reflect::get(&intl, &JsValue::from_str(name)).ok()?.dyn_into::<Function>().ok()
}

thread_local! {
    /// The `Intl.NumberFormat` of each language, number of decimals and grouping.
    static NUMBER_FORMATS: RefCell<HashMap<(String, usize, bool), Function>> = Default::default();
}

fn intl_number(value: f64, decimals: usize, grouping: bool) -> Option<String> {
    let key = (language(), decimals, grouping);
    let cached = NUMBER_FORMATS.with(|formats| formats.borrow().get(&key).cloned());
    let format = match cached {
        Some(format) => format,
        None => {
            let options = Object::new();
            set_option(&options, "minimumFractionDigits", JsValue::from_f64(decimals as f64));
            set_option(&options, "maximumFractionDigits", JsValue::from_f64(decimals as f64));
            set_option(&options, "useGrouping", JsValue::from_bool(grouping));
            let instance = Reflect::construct(&intl_constructor("NumberFormat")?, &Array::of2(&JsValue::from_str(locale()), &options)).ok()?;
            let format: Function = Reflect::get(&instance, &JsValue::from_str("format")).ok()?.dyn_into().ok()?;
            NUMBER_FORMATS.with(|formats| formats.borrow_mut().insert(key, format.clone()));
            format
        }
    };
    format.call1(&JsValue::NULL, &JsValue::from_f64(rounded_zero(value, decimals))).ok()?.as_string()
}

/// A value that rounds to zero carries no minus sign.
fn rounded_zero(value: f64, decimals: usize) -> f64 {
    if (value * 10f64.powi(decimals as i32)).round() == 0.0 { 0.0 } else { value }
}

/// A number as the language of the user writes it: the thousands separator, the decimal mark and
/// the minus sign come from `Intl.NumberFormat`; without it the number has a point and no separator.
pub fn number(value: f64, decimals: usize) -> String {
    intl_number(value, decimals, true).unwrap_or_else(|| format!("{:.*}", decimals, rounded_zero(value, decimals)))
}

/// Decimal places for readings, according to their unit.
pub fn unit_decimals(unit: Option<&str>, value: f64) -> usize {
    match unit {
        Some("°C" | "K" | "kWh") => 1,
        Some("CHF") => 2,
        _ if value.fract() == 0.0 => 0,
        _ => 2,
    }
}

/// The same without a thousands separator, for codes, counts and the text of an input.
pub fn number_plain(value: f64, decimals: usize) -> String {
    intl_number(value, decimals, false).unwrap_or_else(|| format!("{:.*}", decimals, rounded_zero(value, decimals)))
}

/// How long ago something was, in the language of the user: «vor 3 Minuten».
pub fn age_text(seconds: f64) -> String {
    let seconds = seconds.max(0.0);
    let (value, unit) = if seconds < 60.0 {
        (seconds.round(), "second")
    } else if seconds < 3600.0 {
        ((seconds / 60.0).round(), "minute")
    } else if seconds < 86400.0 {
        ((seconds / 3600.0).round(), "hour")
    } else {
        ((seconds / 86400.0).round(), "day")
    };
    let relative = || {
        let options = Object::new();
        set_option(&options, "numeric", JsValue::from_str("auto"));
        let instance = Reflect::construct(&intl_constructor("RelativeTimeFormat")?, &Array::of2(&JsValue::from_str(locale()), &options)).ok()?;
        let format: Function = Reflect::get(&instance, &JsValue::from_str("format")).ok()?.dyn_into().ok()?;
        format.call2(&instance, &JsValue::from_f64(-value), &JsValue::from_str(unit)).ok()?.as_string()
    };
    relative().unwrap_or_else(|| format!("{value} {unit}"))
}

fn date_options(fields: &[(&str, &str)]) -> JsValue {
    let options = Object::new();
    for (key, value) in fields {
        let _ = Reflect::set(&options, &JsValue::from_str(key), &JsValue::from_str(value));
    }
    options.into()
}

/// A time in seconds as date and time in the current language, in one piece: a line breaks before
/// or after it, never inside it.
pub fn date_time(seconds: f64) -> String {
    let date = js_sys::Date::new(&JsValue::from_f64(seconds * 1000.0));
    String::from(date.to_locale_string(
        locale(),
        &date_options(&[("day", "2-digit"), ("month", "2-digit"), ("year", "numeric"), ("hour", "2-digit"), ("minute", "2-digit")]),
    ))
    .replace(' ', "\u{a0}")
}

/// The time of day of a time in seconds: «11:30».
pub fn time_of_day(seconds: f64) -> String {
    let date = js_sys::Date::new(&JsValue::from_f64(seconds * 1000.0));
    date.to_locale_string(locale(), &date_options(&[("hour", "2-digit"), ("minute", "2-digit")])).into()
}

/// A short tick label that tells the ticks of one axis apart: the seconds for a step below a
/// minute, the time for a step below a day (with the date where the axis spans more than two
/// days), else the date.
pub fn tick(seconds: f64, step: f64, span: f64) -> String {
    let date = js_sys::Date::new(&JsValue::from_f64(seconds * 1000.0));
    let fields: &[(&str, &str)] = if step < 60.0 {
        &[("hour", "2-digit"), ("minute", "2-digit"), ("second", "2-digit")]
    } else if step < 86400.0 && span <= 2.0 * 86400.0 {
        &[("hour", "2-digit"), ("minute", "2-digit")]
    } else if step < 86400.0 {
        &[("day", "2-digit"), ("month", "2-digit"), ("hour", "2-digit"), ("minute", "2-digit")]
    } else {
        &[("day", "2-digit"), ("month", "2-digit")]
    };
    date.to_locale_string(locale(), &date_options(fields)).into()
}

/// The local calendar day of a time, `YYYY-MM-DD`.
pub fn local_day(seconds: f64) -> String {
    let date = js_sys::Date::new(&JsValue::from_f64(seconds * 1000.0));
    format!("{:04}-{:02}-{:02}", date.get_full_year(), date.get_month() + 1, date.get_date())
}

/// A day `YYYY-MM-DD` as the axis of a chart names it: «24.11.» or «24/11».
pub fn day_label(day: &str) -> String {
    let parts: Vec<&str> = day.split('-').collect();
    let dotted = matches!(language().as_str(), "de" | "fr");
    match parts.as_slice() {
        [_, m, d] if dotted => format!("{d}.{m}."),
        [_, m, d] => format!("{d}/{m}"),
        _ => day.to_owned(),
    }
}

pub fn now_seconds() -> f64 {
    js_sys::Date::now() / 1000.0
}
