//! Charts drawn as SVG by the components themselves. Colours come from the theme tokens of the
//! stylesheet through the classes `s1` … `s11` and `ref`; text always wears text tokens.
//!
//! Full-width plots retain compact endpoint values; full names and values share the controls
//! below them. Unchanged series retain named references; «Datenreihen» keeps every series
//! selectable and each table retains the underlying values.

use crate::format::{date_time, number, tick};
use crate::icons::{Icon, icon};
use crate::text::{abbr_title, abbreviated, t, table_label, tf};
use crate::view::{layout, update_layout};
use leptos::prelude::*;

/// Fallback before a chart measures its own card, in logical units at a 16-unit root font.
const W: f64 = 640.0;
const H: f64 = 260.0;
const ML: f64 = 56.0;
const MR: f64 = 16.0;
/// The unit of the y axis stands above the plot, in a row of its own; the ticks start below it.
const MT: f64 = 42.0;
const UNIT_BASELINE: f64 = 20.0;
const MB: f64 = 30.0;
/// Space above the horizontal axis reserved below the last endpoint label.
const END_BOTTOM: f64 = 6.0;
/// The heating curve names its axes in wrapping HTML above and below the drawing.
const MB_SCATTER: f64 = MB;
/// The width of a character of the labels at the size of their text (`--size-tick`, 0.875rem,
/// 14 viewBox units), in viewBox units: the estimate where no browser measures the text.
const CHAR: f64 = 7.6;
/// The height of a line of a label.
const LINE: f64 = 15.0;
/// One value occupies about 20 viewBox units at the standard font size.
/// Space the baselines by 28 so equal readings remain easy to distinguish.
const LABEL_GAP: f64 = 13.0;
/// Point budget for a continuous line. Readouts and tables use the recorded samples.
const MAX_POINTS: usize = 800;
/// Most rows in the table view of a chart.
const MAX_ROWS: usize = 300;
/// A reference line that widens the measured range by more than this share is named below the
/// drawing instead, so the plot keeps the scale of what was measured.
const REFERENCE_REACH: f64 = 0.25;
/// Two series run together where this share of their paired samples lies within the threshold.
const TOGETHER_SHARE: f64 = 0.95;

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    /// The stable key of the series, for its switch and the stored choice.
    pub key: String,
    /// The full name: tooltip, table, «Reihen» and the accessible name.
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
    /// The times the recording holds no value of the series, such as a read that failed.
    pub gaps: Vec<f64>,
    /// The recorder supplied every break before reducing the series to the display resolution.
    pub explicit_gaps: bool,
}

impl Line {
    /// A line with its points and nothing else set.
    pub fn new(key: String, label: String, short: String, slot: usize, points: Vec<(f64, f64)>) -> Line {
        Line { key, label, short, slot, points, bounds: None, default_off: false, gaps: Vec::new(), explicit_gaps: false }
    }

    fn last(&self) -> Option<f64> {
        self.points.last().map(|p| p.1)
    }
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
            if measured > ML + MR && (width.get_untracked() - measured).abs() > 0.5 {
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
fn x_label_place(x: f64, label: &str, right: f64) -> (f64, &'static str) {
    let half = text_width(label, false) / 2.0;
    // Leave room between the first time label and the lowest value on the vertical axis.
    let left = ML + 4.0;
    if x - half < left { (left, "start") }
    else if x + half > right { (right, "end") }
    else { (x, "middle") }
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

/// The decimals with which every label of a tick list differs from the others.
fn tick_decimals(ticks: &[f64], least: usize) -> usize {
    (least..=4)
        .find(|d| {
            let labels: std::collections::HashSet<String> = ticks.iter().map(|v| number(*v, *d)).collect();
            labels.len() == ticks.len()
        })
        .unwrap_or(4)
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
fn reading_at(line: &Line, time: f64) -> Option<f64> {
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

/// A number with the unit of its chart, in one piece.
fn with_unit(value: f64, unit: &str) -> String {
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

/// SVG text boxes include ascent and descent, also when the visible letters have no descender.
fn reference_font() -> (f64, f64) {
    text_metrics("Hg", false).map(|(metrics, scale)| (
        (metrics.font_bounding_box_ascent() / scale).ceil().max(LINE),
        (metrics.font_bounding_box_descent() / scale).ceil().max(5.0),
    )).unwrap_or((LINE, 5.0))
}

/// The soft hyphen of a name: where the text of the language allows a word to break, at a compound
/// boundary or after a whole syllable. A label breaks a word nowhere else.
const SOFT_HYPHEN: char = '\u{ad}';

/// A text without its soft hyphens, as it is shown where no word breaks.
fn plain(text: &str) -> String {
    text.chars().filter(|c| *c != SOFT_HYPHEN).collect()
}

/// The lines of `text` that each `fits`: broken at a space, after a colon where `colon` is set, and
/// at a soft hyphen of a word, where the line takes as many of its syllables as fit with the hyphen
/// shown. A word without a soft hyphen, and a syllable too wide for a line of its own, stays whole:
/// no word breaks anywhere else. No line holds a soft hyphen.
fn break_lines(text: &str, fits: &impl Fn(&str) -> bool, colon: bool) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut current = String::new();
    for word in text.split(' ') {
        let mut syllables: Vec<&str> = word.split(SOFT_HYPHEN).collect();
        loop {
            let joined = |piece: &str| if current.is_empty() { piece.to_owned() } else { format!("{current} {piece}") };
            let rest = syllables.concat();
            let after_colon = colon && current.ends_with(':');
            if !after_colon && fits(&joined(&rest)) {
                current = joined(&rest);
                break;
            }
            // the most syllables that fit on this line, with the hyphen
            let take = if after_colon { None } else { (1..syllables.len()).rev().find(|k| fits(&joined(&format!("{}-", syllables[..*k].concat())))) };
            match take {
                Some(k) => {
                    lines.push(joined(&format!("{}-", syllables[..k].concat())));
                    current = String::new();
                    syllables.drain(..k);
                }
                None if !current.is_empty() => lines.push(std::mem::take(&mut current)),
                None if syllables.len() == 1 => {
                    current = rest;
                    break;
                }
                None => {
                    lines.push(format!("{}-", syllables[0]));
                    syllables.drain(..1);
                }
            }
        }
    }
    lines.push(current);
    lines
}


/// The lines of a label of `width` units: the name broken after a colon or at a space where it
/// is too long, a word wider than `width` at a soft hyphen with a hyphen shown, and the value on the
/// last line where it fits, else on a line of its own. No line holds a soft hyphen.
fn label_lines(name: &str, value: &str, width: f64) -> Vec<(String, bool)> {
    let fits = |text: &str| text_width(text, true) <= width;
    let mut out: Vec<(String, bool)> = break_lines(name, &fits, true).into_iter().map(|l| (l, false)).collect();
    // a broken name takes the value on its last line where it fits there: «Austritt 36.7 °C»
    let last = out.last().map(|l| l.0.clone()).unwrap_or_default();
    if out.len() > 1 && fits(&format!("{last} {value}")) {
        out.pop();
        out.push((format!("{last} \u{0}{value}"), true));
    } else {
        out.push((value.to_owned(), true));
    }
    out
}

/// One label at the end of a line: its lines and the y of the end of its line.
struct EndLabel {
    slot: usize,
    lines: Vec<(String, bool)>,
    anchor: f64,
    top: f64,
}

/// Places the labels in the order of their lines, at least a line apart, inside the plot height.
fn place_labels(mut labels: Vec<EndLabel>, top: f64, bottom: f64) -> Vec<EndLabel> {
    labels.sort_by(|a, b| a.anchor.total_cmp(&b.anchor));
    let height = |l: &EndLabel| l.lines.len() as f64 * LINE;
    let mut floor = top;
    for label in labels.iter_mut() {
        label.top = (label.anchor - LINE / 2.0).max(floor);
        floor = label.top + height(label) + LABEL_GAP;
    }
    // where the last label leaves the plot, the labels move up from the end
    let mut ceiling = bottom;
    for label in labels.iter_mut().rev() {
        if label.top + height(label) > ceiling {
            label.top = ceiling - height(label);
        }
        ceiling = label.top - LABEL_GAP;
    }
    labels
}

/// The height of a line chart whose labels at the line ends have these numbers of lines: `H`, or
/// more where their labels would run into the time axis. Keep the top inset and the
/// clearance above the horizontal axis used by `place_labels`.
fn drawing_height(lines: impl Iterator<Item = usize>) -> f64 {
    let (count, total) = lines.fold((0_usize, 0_usize), |(c, t), n| (c + 1, t + n));
    let needed = total as f64 * LINE + count.saturating_sub(1) as f64 * LABEL_GAP;
    H.max(needed + 4.0 + MB + END_BOTTOM)
}

/// The lines of a text in `width` units: broken at a space, a word wider than `width` at a soft
/// hyphen with a hyphen shown; no line holds a soft hyphen.
fn text_lines(text: &str, width: f64, bold: bool) -> Vec<String> {
    break_lines(text, &|t: &str| text_width(t, bold) <= width, false)
}

#[derive(Clone, Copy)]
struct LabelBox {
    left: f64,
    right: f64,
    top: f64,
    bottom: f64,
}

struct ReferenceLabel {
    x: f64,
    baseline: f64,
    leading: f64,
    lines: Vec<String>,
}

/// Try the requested height first, then the free edges nearest to the reference line.
/// If a name cannot fit, the complete set of names and values is shown in the HTML legend.
fn place_reference_labels(names: Vec<(f64, String)>, bottom: f64, plot_right: f64) -> Vec<ReferenceLabel> {
    const GAP: f64 = 4.0;
    let (left, right) = (ML + 6.0, plot_right - 6.0);
    let (ascent, descent) = reference_font();
    let leading = ascent + descent + 2.0;
    let mut boxes: Vec<LabelBox> = Vec::new();
    let mut labels = Vec::new();
    let heights: Vec<_> = names.iter().map(|(y, _)| *y).collect();
    // The uppermost labels have least room above their line. Place them before lower
    // labels can occupy that space, then restore the series order for the SVG.
    let mut ordered: Vec<_> = names.into_iter().enumerate().collect();
    ordered.sort_by(|(_, a), (_, b)| a.0.total_cmp(&b.0));
    for (index, (line_y, text)) in ordered {
        let lines = text_lines(&text, right - left, false);
        let width = lines.iter().map(|line| text_width(line, false)).fold(0.0, f64::max);
        let height = ascent + descent + lines.len().saturating_sub(1) as f64 * leading;
        let top = MT + GAP;
        let lowest = bottom - GAP - height;
        if left + width > right || lowest < top {
            return Vec::new();
        }
        let target = (line_y - GAP - height).clamp(top, lowest);
        let mut rows = vec![target, line_y + GAP, line_y - height / 2.0, top, lowest];
        for &other in &heights {
            if other != line_y {
                rows.extend([other + GAP + 1.0, other - GAP - 1.0 - height]);
            }
        }
        for other in &boxes {
            rows.extend([other.bottom + GAP, other.top - GAP - height]);
        }
        // A label detached from its line would suggest another temperature.
        rows.retain(|&y| {
            let distance = |line: f64| (y - line).max(line - y - height).max(0.0);
            let own = distance(line_y);
            (top..=lowest).contains(&y) && own <= leading &&
                heights.iter().all(|&other| other == line_y || distance(other) > own + GAP)
        });
        rows.sort_by(|a, b| (a - target).abs().total_cmp(&(b - target).abs()));
        let mut columns = vec![left, right - width];
        for other in &boxes {
            columns.extend([other.right + GAP, other.left - GAP - width]);
        }
        columns.retain(|&x| x >= left && x + width <= right);
        columns.sort_by(f64::total_cmp);
        let free = rows.iter().find_map(|&y| columns.iter().find_map(|&x| {
            let area = LabelBox { left: x, right: x + width, top: y, bottom: y + height };
            boxes.iter().all(|other| area.left >= other.right + GAP || area.right <= other.left - GAP
                || area.top >= other.bottom + GAP || area.bottom <= other.top - GAP).then_some(area)
        }));
        let Some(area) = free else { return Vec::new() };
        boxes.push(area);
        labels.push((index, ReferenceLabel { x: area.left, baseline: area.top + ascent, leading, lines }));
    }
    labels.sort_by_key(|(index, _)| *index);
    labels.into_iter().map(|(_, label)| label).collect()
}

/// Cover just the ink of a label so a measurement or grid line cannot run through its letters.
fn label_background(x: f64, baseline: f64, width: f64) -> impl IntoView {
    let (ascent, descent) = text_metrics("ÀHg", false)
        .map(|(metrics, scale)| (metrics.actual_bounding_box_ascent() / scale, metrics.actual_bounding_box_descent() / scale))
        .unwrap_or((12.0, 3.0));
    view! { <rect class="label-background" x={at(x - 1.5)} y={at(baseline - ascent - 1.0)} width={at(width + 3.0)} height={at(ascent + descent + 2.0)} /> }
}

/// Broken reference names keep one text node with a separate measured background for each line.
fn reference_label(ReferenceLabel { x, baseline, leading, lines }: ReferenceLabel) -> AnyView {
    let title = abbr_title(&lines.join(" ")).map(|title| view! { <title>{title}</title> });
    let backgrounds = lines.iter().enumerate().map(|(i, line)| label_background(x, baseline + i as f64 * leading, text_width(line, false))).collect_view();
    view! {
        <g>
            {backgrounds}
            <text class="label ref-label" x={at(x)} y={at(baseline)}>
                {lines.into_iter().enumerate().map(|(i, line)| view! { <tspan x={at(x)} dy=if i == 0 { "0".to_owned() } else { at(leading) }>{line}</tspan> }).collect_view()}
            </text>
            {title}
        </g>
    }.into_any()
}

/// The text of a label line: a line with the value carries it as a quiet tspan after the name. SVG
/// has no `<abbr>`: a name with an abbreviation of the glossary stands in a group whose `<title>`,
/// after the text so the text keeps its own content, holds the expansion.
fn label_line(text: &str, value: bool, x: f64, y: f64) -> AnyView {
    let (name, figure) = match (value, text.split_once('\u{0}')) {
        (true, Some((name, figure))) => (name.to_owned(), Some(figure.to_owned())),
        (true, None) => (String::new(), Some(text.to_owned())),
        (false, _) => (text.to_owned(), None),
    };
    let width = text_width(&name, true) + figure.as_deref().map(|value| text_width(value, false)).unwrap_or_default();
    let figure = figure.map(|figure| view! { <tspan class="number">{figure}</tspan> });
    let title = abbr_title(text).map(|title| view! { <title>{title}</title> });
    view! { <g>{label_background(x, y, width)}<text class="label end" x={at(x)} y={at(y)}>{name}{figure}</text>{title}</g> }.into_any()
}

/// A text of a drawing, such as the name of a reference line, a tick with words or the unit of an
/// axis; one with an abbreviation of the glossary stands in a group with its expansion as `<title>`.
fn svg_text(class: &'static str, x: f64, y: f64, anchor: Option<&'static str>, text: String) -> AnyView {
    match abbr_title(&text) {
        Some(title) => view! { <g><text class=class x={at(x)} y={at(y)} text-anchor=anchor>{text}</text><title>{title}</title></g> }.into_any(),
        None => view! { <text class=class x={at(x)} y={at(y)} text-anchor=anchor>{text}</text> }.into_any(),
    }
}

/// A series colour marker: a solid/dashed line, or a filled swatch for a stacked part.
#[component]
fn SeriesKey(colour: usize, dashed: bool, #[prop(optional)] filled: bool, #[prop(optional)] projected: bool) -> impl IntoView {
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

/// Lines over time on one axis, with a crosshair, a tooltip, the list «Reihen» and a table view.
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
    #[prop(optional)] series_open: bool,
    /// The period the user chose, from and to in seconds; a series counts as unchanged only
    /// against it.
    #[prop(optional)] range: Option<(f64, f64)>,
) -> impl IntoView {
    let (frame, drawing_width) = drawing_size();
    let focused = RwSignal::new(None::<String>);
    let lines: Vec<Line> = lines.into_iter().filter(|l| !l.points.is_empty()).collect();
    let id = title.to_lowercase().replace(|c: char| !c.is_alphanumeric(), "-");
    if lines.is_empty() {
        return view! {
            <figure class="chart" data-chart=id>
                <figcaption><h3>{abbreviated(&title)}</h3></figcaption>
                <p class="empty">{t("ui.chart.no_data")}</p>
            </figure>
        }
        .into_any();
    }
    let chart_key = chart.unwrap_or_else(|| id.clone());
    let default_off: Vec<String> = lines.iter().filter(|l| l.default_off).map(|l| l.key.clone()).collect();
    // the series not drawn: switched off, or off by default and not switched on
    let off = {
        let chart_key = chart_key.clone();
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
        let chart_key = chart_key.clone();
        move |key: String, on: bool, off_by_default: bool| {
            focused.set(None);
            update_layout(|l| {
                let off = l.series_off.entry(chart_key.clone()).or_default();
                off.retain(|k| *k != key);
                if !on && !off_by_default {
                    off.push(key.clone());
                }
                let switched_on = l.series_on.entry(chart_key.clone()).or_default();
                switched_on.retain(|k| *k != key);
                if on && off_by_default {
                    switched_on.push(key.clone());
                }
                l.series_off.retain(|_, v| !v.is_empty());
                l.series_on.retain(|_, v| !v.is_empty());
            });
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
    let rows: Vec<f64> = {
        let mut ts: Vec<f64> = table_lines.iter().flat_map(|line| line.points.iter().rev().take(MAX_ROWS).map(|q| q.0)).collect();
        ts.sort_by(|a, b| a.total_cmp(b));
        ts.dedup();
        ts.into_iter().rev().take(MAX_ROWS).collect()
    };
    // the period the user chose decides what counts as unchanged; without one, the readings' own span
    let (p0, p1) = range.unwrap_or_else(|| lines.iter().flat_map(|l| l.points.iter().map(|p| p.0)).fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), t| (a.min(t), b.max(t))));
    let constant_keys: Vec<String> = lines.iter().filter(|l| unchanged_with_source(&l.points, l.bounds, &l.gaps, p0, p1, l.explicit_gaps)).map(|l| l.key.clone()).collect();
    let list_constant = constant_keys.clone();
    let all_lines = StoredValue::new(lines.clone());
    let figure_unit = unit.clone();
    let drawing_title = title.clone();
    let drawing = move || {
        let off = off.get();
        let lines = all_lines.get_value();
        let shown: Vec<&Line> = lines.iter().filter(|l| !off.contains(&l.key)).collect();
        if shown.is_empty() {
            return view! { <p class="empty chart-no-series">{t("ui.chart.select_series")}</p> }.into_any();
        }
        let is_constant = |l: &Line| constant_keys.contains(&l.key);
        // a chart of unchanged series only draws them as they are
        let (constant, measured): (Vec<&Line>, Vec<&Line>) = shown.iter().copied().partition(|l| is_constant(l) && shown.iter().any(|m| !is_constant(m)));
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
            if drawn.is_empty() || all_references.get() || (v >= m0 - reach && v <= m1 + reach) {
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
        let (x0, x1) = if !x0.is_finite() { (0.0, 1.0) } else if x1 - x0 < 60.0 { (x0 - 60.0, x1 + 60.0) } else { (x0, x1) };
        let values = in_scale.iter().flat_map(|l| l.points.iter().map(|p| p.1));
        let (v0, v1) = values.fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| (a.min(v), b.max(v)));
        let (v0, v1) = if v0.is_finite() { (v0, v1) } else { (0.0, 1.0) };
        let (y0, y1, y_ticks) = nice_ticks(v0, v1, 5.0);
        let w = drawing_width.get();
        // Full names share the controls below the full-width plot. Only numeric endpoint
        // values remain inside the drawing, with the series colour and collision spacing.
        let gutter = MR;
        let unit = figure_unit.clone();
        let texts: Vec<(usize, f64, Vec<(String, bool)>)> = drawn.iter().filter_map(|line| {
            let value = line.last()?;
            let lines = label_lines("", &with_unit(value, &unit), w - ML - MR).into_iter().filter(|(text, _)| !text.is_empty()).collect();
            Some((line.slot, value, lines))
        }).collect();
        let h = drawing_height(texts.iter().map(|(_, _, lines)| lines.len()));
        let scale = Scale { right: gutter, h, ..Scale::new(w, x0, x1, y0, y1) };
        let (x_ticks, x_step) = time_ticks(x0, x1, most_ticks(scale.plot_right() - ML));
        let y_decimals = tick_decimals(&y_ticks, usize::from((y1 - y0) < 10.0));
        let span = x1 - x0;
        let labels = place_labels(
            texts.into_iter().filter(|(_, _, lines)| lines.iter().all(|(text, _)| text_width(text, false) + 8.0 <= scale.plot_right() - ML)).map(|(slot, v, lines)| EndLabel { slot, lines, anchor: scale.y(v), top: 0.0 }).collect(),
            4.0,
            h - MB - END_BOTTOM,
        );
        // Reference names use the left of the plot, leaving room for the endpoint values.
        // Their full names and values remain below the plot when that text would not fit.
        let endpoint_width = drawn.iter().filter_map(|line| line.last()).map(|value| text_width(&with_unit(value, &unit), false)).fold(0.0, f64::max);
        let reference_right = scale.plot_right() - endpoint_width - 16.0;
        let reference_labels = place_reference_labels(
            references
                .iter()
                .map(|l| {
                    let v = l.last().unwrap_or_default();
                    (scale.y(v), format!("{} {}", l.short, number(v, 1)))
                })
                .collect(),
            h - MB,
            reference_right,
        );
        // the crosshair and its tooltip, over the drawn lines and the folded ones
        let hover_lines: Vec<Line> = drawn
            .iter()
            .chain(references.iter())
            .copied()
            .chain(measured.iter().copied().filter(|l| folded.iter().any(|f| f.0 == l.key)))
            .cloned()
            .collect();
        let all_times = inspection_times(&shown, x0, x1);
        let kept = POINTERS.with(|p| p.borrow().get(&pointer_key).copied());
        let active = web_sys::window().and_then(|window| window.document()).and_then(|document| document.active_element())
            .filter(|element| element.get_attribute("data-inspector").as_deref() == Some(&pointer_key));
        let inspected = active.as_ref().and_then(|element| element.get_attribute("data-inspected-time"))
            .and_then(|text| text.parse::<f64>().ok()).and_then(|time| scale.nearest_time(&all_times, scale.x(time)));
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
            let last = times.with_value(|times| times.len() - 1);
            let index = selected();
            let next = match event.key().as_str() {
                "ArrowLeft" | "ArrowDown" => index.saturating_sub(1),
                "ArrowRight" | "ArrowUp" => (index + 1).min(last),
                "Home" => 0,
                "End" => last,
                "Escape" => { hover.set(None); return; }
                _ => return,
            };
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
        let leave_pointer = move |_| {
            POINTERS.with(|p| p.borrow_mut().remove(&leave_key));
            hover.set(None);
        };
        let hover_lines = StoredValue::new(hover_lines);
        // The readout covers every selected series, including references outside the plot.
        // Keep markers restricted to readings that can actually be drawn at this timestamp.
        let selected_lines = StoredValue::new(shown.iter().map(|&line| (line.clone(), is_constant(line))).collect::<Vec<_>>());
        let readout_unit = unit.clone();
        let readout = move || hover.get().map(|time| {
            let entries = selected_lines.with_value(|lines| lines.iter().map(|(line, constant)| {
                view! {
                    <dt><SeriesKey colour=line.slot dashed=*constant /><span class="tooltip-text">{abbreviated(&line.label)}</span></dt>
                    <dd>{inspected_reading(line, time, &readout_unit)}</dd>
                }
            }).collect_view());
            view! { <div class="chart-tooltip" class:at-end={time < (x0 + x1) / 2.0} aria-hidden="true"><p>{date_time(time)}</p><dl>{entries}</dl></div> }
        });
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
            .map(|(_, label, other, threshold)| {
                let text = tf("ui.chart.together_text", &[("name", label.clone()), ("threshold", with_unit(*threshold, &unit)), ("other", other.clone())]);
                view! {
                    <p class="facts" data-facts="together">
                        <strong>{t("ui.chart.together")}</strong>" "{abbreviated(&text)}" "
                        <button type="button" class="link" on:click=show_single.clone()>{t("ui.chart.show_single")}</button>
                    </p>
                }
            })
            .collect_view();
        let plot_right = scale.plot_right();
        let names_below = view! {
            <ul class="chart-ends">
                {shown.iter().map(|line| view! {
                    <li data-series=line.key.clone() on:pointerenter={let key = line.key.clone(); move |_| focused.set(Some(key.clone()))} on:pointerleave=move |_| focused.set(None)><SeriesKey colour=line.slot dashed=is_constant(line) /><span>{abbreviated(&line.label)}</span><span class="series-value">{line.last().map(|v| with_unit(v, &unit))}</span></li>
                }).collect_view()}
            </ul>
        };
        let spoken_unit = unit.clone();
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
                on:keydown=inspect on:focus=move |_| { if hover.get_untracked().is_none() { hover.set(times.with_value(|v| v.last().copied())); } } on:blur=move |_| hover.set(None)>
            <svg
                class="plot" font-size="14"
                viewBox=format!("0 0 {w} {h}")
                data-drawing=drawing_kind(w)
                role="img"
                aria-label=drawing_title.clone()
                on:pointerdown=move_pointer.clone()
                on:pointermove=move_pointer
                on:pointerleave=leave_pointer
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
                            let (x, anchor) = x_label_place(scale.x(*t), &label, plot_right);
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
                {reference_labels.into_iter().map(reference_label).collect_view()}
                {labels
                    .into_iter()
                    .map(|label| {
                        let first = label.top + LINE - 3.0;
                        let label_x = plot_right - 8.0 - label.lines.iter().map(|(text, _)| text_width(text, false)).fold(0.0, f64::max);
                        let moved = (first - 4.0 - label.anchor).abs() > 1.0;
                        view! {
                            <g class=format!("end-label s{}", label.slot)>
                                {moved.then(|| view! { <line class="leader" x1={at(plot_right + 3.0)} y1={at(label.anchor)} x2={at(plot_right - 4.0)} y2={at(first - 4.0)} /> })}
                                {label.lines.iter().enumerate().map(|(i, (text, value))| label_line(text, *value, label_x, first + LINE * i as f64)).collect_view()}
                            </g>
                        }
                    })
                    .collect_view()}
            </svg>
            {readout}
            </div>
            {names_below}
            {facts_above}
            {folded_facts}
        }
        .into_any()
    };
    let list_lines = lines.clone();
    let series_list = move || {
        let excluded = off.get();
        list_lines
            .iter()
            .map(|l| {
                let key = l.key.clone();
                let toggle = toggle.clone();
                let on = !excluded.contains(&l.key);
                let by_default = l.default_off;
                let value = l.last().map(|v| with_unit(v, &unit)).unwrap_or_default();
                let hover_key = key.clone();
                let focus_key = key.clone();
                view! {
                    <label class="series-row" data-series=l.key.clone()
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
    view! {
        <div class="chart-frame" node_ref=frame>
        <figure class="chart line-chart" data-chart=id.clone()>
            <figcaption>
                <h3>{abbreviated(&title)}</h3>
                {note.map(|n| view! { <p class="note">{abbreviated(&n)}</p> })}
            </figcaption>
            {drawing}
            {facts.into_iter().map(|(head, text)| view! { <p class="facts" data-facts="other"><strong>{abbreviated(&head)}</strong>" "{abbreviated(&text)}</p> }).collect_view()}
            <div class="chart-tools">
            <details class="series" data-disclosure=format!("{id}:series") open=is_open(&format!("{id}:series"), series_open) on:toggle=remember_open>
                <summary>{icon(Icon::Settings)}<span class="series-title">{t("ui.chart.series")}</span><span class="series-count" aria-hidden="true">{move || {
                    let off = off.get();
                    all_lines.with_value(|lines| format!("{}/{}", lines.iter().filter(|line| !off.contains(&line.key)).count(), lines.len()))
                }}</span></summary>
                <div class="series-list">{series_list}</div>
            </details>
            <details class="table" data-disclosure=format!("{id}:table") open=is_open(&format!("{id}:table"), false) on:toggle=remember_open>
                <summary>{t("ui.chart.table")}</summary>
                <div class="scroll">
                    <table>
                        <thead>
                            <tr>
                                <th scope="col">{t("ui.chart.time")}</th>
                                {table_lines.iter().map(|l| view! { <th scope="col">{table_label(&l.label)}</th> }).collect_view()}
                            </tr>
                        </thead>
                        <tbody>
                            {rows
                                .into_iter()
                                .map(|t| {
                                    view! {
                                        <tr>
                                            <th scope="row">{date_time(t)}</th>
                                            {table_lines
                                                .iter()
                                                .map(|line| {
                                                    let v = reading_at(line, t).map(|v| number(v, 1)).unwrap_or_default();
                                                    view! { <td>{v}</td> }
                                                })
                                                .collect_view()}
                                        </tr>
                                    }
                                })
                                .collect_view()}
                        </tbody>
                    </table>
                </div>
            </details>
            </div>
        </figure>
        </div>
    }
    .into_any()
}

fn bar_path(x: f64, y: f64, w: f64, base: f64) -> String {
    let r = 4.0f64.min(w / 2.0).min((base - y).max(0.0));
    format!("M{x:.1},{base:.1} V{:.1} Q{x:.1},{y:.1} {:.1},{y:.1} H{:.1} Q{:.1},{y:.1} {:.1},{:.1} V{base:.1} Z", y + r, x + r, x + w - r, x + w, x + w, y + r)
}

/// Columns per category, value at the cap, a tooltip per column and a table view.
#[component]
pub fn BarChart(title: String, unit: String, bars: Vec<(String, f64)>, series: usize) -> impl IntoView {
    responsive_chart(move |w| bar_drawing(title.clone(), unit.clone(), bars.clone(), series, w))
}

fn bar_drawing(title: String, unit: String, bars: Vec<(String, f64)>, series: usize, w: f64) -> AnyView {
    let id = title.to_lowercase().replace(|c: char| !c.is_alphanumeric(), "-");
    if bars.is_empty() {
        return view! {
            <figure class="chart" data-chart=id>
                <figcaption><h3>{abbreviated(&title)}</h3></figcaption>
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
    let value_width = bars.iter().map(|(_, value)| text_width(&number(*value, 0), false)).fold(0.0, f64::max) + 8.0;
    let caps = ((w - ML - MR) / value_width).floor().max(1.0) as usize;
    let cap_every = bars.len().div_ceil(caps).max(1);
    let table = bars.clone();
    let table_unit = unit.clone();
    view! {
        <figure class="chart" data-chart=id>
            <figcaption><h3>{abbreviated(&title)}</h3></figcaption>
            <svg class="plot" font-size="14" viewBox=format!("0 0 {w} {H}") data-drawing=drawing_kind(w) role="img" aria-label=title.clone()>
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
                            <g class="bar">
                                <path class=format!("fill s{series}") d=bar_path(x, y, width, H - MB)>
                                    <title>{format!("{label}: {} {unit}", number(*value, 1))}</title>
                                </path>
                                {(bars.len() <= 14 && i % cap_every == 0).then(|| view! { <text class="label" x={at(x + width / 2.0)} y={at(y - 4.0)} text-anchor="middle">{number(*value, 0)}</text> })}
                                {(i % every == 0).then(|| {
                                    let (at_x, anchor) = x_label_place(x + width / 2.0, label, w - MR);
                                    svg_text("tick", at_x, H - 10.0, Some(anchor), label.clone())
                                })}
                            </g>
                        }
                    })
                    .collect_view()}
                <line class="axis" x1={at(ML)} x2={at(w - MR)} y1={at(H - MB)} y2={at(H - MB)} />
            </svg>
            <details class="table" data-disclosure=format!("{title}:table") open=is_open(&format!("{title}:table"), false) on:toggle=remember_open>
                <summary>{t("ui.chart.table")}</summary>
                <div class="scroll">
                    <table>
                        <thead><tr><th scope="col">{t("ui.chart.day")}</th><th scope="col">{abbreviated(&table_unit)}</th></tr></thead>
                        <tbody>
                            {table.into_iter().map(|(label, value)| view! { <tr><th scope="row">{abbreviated(&label)}</th><td>{number(value, 1)}</td></tr> }).collect_view()}
                        </tbody>
                    </table>
                </div>
            </details>
        </figure>
    }
    .into_any()
}

/// Dots of y against x with horizontal reference lines. A reference line within a quarter of the
/// measured range of y stands in the drawing with its name; the others are named below it with
/// «Alle Grenzen zeigen», which draws every one of them. With a `chart` key that choice is kept
/// with the overview of the user.
#[component]
pub fn Scatter(
    title: String,
    x_unit: String,
    y_unit: String,
    points: Vec<(f64, f64)>,
    references: Vec<(String, f64)>,
    #[prop(optional)] unit: String,
    #[prop(optional)] chart: Option<String>,
) -> impl IntoView {
    let key = chart.unwrap_or_else(|| format!("scatter:{title}"));
    let all_references = {
        let key = key.clone();
        Memo::new(move |_| layout().references.contains(&key))
    };
    responsive_chart(move |w| scatter_drawing(title.clone(), x_unit.clone(), y_unit.clone(), points.clone(), references.clone(), unit.clone(), key.clone(), all_references.get(), w))
}

#[allow(clippy::too_many_arguments)]
fn scatter_drawing(title: String, x_unit: String, y_unit: String, points: Vec<(f64, f64)>, references: Vec<(String, f64)>, unit: String, key: String, show_all: bool, w: f64) -> AnyView {
    let id = title.to_lowercase().replace(|c: char| !c.is_alphanumeric(), "-");
    if points.is_empty() {
        return view! {
            <figure class="chart" data-chart=id>
                <figcaption><h3>{abbreviated(&title)}</h3></figcaption>
                <p class="empty">{t("ui.chart.no_data")}</p>
            </figure>
        }
        .into_any();
    }
    let (xa, xb) = points.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), p| (a.min(p.0), b.max(p.0)));
    let (pa, pb) = points.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), p| (a.min(p.1), b.max(p.1)));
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
    let ys = points.iter().map(|p| p.1).chain(inside.iter().map(|r| r.1));
    let (ya, yb) = ys.fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| (a.min(v), b.max(v)));
    let (x0, x1, x_ticks) = nice_ticks(xa, xb, most_ticks(w - ML - MR));
    let (y0, y1, y_ticks) = nice_ticks(ya, yb, 5.0);
    let (x_decimals, y_decimals) = (tick_decimals(&x_ticks, 0), tick_decimals(&y_ticks, 0));
    let scale = Scale { bottom: MB_SCATTER, w, ..Scale::new(w, x0, x1, y0, y1) };
    let shown: Vec<(f64, f64)> = if points.len() > 2000 { points.iter().step_by(points.len() / 2000 + 1).copied().collect() } else { points.clone() };
    let labels = place_reference_labels(inside.iter().map(|(name, v)| (scale.y(*v), format!("{name} {}", number(*v, 1)))).collect(), H - MB_SCATTER, scale.plot_right());
    let named_references = (labels.is_empty() && !inside.is_empty()).then(|| view! {
        <ul class="chart-ends">
            {inside.iter().map(|(name, value)| view! { <li><SeriesKey colour=0 dashed=true /><span>{abbreviated(name)}</span><span class="series-value">{with_unit(*value, &unit)}</span></li> }).collect_view()}
        </ul>
    });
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
    view! {
        <figure class="chart" data-chart=id>
            <figcaption><h3>{abbreviated(&title)}</h3></figcaption>
            <p class="chart-axis-unit">{abbreviated(&y_unit)}</p>
            <svg class="plot" font-size="14" viewBox=format!("0 0 {w} {H}") data-drawing=drawing_kind(w) role="img" aria-label=title.clone()>
                <rect class="plot-ground" x={at(ML)} y={at(MT)} width={at(w - MR - ML)} height={at(H - MB_SCATTER - MT)} />
                <g class="gridlines">
                    {y_ticks
                        .iter()
                        .map(|v| {
                            let y = scale.y(*v);
                            view! {
                                <line x1={at(ML)} x2={at(w - MR)} y1={at(y)} y2={at(y)} />
                                <text class="tick" x={at(ML - 6.0)} y={at(y + 4.0)} text-anchor="end">{number(*v, y_decimals)}</text>
                            }
                        })
                        .collect_view()}
                    {x_ticks
                        .iter()
                        .map(|v| {
                            let label = number(*v, x_decimals);
                            let (x, anchor) = x_label_place(scale.x(*v), &label, w - MR);
                            view! { <text class="tick" x={at(x)} y={at(H - MB_SCATTER + 16.0)} text-anchor=anchor>{label}</text> }
                        })
                        .collect_view()}
                    <line class="axis" x1={at(ML)} x2={at(w - MR)} y1={at(H - MB_SCATTER)} y2={at(H - MB_SCATTER)} />
                </g>
                {inside.iter().map(|(_, v)| {
                    let y = scale.y(*v);
                    view! { <line class="series ref dashed" x1={at(ML)} x2={at(w - MR)} y1={at(y)} y2={at(y)} /> }
                }).collect_view()}
                {shown
                    .iter()
                    .map(|(x, y)| {
                        view! {
                            <circle class="dot s1" cx={at(scale.x(*x))} cy={at(scale.y(*y))} r="4">
                                <title>{format!("{} {x_unit} → {} {y_unit}", number(*x, 1), number(*y, 1))}</title>
                            </circle>
                        }
                    })
                    .collect_view()}
                {labels.into_iter().map(reference_label).collect_view()}
            </svg>
            <p class="chart-axis-unit x">{abbreviated(&x_unit)}</p>
            {named_references}
            {outside}
            <details class="table" data-disclosure=format!("{title}:table") open=is_open(&format!("{title}:table"), false) on:toggle=remember_open>
                <summary>{t("ui.chart.table")}</summary>
                <div class="scroll">
                    <table>
                        <thead><tr><th scope="col">{abbreviated(&x_unit)}</th><th scope="col">{abbreviated(&y_unit)}</th></tr></thead>
                        <tbody>
                            {points.iter().rev().take(MAX_ROWS).map(|(x, y)| view! { <tr><td>{number(*x, 1)}</td><td>{number(*y, 1)}</td></tr> }).collect_view()}
                        </tbody>
                    </table>
                </div>
            </details>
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
pub fn Timeline(title: String, rows: Vec<TimelineRow>, from: f64, to: f64) -> impl IntoView {
    let rows: Vec<TimelineRow> = rows.into_iter().filter(|r| !r.segments.is_empty()).collect();
    if rows.is_empty() {
        return view! {
            <figure class="chart" data-chart="timeline">
                <figcaption><h3>{abbreviated(&title)}</h3></figcaption>
                <p class="empty">{t("ui.chart.no_data")}</p>
            </figure>
        }
        .into_any();
    }
    let (unchanged, changed): (Vec<&TimelineRow>, Vec<&TimelineRow>) = rows.iter().partition(|r| r.unchanged(from, to));
    let span = (to - from).max(1.0);
    let percent = move |t: f64| ((t - from) / span * 100.0).clamp(0.0, 100.0);
    let (ticks, step) = time_ticks(from, to, 6.0);
    let axis = ticks
        .into_iter()
        .map(|t| {
            let edge = match percent(t) {
                p if p < 10.0 => "start",
                p if p > 90.0 => "end",
                _ => "",
            };
            view! { <span class=format!("timeline-tick {edge}") node_ref=properties(vec![("--at", format!("{:.3}", percent(t)))])>{tick(t, step, span)}</span> }
        })
        .collect_view();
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
            <figcaption><h3>{abbreviated(&title)}</h3></figcaption>
            {any_changed.then(|| view! {
                <div class="timeline-rows" role="img" aria-label=title.clone()>
                    {bars}
                    <div class="timeline-row timeline-axis" aria-hidden="true">
                        <span class="timeline-label"></span>
                        <div class="timeline-track">{axis}</div>
                    </div>
                </div>
            })}
            {folded}
            <details class="table" data-disclosure=format!("{title}:table") open=is_open(&format!("{title}:table"), false) on:toggle=remember_open>
                <summary>{t("ui.chart.table")}</summary>
                <div class="scroll">
                    <table>
                        <thead>
                            <tr>
                                <th scope="col">{t("ui.table.state")}</th>
                                <th scope="col">{t("ui.table.value")}</th>
                                <th scope="col">{t("ui.table.from")}</th>
                                <th scope="col">{t("ui.table.to")}</th>
                            </tr>
                        </thead>
                        <tbody>
                            {rows
                                .iter()
                                .flat_map(|r| r.segments.iter().map(move |s| (r.label.clone(), s.clone())))
                                    .map(|(label, s)| view! { <tr><th scope="row">{table_label(&label)}</th><td>{abbreviated(&s.label)}</td><td>{date_time(s.from)}</td><td>{date_time(s.to)}</td></tr> })
                                .collect_view()}
                        </tbody>
                    </table>
                </div>
            </details>
        </figure>
        </div>
    }
    .into_any()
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

/// A column per period with the series stacked in it, a tooltip per part and a table view whose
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
    if !stacks.iter().any(|s| (0..labels.len()).any(|i| value(s, i).is_some())) {
        return view! {
            <figure class="chart" data-chart=id data-empty="true">
                <figcaption><h3>{abbreviated(&title)}</h3></figcaption>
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
    let label_width = labels.iter().map(|name| text_width(name, false)).fold(0.0, f64::max) + 12.0;
    let fitted = ((plot_right - ML) / label_width).floor().max(1.0) as usize;
    let every = labels.len().div_ceil(fitted).max(1);
    // A label at a column belongs to that interval. The legend gives the sums for the full period.
    let last_column = totals.iter().enumerate().rev().find_map(|(index, total)| total.map(|sum| (index, sum)));
    let cap = last_column.and_then(|(index, sum)| {
        let text = format!("{}\u{a0}{unit}", number(sum, decimals));
        let text_width = text_width(&text, false);
        if text_width > plot_right - ML { return None; }
        let centre = ML + band * (index as f64 + 0.5);
        let x = (centre - text_width / 2.0).clamp(ML, plot_right - text_width);
        let top = stacked(index, true);
        let edge = if top > 0.0 || sum >= 0.0 { scale.y(top) - 6.0 } else { scale.y(stacked(index, false)) + LINE };
        let y = edge.clamp(LINE, h - MB - 3.0);
        Some(view! {
            <g class="end-label" data-column=index.to_string()>
                {label_line(&text, true, x, y)}
            </g>
        })
    });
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
                        <rect class=stack_class(s.slot, s.projected) data-value=v.to_string() data-projected=s.projected.then_some("true") x={at(x)} y={at(from.min(to))} width={at(width)} height={at((from - to).abs())}>
                            <title>{title}</title>
                        </rect>
                    })
                })
                .collect_view();
            let label = (i % every == 0).then(|| {
                let (at_x, anchor) = x_label_place(x + width / 2.0, &labels[i], plot_right);
                svg_text("tick", at_x, h - 10.0, Some(anchor), labels[i].clone())
            });
            view! { <g class="bar" data-column=i.to_string()>{parts}{label}</g> }
        })
        .collect_view();
    let rows = (0..labels.len())
        .map(|i| {
            let cells = stacks.iter().map(|s| view! { <td>{value(s, i).map(|v| number(v, decimals)).unwrap_or_default()}</td> }).collect_view();
            view! {
                <tr>
                    <th scope="row">{abbreviated(&labels[i])}</th>
                    {cells}
                    <td>{totals[i].map(|v| number(v, decimals)).unwrap_or_default()}</td>
                </tr>
            }
        })
        .collect_view();
    let names_below = view! {
        <ul class="chart-ends">
            {stacks.iter().filter(|stack| stack.values.iter().flatten().any(|value| *value != 0.0)).map(|stack| view! {
                <li class="series-total"><SeriesKey colour=stack.slot dashed=false filled=true projected=stack.projected /><span>{abbreviated(&stack.label)}</span><span class="series-value">{abbreviated(&format!("{}\u{a0}{unit}", number(stack.values.iter().flatten().sum(), decimals)))}</span></li>
            }).collect_view()}
        </ul>
    };
    view! {
        <figure class="chart" data-chart=id>
            <figcaption><h3>{abbreviated(&title)}</h3></figcaption>
            <svg class="plot" font-size="14" viewBox=format!("0 0 {w} {h}") data-drawing=drawing_kind(w) role="img" aria-label=title.clone()>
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
                {cap}
            </svg>
            {stacks.iter().any(|stack| stack.values.iter().flatten().any(|value| *value != 0.0)).then(|| view! { <p class="period-totals">{t("ui.chart.period_totals")}</p> })}
            {names_below}
            <details class="table" data-disclosure=format!("{title}:table") open=is_open(&format!("{title}:table"), false) on:toggle=remember_open>
                <summary>{t("ui.chart.table")}</summary>
                <div class="scroll">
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
                </div>
            </details>
        </figure>
    }
    .into_any()
}

#[cfg(test)]
mod tests {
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
    fn f30_a_word_wider_than_the_label_column_breaks_at_its_soft_hyphen() {
        // without a browser the width is estimated with CHAR: 94 units hold 12 characters
        let lines = super::label_lines("Vorlauf bei Auslegungs\u{ad}temperatur", "45.0\u{a0}°C", 94.0);
        let texts: Vec<&str> = lines.iter().map(|(t, _)| t.as_str()).collect();
        assert_eq!(texts, ["Vorlauf bei", "Auslegungs-", "temperatur", "45.0\u{a0}°C"]);
        // a word that fits keeps no soft hyphen and breaks nowhere
        let wide = super::label_lines("Vorlauf bei Auslegungs\u{ad}temperatur", "45.0\u{a0}°C", 400.0);
        assert_eq!(wide[0].0, "Vorlauf bei Auslegungstemperatur");
    }

    #[test]
    fn f30_a_word_without_a_soft_hyphen_never_breaks_inside() {
        let lines = super::label_lines("Auslegungstemperatur", "1", 94.0);
        assert_eq!(lines[0].0, "Auslegungstemperatur");
        // a syllable wider than the column stays whole too
        let lines = super::break_lines("Aus\u{ad}legungstemperatur", &|t: &str| t.chars().count() <= 12, false);
        assert_eq!(lines, ["Aus-", "legungstemperatur"]);
    }

    #[test]
    fn f30_reference_names_break_at_their_soft_hyphen_and_stay_inside_a_narrow_plot() {
        // a plot from ML to 250: 182 units hold 23 characters at the estimate of CHAR
        let names = ["Vorlauf bei Auslegungs\u{ad}temperatur 45.0", "Vorlauf Min. normal 55.0", "Vorlauf Max. 55.0", "Vorlauf Min. reduziert 52.5"];
        let bottom = super::H - super::MB;
        let placed = super::place_reference_labels(names.iter().zip([228., 174., 132., 88.]).map(|(n, y)| (y, (*n).to_owned())).collect(), bottom, 250.0);
        assert_eq!(placed[0].lines, ["Vorlauf bei Auslegungs-", "temperatur 45.0"]);
        for label in &placed {
            assert!(label.x >= super::ML + 6.0 - 1e-9);
            for (i, line) in label.lines.iter().enumerate() {
                assert!(!line.contains('\u{ad}'));
                assert!(label.x + super::text_width(line, false) <= 250.0 - 6.0 + 1e-9, "«{line}» beyond the right of the plot");
                let base = label.baseline + label.leading * i as f64;
                assert!(base - 15.0 >= super::MT && base + 4.1 <= bottom, "«{line}» at {base} outside the height of the plot");
            }
        }
    }

    #[test]
    fn crowded_reference_names_either_fit_or_use_the_visible_legend() {
        let names = || ["Return 55.0", "Designtemperature 55.0", "Minimum normal 55.0", "Maximum 55.0", "Minimum reduced 55.0"]
            .into_iter().map(|name| (65.0, name.to_owned())).collect();
        let placed = super::place_reference_labels(names(), 230.0, 900.0);
        assert_eq!(placed.len(), 5, "the normal chart has space for all five labels");
        let right = |l: &super::ReferenceLabel| l.x + l.lines.iter().map(|line| super::text_width(line, false)).fold(0.0, f64::max);
        let bottom = |l: &super::ReferenceLabel| l.baseline + (l.lines.len() - 1) as f64 * l.leading + 5.0;
        for (i, label) in placed.iter().enumerate() {
            assert!(placed[i + 1..].iter().all(|other| right(label) < other.x || right(other) < label.x
                || bottom(label) < other.baseline - super::LINE || bottom(other) < label.baseline - super::LINE));
        }
        assert!(super::place_reference_labels(names(), 104.0, 190.0).is_empty(), "five wrapped labels cannot fit in this plot");
        assert!(super::place_reference_labels(names(), 500.0, 190.0).is_empty(), "labels cannot move to unrelated values just because the plot is tall");
        let different: Vec<_> = (0..5).map(|i| (65.0 + f64::from(i), format!("Reference {i}"))).collect();
        assert!(super::place_reference_labels(different, 230.0, 900.0).is_empty(), "even a wide plot must not label the wrong closely spaced line");
        let circuit = [
            (194.0, "Rücklauf 27.7"), (112.5, "Vorlauf bei Auslegungstemperatur 45.0"),
            (65.5, "Vorlauf Min. normal 55.0"), (65.5, "Vorlauf Max. 55.0"),
            (77.2, "Vorlauf Min. reduziert 52.5"),
        ];
        let placed = super::place_reference_labels(circuit.iter().map(|(y, text)| (*y, (*text).to_owned())).collect(), 230.0, 502.0);
        assert_eq!(placed.len(), circuit.len(), "all names fit near their lines at the measured desktop card width");
        for (label, &(own, _)) in placed.iter().zip(&circuit) {
            let top = label.baseline - super::LINE;
            let distance = |y: f64| (top - y).max(y - bottom(label)).max(0.0);
            assert!(circuit.iter().all(|&(other, _)| own == other || distance(other) > distance(own)));
        }
        let phone = super::place_reference_labels(circuit.iter().map(|(y, text)| (*y, (*text).to_owned())).collect(), 230.0, 250.0);
        assert!(phone.is_empty(), "the reduced minimum would have to cover a different temperature on the phone");
    }

    #[test]
    fn f30_labels_that_need_more_than_the_column_make_the_drawing_taller() {
        // the circuit chart at 400 px with the room setpoints switched on: eight labels
        let counts = [2, 2, 3, 3, 3, 2, 2, 3];
        let h = super::drawing_height(counts.iter().copied());
        assert!(h > super::H, "{h}");
        let label = |anchor: f64, n: usize| super::EndLabel { slot: 1, lines: vec![("x".into(), false); n], anchor, top: 0.0 };
        // every line ends near the same height: the labels stack
        let placed = super::place_labels(counts.iter().map(|n| label(120.0, *n)).collect(), 4.0, h - super::MB - super::END_BOTTOM);
        assert!(placed[0].top >= 4.0, "the first label starts inside the drawing: {}", placed[0].top);
        let last = placed.last().unwrap();
        assert!(last.top + last.lines.len() as f64 * super::LINE <= h - super::MB - super::END_BOTTOM + 1e-9);
        for pair in placed.windows(2) {
            assert!(pair[1].top >= pair[0].top + pair[0].lines.len() as f64 * super::LINE + super::LABEL_GAP - 1e-9, "the labels keep their gap");
        }
        // with few labels the drawing keeps its height
        assert_eq!(super::drawing_height([2, 2, 3].into_iter()), super::H);
    }

    #[test]
    fn f30_two_stacked_end_labels_keep_their_text_apart() {
        let label = |anchor: f64| super::EndLabel { slot: 1, lines: vec![("Kondensator:".into(), false), ("Austritt \u{0}34.2".into(), true)], anchor, top: 0.0 };
        let placed = super::place_labels(vec![label(62.4), label(86.9)], 4.0, 233.0);
        // a line of text reaches 15 units above its baseline (top + 12) and 4.1 below it
        let first_bottom = placed[0].top + 12.0 + super::LINE + 4.1;
        let second_top = placed[1].top + 12.0 - 15.0;
        assert!(second_top >= first_bottom, "{second_top} below {first_bottom}");
        // Equal readings stack too. Keep a gap after the 20-unit Firefox text box.
        let equal = super::place_labels(vec![label(85.0), label(85.0)], 4.0, 233.0);
        assert!(equal[1].top - (equal[0].top + super::LINE) >= 27.0);
    }
}
