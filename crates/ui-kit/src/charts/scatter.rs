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
    references: Vec<(String, f64)>,
    legacy: bool,
}

/// Scatter series share their horizontal scale. Vertical series with compatible
/// units and categories share a panel. The single-series form accepts reference lines.
#[component]
pub fn Scatter(
    title: String,
    x_unit: String,
    #[prop(optional)] y_unit: String,
    #[prop(optional)] points: Vec<(f64, f64, f64)>,
    #[prop(optional)] references: Vec<(String, f64)>,
    #[prop(optional)] unit: String,
    #[prop(optional)] chart: Option<String>,
    #[prop(optional)] series: Vec<ScatterSeries>,
    #[prop(optional)] x_value_unit: Option<String>,
    #[prop(optional)] x_categories: Vec<(f64, String)>,
) -> impl IntoView {
    let key = chart.unwrap_or_else(|| format!("scatter:{title}"));
    let mut series = series;
    let legacy = series.is_empty();
    if legacy {
        series.push(ScatterSeries {
            key: key.clone(), label: y_unit, unit: unit.clone(), slot: 1, points, categories: Vec::new(),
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
    let data = ScatterData { x_label: x_unit, x_unit: x_value_unit.unwrap_or(unit), x_categories, series, references, legacy };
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

type ReferenceLines = Vec<(String, f64)>;

fn reference_lines(data: &ScatterData, show_all: bool) -> (ReferenceLines, ReferenceLines, ReferenceLines) {
    let (mut inside, mut above, mut below) = (Vec::new(), Vec::new(), Vec::new());
    let first = &data.series[0];
    if data.series.len() == 1 && first.categories.is_empty() {
        let (low, high) = first.points.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), p| (a.min(p.2), b.max(p.2)));
        let reach = (high - low).abs().max(1.0) * REFERENCE_REACH;
        for (label, value) in data.references.iter().filter(|(_, value)| value.is_finite()) {
            let reference = (label.clone(), *value);
            if show_all || (*value >= low - reach && *value <= high + reach) { inside.push(reference); }
            else if *value > high { above.push(reference); }
            else { below.push(reference); }
        }
        above.sort_by(|a, b| b.1.total_cmp(&a.1));
        below.sort_by(|a, b| b.1.total_cmp(&a.1));
    }
    (inside, above, below)
}

fn reference_options(key: &str, unit: &str, above: &[(String, f64)], below: &[(String, f64)]) -> AnyView {
    let list = |items: &[(String, f64)]| items.iter().map(|(label, value)| format!("{label} {}", with_unit(*value, unit))).collect::<Vec<_>>().join(" · ");
    let key = key.to_owned();
    view! {
        {(!above.is_empty() || !below.is_empty()).then(|| view! {
            <p class="facts" data-facts="outside">
                {(!above.is_empty()).then(|| view! { <span><strong>{t("ui.chart.above")}</strong>" "{abbreviated(&list(above))}</span> })}
                {(!below.is_empty()).then(|| view! { <span><strong>{t("ui.chart.below")}</strong>" "{abbreviated(&list(below))}</span> })}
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

fn display_width(lines: &[&str]) -> f64 {
    lines.iter().map(|line| text_width(line.trim_end(), false)).fold(0.0, f64::max)
}

struct HorizontalAxis {
    scale: Scale,
    ticks: Vec<(f64, String)>,
}

impl HorizontalAxis {
    fn new(data: &ScatterData, w: f64) -> Self {
        let widest = data.series.iter().flat_map(|line| &line.categories)
            .map(|(_, label)| text_width(label, false)).fold(0.0, f64::max);
        let left = ML.max((widest + 12.0).min(w * 0.4));
        let values = data.series.iter().flat_map(|line| line.points.iter().map(|point| point.1));
        let (x0, x1, ticks) = scatter_ticks(values, &data.x_categories, most_ticks(w - left - MR));
        let scale = Scale { left, bottom: MB_SCATTER, ..Scale::new(w, x0, x1, 0.0, 1.0) };
        Self { scale, ticks }
    }

    /// Keep the first and last labels where room permits. The tick marks still show
    /// every category when some of the names would overlap on a narrow chart.
    fn labels(&self) -> Vec<(f64, Vec<&str>)> {
        let w = self.scale.w;
        let items: Vec<_> = self.ticks.iter().map(|(coordinate, label)| {
            let lines = axis_name_lines(label, w - 2.0 * AXIS_NAME_MARGIN);
            let half = display_width(&lines) / 2.0;
            (centered_tick(self.scale.x(*coordinate), half, w), half, lines)
        }).collect();
        let Some(last) = items.last() else { return Vec::new(); };
        // Tick labels use tabular figures. Reserve space for their wider glyphs as well.
        let gap = 6.0;
        let limit = last.0 - last.1 - gap;
        if items.len() > 1 && items[0].0 + items[0].1 > limit {
            let middle = &items[items.len() / 2];
            return vec![(middle.0, middle.2.clone())];
        }
        let mut left = f64::NEG_INFINITY;
        let mut labels = Vec::new();
        for (x, half, lines) in &items[..items.len() - 1] {
            if x - half >= left && x + half <= limit {
                labels.push((*x, lines.clone()));
                left = x + half + gap;
            }
        }
        labels.push((last.0, last.2.clone()));
        labels
    }
}

fn tick_lines(lines: Vec<&str>, x: f64, y: f64, anchor: &'static str) -> AnyView {
    view! { <text class="tick" x=at(x) y=at(y) text-anchor=anchor>
        {lines.into_iter().enumerate().map(|(index, text)| {
            let text = text.to_owned();
            view! { <tspan x=at(x) y=at(y + index as f64 * AXIS_TEXT_ROW)>{text}</tspan> }
        }).collect_view()}
    </text> }.into_any()
}

fn scatter_table(data: &ScatterData) -> AnyView {
    let mut times: Vec<_> = data.series.iter().flat_map(|line| line.points.iter().map(|p| (p.0, p.1))).collect();
    times.sort_by(|a, b| b.0.total_cmp(&a.0));
    times.dedup_by(|a, b| a.0 == b.0);
    let cell = |value, categories: &Categories| category(value, categories).map(str::to_owned).unwrap_or_else(|| number(value, 1));
    view! {
        <div class="scroll">
            <table>
                <thead><tr>
                    <th scope="col">{abbreviated(&axis_title(&data.x_label, &data.x_unit))}</th>
                    {data.series.iter().map(|line| view! { <th scope="col">{abbreviated(&axis_title(&line.label, &line.unit))}</th> }).collect_view()}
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
    let x_axis = HorizontalAxis::new(data, w);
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

    let (inside, above, below) = reference_lines(data, show_all);
    let x_title = axis_title(&data.x_label, &data.x_unit);
    let x_lines = axis_name_lines(&x_title, w - 2.0 * AXIS_NAME_MARGIN);
    let x_center = centered_tick((scale.left + scale.plot_right()) / 2.0, display_width(&x_lines) / 2.0, w);
    let x_ticks = x_axis.labels();
    let x_tick_rows = x_ticks.iter().map(|(_, lines)| lines.len()).max().unwrap_or(1);
    let mut y = 0.0;
    let mut panels = Vec::new();
    for group in &groups {
        let (panel, end) = scatter_panel(data, group, scale, y, samples, selection, sample, &inside);
        panels.push(panel);
        y = end;
    }
    let bottom_ticks = y + SCATTER_X_TICK_OFFSET;
    let x_name_y = bottom_ticks + AXIS_TEXT_ROW * x_tick_rows as f64;
    let h = x_name_y + AXIS_NAME_BOTTOM + x_lines.len().saturating_sub(1) as f64 * AXIS_TEXT_ROW;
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
                <svg class="plot scatter-plot" on:pointerleave=move |event: web_sys::PointerEvent| {
                    if event.pointer_type() == "mouse" { selection.set(None); }
                } on:pointercancel=move |_| selection.set(None) font-size="14" viewBox=format!("0 0 {w} {h}") role="img"
                    data-drawing=drawing_kind(w) aria-label=title.to_owned()>
                    {panels}
                    {(!data.x_categories.is_empty()).then(|| x_axis.ticks.iter().map(|(value, _)| {
                        let x = at(scale.x(*value));
                        view! { <line class="axis" x1=x.clone() x2=x y1=at(y) y2=at(y + 5.0) /> }
                    }).collect_view())}
                    {x_ticks.into_iter().map(|(x, lines)| tick_lines(lines, x, bottom_ticks, "middle")).collect_view()}
                    {axis_name(x_lines, x_center, x_name_y, "middle")}
                </svg>
                {readout}
            </div>
            <ul class="chart-ends">
                {data.series.iter().filter(|_| !data.legacy).filter_map(|line| line.points.last().map(|p| view! {
                    <li data-series=line.key.clone()><SeriesKey colour=line.slot dashed=false point=true />
                        <span>{abbreviated(&line.label)}</span><span class="series-value">{reading(p.2, &line.unit, &line.categories)}</span>
                    </li>
                })).collect_view()}
                {inside.iter().map(|(name, value)| view! {
                    <li><SeriesKey colour=0 dashed=true /><span>{abbreviated(name)}</span><span class="series-value">{with_unit(*value, &data.series[0].unit)}</span></li>
                }).collect_view()}
            </ul>
            {menu.panel(options, Some(table))}
        </figure>
    }.into_any()
}

#[allow(clippy::too_many_arguments)]
fn scatter_panel(
    data: &ScatterData, group: &[usize], horizontal: Scale, top: f64, samples: StoredValue<Vec<ScatterPoint>>,
    selection: RwSignal<Option<(usize, f64)>>, sample: impl Fn() -> ScatterPoint + Copy + Send + 'static, references: &[(String, f64)],
) -> (AnyView, f64) {
    let first = &data.series[group[0]];
    let categories = &first.categories;
    let label = group.iter().map(|index| data.series[*index].label.as_str()).collect::<Vec<_>>().join(" · ");
    let title = axis_title(&label, &first.unit);
    let y_lines = axis_name_lines(&title, horizontal.w - 2.0 * AXIS_NAME_MARGIN);
    let name_x = horizontal.left.min(horizontal.w - display_width(&y_lines) - AXIS_NAME_MARGIN);
    let above = y_lines.len().saturating_sub(1) as f64 * AXIS_TEXT_ROW;
    let values = group.iter().flat_map(|index| data.series[*index].points.iter().map(|p| p.2)).chain(references.iter().map(|p| p.1));
    let (y0, y1, ticks) = scatter_ticks(values, categories, 5.0);
    let tick_width = horizontal.left - 8.0;
    let max_lines = ticks.iter().map(|(_, label)| axis_name_lines(label, tick_width).len()).max().unwrap_or(1);
    let label_rows = if categories.is_empty() { 0.0 } else { max_lines as f64 * categories.len() as f64 * AXIS_TEXT_ROW };
    let plot_height = (H - MB_SCATTER - MT).max(label_rows);
    let scale = Scale { y0, y1, h: MT + plot_height + MB_SCATTER, ..horizontal };
    let base = top + above;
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
        {axis_name(y_lines, name_x, top + MT + SCATTER_Y_TICK_OFFSET - AXIS_TEXT_ROW, "start")}
        <g class="scatter-panel" transform=translate>
            <rect class="plot-ground" x=at(left) y=at(MT) width=at(right - left) height=at(plot_height) />
            <g class="gridlines">
                {ticks.iter().map(|(value, label)| {
                    let y = scale.y(*value);
                    let lines = axis_name_lines(label, tick_width);
                    let offset = lines.len().saturating_sub(1) as f64 * AXIS_TEXT_ROW / 2.0;
                    view! {
                        <line x1=at(left) x2=at(right) y1=at(y) y2=at(y) />
                        {tick_lines(lines, left - 6.0, y + SCATTER_Y_TICK_OFFSET - offset, "end")}
                    }
                }).collect_view()}
                <line class="axis" x1=at(left) x2=at(right) y1=at(bottom) y2=at(bottom) />
            </g>
            {references.iter().map(|(_, value)| {
                let y = scale.y(*value);
                view! { <line class="series ref dashed" x1=at(left) x2=at(right) y1=at(y) y2=at(y) /> }
            }).collect_view()}
            {points}
            {mark}
        </g>
    }.into_any();
    (panel, base + bottom)
}
