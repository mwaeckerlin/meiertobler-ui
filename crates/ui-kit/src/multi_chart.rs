//! Independently scaled series sharing the same time window in one chart card.

use crate::charts::{ChartMenu, Line, LineChart, MAX_ROWS, SeriesKey, reading_at, unchanged_with_source, with_unit};
use crate::format::{date_time, number};
use crate::text::{abbreviated, t, table_label};
use crate::view::{layout, update_layout};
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

fn series_switches(chart: &str, bands: &[Band], range: (f64, f64)) -> AnyView {
    let switches = bands.iter().flat_map(|band| band.lines.iter().map(move |line| {
        let key = line.key.clone();
        let chart = chart.to_owned();
        let default_off = line.default_off;
        let checked = {
            let chart = chart.clone();
            let key = key.clone();
            move || layout().series_visible(&chart, &key, default_off)
        };
        let toggle = move |ev| update_layout(|layout| layout.set_series_visible(&chart, &key, event_target_checked(&ev), default_off));
        let value = line.last().map(|v| with_unit(v, &band.unit)).unwrap_or_else(|| t("ui.chart.no_reading"));
        let constant = unchanged_with_source(&line.points, line.bounds, &line.gaps, range.0, range.1, line.explicit_gaps);
        view! {
            <label class="series-row" data-series=line.key.clone()>
                <input type="checkbox" role="switch" prop:checked=checked on:change=toggle />
                <SeriesKey colour=line.slot dashed=constant />
                <span class="series-name">{abbreviated(&line.label)}</span>
                <span class="series-value">{abbreviated(&value)}</span>
            </label>
        }
    })).collect_view();
    view! { <fieldset class="series"><legend>{t("ui.chart.series")}</legend><div class="series-list">{switches}</div></fieldset> }.into_any()
}

fn table(bands: &[Band]) -> AnyView {
    let columns: Vec<_> = bands.iter().flat_map(|band| band.lines.iter().map(move |line| {
        let label = if band.unit.is_empty() { line.label.clone() } else { format!("{} ({})", line.label, band.unit) };
        (line, label)
    })).collect();
    let times = table_times(columns.iter().map(|(line, _)| *line));
    let headings = columns.iter().map(|(_, label)| view! { <th scope="col">{table_label(label)}</th> }).collect_view();
    let rows = times.into_iter().map(|time| {
        let cells = columns.iter().map(|(line, label)| {
            let value = reading_at(line, time).map(|v| number(v, 1)).unwrap_or_else(|| "—".to_owned());
            view! { <td data-label=label.clone()>{value}</td> }
        }).collect_view();
        view! { <tr><th scope="row">{date_time(time)}</th>{cells}</tr> }
    }).collect_view();
    view! { <div class="scroll"><table><thead><tr><th scope="col">{t("ui.chart.time")}</th>{headings}</tr></thead><tbody>{rows}</tbody></table></div> }.into_any()
}

#[component]
pub fn MultiUnitChart(title: String, chart: String, bands: Vec<Band>, range: (f64, f64)) -> impl IntoView {
    if bands.len() <= 1 {
        let (unit, lines) = bands.into_iter().next().map(|band| (band.unit, band.lines)).unwrap_or_default();
        return view! { <LineChart title=title unit=unit lines=lines chart=chart range=range /> }.into_any();
    }
    let menu = ChartMenu::new(&chart, false, false);
    let panel = menu.panel(series_switches(&chart, &bands, range), Some(table(&bands)));
    let drawings = bands.into_iter().map(|section| {
        let key = format!("{chart}:unit:{}", section.key);
        let heading = if section.unit.is_empty() { section.lines.first().map(|line| line.short.clone()).unwrap_or_default() } else { section.unit.clone() };
        view! { <LineChart title=heading unit=section.unit lines=section.lines chart=key selection_key=chart.clone() range=range band=true /> }
    }).collect_view();
    view! {
        <figure class="chart chart-bands" data-chart=chart>
            {menu.heading(&title)}
            <div class="chart-bands-plots" tabindex="0" role="region" aria-label=title>{drawings}</div>
            {panel}
        </figure>
    }.into_any()
}
