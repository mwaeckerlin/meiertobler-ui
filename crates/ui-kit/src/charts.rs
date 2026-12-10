//! Charts drawn as SVG by the components themselves. Colours come from the theme tokens of the
//! stylesheet through the classes `s1` … `s11` and `ref`; text always wears text tokens.
//!
//! The chart keeps the measured curve clear and shows names, units and values in its live legend.
//! The menu contains series switches, reference settings and the data table.

use crate::format::{date_time, number, tick};
use crate::board::{CardHeading, CardMenu};
use crate::icons::{Icon, icon};
use crate::text::{abbr_title, abbreviated, t, table_label, tf};
use crate::view::{Level, layout, level, update_layout};
use leptos::prelude::*;
pub use crate::chart_focus::before_update as preserve_chart_focus;

/// Fallback before a chart measures its own card, in logical units at a 16-unit root font.
const W: f64 = 640.0;
const H: f64 = 260.0;
const ML: f64 = 56.0;
const MR: f64 = 16.0;
/// The unit of the y axis stands above the plot, in a row of its own; the ticks start below it.
const MT: f64 = 42.0;
const UNIT_BASELINE: f64 = 20.0;
const MB: f64 = 30.0;
// SVG text bounds can span 22 units at the chart font size. Reserve a full
// row for each set of tick labels and for each wrapped line of an axis name.
const AXIS_TEXT_ROW: f64 = 26.0;
const SCATTER_Y_TICK_OFFSET: f64 = 4.0;
const SCATTER_X_TICK_OFFSET: f64 = SCATTER_Y_TICK_OFFSET + AXIS_TEXT_ROW;
const MB_SCATTER: f64 = MB + AXIS_TEXT_ROW + 2.0;
const AXIS_NAME_MARGIN: f64 = 4.0;
const AXIS_NAME_BOTTOM: f64 = 8.0;
/// The width of a character of the labels at the size of their text (`--size-tick`, 0.875rem,
/// 14 viewBox units), in viewBox units: the estimate where no browser measures the text.
const CHAR: f64 = 7.6;
/// Point budget for a continuous line. Readouts and tables use the recorded samples.
const MAX_POINTS: usize = 800;
/// Most rows in the table view of a chart.
pub(crate) const MAX_ROWS: usize = 300;
/// A reference line that widens the measured range by more than this share is named below the
/// drawing instead, so the plot keeps the scale of what was measured.
const REFERENCE_REACH: f64 = 0.25;
/// Two series run together where this share of their paired samples lies within the threshold.
const TOGETHER_SHARE: f64 = 0.95;

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    /// The stable key of the series, for its switch and the stored choice.
    pub key: String,
    /// The full name in the legend, table, series selector and accessible description.
    pub label: String,
    /// The name at the end of the line, written out.
    pub short: String,
    /// 1 … 11: categorical slot; 0: reference ink.
    pub slot: usize,
    pub points: Vec<(f64, f64)>,
    /// The lowest minimum and the highest maximum of the averaged points, where the series comes
    /// in averages: a change inside an average counts as a change.
    pub bounds: Option<(f64, f64)>,
    /// Drawn only once the user switches it on, such as a value of another quantity.
    pub default_off: bool,
    /// A successful query established the absence of valid readings for the displayed period.
    pub confirmed_empty: bool,
    /// The times the recording holds no value of the series, such as a read that failed.
    pub gaps: Vec<f64>,
    /// The recorder supplied every break before reducing the series to the display resolution.
    pub explicit_gaps: bool,
}

impl Line {
    /// A line with its points and nothing else set.
    pub fn new(key: String, label: String, short: String, slot: usize, points: Vec<(f64, f64)>) -> Line {
        Line { key, label, short, slot, points, bounds: None, default_off: false, confirmed_empty: false, gaps: Vec::new(), explicit_gaps: false }
    }

    pub(crate) fn last(&self) -> Option<f64> {
        self.points.last().map(|p| p.1)
    }

    pub(crate) fn known_empty(&self) -> bool {
        self.confirmed_empty && self.points.is_empty()
    }

    pub(crate) fn offered(&self, level: Level) -> bool {
        level == Level::Expert || !self.known_empty()
    }

    pub(crate) fn starts_hidden(&self, selected_in_editor: bool) -> bool {
        self.default_off || (self.known_empty() && !selected_in_editor)
    }
}

pub(crate) fn has_selected_readings(chart: &str) -> bool {
    let saved = layout();
    saved.chart_series.contains_key(chart) || saved.custom.contains_key(chart)
}

/// Whether a series held one value through the period from `from` to `to`, the period the user
/// chose: at least two readings, every reading and every minimum and maximum equal, no recorded
/// gap (`gaps`) in the period, no step between readings longer than three typical steps or a
/// quarter of the period, and the readings spanning at least half the period. One reading, or a
/// gap, proves nothing.
pub fn unchanged(points: &[(f64, f64)], bounds: Option<(f64, f64)>, gaps: &[f64], from: f64, to: f64) -> bool {
    unchanged_with_source(points, bounds, gaps, from, to, false)
}

/// Use the recorder's known breaks when available. An older recording needs an estimate of its local sampling interval.
pub fn unchanged_with_source(points: &[(f64, f64)], bounds: Option<(f64, f64)>, gaps: &[f64], from: f64, to: f64, explicit_gaps: bool) -> bool {
    let (Some(first), Some(last)) = (points.first(), points.last()) else { return false };
    let period = to - from;
    if points.len() < 2 || period <= 0.0 || last.0 - first.0 < period / 2.0 {
        return false;
    }
    if gaps.iter().any(|t| *t >= from && *t <= to) {
        return false;
    }
    if points.windows(2).enumerate().any(|(i, w)| w[1].0 - w[0].0 > period / 4.0 || (!explicit_gaps && inferred_break(points, i))) {
        return false;
    }
    let equal = |v: f64| (v - first.1).abs() < 1e-9;
    points.iter().all(|p| equal(p.1)) && bounds.is_none_or(|(low, high)| equal(low) && equal(high))
}

/// Two series that may be drawn as one while they run together: `first` stays, `second` is named
/// below the drawing.
#[derive(Clone, Debug, PartialEq)]
pub struct Together {
    pub first: String,
    pub second: String,
    /// The largest difference that still counts as together, in the unit of the chart.
    pub threshold: f64,
}

thread_local! {
    /// The pointer position over each line chart, as a fraction of its width, by chart title. A chart drawn
    /// anew with new data takes it over, so the crosshair stays while the pointer stays.
    static POINTERS: std::cell::RefCell<std::collections::HashMap<String, f64>> = Default::default();
}

thread_local! {
    /// Whether the user opened a list or a table of a chart, by chart and part: a chart drawn anew
    /// with new data opens them as the user left them.
    static OPEN: std::cell::RefCell<std::collections::HashMap<String, bool>> = Default::default();
}

/// Whether the part `key` of a chart stands open; `default` before the user opened or closed it.
fn is_open(key: &str, default: bool) -> bool {
    OPEN.with(|o| o.borrow().get(key).copied().unwrap_or(default))
}

/// Save the native state before a pending redraw, even if the browser has not yet
/// dispatched its toggle event. An event from a replaced element cannot overwrite it.
pub fn remember_disclosure(details: &web_sys::HtmlDetailsElement) {
    if details.is_connected() && let Some(key) = details.get_attribute("data-disclosure") {
        OPEN.with(|o| o.borrow_mut().insert(key, details.open()));
    }
}

fn remember_open(event: leptos::ev::Event) {
    if let Some(details) = event.target().and_then(|t| wasm_bindgen::JsCast::dyn_into::<web_sys::HtmlDetailsElement>(t).ok()) {
        remember_disclosure(&details);
    }
}

/// Forgets every pointer position, when the page of the charts closes.
pub fn forget_pointers() {
    POINTERS.with(|p| p.borrow_mut().clear());
}

/// Whether the window matches the media query of the phone layout (at most 30em wide).
pub fn narrow_window() -> bool {
    web_sys::window().and_then(|w| w.match_media("(max-width: 30em)").ok().flatten()).is_some_and(|query| query.matches())
}

/// The root font scale converts physical CSS units to the logical coordinates of a drawing.
/// A 14-unit SVG font consequently has the same rendered size as 0.875rem HTML text.
fn font_scale() -> f64 {
    web_sys::window().and_then(|w| w.document().and_then(|d| d.document_element()).and_then(|r| w.get_computed_style(&r).ok().flatten()))
        .and_then(|s| s.get_property_value("font-size").ok())
        .and_then(|s| s.trim_end_matches("px").parse::<f64>().ok())
        .filter(|size| *size > 0.0).unwrap_or(16.0) / 16.0
}

struct DrawingWatch {
    resize: web_sys::ResizeObserver,
    fonts: web_sys::MutationObserver,
    callback: wasm_bindgen::closure::Closure<dyn FnMut()>,
}

impl DrawingWatch {
    fn disconnect(self) {
        use wasm_bindgen::JsCast;
        self.resize.disconnect();
        self.fonts.disconnect();
        if let Some(window) = web_sys::window() {
            for event in ["beforeprint", "afterprint"] {
                let _ = window.remove_event_listener_with_callback(event, self.callback.as_ref().unchecked_ref());
            }
        }
    }
}

thread_local! {
    static DRAWINGS: std::cell::RefCell<std::collections::HashMap<usize, DrawingWatch>> = Default::default();
    static DRAWING_ID: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Measures this card's available content after resizing and changes of the base font. The
/// print events also request a measurement. Observers are released with the mounted chart.
fn drawing_size() -> (NodeRef<leptos::html::Div>, RwSignal<f64>) {
    use wasm_bindgen::JsCast;
    let frame = NodeRef::<leptos::html::Div>::new();
    let width = RwSignal::new(W);
    let id = DRAWING_ID.with(|next| { let id = next.get(); next.set(id + 1); id });
    Effect::new(move |_| {
        let Some(element) = frame.get() else { return };
        let update = move || {
            let Some(window) = web_sys::window() else { return };
            let inset = element.query_selector("figure.chart").ok().flatten()
                .and_then(|figure| window.get_computed_style(&figure).ok().flatten())
                .map(|style| ["padding-left", "padding-right"].iter().map(|name| style.get_property_value(name).ok()
                    .and_then(|v| v.trim_end_matches("px").parse::<f64>().ok()).unwrap_or(0.0)).sum::<f64>()).unwrap_or(0.0);
            let measured = (element.get_bounding_client_rect().width() - inset) / font_scale();
            if measured > ML + MR && width.try_get_untracked().is_some_and(|previous| (previous - measured).abs() > 0.5) {
                preserve_chart_focus();
                width.set(measured);
            }
        };
        update();
        let callback = wasm_bindgen::closure::Closure::<dyn FnMut()>::new(update);
        let (Ok(resize), Ok(fonts)) = (web_sys::ResizeObserver::new(callback.as_ref().unchecked_ref()), web_sys::MutationObserver::new(callback.as_ref().unchecked_ref())) else { return };
        if let Some(element) = frame.get_untracked() { resize.observe(&element); }
        if let Some(document) = web_sys::window().and_then(|w| w.document()) {
            let options = web_sys::MutationObserverInit::new();
            options.set_attributes(true);
            if let Some(root) = document.document_element() { let _ = fonts.observe_with_options(&root, &options); }
            if let Some(body) = document.body() { let _ = fonts.observe_with_options(&body, &options); }
        }
        if let Some(window) = web_sys::window() {
            for event in ["beforeprint", "afterprint"] {
                let _ = window.add_event_listener_with_callback(event, callback.as_ref().unchecked_ref());
            }
        }
        DRAWINGS.with(|drawings| {
            if let Some(previous) = drawings.borrow_mut().insert(id, DrawingWatch { resize, fonts, callback }) {
                previous.disconnect();
            }
        });
    });
    on_cleanup(move || {
        DRAWINGS.with(|drawings| {
            if let Some(watch) = drawings.borrow_mut().remove(&id) {
                watch.disconnect();
            }
        });
    });
    (frame, width)
}

fn responsive_chart(draw: impl Fn(f64) -> AnyView + Send + 'static) -> AnyView {
    let (frame, width) = drawing_size();
    view! { <div class="chart-frame" node_ref=frame>{move || draw(width.get())}</div> }.into_any()
}

fn drawing_kind(w: f64) -> &'static str {
    if w < W { "narrow" } else { "wide" }
}

/// Keeps an x-axis tick inside both edges of the plot; inner ticks remain centred.
fn x_label_place(x: f64, label: &str, right: f64, w: f64) -> (f64, &'static str) {
    let half = text_width(label, false) / 2.0;
    // Leave room between the first time label and the lowest value on the vertical axis.
    let left = ML + 4.0;
    if 2.0 * half > right - left { (centered_tick(x, half, w), "middle") }
    else if x - half < left { (left, "start") }
    else if x + half > right { (right, "end") }
    else { (x, "middle") }
}

/// A centred tick may use the margins outside the plot.
fn centered_tick(x: f64, half: f64, w: f64) -> f64 {
    x.max(half + 2.0).min(w - half - 2.0)
}

/// The time axis reserves room for the formatted dates within the actual plot width.
fn most_ticks(w: f64) -> f64 {
    (w / 90.0).floor().clamp(1.0, 8.0)
}

/// An SVG coordinate as attribute text.
fn at(v: f64) -> String {
    format!("{v:.1}")
}

fn nice_step(span: f64, count: f64) -> f64 {
    let raw = (span / count).max(1e-9);
    let magnitude = 10f64.powf(raw.log10().floor());
    let fraction = raw / magnitude;
    let nice = if fraction <= 1.0 {
        1.0
    } else if fraction <= 2.0 {
        2.0
    } else if fraction <= 2.5 {
        2.5
    } else if fraction <= 5.0 {
        5.0
    } else {
        10.0
    };
    nice * magnitude
}

pub fn nice_ticks(min: f64, max: f64, count: f64) -> (f64, f64, Vec<f64>) {
    let (min, max) = if (max - min).abs() < 1e-9 { (min - 1.0, max + 1.0) } else { (min, max) };
    let step = nice_step(max - min, count);
    let low = (min / step).floor() * step;
    let high = (max / step).ceil() * step;
    let mut ticks = Vec::new();
    let mut v = low;
    while v <= high + step / 2.0 {
        ticks.push((v / step).round() * step);
        v += step;
    }
    (low, high, ticks)
}

/// Keep each scale value exact, including half steps such as 32.5 °C or −0.025 kW.
fn tick_decimals(ticks: &[f64], least: usize) -> usize {
    (least..=10).find(|&digits| {
        let factor = 10f64.powi(digits as i32);
        ticks.iter().all(|value| {
            let scaled = value * factor;
            (scaled - scaled.round()).abs() <= 8. * f64::EPSILON * scaled.abs().max(1.)
        })
    }).unwrap_or(10)
}

/// The ticks of a time axis at whole steps of the local clock, and the step.
fn time_ticks(from: f64, to: f64, most: f64) -> (Vec<f64>, f64) {
    let span = to - from;
    let steps = [
        1.0, 2.0, 5.0, 10.0, 30.0, 60.0, 120.0, 300.0, 600.0, 1800.0, 3600.0, 3.0 * 3600.0, 6.0 * 3600.0, 12.0 * 3600.0, 86400.0, 2.0 * 86400.0, 7.0 * 86400.0,
        30.0 * 86400.0, 91.0 * 86400.0,
    ];
    let step = steps.iter().copied().find(|s| span / s <= most).unwrap_or(365.0 * 86400.0);
    let offset = -js_sys::Date::new_0().get_timezone_offset() * 60.0;
    let mut t = ((from + offset) / step).ceil() * step - offset;
    let mut ticks = Vec::new();
    while t <= to {
        ticks.push(t);
        t += step;
    }
    (ticks, step)
}

/// Compare the interval to its neighbours on either side. A change in recording cadence is continuous on at least one side.
fn inferred_break(points: &[(f64, f64)], left: usize) -> bool {
    fn median_nearby(samples: &[(f64, f64)]) -> Option<f64> {
        let mut steps = [0.0; 3];
        let mut count = 0;
        for pair in samples.windows(2) {
            let delta = pair[1].0 - pair[0].0;
            if delta > 0.0 {
                steps[count] = delta;
                count += 1;
            }
        }
        if count == 0 { return None; }
        steps[..count].sort_unstable_by(f64::total_cmp);
        Some(steps[(count - 1) / 2])
    }
    let right = left + 1;
    let before = median_nearby(&points[left.saturating_sub(3)..=left]);
    let after = median_nearby(&points[right..(right + 4).min(points.len())]);
    before.into_iter().chain(after).reduce(f64::max).is_some_and(|step| points[right].0 - points[left].0 > 3.0 * step)
}

/// Pairs two series by time: equal times, or for live samples the nearest within two minutes.
pub fn pair(a: &[(f64, f64)], b: &[(f64, f64)]) -> Vec<(f64, f64, f64)> {
    a.iter()
        .filter_map(|(t, x)| {
            b.iter()
                .min_by(|p, q| (p.0 - t).abs().total_cmp(&(q.0 - t).abs()))
                .filter(|p| (p.0 - t).abs() <= 120.0)
                .map(|p| (*t, *x, p.1))
        })
        .collect()
}

/// The difference two series keep on `TOGETHER_SHARE` of their paired samples, where it stays
/// within `threshold`; `None` where they part.
fn together_within(a: &[(f64, f64)], b: &[(f64, f64)], threshold: f64) -> Option<f64> {
    let mut differences: Vec<f64> = pair(a, b).into_iter().map(|(_, x, y)| (x - y).abs()).collect();
    if differences.len() < 2 {
        return None;
    }
    differences.sort_by(|x, y| x.total_cmp(y));
    let index = ((differences.len() as f64 * TOGETHER_SHARE).ceil() as usize).clamp(1, differences.len()) - 1;
    let kept = differences[index];
    (kept <= threshold + 1e-9).then_some(kept)
}

#[derive(Clone, Copy)]
struct Scale {
    x0: f64,
    x1: f64,
    y0: f64,
    y1: f64,
    /// The height below the plot, for the ticks of the x axis.
    bottom: f64,
    /// The width of the drawing.
    w: f64,
    /// The width right of the plot.
    right: f64,
    /// The height of the drawing: `H`, more where the labels at the line ends need it.
    h: f64,
}

impl Scale {
    fn new(w: f64, x0: f64, x1: f64, y0: f64, y1: f64) -> Scale {
        Scale { x0, x1, y0, y1, bottom: MB, w, right: MR, h: H }
    }
    fn plot_right(&self) -> f64 {
        self.w - self.right
    }
    fn x(&self, t: f64) -> f64 {
        ML + (t - self.x0) / (self.x1 - self.x0).max(1e-9) * (self.plot_right() - ML)
    }
    fn y(&self, v: f64) -> f64 {
        self.h - self.bottom - (v - self.y0) / (self.y1 - self.y0).max(1e-9) * (self.h - MT - self.bottom)
    }
    /// The time of the data nearest to a pointer position.
    fn nearest_time(&self, times: &[f64], x: f64) -> Option<f64> {
        let t = self.x0 + (x - ML) / (self.plot_right() - ML) * (self.x1 - self.x0);
        let next = times.partition_point(|time| *time < t);
        match (next.checked_sub(1).map(|i| times[i]), times.get(next).copied()) {
            (Some(a), Some(b)) => Some(if t - a <= b - t { a } else { b }),
            (a, b) => a.or(b),
        }
    }
}

/// Break the trace at missing readings before reducing its resolution. Keep both
/// ends and the extrema of each bin, in the order the device measured them.
fn path(points: &[(f64, f64)], gaps: &[f64], scale: &Scale, explicit_gaps: bool) -> String {
    let per = points.len().div_ceil(MAX_POINTS / 2).max(1);
    let mut d = String::new();
    let mut start = 0;
    for end in 1..=points.len() {
        if end < points.len() {
            let gap = gaps.partition_point(|time| *time <= points[end - 1].0);
            let recorded_break = gaps.get(gap).is_some_and(|time| *time < points[end].0);
            if !recorded_break && (explicit_gaps || !inferred_break(points, end - 1)) { continue; }
        }
        let segment = &points[start..end];
        start = end;
        let mut previous = None;
        let mut append = |p: &(f64, f64)| {
            if previous == Some(*p) { return; }
            let command = if previous.is_some() { 'L' } else { 'M' };
            d.push_str(&format!("{command}{:.1},{:.1} ", scale.x(p.0), scale.y(p.1)));
            previous = Some(*p);
        };
        append(&segment[0]);
        for bin in segment.chunks(per) {
            let low = bin.iter().min_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
            let high = bin.iter().max_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
            let (first, last) = if low.0 <= high.0 { (low, high) } else { (high, low) };
            append(first);
            append(last);
        }
        append(&segment[segment.len() - 1]);
        // A zero-length stroked segment has a round cap at exactly the measured coordinates.
        if segment.len() == 1 { d.push_str("l0,0 "); }
    }
    d
}

/// Only report a value at a time when this particular series has a reading.
pub(crate) fn reading_at(line: &Line, time: f64) -> Option<f64> {
    line.points.binary_search_by(|point| point.0.total_cmp(&time)).ok().map(|i| line.points[i].1)
}

fn inspected_reading(line: &Line, time: f64, unit: &str) -> String {
    reading_at(line, time).map(|value| with_unit(value, unit)).unwrap_or_else(|| t("ui.chart.no_reading"))
}

/// Include the observations of off-scale references when stepping through the displayed period.
fn inspection_times(lines: &[&Line], from: f64, to: f64) -> Vec<f64> {
    let mut times: Vec<_> = lines.iter().flat_map(|line| line.points.iter().map(|p| p.0))
        .filter(|time| (from..=to).contains(time)).collect();
    times.sort_by(f64::total_cmp);
    times.dedup();
    times
}

fn slot_class(slot: usize) -> String {
    if slot == 0 { "series ref".into() } else { format!("series s{slot}") }
}

fn pointer_x(ev: &web_sys::PointerEvent, w: f64) -> Option<f64> {
    let target: web_sys::Element = wasm_bindgen::JsCast::dyn_into(ev.current_target()?).ok()?;
    let rect = target.get_bounding_client_rect();
    (rect.width() > 0.0).then(|| (ev.client_x() as f64 - rect.left()) / rect.width() * w)
}

/// Show the selected readings over the drawing, on the side away from the selection.
fn chart_readout(
    heading: String,
    entries: impl IntoIterator<Item = (String, String)>,
    selection: f64,
) -> AnyView {
    let entries = entries.into_iter().map(|(name, value)| view! {
        <div><dt>{abbreviated(&name)}</dt><dd>{abbreviated(&value)}</dd></div>
    }).collect_view();
    view! {
        <div class="chart-readout" data-chart-readout="" data-start={if selection > 0.5 { Some("") } else { None }} aria-hidden="true">
            <p>{heading}</p>
            <dl>{entries}</dl>
        </div>
    }.into_any()
}

fn inspection_step(key: &str, index: usize, last: usize) -> Option<usize> {
    match key {
        "ArrowLeft" | "ArrowDown" => Some(index.saturating_sub(1)),
        "ArrowRight" | "ArrowUp" => Some((index + 1).min(last)),
        "Home" => Some(0),
        "End" => Some(last),
        _ => None,
    }
}

/// A number with the unit of its chart, in one piece.
pub(crate) fn with_unit(value: f64, unit: &str) -> String {
    let decimals = if value.fract() == 0.0 && unit != "°C" && unit != "K" { 0 } else { 1 };
    let text = number(value, decimals);
    if unit.is_empty() { text } else { format!("{text}\u{a0}{unit}") }
}

thread_local! {
    /// The reusable measuring canvas; its font follows the current page font for each measure.
    static MEASURE: Option<web_sys::CanvasRenderingContext2d> = measure();
}

/// The measuring canvas, absent outside a browser.
fn measure() -> Option<web_sys::CanvasRenderingContext2d> {
    use wasm_bindgen::JsCast;
    if !cfg!(target_arch = "wasm32") {
        return None;
    }
    let window = web_sys::window()?;
    let document = window.document()?;
    let canvas: web_sys::HtmlCanvasElement = document.create_element("canvas").ok()?.dyn_into().ok()?;
    let context: web_sys::CanvasRenderingContext2d = canvas.get_context("2d").ok()??.dyn_into().ok()?;
    Some(context)
}

/// The browser measures in the current page font; divide its pixel measurements by the text scale.
fn text_metrics(text: &str, bold: bool) -> Option<(web_sys::TextMetrics, f64)> {
    MEASURE.with(|m| {
        let context = m.as_ref()?;
        let window = web_sys::window()?;
        let family = window.document().and_then(|d| d.body()).and_then(|b| window.get_computed_style(&b).ok().flatten())
            .and_then(|s| s.get_property_value("font-family").ok()).unwrap_or_else(|| "sans-serif".into());
        let scale = font_scale();
        context.set_font(&format!("{} {}px {family}", if bold { 600 } else { 400 }, 14.0 * scale));
        context.measure_text(text).ok().map(|metrics| (metrics, scale))
    })
}

fn text_width(text: &str, bold: bool) -> f64 {
    text_metrics(text, bold).map(|(metrics, scale)| metrics.width() / scale)
        .unwrap_or_else(|| text.chars().count() as f64 * CHAR)
}

/// The soft hyphen of a name: where the text of the language allows a word to break, at a compound
/// boundary or after a whole syllable. A label breaks a word nowhere else.
const SOFT_HYPHEN: char = '\u{ad}';

/// A text without its soft hyphens, as it is shown where no word breaks.
fn plain(text: &str) -> String {
    text.chars().filter(|c| *c != SOFT_HYPHEN).collect()
}

/// Supplied by the overview for each card. Other pages offer only chart actions.
#[derive(Clone, Copy)]
pub(crate) struct BoardChartActions {
    pub anchor: NodeRef<leptos::html::Button>,
    pub open: RwSignal<bool>,
    pub options: NodeRef<leptos::html::Div>,
    pub table: NodeRef<leptos::html::Div>,
    pub show_table: RwSignal<bool>,
}

impl BoardChartActions {
    pub(crate) fn set_table(&self, table: bool) {
        self.show_table.set(table);
        focus_menu(self.anchor, table);
    }
}

pub(crate) fn focus_menu(anchor: NodeRef<leptos::html::Button>, table: bool) {
    let previous = document().active_element();
    request_animation_frame(move || {
        use wasm_bindgen::JsCast;
        if let Some(current) = document().active_element()
            && current.tag_name() != "BODY" && previous.as_ref() != Some(&current) { return; }
        let Some(panel) = anchor.try_get_untracked().flatten().and_then(|button| button.closest(".slot[data-card], figure").ok().flatten())
            .and_then(|card| card.query_selector(".chart-options .popover:not([hidden])").ok().flatten()) else { return };
        let target = if table {
            table_focus_target(&panel)
        } else {
            panel.query_selector(".chart-config:not([hidden]) :is(input:not(:disabled), button:not(:disabled))").ok().flatten()
                .and_then(|element| element.dyn_into::<web_sys::HtmlElement>().ok())
        };
        if let Some(target) = target { let _ = target.focus(); }
    });
}

/// The table itself remains a focus target without rows for a CSV download.
pub(crate) fn table_focus_target(scope: &web_sys::Element) -> Option<web_sys::HtmlElement> {
    use wasm_bindgen::JsCast;
    let table = scope.query_selector("[data-chart-table-content]:not([hidden])").ok()??;
    if table.closest("[hidden]").ok()?.is_some() { return None; }
    let target = if table.query_selector("tbody td").ok()?.is_some() {
        table.query_selector("[data-chart-download]").ok()?.unwrap_or(table)
    } else { table };
    target.dyn_into::<web_sys::HtmlElement>().ok()
}

/// Download the same rows that are displayed in the chart's table.
pub(crate) fn download_table(event: leptos::ev::MouseEvent) {
    use wasm_bindgen::JsCast;
    let Some(button) = event.current_target().and_then(|target| target.dyn_into::<web_sys::Element>().ok()) else { return };
    let Some(table) = button.closest(".table").ok().flatten() else { return };
    let Ok(rows) = table.query_selector_all("tr") else { return };
    let mut csv = String::new();
    for i in 0..rows.length() {
        let Some(row) = rows.item(i).and_then(|node| node.dyn_into::<web_sys::Element>().ok()) else { continue };
        let Ok(cells) = row.query_selector_all("th, td") else { continue };
        for j in 0..cells.length() {
            if j > 0 { csv.push(','); }
            let text = cells.item(j).and_then(|cell| cell.text_content()).unwrap_or_default();
            let value = text.trim();
            csv.push('"');
            if value.starts_with(['=', '+', '-', '@']) && value.parse::<f64>().is_err() { csv.push('\''); }
            csv.push_str(&value.replace('"', "\"\""));
            csv.push('"');
        }
        csv.push_str("\r\n");
    }
    if csv.is_empty() { return; }
    let Ok(link) = document().create_element("a") else { return };
    let Ok(link) = link.dyn_into::<web_sys::HtmlElement>() else { return };
    let uri = format!("data:text/csv;charset=utf-8,{}", String::from(js_sys::encode_uri_component(&csv)));
    let _ = link.set_attribute("href", &uri);
    let _ = link.set_attribute("download", "chart.csv");
    link.click();
}

pub(crate) fn chart_table_tools() -> AnyView {
    view! {
        <div class="chart-table-tools">
            <button type="button" data-chart-download="" aria-label=move || t("ui.chart.csv") title=move || t("ui.chart.csv") on:click=download_table>{icon(Icon::Download)}</button>
        </div>
    }.into_any()
}

/// Keep the card controls mounted while its plot updates with newly received measurements.
fn in_card_menu(target: NodeRef<leptos::html::Div>, content: AnyView) -> AnyView {
    let content = StoredValue::new_local(Some(content));
    (move || target.get().map(|host| {
        let mount: web_sys::Element = host.into();
        view! { <leptos::portal::Portal mount=mount>{content.try_update_value(Option::take).flatten()}</leptos::portal::Portal> }
    })).into_any()
}

/// Put content in the dashboard card's table panel.
pub fn card_table(content: AnyView) -> AnyView {
    use_context::<BoardChartActions>().map(|menu| in_card_menu(menu.table, content)).into_any()
}

/// Mount the second representation of a reading only while its table is visible.
pub fn value_card_table(content: impl Fn() -> AnyView + Send + Sync + 'static) -> AnyView {
    let Some(menu) = use_context::<BoardChartActions>() else { return ().into_any() };
    let visible = Memo::new(move |_| menu.open.get() && menu.show_table.get());
    in_card_menu(menu.table, (move || visible.get().then(&content)).into_any())
}

#[derive(Clone)]
pub(crate) struct ChartMenu {
    key: String,
    anchor: NodeRef<leptos::html::Button>,
    open: RwSignal<bool>,
    table: RwSignal<bool>,
    board: Option<BoardChartActions>,
    band: bool,
}

impl ChartMenu {
    pub(crate) fn new(id: &str, band: bool, initially_open: bool) -> Self {
        let board = use_context::<BoardChartActions>();
        let key = id.to_owned();
        Self {
            open: RwSignal::new(is_open(&format!("{key}:options"), initially_open)),
            table: RwSignal::new(is_open(&format!("{key}:table"), false)),
            key, anchor: NodeRef::new(), board: board.filter(|_| !band), band,
        }
    }

    fn set(&self, open: bool, table: bool) {
        if let Some(card) = self.board {
            card.open.set(open);
            if open { card.set_table(table); }
            return;
        }
        OPEN.with(|states| {
            let mut states = states.borrow_mut();
            states.insert(format!("{}:options", self.key), open);
            states.insert(format!("{}:table", self.key), table);
        });
        self.table.set(table);
        self.open.set(open);
        if open { focus_menu(self.anchor, table); }
    }

    pub(crate) fn heading(&self, title: &str) -> AnyView {
        if self.band {
            return view! { <figcaption class="band-heading"><h4>{abbreviated(title)}</h4></figcaption> }.into_any();
        }
        let menu = self.clone();
        let open = self.open;
        if self.board.is_some() { return ().into_any(); }
        let heading_menu = CardMenu {
            anchor: self.anchor, open, label_key: "ui.chart.options",
            toggle: Callback::new(move |()| menu.set(!open.get_untracked(), false)),
        };
        view! {
            <figcaption><CardHeading title=title.to_owned() menu=heading_menu /></figcaption>
        }.into_any()
    }

    fn empty_heading(&self, title: &str) -> AnyView {
        if self.band { return self.heading(title); }
        if self.board.is_some() { return card_table(view! { <p class="empty">{t("ui.chart.no_data")}</p> }.into_any()); }
        view! { <figcaption><CardHeading title=title.to_owned() /></figcaption> }.into_any()
    }

    pub(crate) fn panel(&self, options: AnyView, table: Option<AnyView>) -> AnyView {
        let dismiss = self.clone();
        let switch = self.clone();
        if let Some(card) = self.board {
            let rows = table.unwrap_or_else(|| view! { <p class="empty">{t("ui.chart.no_data")}</p> }.into_any());
            return view! { {in_card_menu(card.options, options)}{in_card_menu(card.table, rows)} }.into_any();
        }
        let mode = self.table;
        let open = self.open;
        let has_table = table.is_some();
        view! {
            <div class="chart-options" data-print-table=move || (open.get() && mode.get()).then_some("true")>
                <crate::popover::Popover anchor=self.anchor open=open.into() on_dismiss=Callback::new(move |()| dismiss.set(false, false))
                    label=Signal::derive(|| t("ui.chart.options")) closable=Signal::derive(|| true) top_layer=true>
                    <div class="chart-config" hidden=move || mode.get()>
                        {options}
                        {has_table.then(|| view! { <button type="button" class="menu-item" data-chart-table="" on:click=move |_| switch.set(true, true)>{t("ui.chart.table")}</button> })}
                    </div>
                    <div class="table" role="group" data-chart-table-content="" tabindex="-1" aria-label=t("ui.chart.table") hidden=move || !mode.get()>
                        {chart_table_tools()}
                        {table}
                    </div>
                </crate::popover::Popover>
            </div>
        }.into_any()
    }
}

/// A text of a drawing, such as the name of a reference line, a tick with words or the unit of an
/// axis; one with an abbreviation of the glossary stands in a group with its expansion as `<title>`.
fn svg_text(class: &'static str, x: f64, y: f64, anchor: Option<&'static str>, text: String) -> AnyView {
    match abbr_title(&text) {
        Some(title) => view! { <g><text class=class x={at(x)} y={at(y)} text-anchor=anchor>{text}</text><title>{title}</title></g> }.into_any(),
        None => view! { <text class=class x={at(x)} y={at(y)} text-anchor=anchor>{text}</text> }.into_any(),
    }
}

/// Wrap a full axis name, preferring spaces before breaking a word wider than the drawing.
fn axis_name_lines(mut name: &str, width: f64) -> Vec<&str> {
    let mut lines = Vec::new();
    while !name.is_empty() {
        if text_width(name.trim_end(), false) <= width {
            lines.push(name);
            break;
        }
        let mut fits = 0;
        let mut space = None;
        for (index, character) in name.char_indices() {
            let end = index + character.len_utf8();
            if text_width(name[..end].trim_end(), false) > width { break; }
            fits = end;
            if character.is_whitespace() && index > 0 { space = Some(end); }
        }
        let end = space.unwrap_or(fits.max(name.chars().next().map_or(0, char::len_utf8)));
        let (line, rest) = name.split_at(end);
        lines.push(line);
        name = rest;
    }
    lines
}

fn axis_name(lines: Vec<&str>, x: f64, y: f64, anchor: &'static str) -> AnyView {
    view! { <text class="tick axis-label" x={at(x)} y={at(y)} text-anchor=anchor>
        {lines.into_iter().enumerate().map(|(index, line)| {
            let line = line.to_owned();
            view! { <tspan x={at(x)} y={at(y + index as f64 * AXIS_TEXT_ROW)}>{line}</tspan> }
        }).collect_view()}
    </text> }.into_any()
}

/// A series colour marker: a solid/dashed line, or a filled swatch for a stacked part.
#[component]
pub(crate) fn SeriesKey(colour: usize, dashed: bool, #[prop(optional)] filled: bool, #[prop(optional)] projected: bool) -> impl IntoView {
    view! {
        <svg class="key" viewBox="0 0 24 8" aria-hidden="true">
            {if filled {
                view! { <rect class=stack_class(colour, projected) x="1" y="1" width="22" height="6" rx="1" /> }.into_any()
            } else {
                view! { <line class=slot_class(colour) class:dashed=dashed x1="0" y1="4" x2="24" y2="4" /> }.into_any()
            }}
        </svg>
    }
}

/// Time series sharing one scale, with an inspectable legend, individual switches and a data table.
/// `chart` is the stable key of the chart: the switches of its series and the choice to show the
/// series that run together one by one are stored with the overview of the user. `facts` are
/// lines of text below the drawing that the application adds, such as values of another quantity.
#[component]
pub fn LineChart(
    title: String,
    unit: String,
    lines: Vec<Line>,
    #[prop(optional)] note: Option<String>,
    #[prop(optional)] chart: Option<String>,
    #[prop(optional)] together: Vec<Together>,
    #[prop(optional)] facts: Vec<(String, String)>,
    #[prop(optional)] band: bool,
    #[prop(optional)] selection_key: Option<String>,
    #[prop(optional)] series_open: bool,
    /// The period the user chose, from and to in seconds; a series counts as unchanged only
    /// against it.
    #[prop(optional)] range: Option<(f64, f64)>,
) -> impl IntoView {
    let (frame, drawing_width) = drawing_size();
    let focused = RwSignal::new(None::<String>);
    let id = title.to_lowercase().replace(|c: char| !c.is_alphanumeric(), "-");
    let chart_key = chart.unwrap_or_else(|| id.clone());
    let menu = ChartMenu::new(&chart_key, band, series_open);
    let level = level();
    let lines: Vec<_> = lines.into_iter().filter(|line| line.offered(level)).collect();
    if lines.is_empty() {
        return view! {
            <figure class="chart" data-chart=id>
                {menu.empty_heading(&title)}
                <p class="empty">{t("ui.chart.no_data")}</p>
            </figure>
        }
        .into_any();
    }
    let selection_key = selection_key.unwrap_or_else(|| chart_key.clone());
    let selected_in_editor = has_selected_readings(&selection_key);
    let default_off: Vec<String> = lines.iter().filter(|l| l.starts_hidden(selected_in_editor)).map(|l| l.key.clone()).collect();
    // the series not drawn: switched off, or off by default and not switched on
    let off = {
        let chart_key = selection_key.clone();
        Memo::new(move |_| {
            let layout = layout();
            let switched_on = layout.series_on.get(&chart_key).cloned().unwrap_or_default();
            let mut off = layout.series_off.get(&chart_key).cloned().unwrap_or_default();
            off.extend(default_off.iter().filter(|k| !switched_on.contains(k)).cloned());
            off
        })
    };
    let single = {
        let chart_key = chart_key.clone();
        Memo::new(move |_| layout().single.contains(&chart_key))
    };
    let all_references = {
        let chart_key = chart_key.clone();
        Memo::new(move |_| layout().references.contains(&chart_key))
    };
    let toggle = {
        let chart_key = selection_key;
        move |key: String, on: bool, off_by_default: bool| {
            preserve_chart_focus();
            focused.set(None);
            update_layout(|l| l.set_series_visible(&chart_key, &key, on, off_by_default));
        }
    };
    let show_single = {
        let chart_key = chart_key.clone();
        move |_| update_layout(|l| l.single.push(chart_key.clone()))
    };
    let show_references = {
        let chart_key = chart_key.clone();
        move |_| update_layout(|l| l.references.push(chart_key.clone()))
    };
    let pointer_key = chart_key.clone();
    let table_lines = lines.clone();
    let rows = crate::multi_chart::table_times(table_lines.iter());
    // the period the user chose decides what counts as unchanged; without one, the readings' own span
    let (p0, p1) = range.unwrap_or_else(|| lines.iter().flat_map(|l| l.points.iter().map(|p| p.0)).fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), t| (a.min(t), b.max(t))));
    let constant_keys: Vec<String> = lines.iter().filter(|l| unchanged_with_source(&l.points, l.bounds, &l.gaps, p0, p1, l.explicit_gaps)).map(|l| l.key.clone()).collect();
    let list_constant = constant_keys.clone();
    let all_lines = StoredValue::new(lines.clone());
    let figure_unit = unit.clone();
    let drawing_title = title.clone();
    let list_unit = unit.clone();
    let list_lines = lines.clone();
    let series_list = move || {
        let excluded = off.get();
        list_lines
            .iter()
            .map(|l| {
                let key = l.key.clone();
                let toggle = toggle.clone();
                let on = !excluded.contains(&l.key);
                let by_default = l.starts_hidden(selected_in_editor);
                let value = l.last().map(|v| with_unit(v, &list_unit)).unwrap_or_else(|| t("ui.chart.no_reading"));
                let hover_key = key.clone();
                let focus_key = key.clone();
                view! {
                    <label class="series-row" data-series=l.key.clone() data-availability=l.known_empty().then_some("empty")
                        on:pointerenter=move |_| { if !off.get().contains(&hover_key) { focused.set(Some(hover_key.clone())); } }
                        on:pointerleave=move |_| focused.set(None)
                        on:focusin=move |_| { if !off.get().contains(&focus_key) { focused.set(Some(focus_key.clone())); } }
                        on:focusout=move |_| focused.set(None)>
                        <input type="checkbox" role="switch" prop:checked=on on:change=move |ev| toggle(key.clone(), event_target_checked(&ev), by_default) />
                        <SeriesKey colour=l.slot dashed=list_constant.contains(&l.key) />
                        <span class="series-name">{abbreviated(&l.label)}</span>
                        <span class="series-value">{abbreviated(&value)}</span>
                    </label>
                }
            })
            .collect_view()
    };
    let table_view = move || if rows.is_empty() {
        view! { <p class="empty">{t("ui.chart.no_data")}</p> }.into_any()
    } else { view! { <div class="scroll">
                    <table>
                        <thead>
                            <tr>
                                <th scope="col">{t("ui.chart.time")}</th>
                                {table_lines.iter().map(|l| view! { <th scope="col">{table_label(&l.label)}</th> }).collect_view()}
                            </tr>
                        </thead>
                        <tbody>
                            {rows
                                .iter().copied()
                                .map(|t| {
                                    view! {
                                        <tr>
                                            <th scope="row">{date_time(t).replace('\u{a0}', " ")}</th>
                                            {table_lines
                                                .iter()
                                                .map(|line| {
                                                    let v = reading_at(line, t).map(|v| number(v, 1)).unwrap_or_default();
                                                    view! { <td data-label=line.label.clone()>{v}</td> }
                                                })
                                                .collect_view()}
                                        </tr>
                                    }
                                })
                                .collect_view()}
                        </tbody>
                    </table>
                </div> }.into_any() };
    let chart_menu = menu.clone();
    let descriptions = move || view! {
        {note.as_ref().map(|n| view! { <p class="note">{abbreviated(n)}</p> })}
        {facts.iter().map(|(head, text)| view! { <p class="facts" data-facts="other"><strong>{abbreviated(head)}</strong>" "{abbreviated(text)}</p> }).collect_view()}
    };
    let panel = move |notes: AnyView| {
        if band { return ().into_any(); }
        chart_menu.panel(view! {
            <fieldset class="series"><legend>{t("ui.chart.series")}</legend><div class="series-list">{series_list.clone()}</div></fieldset>
            {notes}{descriptions()}
        }.into_any(), Some(table_view()))
    };
    let selection_menu = menu.clone();
    let drawing = move || {
        let off = off.get();
        let lines = all_lines.get_value();
        let shown: Vec<&Line> = lines.iter().filter(|l| !off.contains(&l.key)).collect();
        if shown.is_empty() {
            let selection_menu = selection_menu.clone();
            return view! {
                <div class="empty chart-no-series">{if band {
                    view! { <span>{t("ui.chart.none_selected")}</span> }.into_any()
                } else {
                    view! { <button type="button" on:click=move |_| selection_menu.set(true, false)>{t("ui.chart.select_series")}</button> }.into_any()
                }}</div>
                {panel(().into_any())}
            }.into_any();
        }
        let sampled: Vec<&Line> = shown.iter().copied().filter(|l| !l.points.is_empty()).collect();
        if sampled.is_empty() {
            let pending = shown.iter().any(|line| !line.known_empty());
            return view! {
                <p class="empty" data-awaiting-series=pending.then_some("")>{t("ui.chart.no_data")}</p>
                <div class="live-legend"><ul class="chart-ends">{shown.iter().map(|l| view! {
                    <li data-series=l.key.clone()><SeriesKey colour=l.slot dashed=false /><span>{abbreviated(&l.label)}</span><span class="series-value">{t("ui.chart.no_reading")}</span></li>
                }).collect_view()}</ul></div>
                {panel(().into_any())}
            }.into_any();
        }
        let is_constant = |l: &Line| constant_keys.contains(&l.key);
        // a chart of unchanged series only draws them as they are
        let (constant, measured): (Vec<&Line>, Vec<&Line>) = sampled.iter().copied().partition(|l| is_constant(l) && sampled.iter().any(|m| !is_constant(m)));
        // the second of two series that run together is named below the drawing
        let mut folded: Vec<(String, String, String, f64)> = Vec::new();
        if !single.get() {
            for pair in &together {
                let (Some(a), Some(b)) = (measured.iter().find(|l| l.key == pair.first), measured.iter().find(|l| l.key == pair.second)) else { continue };
                if together_within(&a.points, &b.points, pair.threshold).is_some() {
                    folded.push((b.key.clone(), b.label.clone(), plain(&a.short), pair.threshold));
                }
            }
        }
        let drawn: Vec<&Line> = measured.iter().copied().filter(|l| !folded.iter().any(|f| f.0 == l.key)).collect();
        let values = drawn.iter().flat_map(|l| l.points.iter().map(|p| p.1));
        let (m0, m1) = values.fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| (a.min(v), b.max(v)));
        let reach = ((m1 - m0).abs().max(1.0)) * REFERENCE_REACH;
        let mut above: Vec<(String, f64)> = Vec::new();
        let mut below: Vec<(String, f64)> = Vec::new();
        let mut references: Vec<&Line> = Vec::new();
        for line in &constant {
            let v = line.last().unwrap_or_default();
            if band || drawn.is_empty() || all_references.get() || (v >= m0 - reach && v <= m1 + reach) {
                references.push(line);
            } else if v > m1 {
                above.push((plain(&line.short), v));
            } else {
                below.push((plain(&line.short), v));
            }
        }
        above.sort_by(|a, b| b.1.total_cmp(&a.1));
        below.sort_by(|a, b| b.1.total_cmp(&a.1));
        let in_scale: Vec<&Line> = drawn.iter().chain(references.iter()).copied().collect();
        let times = in_scale.iter().flat_map(|l| l.points.iter().map(|p| p.0));
        let (x0, x1) = times.fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), t| (a.min(t), b.max(t)));
        let (x0, x1) = if band && p0.is_finite() && p1 > p0 { (p0, p1) } else if !x0.is_finite() { (0.0, 1.0) } else if x1 - x0 < 60.0 { (x0 - 60.0, x1 + 60.0) } else { (x0, x1) };
        let values = in_scale.iter().flat_map(|l| l.points.iter().map(|p| p.1));
        let (v0, v1) = values.fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| (a.min(v), b.max(v)));
        let (v0, v1) = if v0.is_finite() { (v0, v1) } else { (0.0, 1.0) };
        let (y0, y1, y_ticks) = nice_ticks(v0, v1, 5.0);
        let w = drawing_width.get();
        // Full names share the controls below the full-width plot. Only numeric endpoint
        // values remain inside the drawing, with the series colour and collision spacing.
        let gutter = MR;
        let unit = figure_unit.clone();
        let h = H;
        let scale = Scale { right: gutter, h, ..Scale::new(w, x0, x1, y0, y1) };
        let (x_ticks, x_step) = time_ticks(x0, x1, most_ticks(scale.plot_right() - ML));
        let y_decimals = tick_decimals(&y_ticks, usize::from((y1 - y0) < 10.0));
        let span = x1 - x0;
        // The cursor identifies measurements of drawn and combined series.
        let hover_lines: Vec<Line> = drawn
            .iter()
            .chain(references.iter())
            .copied()
            .chain(measured.iter().copied().filter(|l| folded.iter().any(|f| f.0 == l.key)))
            .cloned()
            .collect();
        let all_times = inspection_times(&shown, x0, x1);
        if all_times.is_empty() {
            return view! { <p class="empty">{t("ui.chart.no_data")}</p>{panel(().into_any())} }.into_any();
        }
        let kept = POINTERS.with(|p| p.borrow().get(&pointer_key).copied());
        let active = web_sys::window().and_then(|window| window.document()).and_then(|document| document.active_element())
            .filter(|element| element.get_attribute("data-inspector").as_deref() == Some(&pointer_key));
        let inspected = active.as_ref().and_then(|element| element.get_attribute("data-inspected-time"))
            .and_then(|text| text.parse::<f64>().ok()).or_else(|| crate::chart_focus::reading_for(&pointer_key))
            .and_then(|time| scale.nearest_time(&all_times, scale.x(time)));
        let hover = RwSignal::new(inspected.or_else(|| kept.and_then(|fraction| scale.nearest_time(&all_times, fraction * w))));
        let slider = NodeRef::<leptos::html::Div>::new();
        if active.is_some() {
            // Replacing a focused drawing moves browser focus to the body. Preserve a user's
            // position through a new recording or resize, unless they have focused another control.
            request_animation_frame(move || {
                let Some(element) = slider.try_get_untracked().flatten().filter(|element| element.is_connected()) else { return };
                let Some(document) = element.owner_document() else { return };
                if document.active_element().is_some_and(|current| current.tag_name() == "BODY") {
                    let _ = element.focus();
                    hover.set(inspected);
                }
            });
        }
        let times = StoredValue::new(all_times);
        let selected = move || times.with_value(|times| {
            hover.get().and_then(|time| times.binary_search_by(|v| v.total_cmp(&time)).ok()).unwrap_or(times.len() - 1)
        });
        let inspect = move |event: leptos::ev::KeyboardEvent| {
            let key = event.key();
            if key == "Escape" { hover.set(None); return; }
            let last = times.with_value(|times| times.len() - 1);
            let Some(next) = inspection_step(&key, selected(), last) else { return; };
            event.prevent_default();
            hover.set(Some(times.with_value(|times| times[next])));
        };
        let move_key = pointer_key.clone();
        let leave_key = pointer_key.clone();
        let hover_scale = Scale { right: gutter, h, ..Scale::new(w, x0, x1, y0, y1) };
        let move_pointer = move |ev: web_sys::PointerEvent| {
            if let Some(x) = pointer_x(&ev, w) {
                POINTERS.with(|p| p.borrow_mut().insert(move_key.clone(), x / w));
                hover.set(times.with_value(|times| hover_scale.nearest_time(times, x)));
            }
        };
        let clear_pointer = move || {
            POINTERS.with(|p| p.borrow_mut().remove(&leave_key));
            hover.set(None);
        };
        let hover_lines = StoredValue::new(hover_lines);
        // The readout covers every selected series, including references outside the plot.
        // Keep markers restricted to readings that can actually be drawn at this timestamp.
        let selected_lines = StoredValue::new(shown.iter().map(|&line| (line.clone(), is_constant(line))).collect::<Vec<_>>());
        let crosshair = move || {
            hover.get().map(|t| {
                let scale = Scale { right: gutter, h, ..Scale::new(w, x0, x1, y0, y1) };
                let x = scale.x(t);
                let entries = hover_lines.with_value(|lines| lines.iter()
                    .filter_map(|line| reading_at(line, t).map(|v| (line.slot, scale.y(v))))
                    .collect::<Vec<_>>());
                view! {
                    <g class="hover" aria-hidden="true">
                        <line class="crosshair" x1={at(x)} x2={at(x)} y1={at(MT)} y2={at(h - MB)} />
                        {entries.iter().map(|(slot, y)| view! { <circle class=format!("dot {}", slot_class(*slot)) cx={at(x)} cy={at(*y)} r="4" /> }).collect_view()}
                    </g>
                }
            })
        };
        let facts_above = (!above.is_empty() || !below.is_empty()).then(|| {
            let list = |items: &[(String, f64)]| items.iter().map(|(n, v)| format!("{n} {}", with_unit(*v, &unit))).collect::<Vec<_>>().join(" · ");
            view! {
                <p class="facts" data-facts="outside">
                    {(!above.is_empty()).then(|| view! { <span><strong>{t("ui.chart.above")}</strong>" "{list(&above)}</span> })}
                    {(!below.is_empty()).then(|| view! { <span><strong>{t("ui.chart.below")}</strong>" "{list(&below)}</span> })}
                    " "
                    <button type="button" class="link" on:click=show_references.clone()>{t("ui.chart.show_references")}</button>
                </p>
            }
        });
        let folded_facts = folded
            .iter()
            .map(|(series, label, other, threshold)| {
                let text = tf("ui.chart.together_text", &[("name", label.clone()), ("threshold", with_unit(*threshold, &unit)), ("other", other.clone())]);
                view! {
                    <p class="facts" data-facts="together">
                        <strong>{t("ui.chart.together")}</strong>" "{abbreviated(&text)}" "
                        <button type="button" class="link" data-chart-focus=series.clone() on:click=show_single.clone()>{t("ui.chart.show_single")}</button>
                    </p>
                }
            })
            .collect_view();
        let plot_right = scale.plot_right();
        let names_below = view! {
            <div class="live-legend" aria-label=t("ui.chart.legend")>
                <ul class="chart-ends">
                    {shown.iter().map(|line| {
                        let line = (*line).clone();
                        let row_key = line.key.clone();
                        let highlight = row_key.clone();
                        let constant = is_constant(&line);
                        let slot = line.slot;
                        let label = abbreviated(&line.label);
                        let reading = line.last().map(|value| with_unit(value, &unit)).unwrap_or_else(|| t("ui.chart.no_reading"));
                        view! {
                            <li data-series=row_key on:pointerenter=move |_| focused.set(Some(highlight.clone())) on:pointerleave=move |_| focused.set(None)>
                                <SeriesKey colour=slot dashed=constant /><span>{label}</span>
                                <span class="series-value">{reading}</span>
                            </li>
                        }
                    }).collect_view()}
                </ul>
            </div>
        };
        let spoken_unit = unit.clone();
        let readout_unit = unit.clone();
        let readout = move || hover.get().map(|time| {
            let entries = selected_lines.with_value(|lines| lines.iter()
                .map(|(line, _)| (line.label.clone(), inspected_reading(line, time, &readout_unit))).collect::<Vec<_>>());
            chart_readout(date_time(time), entries, scale.x(time) / w)
        });
        let spoken_value = move || {
            let index = selected();
            let time = times.with_value(|times| times[index]);
            let mut values = vec![date_time(time)];
            selected_lines.with_value(|lines| values.extend(lines.iter().map(|(line, _)|
                format!("{} {}", plain(&line.label), inspected_reading(line, time, &spoken_unit))
            )));
            values.join(", ")
        };
        view! {
            <div class="chart-drawing" role="slider" tabindex="0" node_ref=slider data-inspector=pointer_key.clone() data-inspected-time=move || hover.get().map(|time| time.to_string()) aria-label=format!("{} · {}", drawing_title, t("ui.chart.time"))
                aria-valuemin="1" aria-valuemax=times.with_value(Vec::len).to_string() aria-valuenow=move || (selected() + 1).to_string() aria-valuetext=spoken_value
                on:keydown=inspect on:focus=move |_| { if !crate::chart_focus::restoring() && hover.get_untracked().is_none() { hover.set(times.with_value(|v| v.last().copied())); } } on:blur=move |_| hover.set(None)>
            <svg
                class="plot" font-size="14"
                viewBox=format!("0 0 {w} {h}")
                data-drawing=drawing_kind(w)
                role="img"
                aria-label=drawing_title.clone()
                on:pointerdown=move_pointer.clone()
                on:pointermove=move_pointer
                on:pointerleave={let clear = clear_pointer.clone(); move |event: web_sys::PointerEvent| {
                    if event.pointer_type() != "touch" { clear(); }
                }}
                on:pointercancel=move |_| clear_pointer()
            >
                <rect class="plot-ground" x={at(ML)} y={at(MT)} width={at(plot_right - ML)} height={at(h - MB - MT)} />
                <g class="gridlines">
                    {y_ticks
                        .iter()
                        .map(|v| {
                            let y = scale.y(*v);
                            view! {
                                <line x1={at(ML)} x2={at(plot_right)} y1={at(y)} y2={at(y)} />
                                <text class="tick" x={at(ML - 6.0)} y={at(y + 4.0)} text-anchor="end">{number(*v, y_decimals)}</text>
                            }
                        })
                        .collect_view()}
                    {x_ticks
                        .iter()
                        .map(|t| {
                            let label = tick(*t, x_step, span);
                            let (x, anchor) = x_label_place(scale.x(*t), &label, plot_right, w);
                            view! { <text class="tick" x={at(x)} y={at(h - 10.0)} text-anchor=anchor>{label}</text> }
                        })
                        .collect_view()}
                    <line class="axis" x1={at(ML)} x2={at(plot_right)} y1={at(h - MB)} y2={at(h - MB)} />
                </g>
                {svg_text("tick unit", 4.0, UNIT_BASELINE, None, unit.clone())}
                {references
                    .iter()
                    .map(|l| {
                        let y = scale.y(l.last().unwrap_or_default());
                        let key = l.key.clone();
                        let highlight = key.clone();
                        view! { <line class="series ref dashed" class:dimmed=move || focused.get().is_some_and(|current| current != key) class:highlighted=move || focused.get().as_ref() == Some(&highlight) data-series=l.key.clone() x1={at(ML)} x2={at(plot_right)} y1={at(y)} y2={at(y)} /> }
                    })
                    .collect_view()}
                {drawn
                    .iter()
                    .map(|l| {
                        let end = l.points.last().map(|p| (scale.x(p.0), scale.y(p.1)));
                        let mut keys = vec![l.key.clone()];
                        keys.extend(together.iter().filter(|pair| pair.first == l.key && folded.iter().any(|entry| entry.0 == pair.second)).map(|pair| pair.second.clone()));
                        let highlight = keys.clone();
                        view! {
                            <path class=slot_class(l.slot) class:dimmed=move || focused.get().is_some_and(|current| !keys.contains(&current)) class:highlighted=move || focused.get().is_some_and(|current| highlight.contains(&current)) data-series=l.key.clone() d=path(&l.points, &l.gaps, &scale, l.explicit_gaps) />
                            {end.map(|(x, y)| view! { <circle class=format!("dot end {}", slot_class(l.slot)) cx={at(x)} cy={at(y)} r="3" /> })}
                        }
                    })
                    .collect_view()}
                {crosshair}
            </svg>
            {readout}
            </div>
            {names_below}
            {panel(view! { {facts_above}{folded_facts} }.into_any())}
        }
        .into_any()
    };
    view! {
        <div class="chart-frame" node_ref=frame>
        <figure class="chart line-chart" data-chart=id.clone()>
            {menu.heading(&title)}
            {drawing}
        </figure>
        </div>
    }
    .into_any()
}

fn bar_path(x: f64, y: f64, w: f64, base: f64) -> String {
    let r = 4.0f64.min(w / 2.0).min((base - y).max(0.0));
    format!("M{x:.1},{base:.1} V{:.1} Q{x:.1},{y:.1} {:.1},{y:.1} H{:.1} Q{:.1},{y:.1} {:.1},{:.1} V{base:.1} Z", y + r, x + r, x + w - r, x + w, x + w, y + r)
}

/// Columns per category, with a readout for the selected column and all values in the table.
#[component]
pub fn BarChart(title: String, unit: String, bars: Vec<(String, f64)>, series: usize) -> impl IntoView {
    responsive_chart(move |w| bar_drawing(title.clone(), unit.clone(), bars.clone(), series, w))
}

fn bar_drawing(title: String, unit: String, bars: Vec<(String, f64)>, series: usize, w: f64) -> AnyView {
    let id = title.to_lowercase().replace(|c: char| !c.is_alphanumeric(), "-");
    let menu = ChartMenu::new(&id, false, false);
    if bars.is_empty() {
        return view! {
            <figure class="chart" data-chart=id>
                {menu.empty_heading(&title)}
                <p class="empty">{t("ui.chart.no_data")}</p>
            </figure>
        }
        .into_any();
    }
    let max = bars.iter().map(|b| b.1).fold(0.0f64, f64::max);
    // headroom above the highest column, so the value over it stays inside the drawing
    let (_, top, ticks) = nice_ticks(0.0, (max * 1.15).max(1.0), 4.0);
    let decimals = tick_decimals(&ticks, 0);
    let scale = Scale::new(w, 0.0, bars.len() as f64, 0.0, top);
    let band = (w - ML - MR) / bars.len() as f64;
    let width = (band * 0.6).min(24.0);
    // Date labels and cap values each use their measured widths to choose their spacing.
    let label_width = bars.iter().map(|(name, _)| text_width(name, false)).fold(0.0, f64::max) + 12.0;
    let fitted = ((w - ML - MR) / label_width).floor().max(1.0) as usize;
    let every = bars.len().div_ceil(fitted).max(1);
    let hovered = RwSignal::new(None::<usize>);
    let table = bars.clone();
    let table_unit = unit.clone();
    let readout_bars = StoredValue::new(bars.clone());
    let readout_title = title.clone();
    let readout_unit = unit.clone();
    let readout = move || hovered.get().map(|index| readout_bars.with_value(|bars| {
        let (label, value) = &bars[index];
        let point = ML + band * (index as f64 + 0.5);
        chart_readout(label.clone(), [(readout_title.clone(), with_unit(*value, &readout_unit))], point / w)
    }));
    let (last_label, last_value) = &bars[bars.len() - 1];
    view! {
        <figure class="chart" data-chart=id>
            {menu.heading(&title)}
            <div class="chart-drawing">
            <svg class="plot" on:pointerleave=move |event: web_sys::PointerEvent| {
                if event.pointer_type() != "touch" { hovered.set(None); }
            } on:pointercancel=move |_| hovered.set(None) font-size="14" viewBox=format!("0 0 {w} {H}") data-drawing=drawing_kind(w) role="img" aria-label=title.clone()>
                <rect class="plot-ground" x={at(ML)} y={at(MT)} width={at(w - ML - MR)} height={at(H - MT - MB)} />
                <g class="gridlines">
                    {ticks
                        .iter()
                        .map(|v| {
                            let y = scale.y(*v);
                            view! {
                                <line x1={at(ML)} x2={at(w - MR)} y1={at(y)} y2={at(y)} />
                                <text class="tick" x={at(ML - 6.0)} y={at(y + 4.0)} text-anchor="end">{number(*v, decimals)}</text>
                            }
                        })
                        .collect_view()}
                </g>
                {svg_text("tick unit", 4.0, UNIT_BASELINE, None, unit.clone())}
                {bars
                    .iter()
                    .enumerate()
                    .map(|(i, (label, value))| {
                        let x = ML + band * i as f64 + (band - width) / 2.0;
                        let y = scale.y(*value);
                        view! {
                            <g class="bar" tabindex="0" aria-label=format!("{label}: {} {unit}", number(*value, 1))
                                on:pointerenter=move |_| hovered.set(Some(i)) on:pointerdown=move |_| hovered.set(Some(i))
                                on:focus=move |_| hovered.set(Some(i)) on:blur=move |_| hovered.set(None)
                                on:keydown=move |event: leptos::ev::KeyboardEvent| {
                                    if event.key() == "Escape" { hovered.set(None); }
                                }>
                                <path class=format!("fill s{series}") d=bar_path(x, y, width, H - MB) />
                                {(i % every == 0).then(|| {
                                    let at_x = centered_tick(x + width / 2.0, text_width(label, false) / 2.0, w);
                                    svg_text("tick", at_x, H - 10.0, Some("middle"), label.clone())
                                })}
                            </g>
                        }
                    })
                    .collect_view()}
                <line class="axis" x1={at(ML)} x2={at(w - MR)} y1={at(H - MB)} y2={at(H - MB)} />
            </svg>
            {readout}
            </div>
            <ul class="chart-ends"><li><SeriesKey colour=series dashed=false filled=true /><span>{abbreviated(last_label)}</span><span class="series-value">{with_unit(*last_value, &unit)}</span></li></ul>
            {menu.panel(().into_any(), Some(view! { <div class="scroll">
                    <table>
                        <thead><tr><th scope="col">{t("ui.chart.day")}</th><th scope="col">{abbreviated(&table_unit)}</th></tr></thead>
                        <tbody>
                            {table.into_iter().map(|(label, value)| view! { <tr><th scope="row">{abbreviated(&label)}</th><td>{number(value, 1)}</td></tr> }).collect_view()}
                        </tbody>
                    </table>
                </div> }.into_any()))}
        </figure>
    }
    .into_any()
}

/// Each (time, x, y) sample is one selectable dot. The two axis readings always belong to it.
/// Reference values outside the measured range can be included from the chart menu.
#[component]
pub fn Scatter(
    title: String,
    x_unit: String,
    y_unit: String,
    points: Vec<(f64, f64, f64)>,
    references: Vec<(String, f64)>,
    #[prop(optional)] unit: String,
    #[prop(optional)] chart: Option<String>,
) -> impl IntoView {
    let key = chart.unwrap_or_else(|| format!("scatter:{title}"));
    let all_references = {
        let key = key.clone();
        Memo::new(move |_| layout().references.contains(&key))
    };
    let selected_time = RwSignal::new(crate::chart_focus::reading_for(&key));
    responsive_chart(move |w| scatter_drawing(title.clone(), x_unit.clone(), y_unit.clone(), points.clone(), references.clone(), unit.clone(), key.clone(), all_references.get(), selected_time, w))
}

#[allow(clippy::too_many_arguments)]
fn scatter_drawing(title: String, x_unit: String, y_unit: String, points: Vec<(f64, f64, f64)>, references: Vec<(String, f64)>, unit: String, key: String, show_all: bool, selected_time: RwSignal<Option<f64>>, w: f64) -> AnyView {
    let id = title.to_lowercase().replace(|c: char| !c.is_alphanumeric(), "-");
    let menu = ChartMenu::new(&key, false, false);
    if points.is_empty() {
        return view! {
            <figure class="chart" data-chart=id>
                {menu.empty_heading(&title)}
                <p class="empty">{t("ui.chart.no_data")}</p>
            </figure>
        }
        .into_any();
    }
    let (xa, xb) = points.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), &(_, x, _)| (a.min(x), b.max(x)));
    let (pa, pb) = points.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), &(_, _, y)| (a.min(y), b.max(y)));
    let reach = (pb - pa).abs().max(1.0) * REFERENCE_REACH;
    let mut inside: Vec<(String, f64)> = Vec::new();
    let mut above: Vec<(String, f64)> = Vec::new();
    let mut below: Vec<(String, f64)> = Vec::new();
    for (name, v) in references {
        if show_all || (v >= pa - reach && v <= pb + reach) {
            inside.push((name, v));
        } else if v > pb {
            above.push((name, v));
        } else {
            below.push((name, v));
        }
    }
    above.sort_by(|a, b| b.1.total_cmp(&a.1));
    below.sort_by(|a, b| b.1.total_cmp(&a.1));
    let ys = points.iter().map(|p| p.2).chain(inside.iter().map(|r| r.1));
    let (ya, yb) = ys.fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| (a.min(v), b.max(v)));
    let (x0, x1, x_ticks) = nice_ticks(xa, xb, most_ticks(w - ML - MR));
    let (y0, y1, y_ticks) = nice_ticks(ya, yb, 5.0);
    let (x_decimals, y_decimals) = (tick_decimals(&x_ticks, 0), tick_decimals(&y_ticks, 0));
    let scale = Scale { bottom: MB_SCATTER, w, ..Scale::new(w, x0, x1, y0, y1) };
    // Centre the labels under their temperatures. The separate baseline lets
    // both end labels use the margins below the plot when text is enlarged.
    let candidates: Vec<_> = x_ticks.iter().map(|&value| {
        let label = number(value, x_decimals);
        let half = text_width(&label, false) / 2.;
        let x = centered_tick(scale.x(value), half, w);
        (label, x, half)
    }).collect();
    let mut x_labels = Vec::new();
    if let (Some(first), Some(last)) = (candidates.first(), candidates.last()) {
        let gap = 3.;
        let right_limit = last.1 - last.2 - gap;
        if first.1 + first.2 > right_limit {
            x_labels.push(&candidates[candidates.len() / 2]);
        } else {
            let mut next_left = f64::NEG_INFINITY;
            for candidate in &candidates[..candidates.len()-1] {
                let (_, x, half) = candidate;
                if x - half >= next_left && x + half <= right_limit {
                    x_labels.push(candidate);
                    next_left = x + half + gap;
                }
            }
            x_labels.push(last);
        }
    }
    let mut shown: Vec<_> = points.iter().step_by(points.len().div_ceil(2000)).copied().collect();
    if let Some(&latest) = points.last().filter(|point| shown.last() != Some(*point)) {
        shown.push(latest);
    }
    let samples = StoredValue::new(shown);
    let last = samples.with_value(|p| p.len() - 1);
    let selected = move || selected_time.get().and_then(|time| samples.with_value(|p| p.binary_search_by(|s| s.0.total_cmp(&time)).ok())).unwrap_or(last);
    let sample = move || samples.with_value(|p| p[selected()]);
    let inspect = move |event: leptos::ev::KeyboardEvent| {
        let key = event.key();
        if key == "Escape" { selected_time.set(None); return; }
        let Some(index) = inspection_step(&key, selected(), last) else { return; };
        event.prevent_default();
        selected_time.set(Some(samples.with_value(|p| p[index].0)));
    };
    let inspector_key = key.clone();
    let x_axis = t("ui.chart.horizontal_axis");
    let y_axis = t("ui.chart.vertical_axis");
    let spoken = {
        let x = format!("{x_axis} · {x_unit}");
        let y = format!("{y_axis} · {y_unit}");
        let unit = unit.clone();
        move || { let (_, a, b) = sample(); format!("{x} {}, {y} {}", with_unit(a, &unit), with_unit(b, &unit)) }
    };
    let readout_x = x_unit.clone();
    let readout_y = y_unit.clone();
    let readout_unit = unit.clone();
    let readout = move || selected_time.get().map(|_| {
        let (time, x, y) = sample();
        chart_readout(date_time(time), [
            (readout_x.clone(), with_unit(x, &readout_unit)),
            (readout_y.clone(), with_unit(y, &readout_unit)),
        ], scale.x(x) / w)
    });
    let legend = view! {
        <ul class="chart-ends">
            {inside.iter().map(|(name, value)| view! { <li><SeriesKey colour=0 dashed=true /><span>{abbreviated(name)}</span><span class="series-value">{with_unit(*value, &unit)}</span></li> }).collect_view()}
        </ul>
    };
    let list = |items: &[(String, f64)]| items.iter().map(|(n, v)| format!("{n} {}", with_unit(*v, &unit))).collect::<Vec<_>>().join(" · ");
    let outside = (!above.is_empty() || !below.is_empty()).then(|| {
        let show_references = move |_| {
            let key = key.clone();
            update_layout(move |l| {
                if !l.references.contains(&key) {
                    l.references.push(key);
                }
            })
        };
        view! {
            <p class="facts" data-facts="outside">
                {(!above.is_empty()).then(|| view! { <span><strong>{t("ui.chart.above")}</strong>" "{abbreviated(&list(&above))}</span> })}
                {(!below.is_empty()).then(|| view! { <span><strong>{t("ui.chart.below")}</strong>" "{abbreviated(&list(&below))}</span> })}
                " "
                <button type="button" class="link" on:click=show_references>{t("ui.chart.show_references")}</button>
            </p>
        }
    });
    let column_heading = |name: &str| if unit.is_empty() { name.to_string() } else { format!("{name} ({unit})") };
    let x_name = column_heading(&x_unit);
    let y_name = column_heading(&y_unit);
    let x_lines = axis_name_lines(&x_name, w - 2.0 * AXIS_NAME_MARGIN);
    let y_lines = axis_name_lines(&y_name, w - 2.0 * AXIS_NAME_MARGIN);
    let name_width = |lines: &[&str]| lines.iter().map(|line| text_width(line.trim_end(), false)).fold(0.0, f64::max);
    let x_center = centered_tick((ML + w - MR) / 2.0, name_width(&x_lines) / 2.0, w);
    let y_start = ML.min(w - name_width(&y_lines) - AXIS_NAME_MARGIN);
    let above_plot = y_lines.len().saturating_sub(1) as f64 * AXIS_TEXT_ROW;
    let below_plot = x_lines.len().saturating_sub(1) as f64 * AXIS_TEXT_ROW;
    let x_tick_y = H - MB_SCATTER + SCATTER_X_TICK_OFFSET;
    let x_name_y = x_tick_y + AXIS_TEXT_ROW + above_plot;
    let y_name_y = MT + SCATTER_Y_TICK_OFFSET - AXIS_TEXT_ROW;
    let h = x_name_y + AXIS_NAME_BOTTOM + below_plot;
    view! {
        <figure class="chart" data-chart=id>
            {menu.heading(&title)}
            <div class="chart-drawing" role="slider" tabindex="0" data-inspector=inspector_key data-inspected-time=move || selected_time.get().map(|time| time.to_string())
                aria-label=title.clone() aria-valuemin="1" aria-valuemax=(last + 1).to_string() aria-valuenow=move || (selected() + 1).to_string() aria-valuetext=spoken
                on:keydown=inspect on:blur=move |_| selected_time.set(None)>
            <svg class="plot scatter-plot" on:pointerleave=move |event: web_sys::PointerEvent| {
                // Touch leaves the element as soon as the finger lifts. Keep the tapped pair.
                if event.pointer_type() == "mouse" { selected_time.set(None); }
            } on:pointercancel=move |_| selected_time.set(None) font-size="14" viewBox=format!("0 0 {w} {h}") data-drawing=drawing_kind(w) role="img" aria-label=title.clone()>
                {axis_name(y_lines, y_start, y_name_y, "start")}
                {axis_name(x_lines, x_center, x_name_y, "middle")}
                <g transform=format!("translate(0,{})", at(above_plot))>
                <rect class="plot-ground" x={at(ML)} y={at(MT)} width={at(w - MR - ML)} height={at(H - MB_SCATTER - MT)} />
                <g class="gridlines">
                    {y_ticks
                        .iter()
                        .map(|v| {
                            let y = scale.y(*v);
                            view! {
                                <line x1={at(ML)} x2={at(w - MR)} y1={at(y)} y2={at(y)} />
                                <text class="tick" x={at(ML - 6.0)} y={at(y + SCATTER_Y_TICK_OFFSET)} text-anchor="end">{number(*v, y_decimals)}</text>
                            }
                        })
                        .collect_view()}
                    {x_labels.into_iter()
                        .map(|(label,x,_)| {
                            view! { <text class="tick" x={at(*x)} y={at(x_tick_y)} text-anchor="middle">{label.clone()}</text> }
                        })
                        .collect_view()}
                    <line class="axis" x1={at(ML)} x2={at(w - MR)} y1={at(H - MB_SCATTER)} y2={at(H - MB_SCATTER)} />
                </g>
                {inside.iter().map(|(_, v)| {
                    let y = scale.y(*v);
                    view! { <line class="series ref dashed" x1={at(ML)} x2={at(w - MR)} y1={at(y)} y2={at(y)} /> }
                }).collect_view()}
                {samples.with_value(|p| p.iter().map(|&(time, x, y)| {
                        let select = move |_| selected_time.set(Some(time));
                        view! {
                            <circle class="dot s1" on:pointerenter=select on:pointerdown=select cx={at(scale.x(x))} cy={at(scale.y(y))} r="4" />
                        }
                    }).collect_view())}
                {move || selected_time.get().map(|_| { let (_, x, y) = sample(); view! {
                    <circle class="scatter-selection" cx={at(scale.x(x))} cy={at(scale.y(y))} r="7" />
                } })}
                </g>
            </svg>
            {readout}
            </div>
            {legend}
            {menu.panel(outside.into_any(), Some(view! { <div class="scroll">
                    <table>
                        <thead><tr><th scope="col">{abbreviated(&column_heading(&x_unit))}</th><th scope="col">{abbreviated(&column_heading(&y_unit))}</th></tr></thead>
                        <tbody>
                            {points.iter().rev().take(MAX_ROWS).map(|(_, x, y)| view! { <tr><td>{number(*x, 1)}</td><td>{number(*y, 1)}</td></tr> }).collect_view()}
                        </tbody>
                    </table>
                </div> }.into_any()))}
        </figure>
    }
    .into_any()
}

#[derive(Clone, Debug, PartialEq)]
pub struct Segment {
    pub from: f64,
    pub to: f64,
    pub slot: usize,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TimelineRow {
    pub label: String,
    /// The segments, each ending at the next reading or where the recording has a gap.
    pub segments: Vec<Segment>,
    /// The number of readings the segments come from.
    pub readings: usize,
}

impl TimelineRow {
    /// Whether the row held one value through the period from `from` to `to`: at least two
    /// readings, one value, segments without a hole between them, covering at least half the
    /// period. One reading, or a gap, proves nothing.
    fn unchanged(&self, from: f64, to: f64) -> bool {
        let (Some(first), Some(last)) = (self.segments.first(), self.segments.last()) else { return false };
        self.readings >= 2
            && to > from
            && last.to - first.from >= (to - from) / 2.0
            && self.segments.windows(2).all(|w| w[0].label == w[1].label && (w[1].from - w[0].to).abs() < 1e-6)
    }
}

/// Custom properties of an element, set through the CSSOM: a content security policy with
/// `style-src 'self'` refuses a style attribute.
pub fn properties(values: Vec<(&'static str, String)>) -> NodeRef<leptos::html::Span> {
    let node = NodeRef::<leptos::html::Span>::new();
    node.on_load(move |element| {
        let html: &web_sys::HtmlElement = element.as_ref();
        let style = web_sys::HtmlElement::style(html);
        for (name, value) in &values {
            let _ = style.set_property(name, value);
        }
    });
    node
}

/// One row per state; each stretch of equal value is a block in the colour of its value. The rows
/// that held one value through the whole period are folded into one line that names each of them
/// with its value; the table keeps every row.
#[component]
pub fn Timeline(title: String, rows: Vec<TimelineRow>, from: f64, to: f64, #[prop(optional)] band: bool) -> impl IntoView {
    let rows: Vec<TimelineRow> = rows.into_iter().filter(|r| !r.segments.is_empty()).collect();
    let menu = ChartMenu::new("timeline", band, false);
    if rows.is_empty() {
        return view! {
            <figure class="chart" data-chart="timeline">
                {menu.empty_heading(&title)}
                <p class="empty">{t("ui.chart.no_data")}</p>
            </figure>
        }
        .into_any();
    }
    let (unchanged, changed): (Vec<&TimelineRow>, Vec<&TimelineRow>) = rows.iter().partition(|r| r.unchanged(from, to));
    let span = (to - from).max(1.0);
    let percent = move |t: f64| ((t - from) / span * 100.0).clamp(0.0, 100.0);
    let (axis_track, axis_width) = drawing_size();
    let (ticks, step) = time_ticks(from, to, 6.0);
    let labels: Vec<_> = ticks.into_iter().map(|time| (percent(time) / 100.0, tick(time, step, span))).collect();
    let axis = move || {
        let width = axis_width.get();
        let mut previous_right = f64::NEG_INFINITY;
        labels.iter().filter_map(|(position, label)| {
            let label_width = text_width(label, false);
            let left = (position * width - label_width / 2.0).clamp(0.0, (width - label_width).max(0.0));
            if left < previous_right + 4.0 { return None; }
            previous_right = left + label_width;
            let at = 100.0 * left / width;
            Some(view! { <span class="timeline-tick" node_ref=properties(vec![("--at", format!("{at:.3}"))])>{label.clone()}</span> })
        }).collect_view()
    };
    let bars = changed
        .iter()
        .map(|row| {
            let segments = row
                .segments
                .iter()
                .map(|s| {
                    let start = percent(s.from);
                    let width = (percent(s.to) - start).max(0.0);
                    view! {
                        <span
                            class=format!("bar s{}", s.slot)
                            node_ref=properties(vec![
                                ("--start", format!("{start:.3}")),
                                ("--width", format!("{width:.3}")),
                                ("--chars", s.label.chars().count().to_string()),
                            ])
                            data-from=s.from.to_string()
                            title=format!("{}: {} – {}", s.label, date_time(s.from), date_time(s.to))
                        >
                            <span class="bar-text">{abbreviated(&s.label)}</span>
                        </span>
                    }
                })
                .collect_view();
            view! {
                <div class="timeline-row" data-row=row.label.clone()>
                    <span class="timeline-label" title=row.label.clone()>{abbreviated(&row.label)}</span>
                    <div class="timeline-track">{segments}</div>
                </div>
            }
        })
        .collect_view();
    let folded = (!unchanged.is_empty()).then(|| {
        let count = unchanged.len();
        let items = unchanged
            .iter()
            .map(|r| {
                let value = r.segments.first().map(|s| s.label.clone()).unwrap_or_default();
                view! { <dt>{abbreviated(&r.label)}</dt><dd>{abbreviated(&value)}</dd> }
            })
            .collect_view();
        view! {
            <details class="unchanged" data-disclosure="timeline:unchanged" open=is_open("timeline:unchanged", false) on:toggle=remember_open>
                <summary>{tf("ui.chart.unchanged_states", &[("count", count.to_string())])}</summary>
                <dl>{items}</dl>
            </details>
        }
    });
    let any_changed = !changed.is_empty();
    view! {
        <div class="chart-frame">
        <figure class="chart timeline" data-chart="timeline" data-from=from.to_string() data-to=to.to_string()>
            {menu.heading(&title)}
            {any_changed.then(|| view! {
                <div class="timeline-rows" role="img" aria-label=title.clone()>
                    {bars}
                    <div class="timeline-row timeline-axis" aria-hidden="true">
                        <span class="timeline-label"></span>
                        <div class="timeline-track" node_ref=axis_track>{axis}</div>
                    </div>
                </div>
            })}
            <ul class="chart-ends">
                {rows.iter().filter_map(|row| row.segments.last().map(|segment| view! {
                    <li><SeriesKey colour=segment.slot dashed=false filled=true /><span>{abbreviated(&row.label)}</span><span class="series-value">{abbreviated(&segment.label)}</span></li>
                })).collect_view()}
            </ul>
            {(!band).then(|| menu.panel(folded.into_any(), Some(timeline_table(&rows))))}
        </figure>
        </div>
    }
    .into_any()
}

pub(crate) fn timeline_table(rows: &[TimelineRow]) -> AnyView {
    let intervals = rows.iter().flat_map(|row| {
        row.segments.iter().map(move |segment| view! {
            <tr>
                <th scope="row">{table_label(&row.label)}</th>
                <td>{abbreviated(&segment.label)}</td>
                <td>{date_time(segment.from)}</td>
                <td>{date_time(segment.to)}</td>
            </tr>
        })
    }).collect_view();
    view! {
        <div class="scroll"><table>
            <thead><tr>
                <th scope="col">{t("ui.table.state")}</th>
                <th scope="col">{t("ui.table.value")}</th>
                <th scope="col">{t("ui.table.from")}</th>
                <th scope="col">{t("ui.table.to")}</th>
            </tr></thead>
            <tbody>{intervals}</tbody>
        </table></div>
    }.into_any()
}

/// One series of a stacked bar chart: a value per column, `None` where it has none. A projected
/// series is an estimate for time without recording: its parts are filled lightly in the colour
/// of its `slot` with a dashed outline in that colour, as is the swatch before its name, so the
/// projection of each consumer keeps the colour of its consumer. Slot 0 is the reference ink,
/// for a projection of every consumer together.
#[derive(Clone, Debug, PartialEq)]
pub struct Stack {
    pub label: String,
    pub slot: usize,
    pub values: Vec<Option<f64>>,
    pub projected: bool,
}

/// The class of a part of a stack or of its swatch: its colour slot, and the mark of the
/// projection.
fn stack_class(slot: usize, projected: bool) -> String {
    if projected { format!("fill s{slot} projected") } else { format!("fill s{slot}") }
}

/// A column per period with the series stacked in it, a readout with the selected total and a table whose
/// last column, `total`, sums each row. A column without any value stays empty, so a gap in the
/// data shows as a gap; `empty` is the sentence when no column has a value.
#[component]
pub fn StackedBarChart(title: String, unit: String, labels: Vec<String>, stacks: Vec<Stack>, decimals: usize, empty: String, total: String) -> impl IntoView {
    responsive_chart(move |w| stacked_drawing(title.clone(), unit.clone(), labels.clone(), stacks.clone(), decimals, empty.clone(), total.clone(), w))
}

#[allow(clippy::too_many_arguments)]
fn stacked_drawing(title: String, unit: String, labels: Vec<String>, stacks: Vec<Stack>, decimals: usize, empty: String, total: String, w: f64) -> AnyView {
    let id = title.to_lowercase().replace(|c: char| !c.is_alphanumeric(), "-");
    let value = |s: &Stack, i: usize| s.values.get(i).copied().flatten();
    let menu = ChartMenu::new(&id, false, false);
    if !stacks.iter().any(|s| (0..labels.len()).any(|i| value(s, i).is_some())) {
        return view! {
            <figure class="chart" data-chart=id data-empty="true">
                {menu.empty_heading(&title)}
                <p class="empty">{empty}</p>
            </figure>
        }
        .into_any();
    }
    let totals: Vec<Option<f64>> = (0..labels.len())
        .map(|i| {
            let parts: Vec<f64> = stacks.iter().filter_map(|s| value(s, i)).collect();
            (!parts.is_empty()).then(|| parts.iter().sum())
        })
        .collect();
    // positive parts stack up from zero, negative parts, such as a credit, down from zero
    let stacked = |i: usize, positive: bool| stacks.iter().filter_map(|s| value(s, i)).filter(|v| (*v > 0.0) == positive).sum::<f64>();
    let high = (0..labels.len()).map(|i| stacked(i, true)).fold(0.0f64, f64::max);
    let low = (0..labels.len()).map(|i| stacked(i, false)).fold(0.0f64, f64::min);
    let span = (high - low).max(1e-3);
    let lowest = if low < 0.0 { low - span * 0.1 } else { 0.0 };
    let highest = if high > 0.0 { high + span * 0.1 } else { 0.0 };
    let (bottom_value, top_value, ticks) = nice_ticks(lowest, highest.max(lowest + 1e-3), 4.0);
    let tick_places = tick_decimals(&ticks, 0);
    let h = H;
    let scale = Scale::new(w, 0.0, labels.len() as f64, bottom_value, top_value);
    let plot_right = scale.plot_right();
    let zero = scale.y(0.0);
    let band = (plot_right - ML) / labels.len() as f64;
    let width = (band * 0.7).min(28.0);
    let readings = StoredValue::new(labels.iter().zip(&totals).map(|(label, amount)| amount.map(|amount|
        (label.clone(), format!("{} {unit}", number(amount, decimals)).trim_end().to_owned()))).collect::<Vec<_>>());
    let occupied: Vec<_> = totals.iter().enumerate().filter_map(|(index, value)| value.map(|_| index)).collect();
    let count = occupied.len();
    let occupied = StoredValue::new(occupied);
    let selected_column = RwSignal::new(None::<usize>);
    let selected = move || occupied.with_value(|columns| selected_column.get()
        .and_then(|column| columns.binary_search(&column).ok()).unwrap_or(count - 1));
    let move_pointer = move |event: web_sys::PointerEvent| {
        let column = pointer_x(&event, w).filter(|x| (ML..plot_right).contains(x)).map(|x| ((x - ML) / band).floor() as usize)
            .filter(|&column| readings.with_value(|items| items.get(column).is_some_and(Option::is_some)));
        selected_column.set(column);
    };
    let inspect = move |event: leptos::ev::KeyboardEvent| {
        let key = event.key();
        if key == "Escape" { selected_column.set(None); return; }
        let Some(index) = inspection_step(&key, selected(), count - 1) else { return; };
        event.prevent_default();
        selected_column.set(Some(occupied.with_value(|columns| columns[index])));
    };
    let readout_total = total.clone();
    let readout = move || selected_column.get().and_then(|column| readings.with_value(|items| {
        let (label, value) = items.get(column)?.as_ref()?;
        Some(chart_readout(label.clone(), [(readout_total.clone(), value.clone())], (ML + band * (column as f64 + 0.5)) / w))
    }));
    let spoken_total = total.clone();
    let spoken = move || {
        let index = selected();
        let column = occupied.with_value(|columns| columns[index]);
        readings.with_value(|items| items[column].as_ref().map(|(label, value)| format!("{label}, {spoken_total} {value}")))
    };
    let label_width = labels.iter().map(|name| text_width(name, false)).fold(0.0, f64::max) + 12.0;
    let fitted = ((plot_right - ML) / label_width).floor().max(1.0) as usize;
    let every = labels.len().div_ceil(fitted).max(1);
    let columns = (0..labels.len())
        .map(|i| {
            let x = ML + band * i as f64 + (band - width) / 2.0;
            let (mut up, mut down) = (0.0, 0.0);
            let parts = stacks
                .iter()
                .filter_map(|s| {
                    let v = value(s, i).filter(|v| *v != 0.0)?;
                    let base = if v > 0.0 { &mut up } else { &mut down };
                    let (from, to) = (scale.y(*base), scale.y(*base + v));
                    *base += v;
                    let text = format!("{}: {}: {} {unit}", labels[i], s.label, number(v, decimals));
                    let title = match abbr_title(&text) {
                        Some(expansion) => format!("{text}\n{expansion}"),
                        None => text,
                    };
                    Some(view! {
                        <rect class=stack_class(s.slot, s.projected) aria-label=title data-value=v.to_string() data-projected=s.projected.then_some("true") x={at(x)} y={at(from.min(to))} width={at(width)} height={at((from - to).abs())} />
                    })
                })
                .collect_view();
            let label = (i % every == 0).then(|| {
                let (at_x, anchor) = x_label_place(x + width / 2.0, &labels[i], plot_right, w);
                svg_text("tick", at_x, h - 10.0, Some(anchor), labels[i].clone())
            });
            view! { <g class="bar" data-column=i.to_string()>{parts}{label}</g> }
        })
        .collect_view();
    let rows = (0..labels.len())
        .map(|i| {
            let cells = stacks.iter().map(|s| view! { <td data-label=s.label.clone()>{value(s, i).map(|v| number(v, decimals)).unwrap_or_default()}</td> }).collect_view();
            view! {
                <tr>
                    <th scope="row">{abbreviated(&labels[i])}</th>
                    {cells}
                    <td data-label=total.clone()>{totals[i].map(|v| number(v, decimals)).unwrap_or_default()}</td>
                </tr>
            }
        })
        .collect_view();
    view! {
        <figure class="chart" data-chart=id>
            {menu.heading(&title)}
            <div class="chart-drawing" role="slider" tabindex="0" aria-label=title.clone()
                aria-valuemin="1" aria-valuemax=count.to_string() aria-valuenow=move || (selected() + 1).to_string()
                aria-valuetext=spoken on:keydown=inspect on:blur=move |_| selected_column.set(None)>
            <svg class="plot" font-size="14" viewBox=format!("0 0 {w} {h}") data-drawing=drawing_kind(w) role="img" aria-label=title.clone()
                on:pointerdown=move_pointer on:pointermove=move_pointer on:pointerleave=move |event: web_sys::PointerEvent| {
                    if event.pointer_type() != "touch" { selected_column.set(None); }
                } on:pointercancel=move |_| selected_column.set(None)>
                <rect class="plot-ground" x={at(ML)} y={at(MT)} width={at(plot_right - ML)} height={at(h - MB - MT)} />
                <g class="gridlines">
                    {ticks
                        .iter()
                        .map(|v| {
                            let y = scale.y(*v);
                            view! {
                                <line x1={at(ML)} x2={at(plot_right)} y1={at(y)} y2={at(y)} />
                                <text class="tick" x={at(ML - 6.0)} y={at(y + 4.0)} text-anchor="end">{number(*v, tick_places)}</text>
                            }
                        })
                        .collect_view()}
                </g>
                {svg_text("tick unit", 4.0, UNIT_BASELINE, None, unit.clone())}
                {columns}
                <line class="axis" data-zero="true" x1={at(ML)} x2={at(plot_right)} y1={at(zero)} y2={at(zero)} />
            </svg>
            {readout}
            </div>
            {menu.panel(view! { <p class="period-totals">{t("ui.chart.period_totals")}</p> }.into_any(), Some(view! { <div class="scroll">
                    <table>
                        <thead>
                            <tr>
                                <th scope="col">{t("ui.chart.time")}</th>
                                {stacks.iter().map(|s| view! { <th scope="col">{table_label(&s.label)}</th> }).collect_view()}
                                <th scope="col">{abbreviated(&total)}</th>
                            </tr>
                        </thead>
                        <tbody>{rows}</tbody>
                    </table>
                </div> }.into_any()))}
        </figure>
    }
    .into_any()
}

#[cfg(test)]
mod tests {
    #[test]
    fn confirmed_empty_series_are_optional_for_experts_and_zero_is_a_reading() {
        use super::{Level, Line};
        let mut line = Line::new("flow".into(), "Flow".into(), "Flow".into(), 1, Vec::new());
        for level in Level::ALL { assert!(line.offered(level)); }
        line.confirmed_empty = true;
        assert!(!line.offered(Level::Beginner));
        assert!(!line.offered(Level::Standard));
        assert!(line.offered(Level::Expert));
        assert!(line.starts_hidden(false));
        assert!(!line.starts_hidden(true));
        line.points.push((10., 0.));
        for level in Level::ALL { assert!(line.offered(level)); }
        assert!(!line.starts_hidden(false));
    }

    #[test]
    fn axis_labels_preserve_the_scale_values_on_either_side_of_zero() {
        for (from, to, places) in [(31., 42., 1), (-42., -31., 1), (-0.006, 0.006, 4), (-4., 4., 0)] {
            let (_, _, values) = super::nice_ticks(from, to, 5.);
            assert_eq!(super::tick_decimals(&values, 0), places, "{values:?}");
        }
        assert_eq!(super::tick_decimals(&[1., 2.], 1), 1);
    }

    use super::{Segment, TimelineRow, unchanged};

    const DAY: f64 = 86400.0;

    /// A reading every five minutes from `from` to `to` with one value.
    fn steady(from: f64, to: f64, value: f64) -> Vec<(f64, f64)> {
        (0_u32..).map(|i| from + 300.0 * f64::from(i)).take_while(|t| *t <= to).map(|t| (t, value)).collect()
    }

    fn row(segments: &[(f64, f64, &str)], readings: usize) -> TimelineRow {
        TimelineRow {
            label: "Betriebsart".into(),
            segments: segments.iter().map(|(from, to, label)| Segment { from: *from, to: *to, slot: 1, label: (*label).into() }).collect(),
            readings,
        }
    }

    #[test]
    fn f24_a_projected_part_keeps_the_colour_of_its_consumer() {
        assert_eq!(super::stack_class(3, false), "fill s3");
        assert_eq!(super::stack_class(3, true), "fill s3 projected");
        assert_eq!(super::stack_class(0, true), "fill s0 projected", "the projection of every consumer together");
    }

    #[test]
    fn chart_inspection_includes_a_reference_sample_between_two_measured_times() {
        let line = |points| super::Line::new("".into(), "".into(), "".into(), 1, points);
        let measured = line(vec![(0.0, 0.0), (300.0, 5.0)]);
        let reference = line(vec![(-30.0, 55.0), (30.0, 55.0), (270.0, 55.0), (300.0, 55.0), (330.0, 55.0)]);
        assert_eq!(super::inspection_times(&[&measured, &reference], 0.0, 300.0), [0.0, 30.0, 270.0, 300.0]);
        assert_eq!(super::reading_at(&measured, 30.0), None);
        assert_eq!(super::reading_at(&reference, 30.0), Some(55.0));
    }

    #[test]
    fn f30_changing_sample_intervals_keep_the_curve_and_gaps_keep_isolated_points() {
        let mut times = vec![0.0];
        for step in [300.0; 10].into_iter().chain([150.0, 75.0, 38.0, 19.0, 9.0, 5.0]).chain([3.0; 60]).chain([300.0; 5]) {
            times.push(times.last().unwrap() + step);
        }
        let mut samples: Vec<_> = times.into_iter().enumerate().map(|(i, t)| (t, if i == 4 { 80.0 } else { 20.0 })).collect();
        let end = samples.last().unwrap().0;
        samples.extend([(end + 1800.0, 35.0), (end + 3600.0, 60.0), (end + 3603.0, 40.0), (end + 3606.0, 20.0), (end + 3609.0, 30.0)]);
        let scale = super::Scale::new(640.0, 0.0, end + 3609.0, 0.0, 100.0);
        let drawing = super::path(&samples, &[], &scale, false);
        assert_eq!(drawing.matches('M').count(), 3, "both changes in sampling interval stay connected, the two outages break the curve");
        assert!(drawing.contains(&format!("L{:.1},{:.1} ", scale.x(1200.0), scale.y(80.0))), "the older peak is drawn");
        assert!(drawing.contains(&format!("M{:.1},{:.1} l0,0 ", scale.x(end + 1800.0), scale.y(35.0))), "the isolated sample leaves a visible round mark");
        let explicit = super::path(&samples, &[450.0], &scale, true);
        assert_eq!(explicit.matches('M').count(), 2, "an authoritative source determines the breaks even when returned samples are far apart");
        let older = [(0.0, 10.0), (300.0, 31.0), (600.0, 22.0)];
        let separated = super::path(&older, &[3.0, 303.0], &scale, true);
        for (at, value) in older {
            assert!(separated.contains(&format!("M{:.1},{:.1} l0,0 ", scale.x(at), scale.y(value))), "a recorded value stays visible even when the interval of its older source is unknown");
        }
    }

    #[test]
    fn f30_a_dense_trace_keeps_the_measured_peak_the_last_sample_and_the_recording_gap() {
        let mut points: Vec<_> = (0..4000).filter(|i| *i != 2000).map(|i| (f64::from(i), 0.0)).collect();
        points[1234].1 = 80.0;
        points.last_mut().unwrap().1 = 25.0;
        let scale = super::Scale::new(640.0, 0.0, 3999.0, 0.0, 100.0);
        let drawing = super::path(&points, &[2000.0], &scale, false);
        assert_eq!(drawing.matches('M').count(), 2);
        assert!(drawing.contains(&format!("L{:.1},{:.1} ", scale.x(1234.0), scale.y(80.0))));
        assert!(drawing.ends_with(&format!("L{:.1},{:.1} ", scale.x(3999.0), scale.y(25.0))));
        let line = super::Line::new("test".into(), "test".into(), "test".into(), 1, points);
        assert_eq!(super::reading_at(&line, 2000.0), None);
        assert_eq!(super::reading_at(&line, 1234.0), Some(80.0));
    }

    #[test]
    fn f30_an_equal_series_over_the_period_is_unchanged() {
        assert!(unchanged(&steady(0.0, DAY, 20.0), None, &[], 0.0, DAY));
        assert!(unchanged(&steady(0.0, DAY, 20.0), Some((20.0, 20.0)), &[], 0.0, DAY));
    }

    #[test]
    fn f30_one_reading_a_recorded_gap_or_a_change_proves_nothing() {
        assert!(!unchanged(&[(DAY / 2.0, 20.0)], None, &[], 0.0, DAY), "one reading");
        // 20, no value, 20: the known gap breaks it, also over the readings' own span
        assert!(!unchanged(&[(0.0, 20.0), (3600.0, 20.0)], None, &[1800.0], 0.0, 3600.0), "a recorded gap");
        assert!(!unchanged(&steady(0.0, DAY, 20.0), None, &[DAY / 2.0], 0.0, DAY), "a recorded gap in a full day");
        // a gap of the recording outside the chosen period does not count
        assert!(unchanged(&steady(0.0, DAY, 20.0), None, &[-600.0], 0.0, DAY));
        // two readings far apart in the chosen period: no step longer than a quarter of it
        assert!(!unchanged(&[(0.0, 20.0), (DAY, 20.0)], None, &[], 0.0, DAY), "two readings a day apart");
        let mut changed = steady(0.0, DAY, 20.0);
        changed[10].1 = 20.5;
        assert!(!unchanged(&changed, None, &[], 0.0, DAY), "a changed reading");
        assert!(!unchanged(&steady(0.0, DAY, 20.0), Some((19.5, 20.0)), &[], 0.0, DAY), "a minimum inside an average");
    }

    #[test]
    fn f30_the_chosen_period_counts_not_the_span_of_the_readings() {
        // readings over the last two hours of a seven-day period cover far less than half of it
        let week = 7.0 * DAY;
        assert!(!unchanged(&steady(week - 7200.0, week, 20.0), None, &[], 0.0, week));
        assert!(unchanged(&steady(week - 7200.0, week, 20.0), None, &[], week - 7200.0, week));
    }

    #[test]
    fn f30_a_state_row_is_unchanged_only_with_two_readings_without_a_hole_over_half_the_period() {
        assert!(row(&[(0.0, DAY, "Heizen")], 288).unchanged(0.0, DAY));
        assert!(!row(&[(0.0, DAY, "Heizen")], 1).unchanged(0.0, DAY), "one reading");
        assert!(!row(&[(0.0, 3600.0, "Heizen"), (7200.0, DAY, "Heizen")], 100).unchanged(0.0, DAY), "a hole between the segments");
        assert!(!row(&[(0.0, 3600.0, "Heizen"), (3600.0, DAY, "Kühlen")], 100).unchanged(0.0, DAY), "a change");
        assert!(!row(&[(0.0, 3600.0, "Heizen")], 13).unchanged(0.0, DAY), "less than half the period");
        assert!(!row(&[], 0).unchanged(0.0, DAY));
    }

    #[test]
    fn the_inspected_value_refers_to_the_selected_measurement() {
        let line = super::Line::new("sensor".into(), "Vorlauf".into(), "Vorlauf".into(), 1, vec![(10.0, 0.0), (20.0, 25.0)]);
        assert_eq!(super::reading_at(&line, 10.0), Some(0.0));
        assert_eq!(super::reading_at(&line, 15.0), None);
        assert_eq!(super::reading_at(&line, 20.0), Some(25.0));
        assert_eq!(line.last(), Some(25.0));
    }
}
