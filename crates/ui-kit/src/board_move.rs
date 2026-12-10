use leptos::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{Element, HtmlElement, PointerEvent};

type Destination = (String, String, bool);
type ActiveDrag = StoredValue<Option<Drag>, LocalStorage>;

#[derive(Clone, Copy)]
pub(crate) struct BoardDrag(pub RwSignal<bool>);

#[derive(Copy, Clone, PartialEq)]
enum Scope { Board, Series }

impl Scope {
    fn selector(self) -> &'static str {
        match self { Self::Board => ".slot[data-card]", Self::Series => "li[data-chosen-series]" }
    }
    fn key(self) -> &'static str {
        match self { Self::Board => "data-card", Self::Series => "data-chosen-series" }
    }
    fn from_handle(handle: &Element) -> Option<(Self, HtmlElement, HtmlElement)> {
        let item = handle.closest(".slot[data-card], li[data-chosen-series]").ok()??.dyn_into::<HtmlElement>().ok()?;
        let scope = if item.has_attribute("data-chosen-series") { Self::Series } else { Self::Board };
        let grid = item.parent_element()?.dyn_into::<HtmlElement>().ok()?;
        Some((scope, item, grid))
    }
}

struct Drag {
    slot: HtmlElement,
    grid: HtmlElement,
    scope: Scope,
    scroll_area: Option<HtmlElement>,
    page: Option<HtmlElement>,
    page_height: Option<i32>,
    shared_rows: bool,
    row_grids: Vec<(HtmlElement, i32)>,
    pointer: i32,
    point: (i32, i32),
    grab: (f64, f64),
    translation: (f64, f64),
    scroll: (f64, f64),
    wheel_during_drag: bool,
    target: Option<Element>,
    frame: Option<AnimationFrameRequestHandle>,
}

fn window_scroll() -> (f64, f64) {
    (window().scroll_x().unwrap_or_default(), window().scroll_y().unwrap_or_default())
}

fn shared_parent(scope: Scope, grid: &HtmlElement) -> Option<HtmlElement> {
    if scope != Scope::Board { return None; }
    grid.parent_element().filter(|board| board.has_attribute("data-share-row"))
        .and_then(|board| board.dyn_into().ok())
}

fn row_grids(scope: Scope, grid: &HtmlElement, shared: Option<HtmlElement>) -> Vec<(HtmlElement, i32)> {
    if let Some(board) = shared { return vec![(board, -1)]; }
    let mut grids = vec![(grid.clone(), -1)];
    if scope == Scope::Board
        && let Some(sibling) = grid.previous_element_sibling().or_else(|| grid.next_element_sibling())
        && sibling.matches(".board-group:not([hidden])").unwrap_or(false)
        && let Ok(other) = sibling.dyn_into::<HtmlElement>() {
        grids.push((other, -1));
    }
    grids
}

impl Drag {
    fn position(&self) -> (f64, f64) {
        self.scroll_area.as_ref().map_or_else(window_scroll,
            |area| (f64::from(area.scroll_left()), f64::from(area.scroll_top())))
    }

    fn keep_scroll_reachable(&mut self) {
        let (Some(area), Some(floor)) = (&self.scroll_area, self.page_height) else { return };
        if self.wheel_during_drag { return; }
        let scroll_top = self.scroll.1 as i32;
        let height = area.scroll_height();
        let limit = height - area.client_height();
        let current = area.scroll_top();
        // Keep a held card under the pointer when a repaint shifts the viewport off the bottom.
        let shortfall = if scroll_top == limit && current < limit {
            area.set_scroll_top(scroll_top);
            scroll_top - area.scroll_top()
        } else if scroll_top > limit && current == limit {
            scroll_top - limit
        } else {
            return;
        };
        if shortfall <= 0 { return; }
        let floor = floor.max(height) + shortfall;
        if area.style().set_property("--board-drag-page-height", &format!("{floor}px")).is_ok() {
            self.page_height = Some(floor);
            area.set_scroll_top(scroll_top);
        }
    }

    fn inside(&self, point: (i32, i32)) -> bool {
        let contains = |element: &HtmlElement| {
            let rect = element.get_bounding_client_rect();
            let (x, y) = (f64::from(point.0), f64::from(point.1));
            x >= rect.left() && x < rect.right() && y >= rect.top() && y < rect.bottom()
        };
        contains(&self.grid) && self.scroll_area.as_ref().is_none_or(contains)
    }

    fn hold_rows(&mut self) {
        let shared = shared_parent(self.scope, &self.grid);
        if shared.is_some() != self.shared_rows {
            for (grid, _) in &self.row_grids {
                let _ = grid.style().remove_property("--board-drag-rows");
            }
            self.shared_rows = shared.is_some();
            self.row_grids = row_grids(self.scope, &self.grid, shared);
        }
        for (grid, previous_width) in &mut self.row_grids {
            let width = grid.client_width();
            if *previous_width == width { continue; }
            let style = HtmlElement::style(grid);
            let _ = style.remove_property("--board-drag-rows");
            let rows = match self.scope {
                // CSSOM rounds fractional tracks. On long lists, restoring that
                // rounded string changes both row heights and the scroll limit.
                Scope::Series => grid.query_selector_all(self.scope.selector()).ok().map(|items| {
                    (0..items.length()).filter_map(|index| {
                        let row = items.get(index)?.dyn_into::<Element>().ok()?;
                        Some(format!("{}px", row.get_bounding_client_rect().height()))
                    }).collect::<Vec<_>>().join(" ")
                }),
                Scope::Board => window().get_computed_style(grid).ok().flatten()
                    .and_then(|computed| computed.get_property_value("grid-template-rows").ok()),
            };
            if let Some(rows) = rows {
                let _ = style.set_property("--board-drag-rows", &rows);
            }
            *previous_width = grid.client_width();
        }
    }

    /// Keep the same point of the actual card under the pointer, including after a scroll or reflow.
    fn follow(&mut self) {
        let rect = self.slot.get_bounding_client_rect();
        if rect.width() <= 0.0 || rect.height() <= 0.0 { return; }
        let (x, y) = self.point;
        let next = (
            self.translation.0 + 100.0 * (f64::from(x) - self.grab.0 - rect.left()) / rect.width(),
            self.translation.1 + 100.0 * (f64::from(y) - self.grab.1 - rect.top()) / rect.height(),
        );
        if (next.0 - self.translation.0).abs() < 0.002 && (next.1 - self.translation.1).abs() < 0.002 { return; }
        self.translation = next;
        let style = self.slot.style();
        let _ = style.set_property("--board-drag-x", &format!("{}%", next.0));
        let _ = style.set_property("--board-drag-y", &format!("{}%", next.1));
    }

    fn card_at_pointer(&self) -> Option<(Element, bool)> {
        if !self.inside(self.point) { return None; }
        let (x, y) = self.point;
        let hit = document().element_from_point(x as f32, y as f32)?;
        if let Some(slot) = hit.closest(self.scope.selector()).ok()? {
            return (self.grid.contains(Some(&slot)) && !self.slot.is_same_node(Some(&slot))).then_some((slot, false));
        }
        let shared = self.scope == Scope::Board && self.grid.parent_element().is_some_and(|board|
            board.has_attribute("data-share-row") && board.contains(Some(&hit)));
        if !self.grid.contains(Some(&hit)) && !shared { return None; }
        // In the gutter, use the nearest card within one handle-width.
        let radius = self.slot.query_selector("[data-chart-grip]").ok()??.get_bounding_client_rect().width();
        let slots = self.grid.query_selector_all(self.scope.selector()).ok()?;
        let (x, y) = (f64::from(x), f64::from(y));
        let mut closest: Option<(f64, Element)> = None;
        let mut row_end: Option<(f64, Element)> = None;
        for index in 0..slots.length() {
            let Some(slot) = slots.get(index).and_then(|node| node.dyn_into::<Element>().ok()) else { continue };
            let rect = slot.get_bounding_client_rect();
            let source = self.slot.is_same_node(Some(&slot));
            let (tx, ty) = if source { self.translation } else { (0.0, 0.0) };
            let left = rect.left() - rect.width() * tx / 100.0;
            let top = rect.top() - rect.height() * ty / 100.0;
            let right = left + rect.width();
            let bottom = top + rect.height();
            // The dragged item is transparent to hit testing. Its place stays a no-op.
            if source && x >= left && x < right && y >= top && y < bottom { return None; }
            if y >= top && y < bottom && row_end.as_ref().is_none_or(|(last, _)| right > *last) {
                row_end = Some((right, slot.clone()));
            }
            if source { continue; }
            let dx = (left - x).max(x - right).max(0.0);
            let dy = (top - y).max(y - bottom).max(0.0);
            let distance = dx.hypot(dy);
            if distance <= radius && closest.as_ref().is_none_or(|(best, _)| distance < *best) {
                closest = Some((distance, slot));
            }
        }
        // An incomplete row extends through the unused columns up to the grid boundary.
        if self.scope == Scope::Board && let Some((right, last)) = row_end && x >= right {
            return (!self.slot.is_same_node(Some(&last))).then_some((last, true));
        }
        closest.map(|(_, slot)| (slot, false))
    }

    fn clear_target(&mut self) {
        if let Some(target) = self.target.take() {
            let _ = target.remove_attribute("data-drop-target");
            let _ = target.remove_attribute("data-drop-axis");
        }
    }

    fn mark_target(&mut self) {
        let hit = self.card_at_pointer();
        let target = hit.as_ref().map(|(slot, _)| slot.clone());
        if self.target != target { self.clear_target(); }
        let Some((target, trailing)) = hit else { return };
        let rect = target.get_bounding_client_rect();
        let source = self.slot.get_bounding_client_rect();
        let left = source.left() - source.width() * self.translation.0 / 100.0;
        let stacked = self.scope == Scope::Series || !trailing && left < rect.right() && left + source.width() > rect.left();
        let after = if trailing || self.slot.next_element_sibling().as_ref() == Some(&target) { true }
            else if self.slot.previous_element_sibling().as_ref() == Some(&target) { false }
            else if stacked { f64::from(self.point.1) >= rect.top() + rect.height() / 2.0 }
            else { f64::from(self.point.0) >= rect.left() + rect.width() / 2.0 };
        let _ = target.set_attribute("data-drop-target", if after { "after" } else { "before" });
        let _ = target.set_attribute("data-drop-axis", if stacked { "block" } else { "inline" });
        self.target = Some(target);
    }

    fn destination(&self, key: String) -> Option<Destination> {
        let target = self.target.as_ref()?;
        if !self.grid.contains(Some(target)) { return None; }
        Some((key, target.get_attribute(self.scope.key())?, target.get_attribute("data-drop-target")? == "after"))
    }

    fn clear(&mut self) {
        if let Some(frame) = self.frame.take() { frame.cancel(); }
        self.clear_target();
        let _ = self.slot.remove_attribute("data-dragging");
        let style = self.slot.style();
        let _ = style.remove_property("--board-drag-x");
        let _ = style.remove_property("--board-drag-y");
        for (grid, _) in &self.row_grids {
            let _ = HtmlElement::style(grid).remove_property("--board-drag-rows");
        }
        if let Some(page) = &self.page {
            let _ = page.style().remove_property("--board-drag-page-height");
        }
    }
}

/// Continue scrolling while the pointer is held near a viewport edge.
fn next_frame(active: ActiveDrag) {
    let frame = request_animation_frame_with_handle(move || {
        let running = active.try_update_value(|drag| {
            let Some(drag) = drag else { return false };
            drag.hold_rows();
            let y = drag.point.1;
            let height = document().document_element().map(|el| el.client_height()).unwrap_or_default();
            let (top, bottom) = drag.scroll_area.as_ref().map_or((0, height), |area| {
                let rect = area.get_bounding_client_rect();
                ((rect.top() as i32).max(0), (rect.bottom() as i32).min(height))
            });
            let edge = ((bottom - top) / 8).clamp(0, 64);
            let step = if y < top + edge { y - top - edge } else if y > bottom - edge { y - bottom + edge } else { 0 };
            if step == 0 {
                drag.keep_scroll_reachable();
            } else {
                let amount = (f64::from(step) / 3.0).clamp(-24.0, 24.0);
                if let Some(area) = &drag.scroll_area { area.scroll_by_with_x_and_y(0.0, amount); }
                else { window().scroll_by_with_x_and_y(0.0, amount); }
            }
            drag.follow();
            let scroll = drag.position();
            if drag.scroll != scroll { drag.scroll = scroll; drag.mark_target(); }
            true
        });
        if running == Some(true) { next_frame(active); }
    });
    if let Ok(frame) = frame {
        active.try_update_value(|drag| { if let Some(drag) = drag { drag.frame = Some(frame); } });
    }
}

#[component]
pub(crate) fn ChartGrip(key: String, #[prop(into)] label: Signal<String>, on_move: Callback<Destination>) -> impl IntoView {
    let handle = NodeRef::<leptos::html::Button>::new();
    let active: ActiveDrag = StoredValue::new_local(None);
    let board_drag = use_context::<BoardDrag>();
    let reorder = move |destination| {
        let in_list = handle.get_untracked().is_some_and(|b| b.closest("li[data-chosen-series]").ok().flatten().is_some());
        on_move.run(destination);
        if in_list { request_animation_frame(move || {
            if let Some(button) = handle.get_untracked() && button.is_connected() { let _ = button.focus(); }
        }); }
    };
    let clear = move |destination: Option<Destination>| {
        if let Some(Some(mut drag)) = active.try_update_value(Option::take) {
            drag.clear();
            if let Some(button) = handle.get_untracked()
                && button.has_pointer_capture(drag.pointer) { let _ = button.release_pointer_capture(drag.pointer); }
            if let Some(destination) = destination { reorder(destination); }
            if drag.scope == Scope::Board && let Some(BoardDrag(dragging)) = board_drag {
                let _ = dragging.try_set(false);
            }
        }
    };
    let escape = window_event_listener(leptos::ev::keydown, move |event| {
        if event.key() == "Escape" && active.with_value(Option::is_some) { clear(None); event.prevent_default(); }
    });
    let blur = window_event_listener(leptos::ev::blur, move |_| clear(None));
    let wheel = window_event_listener(leptos::ev::wheel, move |_| {
        active.try_update_value(|drag| {
            if let Some(drag) = drag { drag.wheel_during_drag = true; }
        });
    });
    on_cleanup(move || { escape.remove(); blur.remove(); wheel.remove(); clear(None); });

    let down = move |ev: PointerEvent| {
        if !ev.is_primary() || ev.button() != 0 { return; }
        let Some(button) = handle.get_untracked() else { return };
        let Some((scope, slot, grid)) = Scope::from_handle(&button) else { return };
        let dragging = board_drag.filter(|_| scope == Scope::Board).map(|BoardDrag(dragging)| dragging);
        if dragging.is_some_and(|dragging| dragging.get_untracked())
            || grid.query_selector("[data-dragging]").ok().flatten().is_some()
            || button.set_pointer_capture(ev.pointer_id()).is_err() { return; }
        ev.prevent_default();
        let rect = slot.get_bounding_client_rect();
        let point = (ev.client_x(), ev.client_y());
        let board_scroll_area = grid.closest(".app-main").ok().flatten().and_then(|element| element.dyn_into::<HtmlElement>().ok());
        let page = if scope == Scope::Board {
            board_scroll_area.clone().or_else(|| document().document_element().and_then(|root| root.dyn_into::<HtmlElement>().ok()))
        } else { None };
        let page_height = page.as_ref().map(|page| page.scroll_height());
        if let (Some(page), Some(height)) = (&page, page_height) {
            let _ = page.style().set_property("--board-drag-page-height", &format!("{height}px"));
        }
        let scroll_area = if scope == Scope::Series {
            grid.parent_element().and_then(|element| element.dyn_into::<HtmlElement>().ok())
                .filter(|area| area.scroll_height() > area.client_height())
                .or_else(|| grid.closest("dialog").ok().flatten().and_then(|element| element.dyn_into::<HtmlElement>().ok()))
        } else { board_scroll_area };
        let shared = shared_parent(scope, &grid);
        let shared_rows = shared.is_some();
        let row_grids = row_grids(scope, &grid, shared);
        let mut drag = Drag {
            slot, grid, scope, scroll_area, page, page_height, shared_rows, row_grids, pointer: ev.pointer_id(), point,
            grab: (f64::from(point.0) - rect.left(), f64::from(point.1) - rect.top()),
            translation: (0.0, 0.0), scroll: window_scroll(), wheel_during_drag: false, target: None, frame: None,
        };
        drag.scroll = drag.position();
        drag.hold_rows();
        let _ = drag.slot.set_attribute("data-dragging", "");
        active.set_value(Some(drag));
        if let Some(dragging) = dragging { dragging.set(true); }
        next_frame(active);
    };
    let motion = move |ev: PointerEvent| active.update_value(|drag| {
        if let Some(drag) = drag && drag.pointer == ev.pointer_id() {
            drag.point = (ev.client_x(), ev.client_y());
            drag.follow();
            drag.mark_target();
        }
    });
    let key = StoredValue::new(key);
    let up = move |ev: PointerEvent| {
        let Some(destination) = active.try_update_value(|drag| {
            let drag = drag.as_mut().filter(|d| d.pointer == ev.pointer_id())?;
            let point = (ev.client_x(), ev.client_y());
            if !drag.inside(point) { return Some(None); }
            if point != drag.point || drag.target.is_none() { drag.point = point; drag.follow(); drag.mark_target(); }
            Some(drag.destination(key.get_value()))
        }).flatten() else { return };
        clear(destination);
    };
    let cancel = move |ev: PointerEvent| {
        if active.with_value(|drag| drag.as_ref().is_some_and(|d| d.pointer == ev.pointer_id())) { clear(None); }
    };
    let keyboard = move |ev: leptos::ev::KeyboardEvent| {
        let direction = match ev.key().as_str() {
            "ArrowLeft" | "ArrowUp" => -1,
            "ArrowRight" | "ArrowDown" => 1,
            _ => return,
        };
        if active.with_value(Option::is_some) { return; }
        let Some((scope, _, grid)) = handle.get_untracked().and_then(|button| Scope::from_handle(&button)) else { return };
        ev.prevent_default();
        let key = key.get_value();
        let Ok(items) = grid.query_selector_all(scope.selector()) else { return };
        let keys: Vec<_> = (0..items.length()).filter_map(|i| items.get(i)?.dyn_into::<Element>().ok()?.get_attribute(scope.key())).collect();
        if let Some(i) = keys.iter().position(|k| k == &key)
            && let Some(other) = i.checked_add_signed(direction).and_then(|i| keys.get(i)) {
            reorder((key, other.clone(), direction > 0));
        }
    };
    view! {
        <button type="button" node_ref=handle class="board-grip chart-grip" data-chart-grip="" aria-label=label
            aria-keyshortcuts="ArrowUp ArrowDown ArrowLeft ArrowRight"
            on:pointerdown=down on:pointermove=motion on:pointerup=up on:pointercancel=cancel
            on:lostpointercapture=cancel on:keydown=keyboard>
            <svg viewBox="0 0 16 20" fill="currentColor" aria-hidden="true">
                {[4, 10, 16].into_iter().flat_map(|y| [5, 11].map(|x| view! { <circle cx=x cy=y r="1.5" /> })).collect_view()}
            </svg>
        </button>
    }
}
