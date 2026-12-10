//! A popover: a small panel that hangs at an element, covers what lies below it without moving
//! it, stays inside the visible window, and closes with Escape.

use leptos::ev;
use leptos::html;
use leptos::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;
use web_sys::HtmlElement;

use crate::icons::{Icon, icon};
use crate::text::t;

#[component]
pub(crate) fn CloseButton(on_close: Callback<()>, #[prop(optional, into)] disabled: Signal<bool>) -> impl IntoView {
    let button = NodeRef::<html::Button>::new();
    view! {
        <button type="button" class="overlay-action" data-panel-close="" node_ref=button
            aria-label=move || t("ui.popover.close") title=move || t("ui.popover.close") disabled=move || disabled.get()
            on:click=move |_| {
                // A pointer press does not focus buttons on every platform.
                if let Some(button) = button.get_untracked() { let _ = button.focus(); }
                on_close.run(());
            }>{icon(Icon::Close)}</button>
    }
}

/// The size of the root font in pixels, the unit of every length the popover sets.
fn rem(window: &web_sys::Window) -> f64 {
    window
        .document()
        .and_then(|d| d.document_element())
        .and_then(|root| window.get_computed_style(&root).ok().flatten())
        .and_then(|style| style.get_property_value("font-size").ok())
        .and_then(|size| size.trim_end_matches("px").parse::<f64>().ok())
        .filter(|size| *size > 0.0)
        .unwrap_or(16.0)
}

/// Puts the panel below the anchor, aligned to its start; above it where there is no room below;
/// moved inside the visible area where it would reach beyond an edge. A panel opened from the
/// page keeps the navigation and any notice above the page clear.
fn place(anchor: &HtmlElement, panel: &HtmlElement) {
    let Some(window) = web_sys::window() else { return };
    let Some(root) = window.document().and_then(|d| d.document_element()) else { return };
    let unit = rem(&window);
    let (view_width, view_height) = (root.client_width() as f64, root.client_height() as f64);
    let (gap, margin) = (0.25 * unit, 0.5 * unit);
    let rect = anchor.get_bounding_client_rect();
    let width = panel.offset_width() as f64;
    // the whole content, also the part a smaller panel scrolls away, with the border
    let height = panel.scroll_height() as f64 + (panel.offset_height() - panel.client_height()) as f64;
    let left = rect.left().min(view_width - width - margin).max(margin);
    let top_margin = anchor.closest(".app-main").ok().flatten().map_or(margin, |main| {
        (main.get_bounding_client_rect().top() + margin).clamp(margin, (view_height - unit - margin).max(margin))
    });
    let below = rect.bottom() + gap;
    let above = rect.top() - gap - height;
    let last_top = (view_height - height - margin).max(top_margin);
    // Scrolling can move the anchor beyond either edge while its panel remains open.
    let top = if below + height <= view_height - margin { below.max(top_margin) }
              else if above >= top_margin { above.min(last_top) }
              else { last_top };
    let style = panel.style();
    let _ = style.set_property("--popover-left", &format!("{:.3}rem", left / unit));
    let _ = style.set_property("--popover-top", &format!("{:.3}rem", top / unit));
    let _ = style.set_property("--popover-max-height", &format!("{:.3}rem", (view_height - top - margin).max(unit) / unit));
}

thread_local! {
    /// The observers of the open size of each popover's content, by popover, with their callbacks.
    static WATCHED: RefCell<HashMap<u64, (web_sys::ResizeObserver, Closure<dyn FnMut()>)>> = RefCell::new(HashMap::new());
    static NEXT: Cell<u64> = const { Cell::new(0) };
}

/// A panel at `anchor`, shown while `open` is true. While `closable`, it offers a close button and
/// dismisses on outside presses. Escape calls `on_dismiss`. Menus and panels with their own close
/// toolbar set `omit_close`. While it opens, the focus moves to the first
/// element with the attribute `data-popover-focus`; when it closes with the focus inside, the
/// focus returns to the anchor.
#[component]
pub fn Popover(
    anchor: NodeRef<html::Button>,
    open: Signal<bool>,
    on_dismiss: Callback<()>,
    label: Signal<String>,
    closable: Signal<bool>,
    #[prop(optional)] top_layer: bool,
    #[prop(optional, into)] explicit_dismiss: Signal<bool>,
    #[prop(optional, into)] omit_close: Signal<bool>,
    children: Children,
) -> impl IntoView {
    let panel = NodeRef::<html::Div>::new();
    let body = NodeRef::<html::Div>::new();
    let return_focus = StoredValue::new(true);
    let place_now = move || {
        if let (Some(anchor), Some(panel)) = (anchor.try_get_untracked().flatten(), panel.try_get_untracked().flatten()) {
            place(&anchor, &panel);
        }
    };
    // content that grows or shrinks while the panel is open, such as the text «Mehr dazu»
    // reveals, places the panel anew
    let id = NEXT.with(|n| {
        n.set(n.get() + 1);
        n.get()
    });
    Effect::new(move |_| {
        let Some(element) = body.get() else { return };
        let Some(opener) = anchor.get() else { return };
        if WATCHED.with(|w| w.borrow().contains_key(&id)) {
            return;
        }
        let callback = Closure::<dyn FnMut()>::new(move || {
            if open.try_get_untracked() == Some(true) {
                place_now();
            }
        });
        if let Ok(observer) = web_sys::ResizeObserver::new(callback.as_ref().unchecked_ref()) {
            observer.observe(&element);
            if let Ok(Some(main)) = opener.closest(".app-main") { observer.observe(&main); }
            WATCHED.with(|w| w.borrow_mut().insert(id, (observer, callback)));
        }
    });
    Effect::new(move |was_open: Option<bool>| {
        let is_open = open.get();
        if top_layer && let Some(panel) = panel.get() {
            if is_open { let _ = panel.show_popover(); } else { let _ = panel.hide_popover(); }
        }
        if is_open {
            return_focus.set_value(true);
            let opening_focus = document().active_element();
            // after the panel is shown and before it is painted
            request_animation_frame(move || {
                if open.try_get_untracked() != Some(true) { return; }
                place_now();
                // Keep any focus that moved after opening, including keyboard navigation in the panel.
                if was_open != Some(true) && document().active_element() == opening_focus {
                    let target = panel
                        .try_get_untracked().flatten()
                        .and_then(|p| p.query_selector("[data-popover-focus]").ok().flatten())
                        .and_then(|e| e.dyn_into::<HtmlElement>().ok());
                    if let Some(target) = target {
                        let _ = target.focus();
                    }
                }
            });
        } else if was_open == Some(true) && return_focus.get_value() {
            let inside = || {
                let active = web_sys::window().and_then(|w| w.document()).and_then(|d| d.active_element());
                match (panel.get_untracked(), active) {
                    (Some(panel), Some(active)) => {
                        let node: &web_sys::Node = &active;
                        panel.contains(Some(node)) || active.tag_name() == "BODY"
                    }
                    (_, None) => true,
                    _ => false,
                }
            };
            if inside() {
                if let Some(anchor) = anchor.get_untracked() {
                    let _ = anchor.focus();
                }
            }
        }
        is_open
    });
    let resized = window_event_listener(ev::resize, move |_| {
        if open.try_get_untracked() == Some(true) {
            place_now();
        }
    });
    let scroll_window = window();
    let scrolled = Closure::<dyn FnMut(web_sys::Event)>::new(move |_| {
        if open.try_get_untracked() == Some(true) {
            place_now();
        }
    });
    let _ = scroll_window.add_event_listener_with_callback_and_bool("scroll", scrolled.as_ref().unchecked_ref(), true);
    let scroll_handler = StoredValue::new_local(scrolled);
    // The browser otherwise paints the top layer across the printed pages, on top of the report.
    let print_events = top_layer.then(|| {
        let before = window_event_listener(ev::Custom::<ev::Event>::new("beforeprint"), move |_| {
            if open.try_get_untracked() == Some(true) && let Some(element) = panel.try_get_untracked().flatten() {
                let _ = element.remove_attribute("popover");
            }
        });
        let after = window_event_listener(ev::Custom::<ev::Event>::new("afterprint"), move |_| {
            if let Some(element) = panel.try_get_untracked().flatten() {
                let _ = element.set_attribute("popover", "manual");
                if open.try_get_untracked() == Some(true) { let _ = element.show_popover(); place_now(); }
            }
        });
        (before, after)
    });
    let keyed = window_event_listener(ev::keydown, move |event| {
        if open.try_get_untracked() == Some(true) && event.key() == "Escape" {
            event.prevent_default();
            on_dismiss.run(());
        }
    });
    // On touch screens, an outside tap also dismisses feedback that otherwise needs Escape.
    let pressed = window_event_listener(ev::pointerdown, move |event| {
        if open.try_get_untracked() != Some(true) || closable.try_get_untracked() != Some(true)
            || (explicit_dismiss.try_get_untracked() == Some(true) && event.pointer_type() != "touch") {
            return;
        }
        let target = event.target().and_then(|t| t.dyn_into::<web_sys::Node>().ok());
        let inside = |element: Option<&web_sys::Element>| match (element, target.as_ref()) {
            (Some(element), Some(node)) => element.contains(Some(node)),
            _ => false,
        };
        let anchor_element = anchor.get_untracked().map(|a| a.unchecked_into::<web_sys::Element>());
        let panel_element = panel.get_untracked().map(|p| p.unchecked_into::<web_sys::Element>());
        // A top-layer backdrop can report the panel itself as the target.
        let backdrop = top_layer && panel_element.as_ref().zip(target.as_ref()).is_some_and(|(element, node)| {
            if !element.is_same_node(Some(node)) { return false; }
            let rect = element.get_bounding_client_rect();
            let (x, y) = (f64::from(event.client_x()), f64::from(event.client_y()));
            x < rect.left() || x >= rect.right() || y < rect.top() || y >= rect.bottom()
        });
        if backdrop || (!inside(anchor_element.as_ref()) && !inside(panel_element.as_ref())) {
            // Backdrop presses have no control to focus. Otherwise let the browser
            // focus the pressed element without scrolling it out from under the pointer.
            return_focus.set_value(backdrop);
            on_dismiss.run(());
        }
    });
    on_cleanup(move || {
        if let Some((before, after)) = print_events { before.remove(); after.remove(); }
        resized.remove();
        scroll_handler.try_with_value(|listener| {
            let _ = scroll_window.remove_event_listener_with_callback_and_bool("scroll", listener.as_ref().unchecked_ref(), true);
        });
        keyed.remove();
        pressed.remove();
        if let Some((observer, _)) = WATCHED.with(|w| w.borrow_mut().remove(&id)) {
            observer.disconnect();
        }
    });
    view! {
        <div class="popover" role="group" node_ref=panel popover=top_layer.then_some("manual") aria-label=move || label.get() hidden=move || !open.get()>
            <div class="popover-body" node_ref=body>
                <div class="popover-content">{children()}</div>
                <Show when=move || !omit_close.get()>
                    <div class="popover-close">
                        <CloseButton on_close=on_dismiss disabled=Signal::derive(move || !closable.get()) />
                    </div>
                </Show>
            </div>
        </div>
    }
}
