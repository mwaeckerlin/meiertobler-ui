//! Preserve a chart control across the DOM replacement caused by a fresh reading.
use leptos::prelude::*;
use std::cell::{Cell, RefCell};
use wasm_bindgen::{closure::Closure, JsCast};
use web_sys::{Element, HtmlDetailsElement, HtmlElement, KeyboardEvent, MutationObserver, MutationObserverInit, PointerEvent};

const CHART_CONTROL: &str = ".slot[data-plot] > .card-heading > [data-chart-menu], :is(.slot[data-plot] :is(.chart, .chart-options), figure.chart[data-chart]) :is(button, label, input, summary)";

/// Hold the native control at its document coordinates while live readings reflow the grid.
/// The card stays in its grid cell, so scrolling and dragging the pointer away work normally.
struct PressedChart {
    slot: HtmlElement,
    control: Element,
    document_point: (f64, f64),
    shift: (f64, f64),
    frame: Option<AnimationFrameRequestHandle>,
}

impl PressedChart {
    fn position(control: &Element) -> (f64, f64) {
        let rect = control.get_bounding_client_rect();
        if let Ok(Some(main)) = control.closest(".app-main") {
            return (rect.left() + f64::from(main.scroll_left()), rect.top() + f64::from(main.scroll_top()));
        }
        (rect.left() + window().scroll_x().unwrap_or_default(), rect.top() + window().scroll_y().unwrap_or_default())
    }

    fn track(pin: StoredValue<Option<Self>, LocalStorage>) {
        let frame = request_animation_frame_with_handle(move || {
            let tracking = pin.try_update_value(|pin| {
                let Some(press) = pin else { return false };
                if !press.control.is_connected() { return false; }
                let (x, y) = Self::position(&press.control);
                let (dx, dy) = (press.document_point.0 - x, press.document_point.1 - y);
                if dx.abs() > 0.01 || dy.abs() > 0.01 {
                    press.shift = (press.shift.0 + dx, press.shift.1 + dy);
                    let _ = press.slot.style().set_property("--chart-press-shift", &format!("{}px {}px", press.shift.0, press.shift.1));
                }
                true
            });
            if tracking == Some(true) { Self::track(pin); }
        });
        if let Ok(frame) = frame {
            pin.try_update_value(|pin| { if let Some(press) = pin { press.frame = Some(frame); } });
        }
    }

    fn release(self) {
        if let Some(frame) = self.frame { frame.cancel(); }
        let _ = self.slot.remove_attribute("data-chart-press");
        let _ = self.slot.style().remove_property("--chart-press-shift");
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ChartPress { Pointer(i32), Space, Released }

/// Keeps chart controls mounted until pointer or Space activation completes.
/// The application continues collecting readings while its drawing waits.
#[derive(Clone, Copy)]
pub struct ChartInteraction {
    press: StoredValue<Option<ChartPress>>,
    control: StoredValue<Option<Element>, LocalStorage>,
    pin: StoredValue<Option<PressedChart>, LocalStorage>,
    deferred: StoredValue<bool>,
    redraw: Trigger,
}

impl ChartInteraction {
    pub fn new(apply_pending: impl Fn() + Copy + 'static) -> Self {
        let interaction = Self {
            press: StoredValue::new(None),
            control: StoredValue::new_local(None),
            pin: StoredValue::new_local(None),
            deferred: StoredValue::new(false),
            redraw: Trigger::new(),
        };
        let resume = move || {
            interaction.release_pin();
            if let Some(Some(control)) = interaction.control.try_update_value(Option::take)
                && let Some(parent) = control.parent_element().and_then(|p| p.dyn_into::<HtmlDetailsElement>().ok())
            {
                crate::charts::remember_disclosure(&parent);
            }
            interaction.press.set_value(None);
            let redraw = interaction.deferred.try_update_value(std::mem::take) == Some(true);
            if redraw { before_update(); }
            apply_pending();
            if redraw { interaction.redraw.notify(); }
        };
        let finish = move |press| {
            if interaction.press.try_get_value() == Some(Some(press)) {
                interaction.press.set_value(Some(ChartPress::Released));
                request_animation_frame(move || {
                    if interaction.press.try_get_value() == Some(Some(ChartPress::Released)) { resume(); }
                });
            }
        };
        let finish_pointer = move |event: PointerEvent| finish(ChartPress::Pointer(event.pointer_id()));
        let up = window_event_listener(leptos::ev::pointerup, finish_pointer);
        let cancel = window_event_listener(leptos::ev::pointercancel, finish_pointer);
        let key_up = window_event_listener(leptos::ev::keyup, move |event| {
            if event.key() == " " { finish(ChartPress::Space); }
        });
        let blur = window_event_listener(leptos::ev::blur, move |_| resume());
        on_cleanup(move || {
            up.remove();
            cancel.remove();
            key_up.remove();
            blur.remove();
        });
        interaction
    }

    pub fn is_held(self) -> bool {
        self.press.try_get_value().flatten().is_some()
    }

    /// A reactive drawing calls this before replacing its previous view.
    pub fn defer_redraw(self) -> bool {
        self.redraw.track();
        if !self.is_held() { return false; }
        self.deferred.set_value(true);
        true
    }

    pub fn pointer_down(self, event: PointerEvent) {
        if !event.is_primary() || event.button() != 0 { return; }
        let Some(control) = event.target().and_then(|target| target.dyn_into::<Element>().ok())
            .and_then(|target| target.closest(CHART_CONTROL).ok().flatten()) else { return };
        self.release_pin();
        if control.closest(".card-heading, .card-body").ok().flatten().is_some()
            && let Some(slot) = control.closest(".slot[data-plot]").ok().flatten()
                .and_then(|el| el.dyn_into::<HtmlElement>().ok())
        {
            let document_point = PressedChart::position(&control);
            let _ = slot.set_attribute("data-chart-press", "");
            self.pin.set_value(Some(PressedChart { slot, control: control.clone(), document_point, shift: (0.0, 0.0), frame: None }));
            PressedChart::track(self.pin);
        }
        self.press.set_value(Some(ChartPress::Pointer(event.pointer_id())));
        self.control.set_value(Some(control));
    }

    pub fn key_down(self, event: KeyboardEvent) {
        if event.key() == " " && !event.repeat()
            && event.target().and_then(|target| target.dyn_into::<Element>().ok())
                .is_some_and(|el| el.matches(CHART_CONTROL).unwrap_or(false)
                    && el.matches("button, input[type=checkbox], summary").unwrap_or(false))
        {
            self.press.set_value(Some(ChartPress::Space));
        }
    }

    fn release_pin(self) {
        if let Some(Some(press)) = self.pin.try_update_value(Option::take) { press.release(); }
    }
}

#[derive(Clone)]
struct Focused {
    previous: Element,
    chart_attribute: &'static str,
    chart_key: String,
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
    if let Some(key) = element.get_attribute("data-edit-label").or_else(|| element.get_attribute("data-label-input")) {
        // The same series can have a label in both the legend and the table inside one card.
        let scope = [("[data-chart-table-content]", "table"), (".chart-ends", "legend"),
            (".reading-card", "readings"), (".chart-options", "options"), ("figure.chart", "plot")]
            .into_iter()
            .find(|(selector, _)| element.closest(selector).ok().flatten().is_some())
            .map_or("card", |(_, scope)| scope);
        return Some(format!("label/{scope}/{key}"));
    }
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
    let Some((scope, chart_attribute)) = previous.closest("[data-card]").ok().flatten()
        .map(|card| (card, "data-card"))
        .or_else(|| previous.closest("figure.chart[data-chart]").ok().flatten().map(|chart| (chart, "data-chart")))
        else { return };
    let Some(chart_key) = scope.get_attribute(chart_attribute) else { return };
    let reading = previous.get_attribute("data-inspected-time").and_then(|time| time.parse().ok());
    let series = previous.get_attribute("data-inspected-series");
    let schedule = FOCUS.with(|state| state.replace(Some(Focused { previous, chart_attribute, chart_key, control, reading, series })).is_none());
    if schedule {
        // A native key can arrive after DOM replacement and before the next paint.
        // Restore at the mutation checkpoint, once the replacement control exists.
        let changed = Closure::<dyn FnMut()>::new(restore);
        let observer = MutationObserver::new(changed.as_ref().unchecked_ref()).ok();
        if let (Some(observer), Some(board)) = (&observer, scope.parent_element()) {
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
    let Ok(cards) = document.query_selector_all(&format!("[{}]", saved.chart_attribute)) else { return };
    let Some(card) = (0..cards.length()).filter_map(|i| cards.item(i)?.dyn_into::<Element>().ok())
        .find(|element| element.get_attribute(saved.chart_attribute).as_deref() == Some(&saved.chart_key)) else { return };
    let target = if table_control {
        crate::charts::table_focus_target(&card)
    } else {
        let Ok(controls) = card.query_selector_all("[data-inspector], [data-chart-menu], [data-edit-label], .chart-options :is(button, input:not([data-label-input]), a[href])") else { return };
        (0..controls.length()).filter_map(|i| controls.item(i)?.dyn_into::<HtmlElement>().ok())
            .find(|element| {
                if element.closest("[hidden]").ok().flatten().is_some() || control_key(element).as_deref() != Some(&saved.control) {
                    return false;
                }
                if !element.has_attribute("data-edit-label") { return true; }
                let rect = element.get_bounding_client_rect();
                rect.width() > 0.0 && rect.height() > 0.0
            })
    };
    if let Some(target) = target {
        RESTORING.set(true);
        let _ = target.focus();
        RESTORING.set(false);
    }
}
