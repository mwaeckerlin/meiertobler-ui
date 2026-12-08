//! Common date navigation for the history and energy report.

use crate::format::date_text;
use crate::state::t;
use catalogue::energy::zurich;
use leptos::prelude::*;

pub fn period_control<P: Copy + PartialEq + Send + Sync + 'static>(
    presets: &'static [(P, &'static str)],
    selected: RwSignal<P>,
    select: impl Fn(P) + Copy + Send + Sync + 'static,
    end_day: impl Fn() -> i64 + Copy + Send + Sync + 'static,
    shift: impl Fn(i64) + Copy + Send + Sync + 'static,
    today: impl Fn() + Copy + Send + Sync + 'static,
    at_latest: impl Fn() -> bool + Copy + Send + Sync + 'static,
) -> impl IntoView {
    view! {
        <fieldset class="range period-control" aria-label=move || t("range.title")>
            <div class="period-navigation">
                <button type="button" aria-label=move || t("energy.previous") title=move || t("energy.previous") on:click=move |_| shift(-1)>"‹"</button>
                <button type="button" class="period-date" title=move || t("range.today") on:click=move |_| today()>
                    <time datetime=move || zurich::format_date(end_day())>{move || date_text(end_day())}</time>
                </button>
                <button type="button" aria-label=move || t("energy.next") title=move || t("energy.next") disabled=at_latest on:click=move |_| shift(1)>"›"</button>
            </div>
            <div class="period-presets">
                {presets.iter().map(|&(value, key)| view! {
                    <button type="button" aria-pressed=move || (selected.get() == value).to_string()
                        on:click=move |_| if selected.get_untracked() != value { select(value) }>{move || t(key)}</button>
                }).collect_view()}
            </div>
        </fieldset>
    }
}
