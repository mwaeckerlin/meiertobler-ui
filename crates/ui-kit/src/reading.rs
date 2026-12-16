//! Current readings and their table, shared by device dashboards.

use crate::board::EditableLabel;
use crate::charts::value_card_table;
use crate::popover::Popover;
use crate::text::{abbreviated, t};
use leptos::prelude::*;
use std::sync::Arc;

type Reading = (String, &'static str, Option<String>);
type Bounds = (String, String);

/// A large reading and the optional details supplied by the device application.
pub struct ReadingHeadline {
    pub label: String,
    pub series: Option<String>,
    pub read: Arc<dyn Fn() -> Reading + Send + Sync>,
    pub bounds: Option<Arc<dyn Fn() -> Option<Bounds> + Send + Sync>>,
    pub help: Option<ViewFn>,
}

#[derive(Clone, PartialEq)]
pub struct ReadingItem {
    pub key: String,
    pub label_key: Option<String>,
    pub label: String,
    pub value: String,
    pub note: Option<String>,
    pub state: &'static str,
    pub bounds: Option<Bounds>,
}

pub type ReadingRows = Arc<dyn Fn() -> (Vec<ReadingItem>, &'static str) + Send + Sync>;

/// Keep a number and its unit together.
pub fn metric_value(value: &str) -> AnyView {
    if value == t("value.loading") {
        return view! { <span role="img" aria-label=value.to_owned()>"…"</span> }.into_any();
    }
    if !value.trim_start_matches(['+', '-', '−']).starts_with(|c: char| c.is_ascii_digit()) {
        return value.to_owned().into_any();
    }
    let unit_at = value.find(|c: char| c.is_alphabetic() || matches!(c, '°' | '%' | '×'));
    let reading = match unit_at {
        Some(at) if at > 0 => view! {
            <span class="metric-number">{value[..at].trim_end().to_owned()}</span>
            <span class="metric-unit">" "{value[at..].to_owned()}</span>
        }.into_any(),
        _ => view! { <span class="metric-number">{value.to_owned()}</span> }.into_any(),
    };
    view! { <span class="metric-quantity">{reading}</span> }.into_any()
}

fn label(key: Option<String>, name: Signal<String>) -> AnyView {
    match key {
        Some(key) => view! { <EditableLabel value=name label_key=key /> }.into_any(),
        None => (move || name.with(|s| abbreviated(s))).into_any(),
    }
}

fn note(state: &'static str, note: Option<String>) -> Option<AnyView> {
    note.map(|message| match state {
        "warning" | "error" | "unavailable" | "stale" => {
            let level = if state == "error" { "error" } else { "warning" };
            view! { <ReadingDiagnostic state=level message=message /> }.into_any()
        }
        _ => view! { <small>{abbreviated(&message)}</small> }.into_any(),
    })
}

fn extrema(key: &str, (low, high): Bounds, compact: bool) -> AnyView {
    let body = view! {
        <div class="temperature-range" data-extrema-for=key.to_owned()>
            <dl aria-label=t("ui.editor.daily_extrema")>
                <div><dt aria-label=compact.then(|| t("overview.maximum"))><span aria-hidden="true">"↑"</span>
                    {(!compact).then(|| t("overview.maximum"))}</dt><dd>{high}</dd></div>
                <div><dt aria-label=compact.then(|| t("overview.minimum"))><span aria-hidden="true">"↓"</span>
                    {(!compact).then(|| t("overview.minimum"))}</dt><dd>{low}</dd></div>
            </dl>
        </div>
    };
    if compact { view! { <dd class="metric-extrema">{body}</dd> }.into_any() } else { body.into_any() }
}

fn table(rows: Memo<Vec<ReadingItem>>, sum: Option<Memo<Option<String>>>) -> AnyView {
    value_card_table(move || view! {
        <table class="reading-table">
            <thead><tr><th scope="col">{t("table.label")}</th><th scope="col">{t("table.value")}</th></tr></thead>
            <tbody><For each=move || rows.get() key=|row| row.key.clone()
                children=move |item| {
                    let id = item.key;
                    let row = Memo::new(move |_| rows.with(|entries| entries.iter().find(|entry| entry.key == id).cloned()));
                    let name = Signal::derive(move || row.with(|entry| entry.as_ref().map(|entry| entry.label.clone()).unwrap_or_default()));
                    view! { <tr><th scope="row">{label(item.label_key, name)}</th><td>{move || row.get().map(|entry|
                        (metric_value(&entry.value), note(entry.state, entry.note)))}</td></tr> }
                } /></tbody>
            {move || sum.and_then(|amount| amount.get()).map(|amount| view! {
                <tfoot><tr><th scope="row">{t("energy.total")}</th><td>{metric_value(&amount)}</td></tr></tfoot>
            })}
        </table>
    }.into_any())
}

pub fn reading_card(
    kind: &'static str,
    figure: Option<ReadingHeadline>,
    rows: Option<ReadingRows>,
    sum: Option<(Memo<Option<String>>, bool)>,
    show_feature_label: bool,
) -> AnyView {
    let headline = figure.map(|figure| {
        let value = Memo::new(move |_| (figure.read)());
        let bounds = Memo::new(move |_| figure.bounds.as_ref().and_then(|read| read()));
        (figure.label, figure.series, value, bounds, figure.help)
    });
    let rows = rows.map(|read| Memo::new(move |_| read()));
    let feature = headline.as_ref().map(|(name, key, value, bounds, help)| {
        let (value, bounds) = (*value, *bounds);
        let name = name.clone();
        let caption = Signal::derive({
            let name = name.clone();
            move || name.clone()
        });
        let key = key.clone();
        let bounds_key = StoredValue::new(key.clone().unwrap_or_else(|| name.clone()));
        let help = help.clone();
        view! {
            <Show when=move || value.with(|(_, state, _)| *state != "absent")>
                <div class="reading-feature" data-series=key.clone()>
                    <div class="reading-primary">
                        <p class="value" aria-label=name.clone()>{move || metric_value(&value.get().0)}</p>
                        {(show_feature_label || help.is_some()).then(|| view! {
                            <span class="feature-caption">{show_feature_label.then(|| label(key.clone(), caption))}{help.clone().map(|help| help.run())}</span>
                        })}
                    </div>
                    {move || bounds.get().map(|values| bounds_key.with_value(|key| extrema(key, values, false)))}
                    {move || value.with(|(_, state, message)| note(state, message.clone()))}
                </div>
            </Show>
        }
    });
    let row_view = rows.map(|rows| view! {
        <dl class="reading-rows" hidden=move || rows.with(|(values, _)| values.is_empty())>
            <For each=move || rows.with(|(items, _)| items.clone())
                key=|item| item.key.clone()
                children=move |item| {
                    let key = item.key;
                    let row_key = key.clone();
                    let bounds_key = key.clone();
                    let row = Memo::new(move |_| rows.with(|(all, _)| all.iter().find(|row| row.key == row_key).cloned()));
                    let name = Signal::derive(move || row.with(|entry| entry.as_ref().map(|entry| entry.label.clone()).unwrap_or_default()));
                    view! {
                        <div class="metric-pair" data-series=key>
                            <dt>{label(item.label_key, name)}</dt>
                            <dd class="metric-value">{move || row.with(|entry| entry.as_ref().map(|entry| metric_value(&entry.value)))}
                                {move || row.get().and_then(|entry| note(entry.state, entry.note))}</dd>
                            {move || row.get().and_then(|entry| entry.bounds).map(|values| extrema(&bounds_key, values, true))}
                        </div>
                    }
                } />
        </dl>
    });
    let main_value = headline.as_ref().map(|(_, _, value, _, _)| *value);
    let table_rows = Memo::new(move |_| {
        let mut items = Vec::new();
        if let Some((name, key, value, bounds, _)) = &headline {
            let (value, state, note) = value.get();
            if state != "absent" {
                items.push(ReadingItem { key: "headline".into(), label_key: key.clone(), label: name.clone(), value, note, state, bounds: None });
                if let Some((low, high)) = bounds.get() {
                    for (key, name, value) in [("overview.minimum", t("overview.minimum"), low), ("overview.maximum", t("overview.maximum"), high)] {
                        items.push(ReadingItem { key: key.into(), label_key: None, label: name, value, note: None, state: "ok", bounds: None });
                    }
                }
            }
        }
        if let Some(rows) = rows { items.extend(rows.get().0); }
        items
    });
    view! {
        <div class=format!("card reading-card {kind}")
            data-state=move || {
                let row_state = rows.map_or("ok", |rows| rows.with(|(_, state)| *state));
                main_value.map_or(row_state, |value| value.with(|(_, state, _)| if *state == "absent" { row_state } else { *state }))
            }>
            {feature}
            {move || sum.filter(|(_, large)| *large).and_then(|(amount, _)| amount.get()).map(|amount| view! {
                <div class="reading-feature" data-card-sum="large">
                    <div class="reading-primary">
                        <p class="value" aria-label=t("energy.total")>{metric_value(&amount)}</p>
                        {show_feature_label.then(|| view! { <span class="feature-caption">{t("energy.total")}</span> })}
                    </div>
                </div>
            })}
            {row_view}
            {move || sum.filter(|(_, large)| !*large).and_then(|(amount, _)| amount.get()).map(|amount| view! {
                <dl class="reading-sum" data-card-sum="footer"><dt>{t("energy.total")}</dt><dd>{metric_value(&amount)}</dd></dl>
            })}
            {table(table_rows, sum.map(|(amount, _)| amount))}
        </div>
    }.into_any()
}

#[component]
pub fn ReadingDiagnostic(state: &'static str, message: String, #[prop(optional)] detail: String) -> impl IntoView {
    let anchor = NodeRef::<leptos::html::Button>::new();
    let open = RwSignal::new(false);
    let pinned = RwSignal::new(false);
    let hovering = RwSignal::new(false);
    let dismissing = RwSignal::new(false);
    let dismiss = Callback::new(move |()| {
        dismissing.set(true);
        open.set(false);
        pinned.set(false);
        request_animation_frame(move || { let _ = dismissing.try_set(false); });
    });
    let label = Signal::derive(|| t("error.details"));
    view! {
        <span class="reading-diagnostic"
            on:pointerenter=move |_| { hovering.set(true); open.set(true); }
            on:pointerleave=move |_| {
                hovering.set(false);
                set_timeout(move || {
                    if hovering.try_get_untracked() == Some(false) && pinned.try_get_untracked() == Some(false) {
                        let focused = anchor.try_get_untracked().flatten().is_some_and(|marker| marker.matches(":focus-visible").unwrap_or(false));
                        if !focused { let _ = open.try_set(false); }
                    }
                }, std::time::Duration::from_millis(180));
            }>
            <button type="button" class="reading-diagnostic-marker" data-state=state data-reading-diagnostic=state
                node_ref=anchor aria-label=move || label.get() aria-expanded=move || open.get().to_string()
                on:focus=move |_| { if !dismissing.get_untracked() { open.set(true); } }
                on:blur=move |_| { if !hovering.get_untracked() && !pinned.get_untracked() { open.set(false); } }
                on:click=move |_| {
                    if pinned.get_untracked() { dismiss.run(()); }
                    else { pinned.set(true); open.set(true); }
                } />
            <Popover anchor=anchor open=open.into() on_dismiss=dismiss label=label closable=Signal::derive(|| true) top_layer=true>
                <p>{message}</p>
                {(!detail.is_empty()).then(|| view! { <p class="detail">{detail}</p> })}
            </Popover>
        </span>
    }
}

/// Sum available finite readings with a common unit. A missing value still declares its unit.
pub fn compatible_sum<'a>(readings: impl IntoIterator<Item = (&'a str, Option<f64>)>) -> Option<f64> {
    let mut unit = None;
    let mut sum = None;
    for (reading_unit, value) in readings {
        if *unit.get_or_insert(reading_unit) != reading_unit { return None; }
        if let Some(value) = value.filter(|value| value.is_finite()) {
            *sum.get_or_insert(0.0) += value;
        }
    }
    sum
}
