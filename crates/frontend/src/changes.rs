//! The change log: every change of a setting, newest first, and the last change of a datapoint.

use crate::format::{date_time, datapoint_name, unit_name, value_text};
use crate::state::{Change, ChangesAnswer, Failure, get, t, tf, url};
use crate::widgets::ErrorBox;
use catalogue::{Catalogue, Unit};
use leptos::prelude::*;
use leptos::task::spawn_local;
use leptos_router::hooks::use_query_map;

/// When a change happened: its time, or for a change seen by the recorder the span between the
/// last read with the old value and the first with the new one.
pub fn change_time(change: &Change) -> String {
    match change.after {
        Some(after) if change.origin == "outside" => tf("changes.between", &[("from", date_time(after)), ("to", date_time(change.at))]),
        _ => date_time(change.at),
    }
}

/// The user of a change through this interface, «extern» for every other.
pub fn change_user(change: &Change) -> String {
    match (&change.username, change.origin.as_str()) {
        (Some(user), "tool") => user.clone(),
        _ => t("changes.outside"),
    }
}

/// The part of the change log entries for the operating settings.
const SERVICE: &str = "service";

fn setting_text(value: Option<&serde_json::Value>) -> String {
    match value {
        Some(serde_json::Value::String(text)) if text.is_empty() => t("operating.unlimited"),
        Some(value) => i18n::plain_value(crate::state::lang(), value),
        None => t("changes.unknown_old"),
    }
}

/// `old → new`, each with its unit or option label, and for a write the device did not confirm
/// the value sent or the failed read-back.
pub fn change_text(change: &Change) -> String {
    if change.unit == SERVICE {
        return format!("{} → {}", setting_text(change.old.as_ref()), setting_text(Some(&change.new)));
    }
    let dp = Unit::parse(&change.unit).and_then(|unit| Catalogue::embedded().find(unit, change.datapoint));
    // a value of a datapoint the catalogue does not know is shown without unit
    let show = |value: &serde_json::Value| match dp {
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

fn query_text(unit: &str, datapoint: &str, page: i64) -> String {
    let mut parts = vec![format!("page={page}")];
    if !unit.is_empty() {
        parts.push(format!("unit={unit}"));
    }
    if !datapoint.is_empty() {
        parts.push(format!("datapoint={datapoint}"));
    }
    parts.join("&")
}

fn unit_label(key: &str) -> String {
    if key == SERVICE {
        return t("changes.service");
    }
    Unit::parse(key).map(unit_name).unwrap_or_else(|| key.to_owned())
}

/// The name of the changed thing: the datapoint, or the operating setting.
fn entry_label(change: &Change) -> String {
    match &change.setting {
        Some(setting) if change.unit == SERVICE => t(&format!("operating.{setting}")),
        _ => datapoint_label(&change.unit, change.datapoint),
    }
}

fn datapoint_label(key: &str, datapoint: u32) -> String {
    Unit::parse(key)
        .and_then(|u| Catalogue::embedded().find(u, datapoint))
        .map(datapoint_name)
        .unwrap_or_else(|| datapoint.to_string())
}

#[component]
pub fn ChangesPage() -> impl IntoView {
    let query = use_query_map();
    let unit = RwSignal::new(String::new());
    let datapoint = RwSignal::new(String::new());
    let page = RwSignal::new(0i64);
    let answer = RwSignal::new(None::<Result<ChangesAnswer, Failure>>);
    let generation = RwSignal::new(0u32);

    // a link from a unit page sets the filters through the address
    Effect::new(move |_| {
        let map = query.read();
        unit.set(map.get("unit").unwrap_or_default());
        datapoint.set(map.get("datapoint").unwrap_or_default());
        page.set(0);
    });
    Effect::new(move |_| {
        let text = query_text(&unit.get(), &datapoint.get(), page.get());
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

    let filters = move |a: &ChangesAnswer| {
        let mut units: Vec<String> = a.keys.iter().map(|k| k.unit.clone()).collect();
        units.dedup();
        let selected = unit.get();
        // the operating settings have no datapoint to filter by
        let datapoints: Vec<(String, u32)> = a
            .keys
            .iter()
            .filter(|k| k.unit != SERVICE && (selected.is_empty() || k.unit == selected))
            .map(|k| (k.unit.clone(), k.datapoint))
            .collect();
        view! {
            <div class="filters">
                <label>
                    <span>{t("changes.filter_unit")}</span>
                    <select
                        name="unit"
                        prop:value=move || unit.get()
                        on:change=move |ev| {
                            unit.set(event_target_value(&ev));
                            datapoint.set(String::new());
                            page.set(0);
                        }
                    >
                        <option value="">{t("changes.all_units")}</option>
                        {units
                            .into_iter()
                            .map(|key| {
                                let label = unit_label(&key);
                                let value = key.clone();
                                view! { <option value=value selected=move || unit.get() == key>{label}</option> }
                            })
                            .collect_view()}
                    </select>
                </label>
                <label>
                    <span>{t("changes.filter_datapoint")}</span>
                    <select
                        name="datapoint"
                        prop:value=move || datapoint.get()
                        on:change=move |ev| {
                            datapoint.set(event_target_value(&ev));
                            page.set(0);
                        }
                    >
                        <option value="">{t("changes.all_datapoints")}</option>
                        {datapoints
                            .into_iter()
                            .map(|(key, id)| {
                                let label = if selected.is_empty() {
                                    format!("{} · {}", datapoint_label(&key, id), unit_label(&key))
                                } else {
                                    datapoint_label(&key, id)
                                };
                                view! { <option value=id.to_string() selected=move || datapoint.get() == id.to_string()>{format!("{label} ({id})")}</option> }
                            })
                            .collect_view()}
                    </select>
                </label>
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
                    let name = entry_label(c);
                    let id = c.setting.clone().unwrap_or_else(|| c.datapoint.to_string());
                    view! {
                        <tr data-unit=c.unit.clone() data-datapoint=c.datapoint.to_string() data-setting=c.setting.clone().unwrap_or_default() data-origin=c.origin.clone()>
                            <td class="time">{change_time(c)}</td>
                            <td>{part}</td>
                            <th scope="row">{name}<span class="id">{id}</span></th>
                            <td class="change">{change_text(c)}</td>
                            <td class="user">{change_user(c)}</td>
                        </tr>
                    }
                })
                .collect_view();
            let empty = a.entries.is_empty();
            view! {
                {filters(&a)}
                {empty.then(|| view! { <p class="message info" data-changes="empty">{t("changes.empty")}</p> })}
                <div class="scroll">
                    <table class="changes" data-changes="active">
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
                    <button type="button" disabled={current == 0} on:click=move |_| page.update(|p| *p = (*p - 1).max(0))>{t("changes.newer")}</button>
                    <span>{tf("changes.page", &[("page", (current + 1).to_string()), ("pages", pages.to_string()), ("total", a.total.to_string())])}</span>
                    <button type="button" disabled={current + 1 >= pages} on:click=move |_| page.update(|p| *p += 1)>{t("changes.older")}</button>
                </nav>
            }
            .into_any()
        }
    };

    view! {
        <section class="changes-page">
            <h1>{move || t("changes.title")}</h1>
            <p>{move || t("changes.intro")}</p>
            {body}
        </section>
    }
}

/// The last change of one datapoint under its field, with the link to its history.
#[component]
pub fn LastChange(unit: Unit, datapoint: u32, latest: RwSignal<Option<ChangesAnswer>>) -> impl IntoView {
    move || {
        let answer = latest.get()?;
        if !answer.active {
            return None;
        }
        let text = match answer.entries.iter().find(|c| c.datapoint == datapoint) {
            Some(c) if c.origin == "tool" => tf("changes.last_by", &[("time", change_time(c)), ("user", change_user(c))]),
            Some(c) => tf("changes.last_outside", &[("time", change_time(c))]),
            None => t("changes.none_yet"),
        };
        Some(view! {
            <p class="last-change">
                <span>{text}</span>
                " · "
                <a href=history_href(unit, datapoint)>{t("changes.history")}</a>
            </p>
        })
    }
}
