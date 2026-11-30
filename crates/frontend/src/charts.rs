//! Charts drawn as SVG by the components themselves. Colours come from the theme tokens of the
//! stylesheet through the classes `s1` … `s8` and `ref`; text always wears text tokens.

use crate::format::{date_time, number, tick};
use crate::state::t;
use leptos::prelude::*;

const W: f64 = 640.0;
const H: f64 = 260.0;
const ML: f64 = 56.0;
const MR: f64 = 16.0;
const MT: f64 = 14.0;
const MB: f64 = 30.0;
/// Most points drawn per line; longer series are averaged into this many bins.
const MAX_POINTS: usize = 800;
/// Most rows in the table view of a chart.
const MAX_ROWS: usize = 300;

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub label: String,
    /// 1 … 8: categorical slot; 0: reference line in muted ink.
    pub slot: usize,
    pub dashed: bool,
    pub points: Vec<(f64, f64)>,
}

thread_local! {
    /// The pointer position over each line chart, in viewBox units, by chart title. A chart drawn
    /// anew with new data takes it over, so the crosshair stays while the pointer stays.
    static POINTERS: std::cell::RefCell<std::collections::HashMap<String, f64>> = Default::default();
}

/// Forgets every pointer position, when the page of the charts closes.
pub fn forget_pointers() {
    POINTERS.with(|p| p.borrow_mut().clear());
}

/// The time of the data nearest to a pointer position, in viewBox units.
fn nearest_time(times: &[f64], x: f64, x0: f64, x1: f64) -> Option<f64> {
    let t = x0 + (x - ML) / (W - ML - MR) * (x1 - x0);
    times.iter().copied().min_by(|a, b| (a - t).abs().total_cmp(&(b - t).abs()))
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

fn time_ticks(from: f64, to: f64) -> Vec<f64> {
    let span = to - from;
    let steps = [600.0, 1800.0, 3600.0, 3.0 * 3600.0, 6.0 * 3600.0, 12.0 * 3600.0, 86400.0, 2.0 * 86400.0, 7.0 * 86400.0, 30.0 * 86400.0, 91.0 * 86400.0];
    let step = steps.iter().copied().find(|s| span / s <= 6.0).unwrap_or(365.0 * 86400.0);
    let offset = -js_sys::Date::new_0().get_timezone_offset() * 60.0;
    let mut t = ((from + offset) / step).ceil() * step - offset;
    let mut ticks = Vec::new();
    while t <= to {
        ticks.push(t);
        t += step;
    }
    ticks
}

/// Averages a long series into `MAX_POINTS` bins so the path stays light.
fn thin(points: &[(f64, f64)]) -> Vec<(f64, f64)> {
    if points.len() <= MAX_POINTS {
        return points.to_vec();
    }
    let per = points.len().div_ceil(MAX_POINTS);
    points
        .chunks(per)
        .map(|c| (c.iter().map(|p| p.0).sum::<f64>() / c.len() as f64, c.iter().map(|p| p.1).sum::<f64>() / c.len() as f64))
        .collect()
}

/// The typical gap between samples; a gap three times longer breaks the line.
fn typical_gap(points: &[(f64, f64)]) -> f64 {
    let mut gaps: Vec<f64> = points.windows(2).map(|w| w[1].0 - w[0].0).filter(|g| *g > 0.0).collect();
    if gaps.is_empty() {
        return f64::INFINITY;
    }
    gaps.sort_by(|a, b| a.total_cmp(b));
    gaps[gaps.len() / 2]
}

struct Scale {
    x0: f64,
    x1: f64,
    y0: f64,
    y1: f64,
}

impl Scale {
    fn x(&self, t: f64) -> f64 {
        ML + (t - self.x0) / (self.x1 - self.x0).max(1e-9) * (W - ML - MR)
    }
    fn y(&self, v: f64) -> f64 {
        H - MB - (v - self.y0) / (self.y1 - self.y0).max(1e-9) * (H - MT - MB)
    }
}

fn path(points: &[(f64, f64)], scale: &Scale) -> String {
    let gap = typical_gap(points) * 3.0;
    let mut d = String::new();
    let mut previous: Option<f64> = None;
    for (t, v) in points {
        let command = if previous.is_none_or(|p| t - p > gap) { 'M' } else { 'L' };
        d.push_str(&format!("{command}{:.1},{:.1} ", scale.x(*t), scale.y(*v)));
        previous = Some(*t);
    }
    d
}

fn slot_class(slot: usize) -> String {
    if slot == 0 { "series ref".into() } else { format!("series s{slot}") }
}

fn pointer_x(ev: &web_sys::PointerEvent) -> Option<f64> {
    let target: web_sys::Element = wasm_bindgen::JsCast::dyn_into(ev.current_target()?).ok()?;
    let rect = target.get_bounding_client_rect();
    (rect.width() > 0.0).then(|| (ev.client_x() as f64 - rect.left()) / rect.width() * W)
}

#[component]
pub fn Legend(items: Vec<(usize, String, bool)>) -> impl IntoView {
    view! {
        <ul class="legend">
            {items
                .into_iter()
                .map(|(slot, label, dashed)| {
                    view! {
                        <li>
                            <svg class="key" viewBox="0 0 24 8" aria-hidden="true">
                                <line class=slot_class(slot) class:dashed=dashed x1="0" y1="4" x2="24" y2="4" />
                            </svg>
                            {label}
                        </li>
                    }
                })
                .collect_view()}
        </ul>
    }
}

/// Lines over time on one axis, with a crosshair, a tooltip and a table view.
#[component]
pub fn LineChart(title: String, unit: String, lines: Vec<Line>, #[prop(optional)] note: Option<String>) -> impl IntoView {
    let lines: Vec<Line> = lines.into_iter().filter(|l| !l.points.is_empty()).collect();
    let id = title.to_lowercase().replace(|c: char| !c.is_alphanumeric(), "-");
    if lines.is_empty() {
        return view! {
            <figure class="chart" data-chart=id>
                <figcaption><h3>{title}</h3></figcaption>
                <p class="empty">{t("chart.no_data")}</p>
            </figure>
        }
        .into_any();
    }
    let times = lines.iter().flat_map(|l| l.points.iter().map(|p| p.0));
    let (x0, x1) = times.fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), t| (a.min(t), b.max(t)));
    let (x0, x1) = if x1 - x0 < 60.0 { (x0 - 60.0, x1 + 60.0) } else { (x0, x1) };
    let values = lines.iter().flat_map(|l| l.points.iter().map(|p| p.1));
    let (v0, v1) = values.fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| (a.min(v), b.max(v)));
    let (y0, y1, y_ticks) = nice_ticks(v0, v1, 5.0);
    let scale = Scale { x0, x1, y0, y1 };
    let x_ticks = time_ticks(x0, x1);
    let thinned: Vec<(Line, Vec<(f64, f64)>)> = lines.iter().map(|l| (l.clone(), thin(&l.points))).collect();
    let all_times: Vec<f64> = {
        let mut ts: Vec<f64> = thinned.iter().flat_map(|(_, p)| p.iter().map(|q| q.0)).collect();
        ts.sort_by(|a, b| a.total_cmp(b));
        ts.dedup();
        ts
    };
    // a chart drawn anew keeps the crosshair where the pointer still is
    let pointer_key = title.clone();
    let kept = POINTERS.with(|p| p.borrow().get(&pointer_key).copied());
    let hover = RwSignal::new(kept.and_then(|x| nearest_time(&all_times, x, x0, x1)));
    let legend: Vec<(usize, String, bool)> = lines.iter().map(|l| (l.slot, l.label.clone(), l.dashed)).collect();
    let show_legend = lines.len() >= 2;
    let rows: Vec<f64> = all_times.iter().rev().take(MAX_ROWS).copied().collect();
    let table_lines = thinned.clone();
    let hover_lines = thinned.clone();
    let move_key = pointer_key.clone();
    let move_pointer = move |ev: web_sys::PointerEvent| {
        if let Some(x) = pointer_x(&ev) {
            POINTERS.with(|p| p.borrow_mut().insert(move_key.clone(), x));
            hover.set(nearest_time(&all_times, x, x0, x1));
        }
    };
    let leave_pointer = move |_| {
        POINTERS.with(|p| p.borrow_mut().remove(&pointer_key));
        hover.set(None);
    };
    let hover_unit = unit.clone();
    let crosshair = move || {
        let unit = hover_unit.clone();
        hover.get().map(|t| {
            let scale = Scale { x0, x1, y0, y1 };
            let x = scale.x(t);
            let mut entries = Vec::new();
            for (line, points) in &hover_lines {
                if let Some(p) = points.iter().min_by(|a, b| (a.0 - t).abs().total_cmp(&(b.0 - t).abs())) {
                    entries.push((line.slot, line.label.clone(), p.1, scale.y(p.1)));
                }
            }
            let box_x = if x > W / 2.0 { x - 228.0 } else { x + 8.0 };
            let box_h = 22.0 + 16.0 * entries.len() as f64;
            view! {
                <g class="hover" aria-hidden="true">
                    <line class="crosshair" x1={at(x)} x2={at(x)} y1={at(MT)} y2={at(H - MB)} />
                    {entries
                        .iter()
                        .map(|(slot, _, _, y)| view! { <circle class=format!("dot {}", slot_class(*slot)) cx={at(x)} cy={at(*y)} r="4" /> })
                        .collect_view()}
                    <rect class="tooltip" x={at(box_x)} y={at(MT)} width="220" height={at(box_h)} rx="4" />
                    <text class="tooltip-text" x={at(box_x + 8.0)} y={at(MT + 16.0)}>{date_time(t)}</text>
                    {entries
                        .iter()
                        .enumerate()
                        .map(|(i, (_, label, v, _))| {
                            view! {
                                <text class="tooltip-text" x={at(box_x + 8.0)} y={at(MT + 32.0 + 16.0 * i as f64)}>
                                    {format!("{label}: {} {unit}", number(*v, 1))}
                                </text>
                            }
                        })
                        .collect_view()}
                </g>
            }
        })
    };
    let span = x1 - x0;
    view! {
        <figure class="chart" data-chart=id.clone()>
            <figcaption>
                <h3>{title.clone()}</h3>
                {note.map(|n| view! { <p class="note">{n}</p> })}
            </figcaption>
            {show_legend.then(|| view! { <Legend items=legend /> })}
            <svg viewBox=format!("0 0 {W} {H}") role="img" aria-label=title.clone() on:pointermove=move_pointer on:pointerleave=leave_pointer>
                <g class="gridlines">
                    {y_ticks
                        .iter()
                        .map(|v| {
                            let y = scale.y(*v);
                            view! {
                                <line x1={at(ML)} x2={at(W - MR)} y1={at(y)} y2={at(y)} />
                                <text class="tick" x={at(ML - 6.0)} y={at(y + 4.0)} text-anchor="end">{number(*v, if (y1 - y0) < 10.0 { 1 } else { 0 })}</text>
                            }
                        })
                        .collect_view()}
                    {x_ticks
                        .iter()
                        .map(|t| {
                            let x = scale.x(*t);
                            view! { <text class="tick" x={at(x)} y={at(H - 10.0)} text-anchor="middle">{tick(*t, span)}</text> }
                        })
                        .collect_view()}
                    <line class="axis" x1={at(ML)} x2={at(W - MR)} y1={at(H - MB)} y2={at(H - MB)} />
                </g>
                <text class="tick unit" x="4" y={at(MT + 4.0)}>{unit.clone()}</text>
                {thinned
                    .iter()
                    .map(|(line, points)| {
                        view! { <path class=slot_class(line.slot) class:dashed=line.dashed d=path(points, &scale) /> }
                    })
                    .collect_view()}
                {crosshair}
            </svg>
            <details class="table">
                <summary>{t("chart.table")}</summary>
                <div class="scroll">
                    <table>
                        <thead>
                            <tr>
                                <th scope="col">{t("chart.time")}</th>
                                {table_lines.iter().map(|(l, _)| view! { <th scope="col">{l.label.clone()}</th> }).collect_view()}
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
                                                .map(|(_, points)| {
                                                    let v = points.iter().find(|p| p.0 == t).map(|p| number(p.1, 1)).unwrap_or_default();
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
        </figure>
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
    let id = title.to_lowercase().replace(|c: char| !c.is_alphanumeric(), "-");
    if bars.is_empty() {
        return view! {
            <figure class="chart" data-chart=id>
                <figcaption><h3>{title}</h3></figcaption>
                <p class="empty">{t("chart.no_data")}</p>
            </figure>
        }
        .into_any();
    }
    let max = bars.iter().map(|b| b.1).fold(0.0f64, f64::max);
    let (_, top, ticks) = nice_ticks(0.0, max.max(1.0), 4.0);
    let scale = Scale { x0: 0.0, x1: bars.len() as f64, y0: 0.0, y1: top };
    let band = (W - ML - MR) / bars.len() as f64;
    let width = (band * 0.6).min(24.0);
    let table = bars.clone();
    view! {
        <figure class="chart" data-chart=id>
            <figcaption><h3>{title.clone()}</h3></figcaption>
            <svg viewBox=format!("0 0 {W} {H}") role="img" aria-label=title.clone()>
                <g class="gridlines">
                    {ticks
                        .iter()
                        .map(|v| {
                            let y = scale.y(*v);
                            view! {
                                <line x1={at(ML)} x2={at(W - MR)} y1={at(y)} y2={at(y)} />
                                <text class="tick" x={at(ML - 6.0)} y={at(y + 4.0)} text-anchor="end">{number(*v, 0)}</text>
                            }
                        })
                        .collect_view()}
                </g>
                <text class="tick unit" x="4" y={at(MT + 4.0)}>{unit.clone()}</text>
                {bars
                    .iter()
                    .enumerate()
                    .map(|(i, (label, value))| {
                        let x = ML + band * i as f64 + (band - width) / 2.0;
                        let y = scale.y(*value);
                        let every = (bars.len() / 10).max(1);
                        view! {
                            <g class="bar">
                                <path class=format!("fill s{series}") d=bar_path(x, y, width, H - MB)>
                                    <title>{format!("{label}: {} {unit}", number(*value, 1))}</title>
                                </path>
                                {(bars.len() <= 14).then(|| view! { <text class="label" x={at(x + width / 2.0)} y={at(y - 4.0)} text-anchor="middle">{number(*value, 0)}</text> })}
                                {(i % every == 0).then(|| view! { <text class="tick" x={at(x + width / 2.0)} y={at(H - 10.0)} text-anchor="middle">{label.clone()}</text> })}
                            </g>
                        }
                    })
                    .collect_view()}
                <line class="axis" x1={at(ML)} x2={at(W - MR)} y1={at(H - MB)} y2={at(H - MB)} />
            </svg>
            <details class="table">
                <summary>{t("chart.table")}</summary>
                <div class="scroll">
                    <table>
                        <tbody>
                            {table.into_iter().map(|(label, value)| view! { <tr><th scope="row">{label}</th><td>{number(value, 1)}</td></tr> }).collect_view()}
                        </tbody>
                    </table>
                </div>
            </details>
        </figure>
    }
    .into_any()
}

/// Dots of y against x with horizontal reference lines.
#[component]
pub fn Scatter(title: String, x_unit: String, y_unit: String, points: Vec<(f64, f64)>, references: Vec<(String, f64)>) -> impl IntoView {
    let id = title.to_lowercase().replace(|c: char| !c.is_alphanumeric(), "-");
    if points.is_empty() {
        return view! {
            <figure class="chart" data-chart=id>
                <figcaption><h3>{title}</h3></figcaption>
                <p class="empty">{t("chart.no_data")}</p>
            </figure>
        }
        .into_any();
    }
    let (xa, xb) = points.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), p| (a.min(p.0), b.max(p.0)));
    let ys = points.iter().map(|p| p.1).chain(references.iter().map(|r| r.1));
    let (ya, yb) = ys.fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| (a.min(v), b.max(v)));
    let (x0, x1, x_ticks) = nice_ticks(xa, xb, 6.0);
    let (y0, y1, y_ticks) = nice_ticks(ya, yb, 5.0);
    let scale = Scale { x0, x1, y0, y1 };
    let shown: Vec<(f64, f64)> = if points.len() > 2000 { points.iter().step_by(points.len() / 2000 + 1).copied().collect() } else { points.clone() };
    view! {
        <figure class="chart" data-chart=id>
            <figcaption><h3>{title.clone()}</h3></figcaption>
            <svg viewBox=format!("0 0 {W} {H}") role="img" aria-label=title.clone()>
                <g class="gridlines">
                    {y_ticks
                        .iter()
                        .map(|v| {
                            let y = scale.y(*v);
                            view! {
                                <line x1={at(ML)} x2={at(W - MR)} y1={at(y)} y2={at(y)} />
                                <text class="tick" x={at(ML - 6.0)} y={at(y + 4.0)} text-anchor="end">{number(*v, 0)}</text>
                            }
                        })
                        .collect_view()}
                    {x_ticks
                        .iter()
                        .map(|v| view! { <text class="tick" x={at(scale.x(*v))} y={at(H - 10.0)} text-anchor="middle">{number(*v, 0)}</text> })
                        .collect_view()}
                    <line class="axis" x1={at(ML)} x2={at(W - MR)} y1={at(H - MB)} y2={at(H - MB)} />
                </g>
                <text class="tick unit" x="4" y={at(MT + 4.0)}>{y_unit.clone()}</text>
                <text class="tick unit" x={at(W - MR)} y={at(H - MB - 6.0)} text-anchor="end">{x_unit.clone()}</text>
                {references
                    .iter()
                    .map(|(label, v)| {
                        let y = scale.y(*v);
                        view! {
                            <line class="series ref dashed" x1={at(ML)} x2={at(W - MR)} y1={at(y)} y2={at(y)} />
                            <text class="label" x={at(W - MR - 4.0)} y={at(y - 4.0)} text-anchor="end">{format!("{label} {}", number(*v, 1))}</text>
                        }
                    })
                    .collect_view()}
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
            </svg>
            <details class="table">
                <summary>{t("chart.table")}</summary>
                <div class="scroll">
                    <table>
                        <thead><tr><th scope="col">{x_unit.clone()}</th><th scope="col">{y_unit.clone()}</th></tr></thead>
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
    pub segments: Vec<Segment>,
}

/// One row per state datapoint; each stretch of equal value is a block in the colour of its value.
#[component]
pub fn Timeline(title: String, rows: Vec<TimelineRow>, from: f64, to: f64) -> impl IntoView {
    let rows: Vec<TimelineRow> = rows.into_iter().filter(|r| !r.segments.is_empty()).collect();
    if rows.is_empty() {
        return view! {
            <figure class="chart" data-chart="timeline">
                <figcaption><h3>{title}</h3></figcaption>
                <p class="empty">{t("chart.no_data")}</p>
            </figure>
        }
        .into_any();
    }
    let row_h = 30.0;
    let height = MT + row_h * rows.len() as f64 + MB;
    let left = 200.0;
    let x = move |t: f64| left + (t - from) / (to - from).max(1.0) * (W - left - MR);
    let span = to - from;
    view! {
        <figure class="chart" data-chart="timeline">
            <figcaption><h3>{title.clone()}</h3></figcaption>
            <svg viewBox=format!("0 0 {W} {height}") role="img" aria-label=title.clone()>
                {rows
                    .iter()
                    .enumerate()
                    .map(|(i, row)| {
                        let y = MT + row_h * i as f64;
                        view! {
                            <g class="row">
                                <text class="tick" x={at(left - 8.0)} y={at(y + 18.0)} text-anchor="end">{row.label.clone()}</text>
                                {row
                                    .segments
                                    .iter()
                                    .map(|s| {
                                        let x0 = x(s.from);
                                        let w = (x(s.to) - x0 - 2.0).max(1.0);
                                        let fits = w > 8.0 * s.label.chars().count() as f64;
                                        view! {
                                            <rect class=format!("fill s{}", s.slot) x={at(x0)} y={at(y + 4.0)} width={at(w)} height={at(row_h - 8.0)} rx="4">
                                                <title>{format!("{}: {} – {}", s.label, date_time(s.from), date_time(s.to))}</title>
                                            </rect>
                                            {fits.then(|| view! { <text class=format!("inside s{}", s.slot) x={at(x0 + 6.0)} y={at(y + 19.0)}>{s.label.clone()}</text> })}
                                        }
                                    })
                                    .collect_view()}
                            </g>
                        }
                    })
                    .collect_view()}
                {time_ticks(from, to)
                    .into_iter()
                    .map(|t| view! { <text class="tick" x={at(x(t))} y={at(height - 10.0)} text-anchor="middle">{tick(t, span)}</text> })
                    .collect_view()}
            </svg>
            <details class="table">
                <summary>{t("chart.table")}</summary>
                <div class="scroll">
                    <table>
                        <tbody>
                            {rows
                                .iter()
                                .flat_map(|r| r.segments.iter().map(move |s| (r.label.clone(), s.clone())))
                                .map(|(label, s)| view! { <tr><th scope="row">{label}</th><td>{s.label}</td><td>{date_time(s.from)}</td><td>{date_time(s.to)}</td></tr> })
                                .collect_view()}
                        </tbody>
                    </table>
                </div>
            </details>
        </figure>
    }
    .into_any()
}

/// A current value with its label; the state colours its marker, never the text.
#[component]
pub fn Tile(label: String, value: String, state: &'static str, #[prop(optional_no_strip)] note: Option<String>) -> impl IntoView {
    view! {
        <article class="tile" data-state=state>
            <h3>{label}</h3>
            <p class="figure">{value}</p>
            {note.map(|n| view! { <p class="note">{n}</p> })}
        </article>
    }
}
