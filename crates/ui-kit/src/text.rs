//! The language of the interface and the texts of the kit. The application owns its dictionaries:
//! it installs the languages it offers and the function that looks a key up, and it provides every
//! key of the kit (`ui.…`, listed in README.md) in each of its languages. Its glossary of
//! abbreviations (`install_glossary`) has the expansion of each word under the key `abbr.<word>`.

use leptos::prelude::*;

/// A language the application offers: its code, the locale of `Intl`, and its name written in
/// that language, as the language choice shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Language {
    pub code: &'static str,
    pub locale: &'static str,
    pub name: &'static str,
}

/// Looks up `key` in the dictionary of the language `code` and fills its `{name}` placeholders.
pub type Translate = fn(code: &str, key: &str, args: &[(&str, String)]) -> String;

#[derive(Clone)]
struct Setup {
    languages: Vec<Language>,
    translate: Translate,
    storage_key: &'static str,
}

fn missing(_: &str, key: &str, _: &[(&str, String)]) -> String {
    key.to_owned()
}

thread_local! {
    static SETUP: std::cell::RefCell<Setup> = std::cell::RefCell::new(Setup { languages: Vec::new(), translate: missing, storage_key: "ui-kit.language" });
    static CURRENT: ArcRwSignal<String> = ArcRwSignal::new(String::new());
    static GLOSSARY: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok().flatten()
}

/// Installs the languages and the dictionary lookup, and chooses the language: the one remembered
/// in this browser under `storage_key`, else the first of the browser's list the application
/// offers, else the first of `languages`.
pub fn install(languages: Vec<Language>, translate: Translate, storage_key: &'static str) {
    let offered = |code: &str| {
        let code = code.split(['-', '_']).next().unwrap_or_default().to_ascii_lowercase();
        languages.iter().find(|l| l.code == code).map(|l| l.code)
    };
    let remembered = storage().and_then(|s| s.get_item(storage_key).ok().flatten()).and_then(|c| offered(&c));
    let browser = || {
        let navigator = web_sys::window()?.navigator();
        navigator.languages().iter().filter_map(|value| value.as_string()).chain(navigator.language()).find_map(|code| offered(&code))
    };
    let initial = remembered.or_else(browser).or_else(|| languages.first().map(|l| l.code)).unwrap_or("en");
    SETUP.with(|s| *s.borrow_mut() = Setup { languages: languages.clone(), translate, storage_key });
    apply_language(initial);
}

/// The languages the application offers, in the order of the language choice.
pub fn languages() -> Vec<Language> {
    SETUP.with(|s| s.borrow().languages.clone())
}

/// The code of the current language; a view that reads it follows a change.
pub fn language() -> String {
    CURRENT.with(|c| c.get())
}

pub fn language_untracked() -> String {
    CURRENT.with(|c| c.get_untracked())
}

/// The `Intl` locale of the current language.
pub fn locale() -> &'static str {
    let code = language();
    languages().into_iter().find(|l| l.code == code).map_or("en", |l| l.locale)
}

/// Switches the language, remembers it in this browser and marks the document with it.
pub fn set_language(code: &str) {
    let key = SETUP.with(|s| s.borrow().storage_key);
    if let Some(s) = storage() {
        let _ = s.set_item(key, code);
    }
    apply_language(code);
}

fn apply_language(code: &str) {
    if let Some(root) = web_sys::window().and_then(|w| w.document()).and_then(|d| d.document_element()) {
        let _ = root.set_attribute("lang", code);
    }
    CURRENT.with(|c| c.set(code.to_owned()));
}

/// The text of `key` in the current language.
pub fn t(key: &str) -> String {
    tf(key, &[])
}

/// The text of `key` in the current language with its placeholders filled.
pub fn tf(key: &str, args: &[(&str, String)]) -> String {
    let code = language();
    let translate = SETUP.with(|s| s.borrow().translate);
    translate(&code, key, args)
}

/// Installs the abbreviations the interface writes out on hover, as they stand in the texts, such
/// as `EVU` or `Max.`; the dictionaries hold the expansion of each under `abbr.<word>`.
pub fn install_glossary<W: Into<String>>(words: impl IntoIterator<Item = W>) {
    let mut words: Vec<String> = words.into_iter().map(Into::into).filter(|w| !w.trim().is_empty()).collect();
    words.sort();
    words.dedup();
    GLOSSARY.with(|g| *g.borrow_mut() = words);
}

/// The installed abbreviations.
pub fn glossary() -> Vec<String> {
    GLOSSARY.with(|g| g.borrow().clone())
}

/// The expansion of an abbreviation of the glossary in the current language.
pub fn expansion(word: &str) -> String {
    t(&format!("abbr.{word}"))
}

/// A piece of a text: plain text, or an abbreviation of the glossary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Piece {
    Text(String),
    Abbr(String),
}

/// A letter, a digit or `_`: a character that continues a word.
fn continues_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The pieces of `text` with every word of `words` that stands as a whole word: no letter or digit
/// touches it on either side, so «EVU-Sperre» holds `EVU` and «MEVU» holds none. A word that ends
/// in a point, such as `Max.`, needs a boundary only before it. A link token `[[kind:value]]` and
/// an address that starts with `http://`, `https://` or `www.` stay text. Where two words start at
/// one place, the longer one counts.
pub fn abbreviations<W: AsRef<str>>(text: &str, words: &[W]) -> Vec<Piece> {
    let mut out = Vec::new();
    let mut plain = String::new();
    let mut at = 0;
    while let Some(c) = text[at..].chars().next() {
        let rest = &text[at..];
        // a link token or an address up to its end
        let skip = if rest.starts_with("[[") {
            rest[2..].find("]]").map(|end| end + 4)
        } else if ["http://", "https://", "www."].iter().any(|p| rest.starts_with(*p)) {
            Some(rest.find(char::is_whitespace).unwrap_or(rest.len()))
        } else {
            None
        };
        if let Some(length) = skip {
            plain.push_str(&rest[..length]);
            at += length;
            continue;
        }
        let free_before = !text[..at].chars().next_back().is_some_and(continues_word);
        let found = words
            .iter()
            .map(AsRef::<str>::as_ref)
            .filter(|w| free_before && !w.is_empty() && rest.starts_with(*w))
            .filter(|w| !w.chars().next_back().is_some_and(continues_word) || !rest[w.len()..].chars().next().is_some_and(continues_word))
            .max_by_key(|w| w.len());
        match found {
            Some(word) => {
                if !plain.is_empty() {
                    out.push(Piece::Text(std::mem::take(&mut plain)));
                }
                out.push(Piece::Abbr(word.to_owned()));
                at += word.len();
            }
            None => {
                plain.push(c);
                at += c.len_utf8();
            }
        }
    }
    if !plain.is_empty() {
        out.push(Piece::Text(plain));
    }
    out
}

/// `text` as text, with each abbreviation of the glossary as `<abbr title="expansion">`; the
/// expansion follows the language.
pub fn abbreviated(text: &str) -> AnyView {
    render_pieces(GLOSSARY.with(|g| abbreviations(text, g.borrow().as_slice())))
}

fn render_pieces(pieces: Vec<Piece>) -> AnyView {
    pieces.into_iter()
        .map(|piece| match piece {
            Piece::Text(text) => view! { {text} }.into_any(),
            Piece::Abbr(word) => {
                let shown = word.clone();
                view! { <abbr title=move || expansion(&word)>{shown}</abbr> }.into_any()
            }
        })
        .collect_view()
        .into_any()
}

fn definitions(pieces: &[Piece]) -> Vec<(&str, String)> {
    let mut terms: Vec<(&str, String)> = Vec::new();
    for piece in pieces {
        if let Piece::Abbr(word) = piece {
            if !terms.iter().any(|(seen, _)| *seen == word.as_str()) {
                terms.push((word, expansion(word)));
            }
        }
    }
    terms
}

/// Shows the original label and its abbreviation definitions.
pub fn table_label(text: &str) -> AnyView {
    let text = text.to_owned();
    label_with_definitions(Signal::derive(move || text.clone()), false, None, None, None, String::new())
}

pub(crate) fn editable_table_label(text: Signal<String>, key: String, suffix: String) -> AnyView {
    label_with_definitions(text, false, None, None, Some(key), suffix)
}

/// Datapoint rows reveal the definitions when the reader taps or focuses the name.
pub fn datapoint_label(text: Signal<String>, number: Signal<Option<u32>>) -> AnyView {
    label_with_definitions(text, true, Some(number), None, None, String::new())
}

pub fn datapoint_label_with_help(text: Signal<String>, number: Signal<Option<u32>>, trigger: AnyView) -> AnyView {
    label_with_definitions(text, true, Some(number), Some(trigger), None, String::new())
}

pub fn editable_datapoint_label(text: Signal<String>, number: Signal<Option<u32>>, trigger: Option<AnyView>, key: String) -> AnyView {
    label_with_definitions(text, false, Some(number), trigger, Some(key), String::new())
}

fn label_with_definitions(text: Signal<String>, focusable: bool, number: Option<Signal<Option<u32>>>, trigger: Option<AnyView>, key: Option<String>, suffix: String) -> AnyView {
    let has_attachment = number.is_some() || trigger.is_some();
    let notes = Memo::new(move |_| text.with(|text| {
        let pieces = GLOSSARY.with(|g| abbreviations(text, g.borrow().as_slice()));
        let label = text.to_lowercase();
        definitions(&pieces).into_iter()
            .filter(|(_, meaning)| !label.contains(&meaning.to_lowercase()))
            .map(|(word, meaning)| format!("{word} = {meaning}"))
            .collect::<Vec<_>>()
    }));
    let number = move || number.and_then(|number| number.get()).map(|id| view! { <small class="id">{id}</small> });
    let name = match (key, trigger) {
        (Some(label_key), trigger) => view! {
            <span class="editable-point-name">
                <crate::board::EditableLabel value=text label_key=label_key />
                {has_attachment.then(|| view! { <span class="help-attachment">{number}{trigger}</span> })}
            </span>
        }.into_any(),
        (None, Some(trigger)) => crate::help::attach_help(text, view! { {number}{trigger} }.into_any(), abbreviated),
        (None, None) => view! { {move || text.with(|text| abbreviated(text))}{number} }.into_any(),
    };
    view! {
        <span class="name" tabindex=move || (focusable && notes.with(|notes| !notes.is_empty())).then_some("0")>{name}{suffix}</span>
        {move || notes.with(|notes| (!notes.is_empty()).then(|| view! { <small class="abbr-definitions">{notes.join(" · ")}</small> }))}
    }.into_any()
}

/// The expansions of the abbreviations of the glossary in `text`, each once, as «EVU:
/// Energieversorgungsunternehmen»; `None` without one. SVG has no `<abbr>`: a drawing gives its
/// text a `<title>` with this.
pub fn abbr_title(text: &str) -> Option<String> {
    let pieces = GLOSSARY.with(|g| abbreviations(text, g.borrow().as_slice()));
    let terms = definitions(&pieces);
    (!terms.is_empty()).then(|| terms.into_iter().map(|(word, meaning)| format!("{word}: {meaning}")).collect::<Vec<_>>().join("; "))
}

#[cfg(test)]
mod tests {
    use super::{Piece, abbreviations};

    const WORDS: [&str; 4] = ["EVU", "COP", "Max.", "WP"];

    fn text(s: &str) -> Piece {
        Piece::Text(s.to_owned())
    }

    fn abbr(s: &str) -> Piece {
        Piece::Abbr(s.to_owned())
    }

    #[test]
    fn f11_a_whole_word_of_the_glossary_is_an_abbreviation() {
        assert_eq!(abbreviations("EVU-Sperre Status", &WORDS), vec![abbr("EVU"), text("-Sperre Status")]);
        assert_eq!(abbreviations("EVU", &WORDS), vec![abbr("EVU")]);
        assert_eq!(abbreviations("«Aus WP» bedeutet", &WORDS), vec![text("«Aus "), abbr("WP"), text("» bedeutet")]);
    }

    #[test]
    fn f11_a_word_inside_a_longer_word_stays_text() {
        for plain in ["EVUX", "MEVU", "EVU2", "_EVU", "EVU_", "COPS", "aWP", "WPs"] {
            assert_eq!(abbreviations(plain, &WORDS), vec![text(plain)], "{plain}");
        }
        assert_eq!(abbreviations("", &WORDS), Vec::<Piece>::new());
        assert_eq!(abbreviations("EVU", &[] as &[&str]), vec![text("EVU")]);
    }

    #[test]
    fn f11_two_abbreviations_in_one_text_and_a_word_with_a_point() {
        assert_eq!(
            abbreviations("Die EVU sperrt die WP; COP 3.", &WORDS),
            vec![text("Die "), abbr("EVU"), text(" sperrt die "), abbr("WP"), text("; "), abbr("COP"), text(" 3.")]
        );
        assert_eq!(abbreviations("Vorlauf Max.", &WORDS), vec![text("Vorlauf "), abbr("Max.")]);
        assert_eq!(abbreviations("Vorlauf Max. normal", &WORDS), vec![text("Vorlauf "), abbr("Max."), text(" normal")]);
        // without its point it is another word
        assert_eq!(abbreviations("Max Muster", &WORDS), vec![text("Max Muster")]);
    }

    #[test]
    fn f11_a_link_token_and_an_address_stay_untouched() {
        assert_eq!(abbreviations("[[dp:5004]]", &["dp", "5004"]), vec![text("[[dp:5004]]")]);
        assert_eq!(abbreviations("Siehe [[dp:EVU]] und EVU.", &WORDS), vec![text("Siehe [[dp:EVU]] und "), abbr("EVU"), text(".")]);
        assert_eq!(abbreviations("https://example.org/EVU EVU", &WORDS), vec![text("https://example.org/EVU "), abbr("EVU")]);
        // an open token is text, and what follows it is read as usual
        assert_eq!(abbreviations("[[dp EVU", &WORDS), vec![text("[[dp "), abbr("EVU")]);
    }

    #[test]
    fn f11_the_longer_of_two_words_at_one_place_counts() {
        assert_eq!(abbreviations("WPX und WP", &["WP", "WPX"]), vec![abbr("WPX"), text(" und "), abbr("WP")]);
    }
}
