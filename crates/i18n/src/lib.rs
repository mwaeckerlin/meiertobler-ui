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
}
