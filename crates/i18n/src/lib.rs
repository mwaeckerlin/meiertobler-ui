//! The one translation system of the interface: German (Swiss spelling, the default), French
//! (Switzerland), Italian (Switzerland) and English.
//! Datapoint names and enum labels of the catalogue are keys `dp:<name>` and `opt:<label>`; the
//! expansion of an abbreviation the texts show is the key `abbr.<abbreviation>`.

use std::collections::HashMap;
use std::sync::LazyLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Lang {
    De,
    Fr,
    It,
    En,
}

impl Lang {
    pub const ALL: [Lang; 4] = [Lang::De, Lang::Fr, Lang::It, Lang::En];

    pub fn code(&self) -> &'static str {
        match self {
            Lang::De => "de",
            Lang::Fr => "fr",
            Lang::It => "it",
            Lang::En => "en",
        }
    }

    /// The locale for dates and numbers.
    pub fn locale(&self) -> &'static str {
        match self {
            Lang::De => "de-CH",
            Lang::Fr => "fr-CH",
            Lang::It => "it-CH",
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
pub static FR: LazyLock<HashMap<String, String>> =
    LazyLock::new(|| load(include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/fr.json"))));
pub static IT: LazyLock<HashMap<String, String>> =
    LazyLock::new(|| load(include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/it.json"))));
pub static EN: LazyLock<HashMap<String, String>> =
    LazyLock::new(|| load(include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/en.json"))));

pub fn table(lang: Lang) -> &'static HashMap<String, String> {
    match lang {
        Lang::De => &DE,
        Lang::Fr => &FR,
        Lang::It => &IT,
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

/// The abbreviations the interface writes out on hover: every word with a key `abbr.<word>`,
/// whose text is its expansion, such as `abbr.EVU` «Energieversorgungsunternehmen».
pub fn abbreviations() -> Vec<String> {
    let mut words: Vec<String> = DE.keys().filter_map(|key| key.strip_prefix("abbr.")).map(str::to_owned).collect();
    words.sort();
    words
}

/// A number as the locale of the language writes it: the thousands separator is ’ in de-CH and
/// it-CH, a narrow no-break space in fr-CH and a comma in English; the decimal mark is a comma in
/// fr-CH and a point elsewhere. A negative number carries the minus sign −.
pub fn number(lang: Lang, value: f64, decimals: usize) -> String {
    let text = format!("{:.*}", decimals, value.abs());
    let (whole, fraction) = text.split_once('.').map_or((text.as_str(), None), |(w, f)| (w, Some(f)));
    let separator = match lang {
        Lang::De | Lang::It => '’',
        Lang::Fr => '\u{202f}',
        Lang::En => ',',
    };
    let decimal = if lang == Lang::Fr { ',' } else { '.' };
    let mut grouped = String::new();
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i) % 3 == 0 {
            grouped.push(separator);
        }
        grouped.push(c);
    }
    let sign = if value < 0.0 && value.abs() >= 0.5 * 10f64.powi(-(decimals as i32)) { "−" } else { "" };
    match fraction {
        Some(f) => format!("{sign}{grouped}{decimal}{f}"),
        None => format!("{sign}{grouped}"),
    }
}

/// The number a user typed, in any of the forms the languages write it: the minus sign as hyphen
/// or as −, the decimal mark as point or comma, spaces and the thousands separator ’ ignored.
pub fn parse_number(text: &str) -> Option<f64> {
    let cleaned: String = text
        .trim()
        .chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '’' | '\''))
        .map(|c| match c {
            '−' | '–' | '—' => '-',
            ',' => '.',
            other => other,
        })
        .collect();
    cleaned.parse::<f64>().ok().filter(|n| n.is_finite())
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

/// A block of a help text: a paragraph, or the items of a list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Block {
    Paragraph(String),
    List(Vec<String>),
}

/// The blocks of a help text, which is plain text and never markup: an empty line ends a block,
/// a line that starts with «- » is an item of a list, and the other lines of a block form one
/// paragraph, joined by a space. A text without line breaks is one paragraph.
pub fn blocks(text: &str) -> Vec<Block> {
    fn flush_paragraph(paragraph: &mut Vec<&str>, out: &mut Vec<Block>) {
        if !paragraph.is_empty() {
            out.push(Block::Paragraph(paragraph.join(" ")));
            paragraph.clear();
        }
    }
    fn flush_items(items: &mut Vec<String>, out: &mut Vec<Block>) {
        if !items.is_empty() {
            out.push(Block::List(std::mem::take(items)));
        }
    }
    let mut out = Vec::new();
    let mut paragraph: Vec<&str> = Vec::new();
    let mut items: Vec<String> = Vec::new();
    for line in text.lines().map(str::trim) {
        // the lines are trimmed, so an item without text is a bare «-»
        if let Some(item) = line.strip_prefix('-').filter(|rest| rest.is_empty() || rest.starts_with(' ')) {
            flush_paragraph(&mut paragraph, &mut out);
            let item = item.trim();
            if !item.is_empty() {
                items.push(item.to_owned());
            }
        } else if line.is_empty() {
            flush_paragraph(&mut paragraph, &mut out);
            flush_items(&mut items, &mut out);
        } else {
            flush_items(&mut items, &mut out);
            paragraph.push(line);
        }
    }
    flush_paragraph(&mut paragraph, &mut out);
    flush_items(&mut items, &mut out);
    out
}

/// The pages a help text may lead to with `[[page:<name>]]`; the interface maps each to its route.
pub const HELP_PAGES: [&str; 7] = ["overview", "temperature", "energy", "changes", "errors", "system", "settings"];

/// A piece of the text of a paragraph or a list item of a help text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Inline {
    Text(String),
    /// `[[dp:5203]]`: the datapoint 5203 of the part the help belongs to.
    Datapoint(u32),
    /// `[[page:temperature]]`: a page of `HELP_PAGES`.
    Page(String),
}

/// The pieces of the text of a block: `[[dp:<number>]]` and `[[page:<name of HELP_PAGES>]]` are
/// links; every other text, a malformed or unknown token included, stays text as written.
pub fn inlines(text: &str) -> Vec<Inline> {
    fn push_text(out: &mut Vec<Inline>, text: &str) {
        if text.is_empty() {
            return;
        }
        match out.last_mut() {
            Some(Inline::Text(last)) => last.push_str(text),
            _ => out.push(Inline::Text(text.to_owned())),
        }
    }
    fn token(inner: &str) -> Option<Inline> {
        match inner.split_once(':')? {
            ("dp", number) if !number.is_empty() && number.chars().all(|c| c.is_ascii_digit()) => number.parse().ok().map(Inline::Datapoint),
            ("page", name) if HELP_PAGES.contains(&name) => Some(Inline::Page(name.to_owned())),
            _ => None,
        }
    }
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find("[[") {
        push_text(&mut out, &rest[..start]);
        let after = &rest[start + 2..];
        match after.find("]]").and_then(|end| token(&after[..end]).map(|inline| (inline, end))) {
            Some((inline, end)) => {
                out.push(inline);
                rest = &after[end + 2..];
            }
            None => {
                push_text(&mut out, "[[");
                rest = after;
            }
        }
    }
    push_text(&mut out, rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use catalogue::Catalogue;
    use std::collections::BTreeSet;

    #[test]
    fn a_help_text_reads_as_paragraphs_and_lists() {
        let p = |s: &str| Block::Paragraph(s.to_owned());
        let l = |items: &[&str]| Block::List(items.iter().map(|s| (*s).to_owned()).collect());
        assert_eq!(blocks("One sentence."), vec![p("One sentence.")]);
        assert_eq!(blocks("First.\n\nSecond\ncontinues."), vec![p("First."), p("Second continues.")]);
        assert_eq!(blocks("States:\n- Standby\n- Heizen\n\nAfter."), vec![p("States:"), l(&["Standby", "Heizen"]), p("After.")]);
        assert_eq!(blocks("- a\n- b\nAfter the list."), vec![l(&["a", "b"]), p("After the list.")]);
        // a minus sign of a value starts no item, markup stays text, Windows line ends and blank items are no blocks
        assert_eq!(blocks("-5 K <b>x</b>\r\n- \r\n\r\n\r\n"), vec![p("-5 K <b>x</b>")]);
        assert_eq!(blocks(""), Vec::<Block>::new());
    }

    #[test]
    fn a_help_text_links_a_datapoint_and_a_page() {
        let text = |s: &str| Inline::Text(s.to_owned());
        assert_eq!(inlines("Plain text."), vec![text("Plain text.")]);
        assert_eq!(
            inlines("Set [[dp:5203]] or open [[page:temperature]]."),
            vec![text("Set "), Inline::Datapoint(5203), text(" or open "), Inline::Page("temperature".into()), text(".")]
        );
        // a token in a list item, at the start and at the end
        let item = match &blocks("Where:\n- [[dp:5201]] on this page")[1] {
            Block::List(items) => items[0].clone(),
            other => panic!("{other:?}"),
        };
        assert_eq!(inlines(&item), vec![Inline::Datapoint(5201), text(" on this page")]);
        assert_eq!(inlines("[[page:changes]]"), vec![Inline::Page("changes".into())]);
        // unknown kinds and pages, malformed numbers and open tokens stay text as written
        for raw in ["[[page:nowhere]]", "[[dp:]]", "[[dp:5x]]", "[[dp:-1]]", "[[link:http://x]]", "[[dp:5203]", "[[dp 5203]]", "a [[ b"] {
            assert_eq!(inlines(raw), vec![text(raw)], "{raw}");
        }
        assert_eq!(inlines("[[dp:12] then [[dp:5]]"), vec![text("[[dp:12] then "), Inline::Datapoint(5)]);
    }

    #[test]
    fn the_help_texts_with_actions_name_writable_settings_of_their_part() {
        use catalogue::Unit;
        // each help, a part it stands on, the settings it links in every language, the read-only
        // datapoints of the same part it names (they stand as their name, without a link), and
        // whether it links «Raumtemperatur»
        let actions: [(&str, Unit, &[u32], &[u32], bool); 53] = [
            ("help.circuit.1001", Unit::sub(1, 1), &[5201, 5202, 5203, 5204, 5222, 5223, 5225], &[], true),
            ("help.circuit.5003", Unit::sub(1, 1), &[5004], &[], false),
            ("help.circuit.5004", Unit::sub(1, 1), &[], &[5003], false),
            ("help.circuit.5005", Unit::sub(1, 1), &[5004], &[], false),
            ("help.circuit.5071", Unit::sub(1, 1), &[5201, 5203], &[], false),
            ("help.circuit.5072", Unit::sub(1, 1), &[5202, 5204], &[], false),
            // the base setpoint links its correction and «Raumtemperatur»; the correction links its base setpoint
            ("help.circuit.5201", Unit::sub(1, 1), &[5203], &[], true),
            ("help.circuit.5202", Unit::sub(1, 1), &[5204], &[], true),
            ("help.circuit.5203", Unit::sub(1, 1), &[5201], &[], false),
            ("help.circuit.5204", Unit::sub(1, 1), &[5202], &[], false),
            // the Smart Grid corrections link the setpoint they change
            ("help.circuit.5206", Unit::sub(1, 1), &[5201], &[], false),
            ("help.circuit.5207", Unit::sub(1, 1), &[5201], &[], false),
            ("help.circuit.5208", Unit::sub(1, 1), &[5202], &[], false),
            ("help.circuit.5209", Unit::sub(1, 1), &[5202], &[], false),
            ("help.circuit.5225", Unit::sub(1, 1), &[5201, 5203], &[], false),
            ("help.circuit.5801", Unit::sub(1, 1), &[5803], &[5804], false),
            ("help.circuit.5803", Unit::sub(1, 1), &[5801], &[], false),
            ("help.circuit.5804", Unit::sub(1, 1), &[5801, 5802, 5803], &[5003], false),
            ("help.circuit.5224", Unit::sub(1, 1), &[5201, 5203, 5222, 5223, 5225], &[], false),
            ("help.circuit.5252", Unit::sub(1, 1), &[5202, 5204], &[], true),
            ("help.circuit.5256", Unit::sub(1, 1), &[5202, 5204], &[5257, 5258], true),
            ("help.circuit.5257", Unit::sub(1, 1), &[5202, 5204], &[5256, 5258], true),
            ("help.circuit.5258", Unit::sub(1, 1), &[5202, 5204], &[], true),
            // the tile of a circuit on «Übersicht» names its two status rows and links the operating mode and «Raumtemperatur»
            ("overview.circuit_help", Unit::sub(1, 1), &[5004], &[5003, 5005], true),
            ("help.heating_buffer.3106", Unit::sub(2, 1), &[], &[3191, 3192], false),
            ("help.heating_buffer.3191", Unit::sub(2, 1), &[3106], &[3192], false),
            ("help.hot_water.4191", Unit::sub(3, 1), &[], &[4192], false),
            ("help.hot_water.4192", Unit::sub(3, 1), &[], &[4191], false),
            ("help.heat_pump.1167", Unit::sub(1009, 1), &[51167], &[], false),
            ("help.heat_pump.1137", Unit::sub(1009, 1), &[51131], &[], false),
            // the reported hot water target and the request datapoint (only model 1009) link the setting of the target of the same heat pump
            ("help.heat_pump.1131", Unit::sub(1009, 1), &[51131], &[], false),
            ("help.heat_pump.51167", Unit::sub(1009, 1), &[51131], &[1167], false),
            // the settings to the heat pump name what the heat pump reports back
            ("help.heat_pump.51131", Unit::sub(1009, 1), &[], &[1131], false),
            // the readings of a heat pump name the readings they are compared or added with
            ("help.heat_pump.1002", Unit::sub(1009, 1), &[], &[1001], false),
            ("help.heat_pump.1008", Unit::sub(1009, 1), &[], &[1009], false),
            ("help.heat_pump.1009", Unit::sub(1009, 1), &[], &[1008], false),
            ("help.heat_pump.1021", Unit::sub(1009, 1), &[], &[1131], false),
            ("help.heat_pump.1035", Unit::sub(1005, 1), &[], &[1034], false),
            ("help.heat_pump.1036", Unit::sub(1009, 1), &[], &[1034], false),
            ("help.heat_pump.1037", Unit::sub(1004, 1), &[], &[1033], false),
            ("help.heat_pump.1039", Unit::sub(1009, 1), &[], &[1040], false),
            ("help.heat_pump.1040", Unit::sub(1009, 1), &[], &[1039], false),
            ("help.heat_pump.1049", Unit::sub(1009, 1), &[], &[1050], false),
            ("help.heat_pump.1050", Unit::sub(1009, 1), &[], &[1049], false),
            ("help.heat_pump.1174", Unit::sub(1005, 1), &[], &[1177], false),
            ("help.heat_pump.1177", Unit::sub(1005, 1), &[], &[1174], false),
            // the controller links its own settings and names its reported states; the corrections 5206 to 5209 of the circuits stay text
            ("help.controller.2052", Unit::Controller, &[], &[2053], false),
            ("help.controller.2053", Unit::Controller, &[2052], &[], false),
            ("help.controller.2702", Unit::Controller, &[3001, 3002, 3003], &[2703], false),
            ("help.controller.2703", Unit::Controller, &[2702, 3001, 3002, 3003], &[], false),
            ("help.controller.3001", Unit::Controller, &[3002, 3003], &[], false),
            ("help.controller.3002", Unit::Controller, &[3001], &[], false),
            ("help.controller.3003", Unit::Controller, &[3001], &[], false),
        ];
        for (key, unit, links, names, temperature) in actions {
            for lang in Lang::ALL {
                let page = inlines(&table(lang)[key]).contains(&Inline::Page("temperature".into()));
                assert_eq!(page, temperature, "{lang:?} {key}: the link to «Raumtemperatur»");
            }
            for id in links {
                let dp = Catalogue::embedded().find(unit, *id).unwrap_or_else(|| panic!("{key}: {id} is no datapoint of {unit:?}"));
                assert!(dp.writable(), "{key}: {id} cannot be written");
            }
            for id in names {
                let dp = Catalogue::embedded().find(unit, *id).unwrap_or_else(|| panic!("{key}: {id} is no datapoint of {unit:?}"));
                assert!(!dp.writable(), "{key}: {id} can be written, so it is a link");
            }
            let mut ids: Vec<u32> = links.iter().chain(names).copied().collect();
            ids.sort_unstable();
            for lang in Lang::ALL {
                let mut found: Vec<u32> = inlines(&table(lang)[key])
                    .into_iter()
                    .filter_map(|piece| match piece {
                        Inline::Datapoint(id) => Some(id),
                        _ => None,
                    })
                    .collect();
                found.sort_unstable();
                assert_eq!(found, ids, "{lang:?} {key}");
            }
        }
        // the linked target 51131 can be written on every heat pump model, and 51167 exists only on model 1009
        let catalogue = Catalogue::embedded();
        for model in catalogue.heat_pump_subsystems() {
            let target = catalogue.find(Unit::sub(model, 1), 51131).unwrap_or_else(|| panic!("51131 is no datapoint of model {model}"));
            assert!(target.writable(), "51131 cannot be written on model {model}");
            assert_eq!(catalogue.find(Unit::sub(model, 1), 51167).is_some(), model == 1009, "51167 on model {model}");
        }
    }

    /// Every part a help text stands on: each instance of every subsystem (or the controller) whose
    /// page shows the datapoint of `help.<kind>.<number>`; the tile help of the overview stands on
    /// the circuits. A help of a settings field has no part.
    fn help_hosts(key: &str) -> Vec<catalogue::Unit> {
        use catalogue::{Unit, UnitKind};
        if key == "overview.circuit_help" {
            return help_hosts("help.circuit.5003");
        }
        if key == "help.pool_flow" { return help_hosts("help.circuit.1001"); }
        if key == "help.pool_return" { return help_hosts("help.circuit.1002"); }
        // the help of the card «Stromnetz» names datapoints of the controller
        if key == "help.overview.grid" {
            return vec![Unit::Controller];
        }
        let mut parts = key.split('.');
        let (Some("help"), Some(kind), Some(number), None) = (parts.next(), parts.next(), parts.next(), parts.next()) else {
            return Vec::new();
        };
        let Ok(id) = number.parse::<u32>() else { return Vec::new() };
        let kind = match kind {
            "controller" => UnitKind::Controller,
            "circuit" => UnitKind::Circuit,
            "heating_buffer" => UnitKind::HeatingBuffer,
            "hot_water" => UnitKind::HotWater,
            "cooling_buffer" => UnitKind::CoolingBuffer,
            "circulation" => UnitKind::Circulation,
            "heat_pump" => UnitKind::HeatPump,
            _ => return Vec::new(),
        };
        Catalogue::embedded()
            .datapoints
            .iter()
            .filter(|dp| dp.id == id)
            .flat_map(|dp| {
                let subsystem = dp.subsystem;
                dp.instance_range().map(move |instance| subsystem.map_or(Unit::Controller, |s| Unit::sub(s, instance)))
            })
            .filter(|unit| unit.kind() == kind)
            .collect()
    }

    #[test]
    fn every_datapoint_a_help_text_names_exists_on_every_part_it_stands_on() {
        // a datapoint the part lacks would stand as its bare number, and a help without a part
        // (a settings field) has no part whose datapoints it could name
        let catalogue = Catalogue::embedded();
        for key in table(Lang::De).keys().filter(|key| key.starts_with("help.") || key.as_str() == "overview.circuit_help") {
            let tokens = |lang: Lang| {
                let mut found: Vec<Inline> = inlines(&table(lang)[key]).into_iter().filter(|piece| !matches!(piece, Inline::Text(_))).collect();
                found.sort_by_key(|piece| format!("{piece:?}"));
                found
            };
            let de = tokens(Lang::De);
            for lang in Lang::ALL {
                assert_eq!(tokens(lang), de, "{lang:?} {key}: the links and names of the German text");
            }
            let ids: Vec<u32> = de
                .iter()
                .filter_map(|piece| match piece {
                    Inline::Datapoint(id) => Some(*id),
                    _ => None,
                })
                .collect();
            let hosts = help_hosts(key);
            assert!(ids.is_empty() || !hosts.is_empty(), "{key} names the datapoints {ids:?} but stands on no part");
            for unit in hosts {
                for id in &ids {
                    assert!(catalogue.find(unit, *id).is_some(), "{key}: {id} is no datapoint of {unit:?}");
                }
            }
        }
    }

    #[test]
    fn every_token_of_a_help_text_is_a_link() {
        for lang in Lang::ALL {
            for (key, value) in table(lang) {
                let left: Vec<String> = inlines(value)
                    .into_iter()
                    .filter_map(|piece| match piece {
                        Inline::Text(text) if text.contains("[[") => Some(text),
                        _ => None,
                    })
                    .collect();
                assert!(left.is_empty(), "{lang:?} {key}: a token that is no link: {left:?}");
            }
        }
    }

    #[test]
    fn every_help_text_has_a_block_and_no_empty_one() {
        for lang in Lang::ALL {
            for (key, value) in table(lang).iter().filter(|(key, _)| key.starts_with("help.") || key.as_str() == "overview.circuit_help") {
                let found = blocks(value);
                assert!(!found.is_empty(), "{lang:?} {key} has no block");
                for block in found {
                    match block {
                        Block::Paragraph(text) => assert!(!text.is_empty(), "{lang:?} {key}"),
                        Block::List(items) => assert!(items.iter().all(|i| !i.is_empty()), "{lang:?} {key}"),
                    }
                }
            }
        }
    }

    #[test]
    fn every_language_has_the_same_keys_and_no_empty_text() {
        let de: BTreeSet<&String> = DE.keys().collect();
        for lang in Lang::ALL {
            let keys: BTreeSet<&String> = table(lang).keys().collect();
            assert_eq!(de.difference(&keys).collect::<Vec<_>>(), Vec::<&&String>::new(), "missing in {lang:?}");
            assert_eq!(keys.difference(&de).collect::<Vec<_>>(), Vec::<&&String>::new(), "only in {lang:?}");
            for (key, value) in table(lang) {
                assert!(!value.trim().is_empty(), "{lang:?} {key} is empty");
            }
        }
    }

    #[test]
    fn placeholders_match() {
        for lang in Lang::ALL {
            for (key, value) in DE.iter() {
                assert_eq!(placeholders(value), placeholders(&table(lang)[key]), "{lang:?} {key}");
            }
        }
    }

    #[test]
    fn no_sharp_s_in_any_language() {
        for lang in Lang::ALL {
            for (key, value) in table(lang) {
                assert!(!value.contains('ß'), "{lang:?} {key}: {value}");
            }
        }
    }

    /// Whether `word` stands in `text` with no letter or digit touching it; a word that ends in a
    /// point needs the boundary only before it.
    fn whole_word(text: &str, word: &str) -> bool {
        let continues = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
        text.match_indices(word).any(|(at, _)| {
            let after = text[at + word.len()..].chars().next();
            !continues(text[..at].chars().next_back()) && (word.ends_with('.') || !continues(after))
        })
    }

    /// The texts of the interface, without the glossary itself.
    fn shown(lang: Lang) -> impl Iterator<Item = (&'static String, &'static String)> {
        table(lang).iter().filter(|(key, _)| !key.starts_with("abbr."))
    }

    #[test]
    fn f11_every_abbreviation_of_the_glossary_stands_in_a_text_and_has_an_expansion() {
        let words = abbreviations();
        assert!(!words.is_empty(), "no key abbr.<word>");
        for word in &words {
            assert!(!word.is_empty() && !word.contains(char::is_whitespace), "abbr.{word}: the word is one word");
            assert!(Lang::ALL.iter().any(|lang| shown(*lang).any(|(_, value)| whole_word(value, word))), "abbr.{word}: no text shows {word}");
            for lang in Lang::ALL {
                let expansion = &table(lang)[&format!("abbr.{word}")];
                assert_ne!(expansion, word, "{lang:?} abbr.{word} repeats the abbreviation");
                assert!(!expansion.contains('{') && !expansion.contains("[["), "{lang:?} abbr.{word}: {expansion}");
            }
        }
        assert!(whole_word("EVU-Sperre", "EVU") && !whole_word("MEVU", "EVU") && !whole_word("EVUX", "EVU") && whole_word("Vorlauf Max.", "Max."));
    }

    #[test]
    fn f11_every_word_of_capitals_a_text_shows_is_in_the_glossary() {
        // capitals that are no abbreviation: a model name and the German words «Soll» and «Ist»;
        // «Bus», which the document names of the datapoints write in capitals; and product codes
        // of the utilities whose expansion no tariff sheet names
        let not_glossary = ["OERTLI", "SI", "GEO", "PRO", "SOLL", "IST", "BUS", "GR", "NNA", "NNB", "ES"];
        let words = abbreviations();
        let mut missing: BTreeSet<String> = BTreeSet::new();
        for lang in Lang::ALL {
            for (_, value) in shown(lang) {
                // a setting such as `OIDC_ADMIN_GROUP` is one identifier, no row of abbreviations
                for token in value.split(|c: char| !(c.is_alphanumeric() || c == '_')).filter(|t| !t.contains('_')) {
                    let capitals = token.chars().count() >= 2 && token.chars().all(|c| c.is_alphabetic() && c.is_uppercase());
                    if capitals && !words.iter().any(|w| w == token) && !not_glossary.contains(&token) {
                        missing.insert(format!("{lang:?} {token}"));
                    }
                }
            }
        }
        assert!(missing.is_empty(), "abbreviations without a key abbr.<word>: {missing:?}");
    }

    #[test]
    fn interface_texts_differ_between_languages() {
        // proper names and the document's own labels may be equal; interface texts may not
        let allowed = [
            "app.title",
            "unit.kw",
            "unit.hours_short",
            "nav.system",
            "ui.nav.menu",
            // the names of the display levels, «Status», and an amount with its unit
            "ui.level.standard",
            "ui.level.expert",
            "ui.status.short",
            "overview.chf",
            "short.maximum",
            "system.title",
            "field.hardware",
            "field.firmware",
            "operating.variable_is",
            "login.password",
            "table.address",
            "system.versions",
            "system.instance",
            "value.false",
            "energy.unit_kwh",
            "energy.unit_chf",
            "energy.percent",
            // the share «< 1%» and «> 99%» is a sign and a number in German and Italian
            "energy.percent_below",
            "energy.percent_above",
            // «Tarif» is the same word in German and French
            "energy.field_template_tariff",
            // the actor the service names for a change outside this interface
            "changes.outside",
            // the expansion of the abbreviation of a company or a place is its proper name in every
            // language, and «Max.» and «Min.» expand to the same word in English and French
            "abbr.AIL",
            "abbr.CKW",
            "abbr.IWB",
            "abbr.SIG",
            "abbr.ewz",
            "abbr.St.",
            "abbr.Max.",
            "abbr.Min.",
        ];
        for (i, a) in Lang::ALL.iter().enumerate() {
            for b in &Lang::ALL[i + 1..] {
                let same: Vec<&String> = table(*a)
                    .iter()
                    .filter(|(key, _)| !key.starts_with("dp:") && !key.starts_with("opt:"))
                    .filter(|(key, value)| table(*b)[*key] == **value && value.chars().any(char::is_alphabetic))
                    .map(|(key, _)| key)
                    .filter(|key| !allowed.contains(&key.as_str()))
                    // Shared notation is valid only with its actual symbol or standard format name.
                    .filter(|key| !matches!((key.as_str(), table(*a)[*key].as_str()),
                        ("overview.minimum", "Min.") | ("overview.maximum", "Max.") |
                        ("overview.day_short", "24 h") | ("system.export.json", "JSON")))
                    .collect();
                assert!(same.is_empty(), "same text in {a:?} and {b:?}: {same:?}");
            }
        }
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
    fn labels_the_device_documents_in_english_are_translated() {
        for label in ["None", "Off", "Forced", "BUS cooling", "BUS heating", "No BUS demand"] {
            for lang in [Lang::De, Lang::Fr, Lang::It] {
                assert_ne!(option(lang, label), label, "{lang:?} shows the raw label {label}");
            }
        }
        assert_ne!(option(Lang::En, "None"), "None");
    }

    #[test]
    fn format_replaces_placeholders() {
        assert_eq!(placeholders("a {x} b {y}"), vec!["x", "y"]);
        assert!(format(Lang::De, "error.device_timeout", &[("seconds", "10".into())]).contains("10"));
        assert_eq!(Lang::parse("de-CH"), Some(Lang::De));
        assert_eq!(Lang::parse("en-US"), Some(Lang::En));
        assert_eq!(Lang::parse("fr-CH"), Some(Lang::Fr));
        assert_eq!(Lang::parse("it-CH"), Some(Lang::It));
        assert_eq!(Lang::parse("nl"), None);
        assert_eq!(text(Lang::De, "no.such.key"), "⟦no.such.key⟧");
    }

    #[test]
    fn a_typed_number_takes_either_minus_and_either_decimal_mark() {
        assert_eq!(parse_number("-2.5"), Some(-2.5));
        assert_eq!(parse_number("−2.5"), Some(-2.5));
        assert_eq!(parse_number(" −2,5 "), Some(-2.5));
        assert_eq!(parse_number("21"), Some(21.0));
        assert_eq!(parse_number("1’254.5"), Some(1254.5));
        assert_eq!(parse_number("1\u{202f}254,5"), Some(1254.5));
        assert_eq!(parse_number(""), None);
        assert_eq!(parse_number("abc"), None);
        assert_eq!(parse_number("NaN"), None);
        assert_eq!(parse_number("inf"), None);
        assert_eq!(parse_number("2-3"), None);
    }

    #[test]
    fn values_without_a_datapoint_read_as_plain_values() {
        use serde_json::json;
        assert_eq!(plain_value(Lang::De, &json!(20.0)), "20");
        assert_eq!(plain_value(Lang::De, &json!(21.5)), "21.5");
        assert_eq!(plain_value(Lang::De, &json!(-0.25)), "−0.25");
        assert_eq!(plain_value(Lang::De, &json!(1254)), "1’254");
        assert_eq!(plain_value(Lang::En, &json!(1254)), "1,254");
        assert_eq!(plain_value(Lang::It, &json!(1254)), "1’254");
        assert_eq!(plain_value(Lang::Fr, &json!(1254)), "1\u{202f}254");
        assert_eq!(plain_value(Lang::Fr, &json!(-0.25)), "−0,25");
        assert_eq!(plain_value(Lang::It, &json!(21.5)), "21.5");
        assert_eq!(plain_value(Lang::De, &json!(true)), text(Lang::De, "value.true"));
        assert_eq!(plain_value(Lang::De, &json!("60s")), "60s");
        assert_eq!(plain_value(Lang::De, &serde_json::Value::Null), "unbekannt");
        for value in [json!(20.0), json!(true), json!("x"), json!(null), json!([1, 2])] {
            let text = plain_value(Lang::De, &value);
            assert!(!text.contains("Some(") && !text.contains("Number(") && !text.contains("String("), "{text}");
        }
    }
}
