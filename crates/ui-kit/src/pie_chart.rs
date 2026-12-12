use crate::charts::{ChartMenu, editable_chart_label};
use crate::format::{number, unit_decimals};
use crate::text::t;
use leptos::prelude::*;
use std::f64::consts::{FRAC_PI_2, TAU};

#[derive(Clone)]
pub struct PieSlice {
    pub id: String,
    pub label: String,
    pub label_key: Option<String>,
    pub slot: usize,
    pub amount: f64,
}

/// Round shares to whole percentage points that add to 100.
pub fn rounded_shares(values: impl Iterator<Item = Option<f64>>) -> Vec<Option<f64>> {
    let values: Vec<_> = values.collect();
    let sum: f64 = values.iter().flatten().sum();
    if sum.abs() <= 1e-9 { return vec![None; values.len()]; }
    let mut points = vec![None; values.len()];
    let mut remainder = Vec::new();
    let mut used = 0.;
    for (index, value) in values.into_iter().enumerate() {
        if let Some(value) = value {
            let exact = 100. * (value / sum);
            let floor = exact.floor();
            used += floor;
            points[index] = Some(floor);
            remainder.push((index, exact - floor));
        }
    }
    remainder.sort_by(|a, b| b.1.total_cmp(&a.1));
    for (index, _) in remainder.into_iter().take((100. - used).round() as usize) {
        points[index] = points[index].map(|point| point + 1.);
    }
    points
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
pub fn PieChart(
    chart: String,
    title: String,
    unit: String,
    slices: Vec<PieSlice>,
    empty: String,
    /// Name and amount of the first selected source when it is shown above the legend.
    #[prop(optional_no_strip)] featured: Option<(String, f64)>,
    #[prop(optional_no_strip)] featured_label_key: Option<String>,
    /// Sum of the selected amounts when the card explicitly asks for it.
    #[prop(optional_no_strip)] sum: Option<(String, f64)>,
    #[prop(optional)] sum_feature: bool,
    #[prop(optional)] show_feature_label: bool,
) -> impl IntoView {
    let menu = ChartMenu::new(&chart, false, false);
    let total: f64 = slices.iter().map(|slice| slice.amount).sum();
    let nonzero: Vec<_> = slices.iter().filter(|slice| slice.amount != 0.0).collect();
    let pie = total.abs() > 1e-9 && slices.iter()
        .all(|slice| slice.amount == 0.0 || slice.amount.is_sign_positive() == total.is_sign_positive());
    let mixed = !pie && !nonzero.is_empty();
    let shares = if pie {
        rounded_shares(slices.iter().map(|slice| Some(slice.amount)))
    } else {
        vec![None; slices.len()]
    };
    let heading = menu.heading(&title);
    let format_amount = |amount: f64| {
        let value = number(amount, unit_decimals(Some(&unit), amount));
        if unit.is_empty() { value } else { format!("{value} {unit}") }
    };
    let format_share = |share: Option<f64>| share.map(|value| format!("{}%", number(value, 0))).unwrap_or_default();
    let sum = sum.filter(|(_, value)| value.is_finite());
    let sum = sum.map(|(label, value)| (label, format_amount(value)));
    let featured = featured.filter(|(_, value)| value.is_finite());
    let total_share = (pie && featured.is_none()).then_some("100%");
    let featured_row = featured.as_ref().map(|(label, value)| view! {
        <tr><th scope="row">{editable_chart_label(label, featured_label_key.as_deref())}</th>
            <td class="num">{format_amount(*value)}</td><td class="num"></td></tr>
    });
    let feature = featured.map(|(label, value)| view! {
        <dl class="pie-feature" data-pie-feature="">
            <dt class="feature-caption" hidden=!show_feature_label>{editable_chart_label(&label, featured_label_key.as_deref())}</dt>
            <dd>{format_amount(value)}</dd>
        </dl>
    });
    let sum_caption = sum.as_ref().map(|(label, value)| {
        let label = label.clone();
        let value = value.clone();
        let class = if sum_feature { "pie-feature" } else { "pie-total" };
        let size = if sum_feature { "large" } else { "footer" };
        let hide_caption = sum_feature && !show_feature_label;
        view! {
            <dl class=class data-card-sum=size>
                <dt class:feature-caption=sum_feature hidden=hide_caption>{label}</dt>
                <dd>{value}</dd>
            </dl>
        }
    });
    let diagram = if pie {
        let count = nonzero.len();
        let mut start = 0.0;
        let drawing = nonzero.iter().enumerate().map(|(index, slice)| {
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
    let legend = slices.iter().zip(&shares).map(|(slice, &percentage)| {
        let dot = format!("pie-key s{}", slice.slot);
        let name = editable_chart_label(&slice.label, slice.label_key.as_deref());
        let amount = format_amount(slice.amount);
        let share = format_share(percentage);
        view! {
            <li data-pie-consumer=slice.id.clone() data-value=slice.amount.to_string() data-share=percentage.map(|value| value.to_string())>
                <span class=dot aria-hidden="true"></span>
                <span class="pie-name">{name}</span>
                <span class="pie-amount">{amount}</span>
                <span class="pie-share">{share}</span>
            </li>
        }
    }).collect_view();
    let amounts = slices.iter().zip(&shares).map(|(slice, &percentage)| {
        let amount = format_amount(slice.amount);
        let share = format_share(percentage);
        view! {
            <tr><th scope="row">{editable_chart_label(&slice.label, slice.label_key.as_deref())}</th><td class="num">{amount}</td><td class="num">{share}</td></tr>
        }
    }).collect_view();
    let empty_slices = slices.is_empty();
    let sum_row = sum.as_ref().map(|(label, value)| view! {
        <tfoot><tr><th scope="row">{label.clone()}</th><td class="num">{value.clone()}</td><td class="num">{total_share}</td></tr></tfoot>
    });
    let table = view! {
        <table aria-label=title>
            <thead><tr><th scope="col">{t("ui.chart.series")}</th><th scope="col">{t("ui.table.value")}</th><th scope="col">{t("ui.chart.share")}</th></tr></thead>
            <tbody>{featured_row}{amounts}</tbody>
            {sum_row}
        </table>
    }.into_any();
    let show_sum = sum.is_some();
    let no_values = empty_slices && feature.is_none() && !show_sum;
    let panel = menu.panel(().into_any(), if no_values { Some(view! { <p class="empty">{empty.clone()}</p> }.into_any()) } else { Some(table) });
    let (sum_above, sum_below) = if sum_feature { (sum_caption, None) } else { (None, sum_caption) };
    view! {
        <figure class="chart pie-chart" data-chart=chart data-empty=no_values.then_some("true")>
            {heading}
            {if no_values {
                view! { <p class="empty">{empty}</p> }.into_any()
            } else {
                view! {
                    <div class="pie-body">
                        {diagram}
                        <div class="pie-amounts">
                            {feature}
                            {sum_above}
                            {(!empty_slices).then(|| {
                                view! {
                                    {mixed.then(|| view! { <p class="context">{t("ui.chart.mixed_amounts")}</p> })}
                                    <ul class="pie-legend">{legend}</ul>
                                }
                            })}
                            {sum_below}
                        </div>
                    </div>
                }.into_any()
            }}
            {panel}
        </figure>
    }
}
