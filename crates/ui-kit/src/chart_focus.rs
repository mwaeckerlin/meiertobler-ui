//! Preserve a chart control across the DOM replacement caused by a fresh reading.
use leptos::prelude::request_animation_frame;
use std::cell::{Cell, RefCell};
use wasm_bindgen::{closure::Closure, JsCast};
use web_sys::{Element, HtmlElement, MutationObserver, MutationObserverInit};

#[derive(Clone)]
struct Focused {
    previous: Element,
    card: String,
    control: String,
    reading: Option<f64>,
    series: Option<String>,
}

thread_local! {
    // Kept only from the data change until the next paint.
    static FOCUS: RefCell<Option<Focused>> = const { RefCell::new(None) };
    static RESTORING: Cell<bool> = const { Cell::new(false) };
}

fn control_key(element: &Element) -> Option<String> {
    if let Some(key) = element.get_attribute("data-inspector") { return Some(format!("reading/{key}")); }
    if element.has_attribute("data-chart-menu") { return Some("options".into()); }
    element.closest(".chart-options").ok().flatten()?;
    for key in ["data-chart-table", "data-chart-download", "data-chart-table-content", "data-panel-close"] {
        if element.has_attribute(key) { return Some(key.to_owned()); }
    }
    if let Some(action) = element.get_attribute("data-board-action") { return Some(format!("card/{action}")); }
    if let Some(key) = element.closest("[data-series]").ok().flatten().and_then(|row| row.get_attribute("data-series")) {
        return Some(format!("series/{key}"));
    }
    if element.tag_name() == "BUTTON" {
        return element.get_attribute("data-chart-focus").or_else(|| element.text_content()).map(|name| format!("action/{name}"));
    }
    None
}

/// Save the actual focused control before the old chart disappears. A mouse position by
/// itself never moves keyboard focus into a chart.
pub fn before_update() {
    let Some(document) = web_sys::window().and_then(|w| w.document()) else { return };
    let Some(previous) = document.active_element() else { return };
    let Some(control) = control_key(&previous) else { return };
    let Some(tile) = previous.closest("[data-card]").ok().flatten() else { return };
    let Some(card) = tile.get_attribute("data-card") else { return };
    let reading = previous.get_attribute("data-inspected-time").and_then(|time| time.parse().ok());
    let series = previous.get_attribute("data-inspected-series");
    let schedule = FOCUS.with(|state| state.replace(Some(Focused { previous, card, control, reading, series })).is_none());
    if schedule {
        // A native key can arrive after DOM replacement and before the next paint.
        // Restore at the mutation checkpoint, once the replacement control exists.
        let changed = Closure::<dyn FnMut()>::new(restore);
        let observer = MutationObserver::new(changed.as_ref().unchecked_ref()).ok();
        if let (Some(observer), Some(board)) = (&observer, tile.parent_element()) {
            let options = MutationObserverInit::new();
            options.set_child_list(true);
            options.set_subtree(true);
            let _ = observer.observe_with_options(&board, &options);
        }
        request_animation_frame(move || {
            if let Some(observer) = observer { observer.disconnect(); }
            restore();
            FOCUS.take();
            drop(changed);
        });
    }
}

pub(crate) fn reading_for(inspector: &str) -> Option<f64> {
    FOCUS.with_borrow(|state| state.as_ref().filter(|saved| saved.control.strip_prefix("reading/") == Some(inspector)).and_then(|saved| saved.reading))
}

pub(crate) fn scatter_reading_for(inspector: &str) -> Option<(String, f64)> {
    FOCUS.with_borrow(|state| {
        let saved = state.as_ref().filter(|saved| saved.control.strip_prefix("reading/") == Some(inspector))?;
        Some((saved.series.clone()?, saved.reading?))
    })
}

pub(crate) fn restoring() -> bool { RESTORING.get() }

fn restore() {
    let Some(saved) = FOCUS.with_borrow(Clone::clone) else { return };
    let Some(document) = saved.previous.owner_document() else { return };
    let table_control = matches!(saved.control.as_str(), "data-chart-download" | "data-chart-table-content");
    if (saved.previous.is_connected() && !table_control)
        || !document.active_element().is_some_and(|e| e.tag_name() == "BODY") { return; }
    let Ok(cards) = document.query_selector_all("[data-card]") else { return };
    let Some(card) = (0..cards.length()).filter_map(|i| cards.item(i)?.dyn_into::<Element>().ok())
        .find(|element| element.get_attribute("data-card").as_deref() == Some(&saved.card)) else { return };
    let target = if table_control {
        crate::charts::table_focus_target(&card)
    } else {
        let Ok(controls) = card.query_selector_all("[data-inspector], [data-chart-menu], .chart-options :is(button, input, a[href])") else { return };
        (0..controls.length()).filter_map(|i| controls.item(i)?.dyn_into::<HtmlElement>().ok())
            .find(|element| element.closest("[hidden]").ok().flatten().is_none() && control_key(element).as_deref() == Some(&saved.control))
    };
    if let Some(target) = target {
        RESTORING.set(true);
        let _ = target.focus();
        RESTORING.set(false);
    }
}
