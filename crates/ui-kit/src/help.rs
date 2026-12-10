//! The help of a name: an (i) button and a popover with the name and its text. A help text is
//! plain text: an empty line ends a block, a line that starts with «- » is an item of a list, and
//! `[[kind:value]]` is a link the application resolves (`HelpLinks`).

use crate::popover::Popover;
use crate::text::{abbreviated, t, tf};
use leptos::prelude::*;
use std::sync::Arc;

/// Places the help trigger inside the caption while keeping the popover outside it.
pub type HelpCaption = Callback<AnyView, AnyView>;

/// The last word and the help button share one inline box. The rest of the caption can wrap.
pub fn attach_help(
    label: Signal<String>,
    trigger: AnyView,
    piece: impl Fn(&str) -> AnyView + Clone + Send + Sync + 'static,
) -> AnyView {
    let parts = Memo::new(move |_| {
        let label = label.get();
        let label = label.trim_end();
        let split = label.char_indices().rev().find(|(_, ch)| ch.is_whitespace())
            .map_or(0, |(index, ch)| index + ch.len_utf8());
        (label[..split].to_owned(), label[split..].to_owned())
    });
    let leading = piece.clone();
    view! {
        {move || parts.with(|(head, _)| (!head.is_empty()).then(|| leading(head)))}
        <span class="help-attachment">
            <span class="help-tail">{move || parts.with(|(_, tail)| piece(tail))}</span>
            {trigger}
        </span>
    }.into_any()
}

pub fn label_with_help(label: Signal<String>, trigger: AnyView) -> AnyView {
    attach_help(label, trigger, |text| text.to_owned().into_any())
}

/// A block of a help text: a paragraph, or the items of a list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Block {
    Paragraph(String),
    List(Vec<String>),
}

/// The blocks of a help text; a text without line breaks is one paragraph.
pub fn blocks(text: &str) -> Vec<Block> {
    let mut out = Vec::new();
    let mut paragraph: Vec<&str> = Vec::new();
    let mut items: Vec<String> = Vec::new();
    let flush_paragraph = |paragraph: &mut Vec<&str>, out: &mut Vec<Block>| {
        if !paragraph.is_empty() {
            out.push(Block::Paragraph(paragraph.join(" ")));
            paragraph.clear();
        }
    };
    let flush_items = |items: &mut Vec<String>, out: &mut Vec<Block>| {
        if !items.is_empty() {
            out.push(Block::List(std::mem::take(items)));
        }
    };
    for line in text.lines().map(str::trim) {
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

/// A piece of a block: text, or a link token `[[kind:value]]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Inline {
    Text(String),
    Link { kind: String, value: String },
}

/// The pieces of a block; a `[[` without a closing `]]` or without a colon stays text.
pub fn inlines(text: &str) -> Vec<Inline> {
    let mut out: Vec<Inline> = Vec::new();
    let push_text = |out: &mut Vec<Inline>, text: &str| {
        if text.is_empty() {
            return;
        }
        match out.last_mut() {
            Some(Inline::Text(last)) => last.push_str(text),
            _ => out.push(Inline::Text(text.to_owned())),
        }
    };
    let mut rest = text;
    while let Some(start) = rest.find("[[") {
        push_text(&mut out, &rest[..start]);
        let after = &rest[start + 2..];
        let token = after.find("]]").and_then(|end| after[..end].split_once(':').map(|(k, v)| (k.to_owned(), v.to_owned(), end)));
        match token {
            Some((kind, value, end)) if !kind.is_empty() && !value.is_empty() => {
                out.push(Inline::Link { kind, value });
                rest = &after[end + 2..];
            }
            _ => {
                push_text(&mut out, "[[");
                rest = after;
            }
        }
    }
    push_text(&mut out, rest);
    out
}

/// The application's resolution of the link tokens of its help texts. `close` closes the help,
/// for a link that leads elsewhere.
pub trait HelpLinks: Send + Sync + 'static {
    /// The link a token stands for; `None` where it leads nowhere here.
    fn link(&self, kind: &str, value: &str, close: Callback<()>) -> Option<AnyView>;
    /// The text of a token the application knows but shows without a link, such as the name of a
    /// datapoint that cannot be written. `None`, the default, marks a token the application does
    /// not know: it stays as written, `[[kind:value]]`.
    fn text(&self, _kind: &str, _value: &str) -> Option<String> {
        None
    }
}

/// A token as it stands in the text.
fn verbatim(kind: &str, value: &str) -> String {
    format!("[[{kind}:{value}]]")
}

fn pieces(text: &str, links: &Option<Arc<dyn HelpLinks>>, close: Callback<()>) -> AnyView {
    inlines(text)
        .into_iter()
        .map(|piece| match piece {
            Inline::Text(text) => abbreviated(&text),
            Inline::Link { kind, value } => match links {
                Some(links) => links.link(&kind, &value, close).unwrap_or_else(|| match links.text(&kind, &value) {
                    Some(text) => abbreviated(&text),
                    None => {
                        let text = verbatim(&kind, &value);
                        view! { {text} }.into_any()
                    }
                }),
                None => {
                    let text = verbatim(&kind, &value);
                    view! { {text} }.into_any()
                }
            },
        })
        .collect_view()
        .into_any()
}

/// The mark of the first block «Mehr dazu» reveals; it takes the focus from the button, which goes.
const CONTINUED: &str = "data-help-continued";

/// A help text as its blocks; `brief` shows the first block and the button «Mehr dazu».
fn help_blocks(text: &str, links: &Option<Arc<dyn HelpLinks>>, close: Callback<()>, brief: bool, more: RwSignal<bool>) -> AnyView {
    let all = blocks(text);
    let expanded = more.get();
    let shown = if brief && !expanded { all.iter().take(1).cloned().collect() } else { all.clone() };
    let rest = brief && !expanded && all.len() > 1;
    let views = shown
        .into_iter()
        .enumerate()
        .map(|(index, block)| {
            // after «Mehr dazu», the second block is where the keyboard goes on reading
            let continued = (brief && expanded && index == 1).then_some("true");
            let focusable = continued.map(|_| "-1");
            match block {
                Block::Paragraph(text) => view! { <p data-help-continued=continued tabindex=focusable>{pieces(&text, links, close)}</p> }.into_any(),
                Block::List(items) => view! {
                    <ul data-help-continued=continued tabindex=focusable>{items.into_iter().map(|item| view! { <li>{pieces(&item, links, close)}</li> }).collect_view()}</ul>
                }
                .into_any(),
            }
        })
        .collect_view();
    let expand = move |ev: leptos::ev::MouseEvent| {
        use wasm_bindgen::JsCast;
        let panel = ev.target().and_then(|t| t.dyn_into::<web_sys::Element>().ok()).and_then(|e| e.closest(".popover").ok().flatten());
        more.set(true);
        request_animation_frame(move || {
            let target = panel
                .and_then(|p| p.query_selector(&format!("[{CONTINUED}]")).ok().flatten())
                .and_then(|e| e.dyn_into::<web_sys::HtmlElement>().ok());
            if let Some(target) = target {
                let _ = target.focus();
            }
        });
    };
    view! {
        {views}
        {rest.then(|| view! { <p><button type="button" class="more" on:click=expand>{t("ui.help.more")}</button></p> })}
    }
    .into_any()
}

/// The (i) button of a name and the popover with the name and its help text. `brief` shows the
/// first block until the user asks for more; `facts` are lines that follow the text.
#[component]
pub fn Help(
    name: Signal<String>,
    text: Signal<String>,
    #[prop(optional)] links: Option<Arc<dyn HelpLinks>>,
    #[prop(optional, into)] brief: Signal<bool>,
    #[prop(optional, into)] facts: Signal<Vec<String>>,
    #[prop(optional_no_strip)] caption: Option<HelpCaption>,
) -> impl IntoView {
    let button = NodeRef::<leptos::html::Button>::new();
    let open = RwSignal::new(false);
    let more = RwSignal::new(false);
    let close = Callback::new(move |_: ()| open.set(false));
    let title = Signal::derive(move || tf("ui.popover.help_for", &[("name", name.get())]));
    let links = StoredValue::new(links);
    let trigger = view! {
        <button
            type="button"
            class="help"
            node_ref=button
            aria-expanded=move || open.get().to_string()
            aria-label=move || title.get()
            on:click=move |_| {
                more.set(false);
                open.update(|o| *o = !*o)
            }
        ></button>
    }.into_any();
    let trigger = match caption {
        Some(caption) => caption.run(trigger),
        None => trigger,
    };
    view! {
        {trigger}
        <Popover anchor=button open=open.into() on_dismiss=close label=title closable=Signal::derive(|| true)>
            {move || {
                // drawn anew at each opening: a link that no longer leads anywhere becomes text
                open.track();
                let body = links.with_value(|links| help_blocks(&text.get(), links, close, brief.get(), more));
                let lines = facts.get();
                view! {
                    <p class="help-title">{move || abbreviated(&name.get())}</p>
                    <div class="help-text">{body}</div>
                    {(!lines.is_empty()).then(|| view! { <ul class="help-facts">{lines.into_iter().map(|l| view! { <li>{abbreviated(&l)}</li> }).collect_view()}</ul> })}
                }
            }}
        </Popover>
    }
}

#[cfg(test)]
mod tests {
    use super::{Block, Inline, blocks, inlines, verbatim};

    #[test]
    fn f27_a_token_keeps_its_kind_and_value_and_a_broken_one_stays_text() {
        assert_eq!(
            inlines("Siehe [[dp:5004]] und [[page:energy]]."),
            vec![
                Inline::Text("Siehe ".into()),
                Inline::Link { kind: "dp".into(), value: "5004".into() },
                Inline::Text(" und ".into()),
                Inline::Link { kind: "page".into(), value: "energy".into() },
                Inline::Text(".".into()),
            ]
        );
        assert_eq!(inlines("[[ohne Doppelpunkt]] und [[offen"), vec![Inline::Text("[[ohne Doppelpunkt]] und [[offen".into())]);
        assert_eq!(inlines("[[:leer]]"), vec![Inline::Text("[[:leer]]".into())]);
    }

    #[test]
    fn f27_an_unknown_token_is_shown_as_written() {
        assert_eq!(verbatim("other", "x"), "[[other:x]]");
        assert_eq!(verbatim("page", "unknown"), "[[page:unknown]]");
        // what `inlines` takes apart, `verbatim` puts back together
        for text in ["[[other:x]]", "[[page:unknown]]", "[[dp:12a]]"] {
            match inlines(text).as_slice() {
                [Inline::Link { kind, value }] => assert_eq!(verbatim(kind, value), text),
                other => panic!("{text} gave {other:?}"),
            }
        }
    }

    #[test]
    fn f27_a_help_text_has_paragraphs_and_lists() {
        assert_eq!(
            blocks("Erster Satz.\nzweite Zeile.\n\n- eins\n- zwei\nDanach."),
            vec![Block::Paragraph("Erster Satz. zweite Zeile.".into()), Block::List(vec!["eins".into(), "zwei".into()]), Block::Paragraph("Danach.".into())]
        );
    }
}
