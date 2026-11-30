//! The one translation system of the interface: German (Swiss spelling, the default) and English.
//! Datapoint names and enum labels of the catalogue are keys `dp:<name>` and `opt:<label>`.

use std::collections::HashMap;
use std::sync::LazyLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Lang {
    De,
    En,
}

impl Lang {
    pub const ALL: [Lang; 2] = [Lang::De, Lang::En];

    pub fn code(&self) -> &'static str {
        match self {
            Lang::De => "de",
            Lang::En => "en",
        }
    }

    /// The locale for dates and numbers.
    pub fn locale(&self) -> &'static str {
        match self {
            Lang::De => "de-CH",
            Lang::En => "en-GB",
        }
    }

    pub fn parse(code: &str) -> Option<Lang> {
        Lang::ALL.into_iter().find(|l| code.to_ascii_lowercase().starts_with(l.code()))
    }
}

fn load(source: &str) -> HashMap<String, String> {
    serde_json::from_str(source).expect("translation file is a flat JSON object of strings")
}

pub static DE: LazyLock<HashMap<String, String>> =
    LazyLock::new(|| load(include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/de.json"))));
pub static EN: LazyLock<HashMap<String, String>> =
    LazyLock::new(|| load(include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/en.json"))));

pub fn table(lang: Lang) -> &'static HashMap<String, String> {
    match lang {
        Lang::De => &DE,
        Lang::En => &EN,
    }
}

/// The text of a key; a missing key shows as `⟦key⟧`, which the tests never let through.
pub fn text(lang: Lang, key: &str) -> String {
    table(lang).get(key).cloned().unwrap_or_else(|| format!("⟦{key}⟧"))
}

/// The text of a key with its `{name}` placeholders replaced.
pub fn format(lang: Lang, key: &str, args: &[(&str, String)]) -> String {
    args.iter().fold(text(lang, key), |text, (name, value)| text.replace(&format!("{{{name}}}"), value))
}

pub fn datapoint(lang: Lang, name: &str) -> String {
    text(lang, &format!("dp:{name}"))
}

pub fn option(lang: Lang, label: &str) -> String {
    text(lang, &format!("opt:{label}"))
}

/// A number with a thousands separator (’ in German, a comma in English) and a decimal point;
/// a negative number carries the minus sign −.
pub fn number(lang: Lang, value: f64, decimals: usize) -> String {
    let text = format!("{:.*}", decimals, value.abs());
    let (whole, fraction) = text.split_once('.').map_or((text.as_str(), None), |(w, f)| (w, Some(f)));
    let separator = if lang == Lang::De { '’' } else { ',' };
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

/// A value without a datapoint to name its unit or options: a text as it is, a whole number
/// without decimals, another number with up to two, yes or no, and «unbekannt» for nothing.
pub fn plain_value(lang: Lang, value: &serde_json::Value) -> String {
    use serde_json::Value;
    match value {
        Value::String(s) => s.clone(),
        Value::Bool(b) => text(lang, if *b { "value.true" } else { "value.false" }),
        Value::Number(n) => match n.as_f64() {
            Some(f) if f.fract() == 0.0 => number(lang, f, 0),
            Some(f) => number(lang, (f * 100.0).round() / 100.0, if (f * 10.0).fract() == 0.0 { 1 } else { 2 }),
            None => n.to_string(),
        },
        Value::Null => text(lang, "changes.unknown_old"),
        Value::Array(items) => items.iter().map(|v| plain_value(lang, v)).collect::<Vec<_>>().join(", "),
        Value::Object(map) => map.iter().map(|(k, v)| format!("{k}: {}", plain_value(lang, v))).collect::<Vec<_>>().join(", "),
    }
}

/// The `{name}` placeholders of a text, sorted.
pub fn placeholders(text: &str) -> Vec<String> {
    let mut names: Vec<String> = text
        .split('{')
        .skip(1)
        .filter_map(|part| part.split_once('}').map(|(name, _)| name.to_owned()))
        .collect();
    names.sort();
    names
}

#[cfg(test)]
mod tests {
    use super::*;
    use catalogue::Catalogue;
    use std::collections::BTreeSet;

    #[test]
    fn both_languages_have_the_same_keys_and_no_empty_text() {
        let de: BTreeSet<&String> = DE.keys().collect();
        let en: BTreeSet<&String> = EN.keys().collect();
        assert_eq!(de.difference(&en).collect::<Vec<_>>(), Vec::<&&String>::new(), "missing in English");
        assert_eq!(en.difference(&de).collect::<Vec<_>>(), Vec::<&&String>::new(), "missing in German");
        for (lang, table) in [(Lang::De, &*DE), (Lang::En, &*EN)] {
            for (key, value) in table {
                assert!(!value.trim().is_empty(), "{lang:?} {key} is empty");
            }
        }
    }

    #[test]
    fn placeholders_match() {
        for (key, value) in DE.iter() {
            assert_eq!(placeholders(value), placeholders(&EN[key]), "{key}");
        }
    }

    #[test]
    fn swiss_spelling() {
        for (key, value) in DE.iter() {
            assert!(!value.contains('ß'), "{key}: {value}");
        }
    }

    #[test]
    fn interface_texts_differ_between_languages() {
        // proper names and the document's own labels may be equal; interface texts may not
        let same: Vec<&String> = DE
            .iter()
            .filter(|(key, _)| !key.starts_with("dp:") && !key.starts_with("opt:"))
            .filter(|(key, value)| EN[*key] == **value && value.chars().any(char::is_alphabetic))
            .map(|(key, _)| key)
            .collect();
        // product names, units and words both languages use alike
        let allowed = [
            "app.title",
            "unit.kw",
            "unit.hours_short",
            "chart.cop_unit",
            "nav.system",
            "system.title",
            "field.hardware",
            "field.firmware",
            "operating.variable_is",
        ];
        let unexpected: Vec<&&String> = same.iter().filter(|k| !allowed.contains(&k.as_str())).collect();
        assert!(unexpected.is_empty(), "same text in both languages: {unexpected:?}");
    }

    #[test]
    fn every_catalogue_name_and_label_is_translated() {
        for dp in &Catalogue::embedded().datapoints {
            for lang in Lang::ALL {
                assert!(table(lang).contains_key(&format!("dp:{}", dp.name)), "{lang:?} dp:{}", dp.name);
                for (_, label) in dp.options() {
                    assert!(table(lang).contains_key(&format!("opt:{label}")), "{lang:?} opt:{label}");
                }
            }
        }
    }

    #[test]
    fn format_replaces_placeholders() {
        assert_eq!(placeholders("a {x} b {y}"), vec!["x", "y"]);
        assert!(format(Lang::De, "error.device_timeout", &[("seconds", "10".into())]).contains("10"));
        assert_eq!(Lang::parse("de-CH"), Some(Lang::De));
        assert_eq!(Lang::parse("en-US"), Some(Lang::En));
        assert_eq!(text(Lang::De, "no.such.key"), "⟦no.such.key⟧");
    }

    #[test]
    fn values_without_a_datapoint_read_as_plain_values() {
        use serde_json::json;
        assert_eq!(plain_value(Lang::De, &json!(20.0)), "20");
        assert_eq!(plain_value(Lang::De, &json!(21.5)), "21.5");
        assert_eq!(plain_value(Lang::De, &json!(-0.25)), "−0.25");
        assert_eq!(plain_value(Lang::De, &json!(1254)), "1’254");
        assert_eq!(plain_value(Lang::En, &json!(1254)), "1,254");
        assert_eq!(plain_value(Lang::De, &json!(true)), text(Lang::De, "value.true"));
        assert_eq!(plain_value(Lang::De, &json!("60s")), "60s");
        assert_eq!(plain_value(Lang::De, &serde_json::Value::Null), "unbekannt");
        for value in [json!(20.0), json!(true), json!("x"), json!(null), json!([1, 2])] {
            let text = plain_value(Lang::De, &value);
            assert!(!text.contains("Some(") && !text.contains("Number(") && !text.contains("String("), "{text}");
        }
    }
}
