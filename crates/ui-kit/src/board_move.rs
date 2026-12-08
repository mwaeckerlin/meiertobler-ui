use leptos::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{Element, PointerEvent};

type Destination = (String, String, bool);

fn card_at(hit: &Element, source: &Element, x: i32, y: i32) -> Option<Element> {
    if let Some(chart) = hit.closest(".board .slot[data-card]").ok()? {
        return Some(chart);
    }
    // A pointer released in the gutter between two cards belongs to the neighbouring card.
    let grid = hit.closest(".plot-grid, .board-cards").ok()??;
    let charts = grid.query_selector_all(".slot[data-card]").ok()?;
    let (x, y) = (f64::from(x), f64::from(y));
    let radius = source.query_selector("[data-chart-grip]").ok()??.get_bounding_client_rect().width();
    (0..charts.length()).filter_map(|i| {
        let chart = charts.get(i)?.dyn_into::<Element>().ok()?;
        if &chart == source { return None; }
        let rect = chart.get_bounding_client_rect();
        let dx = (rect.left() - x).max(x - rect.right()).max(0.0);
        let dy = (rect.top() - y).max(y - rect.bottom()).max(0.0);
        let distance = dx.hypot(dy);
        (distance <= radius).then_some((distance, chart))
    }).min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, el)| el)
}

fn unmark() {
    for attr in ["data-drop-target", "data-dragging"] {
        if let Ok(Some(el)) = document().query_selector(&format!(".board [{attr}]")) {
            let _ = el.remove_attribute(attr);
        }
    }
}

fn mark_at(key: &str, x: i32, y: i32) -> Option<()> {
    let source = document().query_selector(".board .slot[data-dragging]").ok()??;
    let target = document().element_from_point(x as f32, y as f32).and_then(|hit| card_at(&hit, &source, x, y));
    if let Ok(Some(previous)) = document().query_selector(".board [data-drop-target]")
        && Some(&previous) != target.as_ref() {
        let _ = previous.remove_attribute("data-drop-target");
    }
    let target = target?;
    let dest = target.get_attribute("data-card")?;
    if key == dest { return None; }
    let rect = target.get_bounding_client_rect();
    // Dropping on a neighbour swaps the two cards, including on the near edge.
    let source_rect = source.get_bounding_client_rect();
    let after = if source.next_element_sibling().as_ref() == Some(&target) { true }
        else if source.previous_element_sibling().as_ref() == Some(&target) { false }
        else if source_rect.right() > rect.left() && source_rect.left() < rect.right() {
            f64::from(y) >= rect.top() + rect.height() / 2.0
        } else {
            f64::from(x) >= rect.left() + rect.width() / 2.0
        };
    let _ = target.set_attribute("data-drop-target", if after { "after" } else { "before" });
    Some(())
}

fn marked_destination(key: String) -> Option<Destination> {
    let target = document().query_selector(".board .slot[data-card][data-drop-target]").ok()??;
    let after = target.get_attribute("data-drop-target")? == "after";
    Some((key, target.get_attribute("data-card")?, after))
}

/// Continue scrolling while a held handle is near the top or bottom of the window.
fn scroll_while_dragging(key: String, position: StoredValue<Option<(i32, i32)>>) {
    request_animation_frame(move || {
        let Some(Some((x, y))) = position.try_get_value() else { return };
        let window = window();
        let height = document().document_element().map(|root| root.client_height()).unwrap_or(0);
        let edge = (height / 8).min(64);
        let step = if y < edge { y - edge } else if y > height - edge { y - height + edge } else { 0 };
        if step != 0 {
            window.scroll_by_with_x_and_y(0.0, (step as f64 / 3.0).clamp(-24.0, 24.0));
            mark_at(&key, x, y);
        }
        scroll_while_dragging(key, position);
    });
}

#[component]
pub(crate) fn ChartGrip(key: String, label: String, on_move: Callback<Destination>) -> impl IntoView {
    let handle = NodeRef::<leptos::html::Button>::new();
    let position = StoredValue::new(None::<(i32, i32)>);
    let pointer = StoredValue::new(None::<i32>);
    let key = StoredValue::new(key);
    let clear = move || { position.set_value(None); pointer.set_value(None); unmark(); };
    on_cleanup(move || { if pointer.try_get_value().flatten().is_some() { unmark(); } });
    let down = move |ev: PointerEvent| {
        if !ev.is_primary() || ev.button() != 0 { return; }
        let Some(button) = handle.get_untracked() else { return };
        if button.set_pointer_capture(ev.pointer_id()).is_err() { return; }
        ev.prevent_default();
        if let Ok(Some(item)) = button.closest(".slot[data-card]") { let _ = item.set_attribute("data-dragging", ""); }
        pointer.set_value(Some(ev.pointer_id()));
        position.set_value(Some((ev.client_x(), ev.client_y())));
        scroll_while_dragging(key.get_value(), position);
    };
    let motion = move |ev: PointerEvent| {
        if pointer.get_value() == Some(ev.pointer_id()) {
            position.set_value(Some((ev.client_x(), ev.client_y())));
            mark_at(&key.get_value(), ev.client_x(), ev.client_y());
        }
    };
    let up = move |ev: PointerEvent| {
        if pointer.get_value() != Some(ev.pointer_id()) { return; }
        let point = (ev.client_x(), ev.client_y());
        // A reading can reflow the board under a stationary pointer. Drop at the
        // visible insertion marker unless the release carries a new position.
        if position.get_value() != Some(point) {
            mark_at(&key.get_value(), point.0, point.1);
        }
        let destination = marked_destination(key.get_value());
        clear();
        if let Some(destination) = destination { on_move.run(destination); }
    };
    let keyboard = move |ev: leptos::ev::KeyboardEvent| {
        let direction = match ev.key().as_str() {
            "ArrowLeft" | "ArrowUp" => -1,
            "ArrowRight" | "ArrowDown" => 1,
            "Escape" => { clear(); return; }
            _ => return,
        };
        ev.prevent_default();
        let key = key.get_value();
        let Ok(items) = document().query_selector_all(".board .slot:has([data-chart-grip])") else { return };
        let keys: Vec<_> = (0..items.length()).filter_map(|i| {
            let item = items.get(i)?.dyn_into::<Element>().ok()?;
            item.get_attribute("data-card")
        }).collect();
        if let Some(i) = keys.iter().position(|k| k == &key)
            && let Some(other) = i.checked_add_signed(direction).and_then(|i| keys.get(i)) {
            on_move.run((key, other.clone(), direction > 0));
        }
    };
    view! {
        <button type="button" node_ref=handle class="chart-grip" data-chart-grip="" aria-label=label
            aria-keyshortcuts="ArrowUp ArrowDown ArrowLeft ArrowRight"
            on:pointerdown=down on:pointermove=motion on:pointerup=up on:pointercancel=move |_| clear()
            on:lostpointercapture=move |_| { if pointer.get_value().is_some() { clear(); } } on:keydown=keyboard>
            <svg viewBox="0 0 16 20" fill="currentColor" aria-hidden="true">
                {[4, 10, 16].into_iter().flat_map(|y| [5, 11].map(|x| view! { <circle cx=x cy=y r="1.5" /> })).collect_view()}
            </svg>
        </button>
    }
}
