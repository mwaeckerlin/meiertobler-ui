use super::*;

/// One vertical series paired with the readings of the shared horizontal series.
#[derive(Clone, Debug, PartialEq)]
pub struct ScatterSeries {
    pub key: String,
    pub label: String,
    pub unit: String,
    pub slot: usize,
    /// Each sample contains its time, horizontal reading and vertical reading.
    pub points: Vec<(f64, f64, f64)>,
    /// The codes and labels of a categorical series, in axis order.
    pub categories: Vec<(f64, String)>,
}

struct ScatterData {
    x_label: String,
    x_unit: String,
    x_categories: Vec<(f64, String)>,
    series: Vec<ScatterSeries>,
    references: Vec<ReferenceLine>,
    editable_y: bool,
    x_label_key: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ReferenceLine {
    pub label: String,
    pub value: f64,
    pub label_key: Option<String>,
}

/// Scatter series share their horizontal scale. Vertical series with compatible
/// units and categories share a panel. The single-series form accepts reference lines.
#[component]
pub fn Scatter(
    title: String,
    x_unit: String,
    #[prop(optional)] y_unit: String,
    #[prop(optional)] points: Vec<(f64, f64, f64)>,
    #[prop(optional)] references: Vec<ReferenceLine>,
    #[prop(optional)] unit: String,
    #[prop(optional)] chart: Option<String>,
    #[prop(optional)] series: Vec<ScatterSeries>,
    #[prop(optional)] x_value_unit: Option<String>,
    #[prop(optional)] x_categories: Vec<(f64, String)>,
    #[prop(optional)] x_label_key: Option<String>,
    #[prop(optional)] y_label_key: Option<String>,
) -> impl IntoView {
    let key = chart.unwrap_or_else(|| format!("scatter:{title}"));
    let mut series = series;
    let editable_y = !series.is_empty() || y_label_key.is_some();
    if series.is_empty() {
        series.push(ScatterSeries {
            key: y_label_key.unwrap_or_else(|| key.clone()), label: y_unit, unit: unit.clone(), slot: 1, points, categories: Vec::new(),
        });
    }
    for line in &mut series {
        line.points.retain(|(t, x, y)| t.is_finite() && coordinate(*x, &x_categories).is_some() && coordinate(*y, &line.categories).is_some());
        line.points.sort_by(|a, b| a.0.total_cmp(&b.0));
    }
    series.retain(|line| !line.points.is_empty());
    let current = crate::chart_focus::scatter_reading_for(&key)
        .and_then(|(name, time)| series.iter().position(|line| line.key == name).map(|line| (line, time)));
    let selection = RwSignal::new(current);
    let all_references = {
        let key = key.clone();
        Memo::new(move |_| layout().references.contains(&key))
    };
    let data = ScatterData { x_label: x_unit, x_unit: x_value_unit.unwrap_or(unit), x_categories, series, references, editable_y, x_label_key };
    responsive_chart(move |w| scatter_drawing(&title, &key, &data, all_references.get(), selection, w))
}

type Categories = [(f64, String)];

fn coordinate(value: f64, categories: &Categories) -> Option<f64> {
    if !value.is_finite() { return None; }
    if categories.is_empty() { return Some(value); }
    categories.iter().position(|(code, _)| *code == value).map(|position| position as f64)
}

fn category(value: f64, categories: &Categories) -> Option<&str> {
    categories.iter().find(|(code, _)| *code == value).map(|(_, label)| label.as_str())
}

fn reading(value: f64, unit: &str, categories: &Categories) -> String {
    category(value, categories).map(str::to_owned).unwrap_or_else(|| with_unit(value, unit))
}

fn axis_title(label: &str, unit: &str) -> String {
    if unit.is_empty() { label.to_owned() } else { format!("{label} ({unit})") }
}

fn scatter_ticks(values: impl Iterator<Item = f64>, categories: &Categories, desired: f64) -> (f64, f64, Vec<(f64, String)>) {
    if !categories.is_empty() {
        let ticks = categories.iter().enumerate().map(|(position, (_, label))| (position as f64, label.clone())).collect();
        return (-0.5, categories.len() as f64 - 0.5, ticks);
    }
    let (low, high) = values.fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), value| (a.min(value), b.max(value)));
    let (low, high, ticks) = nice_ticks(low, high, desired);
    let decimals = tick_decimals(&ticks, 0);
    (low, high, ticks.into_iter().map(|value| (value, number(value, decimals))).collect())
}

type ReferenceLines = Vec<ReferenceLine>;

fn reference_lines(data: &ScatterData, show_all: bool) -> (ReferenceLines, ReferenceLines, ReferenceLines) {
    let (mut inside, mut above, mut below) = (Vec::new(), Vec::new(), Vec::new());
    let first = &data.series[0];
    if data.series.len() == 1 && first.categories.is_empty() {
        let (low, high) = first.points.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), p| (a.min(p.2), b.max(p.2)));
        let reach = (high - low).abs().max(1.0) * REFERENCE_REACH;
        for reference in data.references.iter().filter(|reference| reference.value.is_finite()) {
            if show_all || (reference.value >= low - reach && reference.value <= high + reach) { inside.push(reference.clone()); }
            else if reference.value > high { above.push(reference.clone()); }
            else { below.push(reference.clone()); }
        }
        above.sort_by(|a, b| b.value.total_cmp(&a.value));
        below.sort_by(|a, b| b.value.total_cmp(&a.value));
    }
    (inside, above, below)
}

fn reference_options(key: &str, unit: &str, above: &[ReferenceLine], below: &[ReferenceLine]) -> AnyView {
    let list = |items: &[ReferenceLine]| items.iter().enumerate().map(|(index, reference)| view! {
        {(index != 0).then_some(" · ")}
        {editable_chart_label(&reference.label, reference.label_key.as_deref())}" "{with_unit(reference.value, unit)}
    }).collect_view();
    let key = key.to_owned();
    view! {
        {(!above.is_empty() || !below.is_empty()).then(|| view! {
            <p class="facts" data-facts="outside">
                {(!above.is_empty()).then(|| view! { <span><strong>{t("ui.chart.above")}</strong>" "{list(above)}</span> })}
                {(!below.is_empty()).then(|| view! { <span><strong>{t("ui.chart.below")}</strong>" "{list(below)}</span> })}
                " "
                <button type="button" class="link" on:click=move |_| {
                    let key = key.clone();
                    update_layout(move |layout| if !layout.references.contains(&key) { layout.references.push(key); });
                }>{t("ui.chart.show_references")}</button>
            </p>
        })}
    }.into_any()
}

#[derive(Clone, Copy)]
struct ScatterPoint {
    line: usize,
    time: f64,
    x: f64,
    y: f64,
}

impl ScatterPoint {
    fn compare(&self, (line, time): (usize, f64)) -> std::cmp::Ordering {
        self.time.total_cmp(&time).then(self.line.cmp(&line))
    }
}

fn points_for_drawing(data: &ScatterData, selected: Option<(usize, f64)>) -> Vec<ScatterPoint> {
    let budget = (2000 / data.series.len()).max(1);
    let mut drawn = Vec::new();
    for (line, series) in data.series.iter().enumerate() {
        let step = series.points.len().div_ceil(budget);
        drawn.extend(series.points.iter().enumerate().filter_map(|(index, &(time, x, y))|
            (index % step == 0 || index == series.points.len() - 1 || selected == Some((line, time)))
                .then_some(ScatterPoint { line, time, x, y })
        ));
    }
    drawn.sort_by(|a, b| a.compare((b.line, b.time)));
    drawn
}

fn panel_groups(data: &ScatterData) -> Vec<Vec<usize>> {
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for (line, series) in data.series.iter().enumerate() {
        if let Some(group) = groups.iter_mut().find(|group| {
            let first = &data.series[group[0]];
            first.unit == series.unit && first.categories == series.categories
        }) {
            group.push(line);
        } else {
            groups.push(vec![line]);
        }
    }
    groups
}

struct VerticalAxis {
    low: f64,
    high: f64,
    ticks: Vec<(f64, String)>,
}

impl VerticalAxis {
    fn new(data: &ScatterData, group: &[usize], references: &[ReferenceLine]) -> Self {
        let categories = &data.series[group[0]].categories;
        let values = group.iter().flat_map(|index| data.series[*index].points.iter().map(|p| p.2))
            .chain(references.iter().map(|reference| reference.value));
        let (low, high, ticks) = scatter_ticks(values, categories, 5.0);
        Self { low, high, ticks }
    }
}

struct HorizontalAxis {
    scale: Scale,
    ticks: Vec<(f64, String)>,
}

impl HorizontalAxis {
    fn new(data: &ScatterData, vertical_axes: &[VerticalAxis], w: f64) -> Self {
        let widest = vertical_axes.iter().flat_map(|axis| &axis.ticks)
            .map(|(_, label)| text_width(label, false)).fold(0.0, f64::max);
        let left = ML.max((widest + 12.0).min(w * 0.4));
        let values = data.series.iter().flat_map(|line| line.points.iter().map(|point| point.1));
        let (x0, x1, ticks) = scatter_ticks(values, &data.x_categories, most_ticks(w - left - MR));
        let scale = Scale { left, ..Scale::new(w, x0, x1, 0.0, 1.0) };
        Self { scale, ticks }
    }

    /// Keep the first and last labels where room permits. The tick marks still show
    /// every category when some of the names would overlap on a narrow chart.
    fn labels(&self) -> Vec<(f64, Vec<&str>)> {
        let width = self.scale.plot_right() - self.scale.left - 4.0;
        let items: Vec<_> = self.ticks.iter().map(|(coordinate, label)| {
            let lines = axis_name_lines(label, width);
            let x = self.scale.x(*coordinate);
            (x, horizontal_tick_position(&lines, x, self.scale), lines)
        }).collect();
        let Some(last) = items.last() else { return Vec::new(); };
        // Tick labels use tabular figures. Reserve space for their wider glyphs as well.
        let gap = 6.0;
        let limit = last.1.left - gap;
        if items.len() > 1 && items[0].1.right > limit {
            let middle = &items[items.len() / 2];
            return vec![(middle.0, middle.2.clone())];
        }
        let mut left = f64::NEG_INFINITY;
        let mut labels = Vec::new();
        for (x, position, lines) in &items[..items.len() - 1] {
            if position.left >= left && position.right <= limit {
                labels.push((*x, lines.clone()));
                left = position.right + gap;
            }
        }
        labels.push((last.0, last.2.clone()));
        labels
    }
}

fn scatter_table(data: &ScatterData) -> AnyView {
    let mut times: Vec<_> = data.series.iter().flat_map(|line| line.points.iter().map(|p| (p.0, p.1))).collect();
    times.sort_by(|a, b| b.0.total_cmp(&a.0));
    times.dedup_by(|a, b| a.0 == b.0);
    let cell = |value, categories: &Categories| category(value, categories).map(str::to_owned).unwrap_or_else(|| number(value, 1));
    let column = |label: &str, key: Option<&str>, unit: &str| {
        let suffix = if unit.is_empty() { String::new() } else { format!(" ({unit})") };
        table_chart_label(label, key, &suffix)
    };
    view! {
        <div class="scroll">
            <table>
                <thead><tr>
                    <th scope="col">{column(&data.x_label, data.x_label_key.as_deref(), &data.x_unit)}</th>
                    {data.series.iter().map(|line| {
                        let key = data.editable_y.then_some(line.key.as_str());
                        view! { <th scope="col">{column(&line.label, key, &line.unit)}</th> }
                    }).collect_view()}
                </tr></thead>
                <tbody>{times.into_iter().take(MAX_ROWS).map(|(time, x)| view! {
                    <tr>
                        <td>{cell(x, &data.x_categories)}</td>
                        {data.series.iter().map(|line| {
                            let y = line.points.binary_search_by(|p| p.0.total_cmp(&time)).ok()
                                .map(|index| cell(line.points[index].2, &line.categories)).unwrap_or_default();
                            view! { <td>{y}</td> }
                        }).collect_view()}
                    </tr>
                }).collect_view()}</tbody>
            </table>
        </div>
    }.into_any()
}

fn scatter_drawing(title: &str, key: &str, data: &ScatterData, show_all: bool, selection: RwSignal<Option<(usize, f64)>>, w: f64) -> AnyView {
    let id = title.to_lowercase().replace(|c: char| !c.is_alphanumeric(), "-");
    let menu = ChartMenu::new(key, false, false);
    if data.series.is_empty() {
        return view! {
            <figure class="chart" data-chart=id>
                {menu.empty_heading(title)}
                <p class="empty">{t("ui.chart.no_data")}</p>
            </figure>
        }.into_any();
    }
    let groups = panel_groups(data);
    let (inside, above, below) = reference_lines(data, show_all);
    let vertical_axes: Vec<_> = groups.iter().map(|group| VerticalAxis::new(data, group, &inside)).collect();
    let x_axis = HorizontalAxis::new(data, &vertical_axes, w);
    let scale = x_axis.scale;
    let samples = StoredValue::new(points_for_drawing(data, selection.get_untracked()));
    let last = samples.with_value(|points| points.len() - 1);
    let active = move || selection.get().and_then(|wanted| samples.with_value(|points| points.binary_search_by(|p| p.compare(wanted)).ok()));
    let sample = move || samples.with_value(|points| points[active().unwrap_or(last)]);
    let inspect = move |event: leptos::ev::KeyboardEvent| {
        if event.key() == "Escape" { selection.set(None); return; }
        let Some(index) = inspection_step(&event.key(), active().unwrap_or(last), last) else { return; };
        event.prevent_default();
        let point = samples.with_value(|points| points[index]);
        selection.set(Some((point.line, point.time)));
    };
    let legend_series = StoredValue::new(data.series.iter().map(|line| (line.key.clone(), line.label.clone(), line.unit.clone(), line.categories.clone())).collect::<Vec<_>>());
    let x_format = StoredValue::new((data.x_label.clone(), data.x_unit.clone(), data.x_categories.clone()));
    let entries = move |point: ScatterPoint| {
        let x = x_format.with_value(|(label, unit, categories)| (label.clone(), reading(point.x, unit, categories)));
        let y = legend_series.with_value(|lines| {
            let (_, label, unit, categories) = &lines[point.line];
            (label.clone(), reading(point.y, unit, categories))
        });
        [x, y]
    };
    let x_direction = t("ui.chart.horizontal_axis");
    let y_direction = t("ui.chart.vertical_axis");
    let spoken = move || {
        let [(x_label, x), (y_label, y)] = entries(sample());
        format!("{x_direction} · {x_label} {x}, {y_direction} · {y_label} {y}")
    };
    let readout = move || active().map(|_| {
        let point = sample();
        let x = x_format.with_value(|(_, _, categories)| coordinate(point.x, categories).unwrap_or(point.x));
        chart_readout(date_time(point.time), entries(point), scale.x(x) / w)
    });

    let x_title = axis_title(&data.x_label, &data.x_unit);
    let x_center = (scale.left + scale.plot_right()) / 2.0;
    let x_ticks = x_axis.labels();
    let x_tick_rows = x_ticks.iter().map(|(_, lines)| lines.len()).max().unwrap_or(1);
    let mut y = 0.0;
    let mut panels = Vec::new();
    for (group, axis) in groups.iter().zip(&vertical_axes) {
        let (panel, end) = scatter_panel(data, group, axis, scale, y, samples, selection, sample, &inside);
        panels.push(panel);
        y = end;
    }
    let options = reference_options(key, &data.series[0].unit, &above, &below);
    let table = scatter_table(data);
    view! {
        <figure class="chart" data-chart=id>
            {menu.heading(title)}
            <div class="chart-drawing" role="slider" tabindex="0" data-inspector=key.to_owned()
                data-inspected-time=move || active().map(|_| sample().time.to_string())
                data-inspected-series=move || active().map(|_| legend_series.with_value(|lines| lines[sample().line].0.clone()))
                aria-label=title.to_owned() aria-valuemin="1" aria-valuemax=(last + 1).to_string() aria-valuenow=move || (active().unwrap_or(last) + 1).to_string()
                aria-valuetext=spoken on:keydown=inspect on:blur=move |_| selection.set(None)>
                <CartesianPlot title=title.to_owned() width=w scatter=true clear=Callback::new(move |()| selection.set(None))
                    horizontal={HorizontalCaption { name: x_title, plot_bottom: y, tick_rows: x_tick_rows, center: x_center }}
                    content={view! {
                    {panels}
                    {(!data.x_categories.is_empty()).then(|| x_axis.ticks.iter().map(|(value, _)| {
                        let x = at(scale.x(*value));
                        view! { <line class="axis" x1=x.clone() x2=x y1=at(y) y2=at(y + 5.0) /> }
                    }).collect_view())}
                    {x_ticks.into_iter().map(|(x, lines)| {
                        horizontal_tick(lines.into_iter().map(str::to_owned).collect(), x, y, scale)
                    }).collect_view()}
                }.into_any()} />
                {readout}
            </div>
            <ul class="chart-ends">
                {data.series.iter().filter_map(|line| line.points.last().map(|p| view! {
                    <li data-series=line.key.clone()><SeriesKey colour=line.slot dashed=false point=true />
                        <span>{editable_chart_label(&line.label, data.editable_y.then_some(line.key.as_str()))}</span><span class="series-value">{reading(p.2, &line.unit, &line.categories)}</span>
                    </li>
                })).collect_view()}
                {inside.iter().map(|reference| view! {
                    <li><SeriesKey colour=0 dashed=true /><span>{editable_chart_label(&reference.label, reference.label_key.as_deref())}</span><span class="series-value">{with_unit(reference.value, &data.series[0].unit)}</span></li>
                }).collect_view()}
            </ul>
            {menu.panel(options, Some(table))}
        </figure>
    }.into_any()
}

#[allow(clippy::too_many_arguments)]
fn scatter_panel(
    data: &ScatterData, group: &[usize], axis: &VerticalAxis, horizontal: Scale, top: f64, samples: StoredValue<Vec<ScatterPoint>>,
    selection: RwSignal<Option<(usize, f64)>>, sample: impl Fn() -> ScatterPoint + Copy + Send + 'static, references: &[ReferenceLine],
) -> (AnyView, f64) {
    let first = &data.series[group[0]];
    let categories = &first.categories;
    let label = group.iter().map(|index| data.series[*index].label.as_str()).collect::<Vec<_>>().join(" · ");
    let title = axis_title(&label, &first.unit);
    let tick_width = horizontal.left - 8.0;
    let ticks: Vec<_> = axis.ticks.iter().map(|(value, label)| {
        (*value, axis_name_lines(label, tick_width).into_iter().map(str::to_owned).collect::<Vec<_>>())
    }).collect();
    let max_lines = ticks.iter().map(|(_, lines)| lines.len()).max().unwrap_or(1);
    let intervals = if categories.is_empty() { ticks.len().saturating_sub(1) } else { ticks.len() };
    let plot_height = PLOT_HEIGHT.max((max_lines * intervals) as f64 * AXIS_TEXT_ROW);
    // Wrapped tick labels extend on both sides of their usual baseline.
    let tick_inset = max_lines.saturating_sub(1) as f64 * AXIS_TEXT_ROW / 2.0;
    let scale = Scale { y0: axis.low, y1: axis.high, h: MT + plot_height + MB, ..horizontal };
    let base = top + tick_inset;
    let left = scale.left;
    let right = scale.plot_right();
    let bottom = MT + plot_height;
    let translate = format!("translate(0,{})", at(base));
    let group_keys = group.to_vec();
    let x_categories = StoredValue::new(data.x_categories.clone());
    let y_categories = StoredValue::new(categories.to_vec());
    let position = move |point: ScatterPoint| {
        let x = x_categories.with_value(|categories| coordinate(point.x, categories).unwrap_or(point.x));
        let y = y_categories.with_value(|categories| coordinate(point.y, categories).unwrap_or(point.y));
        (scale.x(x), scale.y(y))
    };
    let points = samples.with_value(|points| points.iter().filter(|point| group.contains(&point.line)).map(|&point| {
        let (x, y) = position(point);
        let line = &data.series[point.line];
        let select = move |_| selection.set(Some((point.line, point.time)));
        view! { <circle class=format!("dot {}", slot_class(line.slot)) data-series=line.key.clone()
            on:pointerenter=select on:pointerdown=select cx=at(x) cy=at(y) r="4" /> }
    }).collect_view());
    let mark = move || {
        selection.get()?;
        let point = sample();
        if !group_keys.contains(&point.line) { return None; }
        let (x, y) = position(point);
        Some(view! { <circle class="scatter-selection" cx=at(x) cy=at(y) r="7" /> })
    };
    let panel = view! {
        <g class="scatter-panel" transform=translate>
            <CartesianGrid scale=scale ticks=ticks caption=title named=true inset=tick_inset />
            {cartesian_baseline(scale, false)}
            {references.iter().map(|reference| {
                let y = scale.y(reference.value);
                view! { <line class="series ref dashed" x1=at(left) x2=at(right) y1=at(y) y2=at(y) /> }
            }).collect_view()}
            {points}
            {mark}
        </g>
    }.into_any();
    (panel, base + bottom + tick_inset)
}

#[cfg(test)]
mod tests {
    use super::{HorizontalAxis, Scale, horizontal_tick_position};

    #[test]
    fn category_labels_use_the_rendered_space_at_the_plot_edges() {
        let scale = Scale::new(300.0, -0.5, 3.5, 0.0, 1.0);
        let ticks = ["Heating now", "On", "Off", "Ready"].into_iter().enumerate()
            .map(|(i, label)| (i as f64, label.to_owned())).collect();
        let axis = HorizontalAxis { scale, ticks };
        let labels = axis.labels();
        assert_eq!(labels.iter().map(|(_, text)| text.join(" ")).collect::<Vec<_>>(), ["Heating now", "Off", "Ready"]);
        let bounds: Vec<_> = labels.iter().map(|(x, lines)| horizontal_tick_position(lines, *x, scale)).collect();
        assert!(bounds.windows(2).all(|pair| pair[0].right < pair[1].left));
    }
}
