//! Common date navigation for the history and energy report.

use crate::text::{language, t};
pub use catalogue::energy::zurich;
use leptos::prelude::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Span { Day, Week, Month, Year, Range }

impl Span {
    pub fn days(self) -> Option<i64> {
        match self { Self::Day => Some(1), Self::Week => Some(7), Self::Month => Some(30), Self::Year => Some(365), Self::Range => None }
    }
}

const PRESETS: [(Span, &str); 5] = [(Span::Day,"range.day"), (Span::Week,"range.week"), (Span::Month,"range.month"), (Span::Year,"range.year"), (Span::Range,"energy.span_range")];

pub fn period_control(
    selected: RwSignal<Span>,
    select: impl Fn(Span) + Copy + Send + Sync + 'static,
    end_day: impl Fn() -> i64 + Copy + Send + Sync + 'static,
    shift: impl Fn(i64) + Copy + Send + Sync + 'static,
    today: impl Fn() + Copy + Send + Sync + 'static,
    choose_end: impl Fn(i64) + Copy + Send + Sync + 'static,
    at_latest: impl Fn() -> bool + Copy + Send + Sync + 'static,
    custom: RwSignal<(i64, i64)>,
    choose_custom: impl Fn(i64, i64) + Copy + Send + Sync + 'static,
) -> impl IntoView {
    let date_button = NodeRef::<leptos::html::Button>::new();
    let date_open = RwSignal::new(false);
    let close_date = Callback::new(move |_: ()| date_open.set(false));
    view! {
        <fieldset class="range period-control" aria-label=move || t("range.title")>
            <div class="period-navigation">
                <button type="button" aria-label=move || t("energy.previous") title=move || t("energy.previous") on:click=move |_| shift(-1)>"‹"</button>
                <button type="button" class="period-date" node_ref=date_button
                    aria-expanded=move || date_open.get().to_string()
                    on:click=move |_| date_open.update(|open| *open = !*open)>
                    <time datetime=move || zurich::format_date(end_day())>{move || date_text(end_day())}</time>
                </button>
                <crate::popover::Popover anchor=date_button open=date_open.into() on_dismiss=close_date
                    label=Signal::derive(|| t("energy.date")) closable=Signal::derive(|| true) top_layer=true>
                    <div class="period-picker">
                        <label>
                            {move || t("energy.date")}
                            <input type="date" data-popover-focus="" prop:value=move || zurich::format_date(end_day())
                                on:change=move |ev| if let Some(day) = zurich::parse_date(&event_target_value(&ev)) {
                                    choose_end(day);
                                } />
                        </label>
                        <button type="button" on:click=move |_| { today(); date_open.set(false); }>
                            {move || t("range.today")}
                        </button>
                    </div>
                </crate::popover::Popover>
                <button type="button" aria-label=move || t("energy.next") title=move || t("energy.next") disabled=at_latest on:click=move |_| shift(1)>"›"</button>
            </div>
            <div class="period-presets">
                {PRESETS.iter().map(|&(value, key)| view! {
                    <button type="button" aria-pressed=move || (selected.get() == value).to_string()
                        on:click=move |_| if selected.get_untracked() != value { select(value) }>{move || t(key)}</button>
                }).collect_view()}
            </div>
            {move || (selected.get() == Span::Range).then(|| view! {
                <div class="period-custom">
                    <label>{t("energy.from")}<input type="date" name="from" prop:value=move || zurich::format_date(custom.get().0)
                        on:change=move |ev| if let Some(from) = zurich::parse_date(&event_target_value(&ev)) { choose_custom(from, custom.get_untracked().1.max(from)); } /></label>
                    <label>{t("energy.to")}<input type="date" name="to" prop:value=move || zurich::format_date(custom.get().1)
                        on:change=move |ev| if let Some(to) = zurich::parse_date(&event_target_value(&ev)) { choose_custom(custom.get_untracked().0.min(to), to); } /></label>
                </div>
            })}
        </fieldset>
    }
}

/// Format a civil date using the selected interface language.
pub fn date_text(days: i64) -> String {
    let (y, m, d) = zurich::civil_from_days(days);
    match language().as_str() {
        "de" | "fr" => format!("{d:02}.{m:02}.{y}"),
        _ => format!("{d:02}/{m:02}/{y}"),
    }
}

/// Shift a preset by whole civil days when it ends at midnight, and by elapsed days when it rolls.
pub fn shift_preset_end(end: i64, direction: i64, days: i64) -> i64 {
    let day = zurich::local_day(end);
    let shift = direction * days;
    if end + 1 == zurich::midnight(day + 1) {
        zurich::midnight(day + 1 + shift) - 1
    } else {
        end + shift * zurich::DAY
    }
}

/// Half-open history bounds. Date selections follow Zurich civil days, while
/// rolling presets end immediately after the selected or current second.
pub fn history_interval(span: Span, custom: (i64, i64), past: Option<i64>, now: i64) -> (i64, i64) {
    let Some(days) = span.days() else {
        return (zurich::midnight(custom.0), zurich::midnight(custom.1 + 1));
    };
    let cutoff = past.unwrap_or(now);
    let end = cutoff + 1;
    let last = zurich::local_day(cutoff);
    let start = if past.is_some() && end == zurich::midnight(last + 1) {
        zurich::midnight(last + 1 - days)
    } else {
        end - days * zurich::DAY
    };
    (start, end)
}
