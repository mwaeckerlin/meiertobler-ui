//! The small actions beside a value: a symbol in the colour of the quiet text, a tip that names
//! the action on hover and on keyboard focus, and an accessible name that names the action and
//! the thing it acts on. The symbols are inline SVG with the paths of the Lucide icons «pencil»
//! and «history» (ISC licence).

use crate::icons::{Icon, icon};
use crate::text::{t, tf};
use leptos::html;
use leptos::prelude::*;
use std::cell::Cell;

/// The symbol of an action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Symbol {
    /// The pencil of «Bearbeiten».
    Pencil,
    /// The clock with the arrow back of «Verlauf».
    History,
}

fn drawing(symbol: Symbol) -> AnyView {
    icon(match symbol {
        Symbol::Pencil => Icon::Edit,
        Symbol::History => Icon::Changes,
    })
}

thread_local! {
    static NEXT: Cell<u64> = const { Cell::new(0) };
}

/// A new id for the tip of an action, unique on the page.
fn tip_id() -> String {
    NEXT.with(|n| {
        n.set(n.get() + 1);
        format!("action-tip-{}", n.get())
    })
}

/// A button beside a value. `label` is its accessible name; `tip` the text it shows on hover and
/// on keyboard focus, which assistive technology reads as its description; `expanded` whether
/// what it opens is open; `action` its `data-action`; `anchor` the reference a popover at the
/// button hangs at.
#[component]
pub fn ActionButton(
    symbol: Symbol,
    action: &'static str,
    label: Signal<String>,
    tip: Signal<String>,
    expanded: Signal<bool>,
    on_click: Callback<()>,
    #[prop(optional)] anchor: Option<NodeRef<html::Button>>,
    #[prop(optional)] disabled: Option<Signal<bool>>,
) -> impl IntoView {
    let anchor = anchor.unwrap_or_else(NodeRef::new);
    let id = tip_id();
    let described = id.clone();
    view! {
        <button
            type="button"
            class="action"
            data-action=action
            node_ref=anchor
            disabled=move || disabled.is_some_and(|signal| signal.get())
            aria-label=move || label.get()
            aria-describedby=described
            aria-expanded=move || expanded.get().to_string()
            on:click=move |_| on_click.run(())
        >
            {drawing(symbol)}
            <span class="tip" id=id>{move || tip.get()}</span>
        </button>
    }
}

/// Opens the editor beside a value, or shows the required display level.
#[component]
pub fn EditValueButton(
    name: Signal<String>,
    expanded: Signal<bool>,
    on_click: Callback<()>,
    #[prop(optional)] tip: Option<Signal<String>>,
    #[prop(optional)] anchor: Option<NodeRef<html::Button>>,
    #[prop(optional)] disabled: Signal<bool>,
) -> impl IntoView {
    let label = Signal::derive(move || tf("row.edit", &[("name", name.get())]));
    let tip = tip.unwrap_or_else(|| Signal::derive(|| t("row.edit_tip")));
    let anchor = anchor.unwrap_or_else(NodeRef::new);
    view! {
        <ActionButton symbol=Symbol::Pencil action="edit" label=label tip=tip expanded=expanded
            on_click=on_click anchor=anchor disabled=disabled />
    }
}

/// A link beside a value, with the same symbol, tip and name as `ActionButton`.
#[component]
pub fn ActionLink(symbol: Symbol, action: &'static str, href: String, label: Signal<String>, tip: Signal<String>) -> impl IntoView {
    let id = tip_id();
    let described = id.clone();
    view! {
        <a class="action" data-action=action href=href aria-label=move || label.get() aria-describedby=described>
            {drawing(symbol)}
            <span class="tip" id=id>{move || tip.get()}</span>
        </a>
    }
}
