use crate::charts::ChartMenu;
use crate::format::number;
use crate::text::t;
use leptos::prelude::*;
use std::f64::consts::{FRAC_PI_2, TAU};

#[derive(Clone)]
pub struct PieSlice {
    pub id: String,
    pub label: String,
    pub slot: usize,
    pub amount: f64,
    pub share: Option<f64>,
}

const MIDPOINT: f64 = 50.0;
const RADIUS: f64 = 48.0;

fn arc(start: f64, end: f64) -> String {
    let point = |part: f64| {
        let (y, x) = (part * TAU - FRAC_PI_2).sin_cos();
        (MIDPOINT + RADIUS * x, MIDPOINT + RADIUS * y)
    };
    let (x0, y0) = point(start);
    let (x1, y1) = point(end);
    let large = u8::from(end - start > 0.5);
    format!("M{MIDPOINT} {MIDPOINT} L{x0} {y0} A{RADIUS} {RADIUS} 0 {large} 1 {x1} {y1} Z")
}

/// Angles use the actual amounts. Rounded shares are reserved for the legend and table.
#[component]
pub fn PieChart(chart: String, title: String, total_label: String, unit: String, decimals: usize, slices: Vec<PieSlice>, empty: String) -> impl IntoView {
    let menu = ChartMenu::new(&chart, false, false);
    let total: f64 = slices.iter().map(|slice| slice.amount).sum();
    let pie = total != 0.0 && slices.iter()
        .all(|slice| slice.share.is_some() && slice.amount.is_sign_positive() == total.is_sign_positive());
    let heading = menu.heading(&title);
    let format_amount = |amount: f64| format!("{} {unit}", number(amount, decimals));
    let format_share = |share: Option<f64>| share.map(|value| format!("{}%", number(value, 0))).unwrap_or_default();
    let total_text = format_amount(total);
    let diagram = if pie {
        let count = slices.len();
        let mut start = 0.0;
        let drawing = slices.iter().enumerate().map(|(index, slice)| {
            let end = if index + 1 == count { 1.0 } else { start + slice.amount / total };
            let class = format!("pie-segment s{}", slice.slot);
            let key = slice.id.clone();
            let shape = if count == 1 {
                view! { <circle class=class data-slice=key cx=MIDPOINT cy=MIDPOINT r=RADIUS /> }.into_any()
            } else {
                view! { <path class=class data-slice=key d=arc(start, end) /> }.into_any()
            };
            start = end;
            shape
        }).collect_view();
        Some(view! { <svg class="pie-plot" viewBox="0 0 100 100" role="img" aria-label=title.clone()>{drawing}</svg> })
    } else {
        None
    };
    let legend = slices.iter().map(|slice| {
        let dot = format!("pie-key s{}", slice.slot);
        let name = slice.label.clone();
        let amount = format_amount(slice.amount);
        let share = format_share(slice.share);
        view! {
            <li data-pie-consumer=slice.id.clone() data-value=slice.amount.to_string() data-share=slice.share.map(|value| value.to_string())>
                <span class=dot aria-hidden="true"></span>
                <span class="pie-name">{name}</span>
                <span class="pie-amount">{amount}</span>
                <span class="pie-share">{share}</span>
            </li>
        }
    }).collect_view();
    let amounts = slices.iter().map(|slice| {
        let amount = format_amount(slice.amount);
        let share = format_share(slice.share);
        view! {
            <tr><th scope="row">{slice.label.clone()}</th><td class="num">{amount}</td><td class="num">{share}</td></tr>
        }
    }).collect_view();
    let total_share = pie.then_some("100%");
    let table = view! {
        <table aria-label=title>
            <thead><tr><th scope="col">{t("ui.chart.series")}</th><th scope="col">{t("ui.table.value")}</th><th scope="col">{t("ui.chart.share")}</th></tr></thead>
            <tbody>{amounts}</tbody>
            <tfoot><tr><th scope="row">{total_label.clone()}</th><td class="num">{total_text.clone()}</td><td class="num">{total_share}</td></tr></tfoot>
        </table>
    }.into_any();
    let panel = menu.panel(().into_any(), if slices.is_empty() { Some(view! { <p class="empty">{empty.clone()}</p> }.into_any()) } else { Some(table) });
    view! {
        <figure class="chart pie-chart" data-chart=chart data-empty=slices.is_empty().then_some("true")>
            {heading}
            {if slices.is_empty() {
                view! { <p class="empty">{empty}</p> }.into_any()
            } else {
                view! {
                    <div class="pie-body">
                        {diagram}
                        <div class="pie-amounts">
                            {(!pie).then(|| view! { <p class="context">{t("ui.chart.mixed_amounts")}</p> })}
                            <ul class="pie-legend">{legend}</ul>
                            <dl class="pie-total"><dt>{total_label}</dt><dd data-pie-total="">{total_text}</dd></dl>
                        </div>
                    </div>
                }.into_any()
            }}
            {panel}
        </figure>
    }
}
