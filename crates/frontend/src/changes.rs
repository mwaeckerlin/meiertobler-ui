//! Changes to the heating system, newest first, and the last change of a datapoint.

use crate::format::{date_time, datapoint_label, unit_name, value_text};
use crate::state::{Change, ChangesAnswer, Failure, get, t, tf, url};
use crate::widgets::ErrorBox;
use catalogue::{Catalogue, Unit};
use leptos::prelude::*;
use leptos::task::spawn_local;
use leptos_router::hooks::use_query_map;
use serde_json::Value;
use ui_kit::actions::{ActionLink, Symbol};

/// When a change happened: its time, or for a change seen by the recorder the span between the
/// last read with the old value and the first with the new one.
pub fn change_time(change: &Change) -> String {
    match change.after {
        Some(after) if change.origin == "outside" => tf("changes.between", &[("from", date_time(after)), ("to", date_time(change.at))]),
        _ => date_time(change.at),
    }
}

/// Who made a change: the user of this interface, or `<external>` as the service names a change
/// the recorder saw.
pub fn change_user(change: &Change) -> String {
    match (&change.username, change.origin.as_str()) {
        (Some(user), "tool") => user.clone(),
        // a change of this interface whose user was not stored
        (None, "tool") => t("changes.unknown_old"),
        _ if !change.actor.is_empty() => change.actor.clone(),
        _ => t("changes.outside"),
    }
}

/// How the user of a change signed in: the SmartGuard login, or the identity provider with its
/// subject; nothing where the entry does not record it.
fn sign_in_text(change: &Change) -> Option<String> {
    match (change.sign_in.as_deref(), &change.subject) {
        (Some("oidc"), Some(subject)) => Some(tf("changes.sign_in_oidc", &[("subject", subject.clone())])),
        (Some("device"), _) => Some(t("changes.sign_in_device")),
        _ => None,
    }
}

/// `old → new` with units or option labels, plus the requested value or read-back failure when relevant.
fn change_text(change: &Change) -> String {
    let dp = Unit::parse(&change.unit).and_then(|unit| Catalogue::embedded().find(unit, change.datapoint));
    // a value of a datapoint the catalogue does not know is shown without unit
    let show = |value: &Value| match dp {
        Some(dp) => value_text(dp, value),
        None => i18n::plain_value(crate::state::lang(), value),
    };
    let old = change.old.as_ref().map(show).unwrap_or_else(|| t("changes.unknown_old"));
    let text = format!("{old} → {}", show(&change.new));
    match (change.outcome.as_deref(), &change.requested) {
        (Some("differs"), Some(requested)) => format!("{text} ({})", tf("changes.outcome_differs", &[("requested", show(requested))])),
        (Some("readback_failed"), _) => format!("{text} ({})", t("changes.outcome_readback_failed")),
        _ => text,
    }
}

/// The address of the change log of one datapoint.
pub fn history_href(unit: Unit, datapoint: u32) -> String {
    url(&format!("changes?unit={}&datapoint={datapoint}", unit.key()))
}

/// The filters of the page as the address and the service name them.
#[derive(Clone, Copy)]
struct Filters {
    origin: RwSignal<String>,
    unit: RwSignal<String>,
    datapoint: RwSignal<String>,
    page: RwSignal<i64>,
}

impl Filters {
    /// The query of the service; the values come from the address and are encoded.
    fn query(self) -> String {
        let mut parts = vec![format!("scope=device&page={}", self.page.get())];
        let origin = self.origin.get();
        let unit = self.unit.get();
        let selected = self.datapoint.get();
        let (point_unit, datapoint) = selected.rsplit_once('/').unwrap_or(("", &selected));
        let area = if unit.is_empty() { point_unit } else { &unit };
        for (name, value) in [("origin", origin.as_str()), ("unit", area), ("datapoint", datapoint)] {
            if !value.is_empty() {
                parts.push(format!("{name}={}", String::from(js_sys::encode_uri_component(value))));
            }
        }
        parts.join("&")
    }
}

fn unit_label(key: &str) -> String {
    Unit::parse(key).map(unit_name).unwrap_or_else(|| key.to_owned())
}

fn change_datapoint_label(unit: Option<Unit>, datapoint: u32) -> String {
    unit.and_then(|unit| Catalogue::embedded().find(unit, datapoint).map(|dp| datapoint_label(unit, dp)))
        .unwrap_or_else(|| datapoint.to_string())
}

/// A choice of a filter; changing it starts again at the first page.
fn select(name: &'static str, label: &'static str, value: RwSignal<String>, options: Vec<(String, Signal<String>)>, on_change: impl Fn() + 'static) -> impl IntoView {
    view! {
        <label>
            <span>{t(label)}</span>
            <select
                name=name
                prop:value=move || value.get()
                on:change=move |ev| {
                    value.set(event_target_value(&ev));
                    on_change();
                }
            >
                {options
                    .into_iter()
                    .map(|(key, text)| {
                        let selected = key.clone();
                        view! { <option value=key selected=move || value.get() == selected>{move || text.get()}</option> }
                    })
                    .collect_view()}
            </select>
        </label>
    }
}

#[component]
pub fn ChangesPage() -> impl IntoView {
    let query = use_query_map();
    let filters = Filters {
        origin: RwSignal::new(String::new()),
        unit: RwSignal::new(String::new()),
        datapoint: RwSignal::new(String::new()),
        page: RwSignal::new(0i64),
    };
    let answer = RwSignal::new(None::<Result<ChangesAnswer, Failure>>);
    let generation = RwSignal::new(0u32);

    // A unit-page link preselects a datapoint. Old local addresses open the heating history.
    Effect::new(move |_| {
        let map = query.read();
        let unit = map.get("unit").unwrap_or_default();
        let device = Unit::parse(&unit).is_some();
        filters.origin.set(map.get("origin").unwrap_or_default());
        filters.datapoint.set(if unit.is_empty() || device { map.get("datapoint").unwrap_or_default() } else { String::new() });
        filters.unit.set(if device { unit } else { String::new() });
        filters.page.set(0);
    });
    Effect::new(move |_| {
        let text = filters.query();
        let current = generation.get_untracked() + 1;
        generation.set(current);
        spawn_local(async move {
            let result = get::<ChangesAnswer>(&format!("/api/changes?{text}")).await;
            // an older request that answers late does not replace the newer one
            if generation.get_untracked() == current {
                let _ = answer.try_set(Some(result));
            }
        });
    });

    let filter_view = move |a: &ChangesAnswer| {
        let mut units: Vec<String> = a.keys.iter().map(|k| k.unit.clone()).collect();
        if let Some(Ok(discovery)) = crate::state::units() {
            units.extend(discovery.enabled().into_iter().map(|unit| unit.key().to_string()));
        }
        units.sort();
        units.dedup();
        let mut origins = vec![(String::new(), Signal::derive(|| t("changes.all_origins")))];
        for origin in &a.origins {
            let key = if origin == "tool" { "changes.origin_tool" } else { "changes.outside" };
            origins.push((origin.clone(), Signal::derive(move || t(key))));
        }
        let selected = filters.unit.get();
        let mut unit_options = vec![(String::new(), Signal::derive(|| t("changes.all_units")))];
        unit_options.extend(units.into_iter().map(|key| (key.clone(), Signal::derive(move || unit_label(&key)))));
        let mut datapoint_options = vec![(String::new(), Signal::derive(|| t("changes.all_datapoints")))];
        datapoint_options.extend(a.keys.iter().filter(|k| selected.is_empty() || k.unit == selected).map(|k| {
            let (key, id, show_unit) = (k.unit.clone(), k.datapoint, selected.is_empty());
            let unit = Unit::parse(&key);
            let value = if show_unit { format!("{key}/{id}") } else { id.to_string() };
            let name = Signal::derive(move || {
                let name = change_datapoint_label(unit, id);
                if show_unit { format!("{name} · {} ({id})", unit_label(&key)) } else { format!("{name} ({id})") }
            });
            (value, name)
        }));
        let first_page = move || filters.page.set(0);
        view! {
            <div class="filters">
                {select("origin", "changes.filter_origin", filters.origin, origins, first_page)}
                {select("unit", "changes.filter_unit", filters.unit, unit_options, move || {
                    filters.datapoint.set(String::new());
                    first_page();
                })}
                {select("datapoint", "changes.filter_datapoint", filters.datapoint, datapoint_options, first_page)}
            </div>
        }
    };

    let body = move || match answer.get() {
        None => view! { <p class="message info" role="status">{t("changes.loading")}</p> }.into_any(),
        Some(Err(failure)) => view! { <ErrorBox failure=failure /> }.into_any(),
        Some(Ok(a)) if !a.active => {
            let reason = a.reason.clone().unwrap_or_else(|| "no_database".into());
            view! { <p class="message info" data-changes="inactive" data-reason=reason.clone()>{t(&format!("changes.{reason}"))}</p> }.into_any()
        }
        Some(Ok(a)) => {
            let pages = ((a.total + a.page_size.max(1) - 1) / a.page_size.max(1)).max(1);
            let current = a.page;
            let rows = a
                .entries
                .iter()
                .map(|c| {
                    let part = unit_label(&c.unit);
                    let name = crate::widgets::editable_datapoint_name(Unit::parse(&c.unit), c.datapoint);
                    let id = c.datapoint.to_string();
                    let sign_in = sign_in_text(c).map(|text| view! { <span class="sign-in">{text}</span> });
                    view! {
                        <tr
                            data-unit=c.unit.clone()
                            data-datapoint=c.datapoint.to_string()
                            data-origin=c.origin.clone()
                            data-scope=c.scope.clone()
                        >
                            // a row stacked on a phone names its cells with `data-label` (style.css)
                            <td class="time" data-label=t("changes.time")>{change_time(c)}</td>
                            <td class="part" data-label=t("changes.unit")>{part}</td>
                            <th scope="row">{name}<span class="id">{id}</span></th>
                            <td class="change">{change_text(c)}</td>
                            <td class="user" data-label=t("changes.user")>
                                <span class="actor">{change_user(c)}</span>
                                {sign_in}
                            </td>
                        </tr>
                    }
                })
                .collect_view();
            let empty = a.entries.is_empty();
            view! {
                {filter_view(&a)}
                {empty.then(|| view! { <p class="message info" data-changes="empty">{t("changes.empty")}</p> })}
                <div class="scroll">
                    <table class="changes" data-changes="active">
                        <colgroup>
                            <col class="col-time" />
                            <col class="col-part" />
                            <col class="col-datapoint" />
                            <col class="col-change" />
                            <col class="col-user" />
                        </colgroup>
                        <thead>
                            <tr>
                                <th scope="col">{t("changes.time")}</th>
                                <th scope="col">{t("changes.unit")}</th>
                                <th scope="col">{t("changes.datapoint")}</th>
                                <th scope="col">{t("changes.change")}</th>
                                <th scope="col">{t("changes.user")}</th>
                            </tr>
                        </thead>
                        <tbody>{rows}</tbody>
                    </table>
                </div>
                <nav class="pages" aria-label=t("changes.title")>
                    <button type="button" disabled={current == 0} on:click=move |_| filters.page.update(|p| *p = (*p - 1).max(0))>{t("changes.newer")}</button>
                    <span>{tf("changes.page", &[("page", (current + 1).to_string()), ("pages", pages.to_string()), ("total", a.total.to_string())])}</span>
                    <button type="button" disabled={current + 1 >= pages} on:click=move |_| filters.page.update(|p| *p += 1)>{t("changes.older")}</button>
                </nav>
            }
            .into_any()
        }
    };

    let title = Signal::derive(|| t("changes.title"));
    view! {
        <section class="changes-page">
            <header class="with-help">
                <crate::widgets::Help text_key="changes.intro".to_owned() name=title
                    caption=Some(Callback::new(move |trigger| view! {
                        <h1 aria-label=move || title.get()>
                            {ui_kit::help::label_with_help(title, trigger)}
                        </h1>
                    }.into_any())) />
            </header>
            {body}
        </section>
    }
}

/// «Verlauf» of one datapoint: the small action beside its value that leads to its change log,
/// while the service records changes. Its tip names it and, where the log holds one, the last
/// change with its time and user; it never claims that nothing changed, because the log starts
/// with the recording and a failed read of it says nothing.
#[component]
pub fn LastChange(unit: Unit, datapoint: u32, latest: RwSignal<Option<ChangesAnswer>>) -> impl IntoView {
    let name = move || change_datapoint_label(Some(unit), datapoint);
    move || {
        let answer = latest.get()?;
        if !answer.active {
            return None;
        }
        let last = answer.entries.iter().find(|c| c.datapoint == datapoint).map(|c| match c.origin.as_str() {
            "tool" => tf("changes.last_by", &[("time", change_time(c)), ("user", change_user(c))]),
            _ => tf("changes.last_outside", &[("time", change_time(c))]),
        });
        let tip = match last {
            Some(last) => format!("{}\n{last}", t("changes.history")),
            None => t("changes.history"),
        };
        let label = Signal::derive(move || tf("row.history", &[("name", name())]));
        Some(view! {
            <ActionLink symbol=Symbol::History action="history" href=history_href(unit, datapoint) label=label tip=Signal::derive(move || tip.clone()) />
        })
    }
}
