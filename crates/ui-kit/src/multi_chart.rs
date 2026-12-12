//! Independently scaled series sharing the same time window in one chart card.

use crate::charts::{ChartMenu, Line, LineChart, MAX_ROWS, SeriesKey, Timeline, TimelineRow, has_selected_readings, reading_at, state_colours, state_swatch, table_chart_label, timeline_table, unchanged_with_source, with_unit};
use crate::format::{date_time, number};
use crate::text::{abbreviated, t};
use crate::view::{layout, level, update_layout};
use leptos::prelude::*;

#[derive(Clone)]
pub struct Band {
    pub key: String,
    pub unit: String,
    pub lines: Vec<Line>,
}

/// The latest recorded instants from every band, regardless of the individual sampling rates.
pub(crate) fn table_times<'a>(lines: impl Iterator<Item = &'a Line>) -> Vec<f64> {
    let mut times: Vec<_> = lines.flat_map(|line| line.points.iter().rev().take(MAX_ROWS).map(|p| p.0)).collect();
    times.sort_unstable_by(f64::total_cmp);
    times.dedup();
    times.into_iter().rev().take(MAX_ROWS).collect()
}

fn series_switches(chart: &str, bands: &[Band], states: &[(String, TimelineRow)], colours: &std::collections::BTreeMap<String, usize>, range: (f64, f64)) -> AnyView {
    let selected_in_editor = has_selected_readings(chart);
    let quantities = bands.iter().flat_map(|band| band.lines.iter().map(move |line| {
        let value = line.last().map(|v| with_unit(v, &band.unit));
        let constant = unchanged_with_source(&line.points, line.bounds, &line.gaps, range.0, range.1, line.explicit_gaps);
        let swatch = view! { <SeriesKey colour=line.slot dashed=constant /> }.into_any();
        (&line.key, &line.label, swatch, value, line.known_empty(), line.starts_hidden(selected_in_editor))
    }));
    let categories = states.iter().map(|(key, row)| {
        let last = row.segments.last();
        let swatch = last.map(|s| state_swatch(colours[&s.label])).into_any();
        (key, &row.label, swatch, last.map(|s| s.label.clone()), last.is_none(), false)
    });
    let switches = quantities.chain(categories).map(|(key, label, swatch, value, empty, default_off)| {
        let series_key = key.clone();
        let key = key.clone();
        let chart = chart.to_owned();
        let checked = {
            let chart = chart.clone();
            let key = key.clone();
            move || layout().series_visible(&chart, &key, default_off)
        };
        let toggle = move |ev| {
            crate::charts::preserve_chart_focus();
            update_layout(|layout| layout.set_series_visible(&chart, &key, event_target_checked(&ev), default_off));
        };
        let value = value.unwrap_or_else(|| t("ui.chart.no_reading"));
        view! {
            <label class="series-row" data-series=series_key data-availability=empty.then_some("empty")>
                <input type="checkbox" role="switch" prop:checked=checked on:change=toggle />
                {swatch}
                <span class="series-name">{abbreviated(label)}</span>
                <span class="series-value">{abbreviated(&value)}</span>
            </label>
        }
    }).collect_view();
    view! { <fieldset class="series"><legend>{t("ui.chart.series")}</legend><div class="series-list">{switches}</div></fieldset> }.into_any()
}

fn table(bands: &[Band]) -> AnyView {
    let columns: Vec<_> = bands.iter().flat_map(|band| band.lines.iter().map(move |line| {
        let suffix = if band.unit.is_empty() { String::new() } else { format!(" ({})", band.unit) };
        let label = format!("{}{suffix}", line.label);
        (line, suffix, label)
    })).collect();
    let times = table_times(columns.iter().map(|(line, ..)| *line));
    if times.is_empty() { return view! { <p class="empty">{t("ui.chart.no_data")}</p> }.into_any(); }
    let headings = columns.iter().map(|(line, suffix, _)| view! {
        <th scope="col">{table_chart_label(&line.label, Some(&line.key), suffix)}</th>
    }).collect_view();
    let rows = times.into_iter().map(|time| {
        let cells = columns.iter().map(|(line, _, label)| {
            let value = reading_at(line, time).map(|v| number(v, 1)).unwrap_or_default();
            view! { <td data-label=label.clone()>{value}</td> }
        }).collect_view();
        view! { <tr><th scope="row">{date_time(time)}</th>{cells}</tr> }
    }).collect_view();
    view! { <div class="scroll"><table><thead><tr><th scope="col">{t("ui.chart.time")}</th>{headings}</tr></thead><tbody>{rows}</tbody></table></div> }.into_any()
}

#[component]
pub fn MultiUnitChart(title: String, chart: String, bands: Vec<Band>, #[prop(optional)] states: Vec<(String, TimelineRow)>, range: (f64, f64)) -> impl IntoView {
    let level = level();
    let mut bands = bands;
    for band in &mut bands { band.lines.retain(|line| line.offered(level)); }
    bands.retain(|band| !band.lines.is_empty());
    if bands.len() <= 1 && states.is_empty() {
        let (unit, lines) = bands.into_iter().next().map(|band| (band.unit, band.lines)).unwrap_or_default();
        return view! { <LineChart title=title unit=unit lines=lines chart=chart range=range /> }.into_any();
    }
    let menu = ChartMenu::new(&chart, false, false);
    let rows = states.iter().map(|(_, row)| row.clone()).collect::<Vec<_>>();
    let tables = view! {
        {(!bands.is_empty()).then(|| table(&bands))}
        {(!rows.is_empty()).then(|| timeline_table(&rows))}
    };
    let colours = state_colours(rows.iter(), Default::default());
    let panel = menu.panel(series_switches(&chart, &bands, &states, &colours, range), Some(tables.into_any()));
    let drawings = bands.into_iter().map(|section| {
        let key = format!("{chart}:unit:{}", section.key);
        let heading = if section.unit.is_empty() { section.lines.first().map(|line| line.short.clone()).unwrap_or_default() } else { section.unit.clone() };
        view! { <LineChart title=heading unit=section.unit lines=section.lines chart=key selection_key=chart.clone() range=range band=true /> }
    }).collect_view();
    let state_chart = chart.clone();
    let state_drawing = move || {
        let prefs = layout();
        let rows: Vec<_> = states.iter().filter(|(key, _)| prefs.series_visible(&state_chart, key, false))
            .map(|(_, row)| row.clone()).collect();
        (!rows.is_empty()).then(|| view! { <Timeline title=t("ui.table.state") rows=rows from=range.0 to=range.1 band=true colours=colours.clone() /> })
    };
    view! {
        <figure class="chart chart-bands" data-chart=chart>
            {menu.heading(&title)}
            <div class="chart-bands-plots" tabindex="0" role="region" aria-label=title>{drawings}{state_drawing}</div>
            {panel}
        </figure>
    }.into_any()
}
