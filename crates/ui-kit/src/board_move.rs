use leptos::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{Element, PointerEvent};

type Destination = (String, String, bool);

fn chart_at(x: i32, y: i32) -> Option<Element> {
    document().element_from_point(x as f32, y as f32)?.closest(".board .slot[data-plot]").ok()?
}

fn unmark() {
    for attr in ["data-drop-target", "data-dragging"] {
        if let Ok(Some(el)) = document().query_selector(&format!(".board .slot[{attr}]")) {
            let _ = el.remove_attribute(attr);
        }
    }
}

fn mark_at(key: &str, x: i32, y: i32) -> Option<Destination> {
    let target = chart_at(x, y);
    if let Ok(Some(previous)) = document().query_selector(".board .slot[data-drop-target]")
        && Some(&previous) != target.as_ref() {
        let _ = previous.remove_attribute("data-drop-target");
    }
    let target = target?;
    let dest = target.get_attribute("data-card")?;
    if key == dest { return None; }
    let rect = target.get_bounding_client_rect();
    let after = x as f64 >= rect.left() + rect.width() / 2.0;
    let _ = target.set_attribute("data-drop-target", if after { "after" } else { "before" });
    Some((key.into(), dest, after))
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
    let position = StoredValue::new(None::<(i32, i32)>);
    let pointer = StoredValue::new(None::<i32>);
    let key = StoredValue::new(key);
    let clear = move || { position.set_value(None); pointer.set_value(None); unmark(); };
    on_cleanup(move || { if pointer.try_get_value().flatten().is_some() { unmark(); } });
    let down = move |ev: PointerEvent| {
        if !ev.is_primary() || ev.button() != 0 { return; }
        let Some(button) = ev.current_target().and_then(|e| e.dyn_into::<Element>().ok()) else { return };
        if button.set_pointer_capture(ev.pointer_id()).is_err() { return; }
        ev.prevent_default();
        if let Ok(Some(slot)) = button.closest(".slot") { let _ = slot.set_attribute("data-dragging", ""); }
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
        let destination = mark_at(&key.get_value(), ev.client_x(), ev.client_y());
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
        let Ok(slots) = document().query_selector_all(".board .slot[data-plot]") else { return };
        let keys: Vec<_> = (0..slots.length()).filter_map(|i| slots.get(i)?.dyn_into::<Element>().ok()?.get_attribute("data-card")).collect();
        let key = key.get_value();
        if let Some(i) = keys.iter().position(|k| k == &key)
            && let Some(other) = i.checked_add_signed(direction).and_then(|i| keys.get(i)) {
            on_move.run((key, other.clone(), direction > 0));
        }
    };
    view! {
        <button type="button" class="chart-grip" data-chart-grip="" title=label.clone() aria-label=label
            aria-keyshortcuts="ArrowUp ArrowDown ArrowLeft ArrowRight"
            on:pointerdown=down on:pointermove=motion on:pointerup=up on:pointercancel=move |_| clear()
            on:lostpointercapture=move |_| { if pointer.get_value().is_some() { clear(); } } on:keydown=keyboard>
            <svg viewBox="0 0 16 20" fill="currentColor" aria-hidden="true">
                {[4, 10, 16].into_iter().flat_map(|y| [5, 11].map(|x| view! { <circle cx=x cy=y r="1.5" /> })).collect_view()}
            </svg>
        </button>
    }
}
