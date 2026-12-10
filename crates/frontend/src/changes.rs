//! The change log: every change of the heat pump and of the settings of this service, newest
//! first, and the last change of a datapoint.

use crate::format::{date_time, datapoint_name, unit_name, value_text};
use crate::state::{Change, ChangeItem, ChangesAnswer, Failure, get, t, tf, url};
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

/// The part of the change log entries for the operating settings and the recorder login.
const SERVICE: &str = "service";
/// The part of the change log entries for the energy settings, before one save took every part.
const ENERGY: &str = "energy";
/// The part of the entries of one save of the settings page.
const SETTINGS: &str = "settings";
/// The part of the items of the display level and the overview.
const VIEW: &str = "view";

fn setting_text(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(text)) if text.is_empty() => t("operating.unlimited"),
        Some(value) => i18n::plain_value(crate::state::lang(), value),
        None => t("changes.unknown_old"),
    }
}

/// A value of an operating setting or of the recorder login; no user of the login is «keines».
fn service_value(setting: &str, value: Option<&Value>) -> String {
    let login = setting == "recorder_login";
    match value {
        Some(Value::String(user)) if login && user.is_empty() => t("operating.recorder_login_none"),
        None | Some(Value::Null) if login => t("operating.recorder_login_none"),
        other => setting_text(other),
    }
}

/// A value of the view: the name of a level, the number of own changes of an overview.
fn view_value(setting: &str, value: Option<&Value>) -> String {
    match (setting, value) {
        ("level", Some(Value::String(code))) => ui_kit::view::Level::parse(code).map(|l| l.name()).unwrap_or_else(|| code.clone()),
        ("layout", Some(layout)) => {
            let count = serde_json::from_value::<ui_kit::view::Layout>(layout.clone()).map(|l| l.changes()).unwrap_or_default();
            tf("changes.layout_changes", &[("count", count.to_string())])
        }
        (_, None | Some(Value::Null)) => t("changes.unknown_old"),
        (_, Some(value)) => i18n::plain_value(crate::state::lang(), value),
    }
}

/// The name of one changed setting of a save.
fn item_label(item: &ChangeItem) -> String {
    match item.part.as_str() {
        ENERGY => crate::energy::field_label(&item.setting),
        VIEW if item.setting == "level" => t("changes.view_level"),
        VIEW => t("changes.view_layout"),
        _ => t(&format!("operating.{}", item.setting)),
    }
}

/// `old → new` of one changed setting of a save; a password only «geändert».
fn item_text(item: &ChangeItem) -> String {
    if item.secret {
        return t("changes.secret_changed");
    }
    let value = |v: Option<&Value>| match item.part.as_str() {
        ENERGY => crate::energy::setting_value_text(&item.setting, v),
        VIEW => view_value(&item.setting, v),
        _ => service_value(&item.setting, v),
    };
    format!("{} → {}", value(item.old.as_ref()), value(item.new.as_ref()))
}

/// `old → new`, each with its unit or option label, and for a write the device did not confirm
/// the value sent or the failed read-back. An entry of a save lists its settings below.
pub fn change_text(change: &Change) -> String {
    if change.items.is_some() {
        return String::new();
    }
    if change.unit == SERVICE {
        let setting = change.setting.as_deref().unwrap_or_default();
        return format!("{} → {}", service_value(setting, change.old.as_ref()), service_value(setting, Some(&change.new)));
    }
    if change.unit == ENERGY {
        let field = change.setting.as_deref().unwrap_or_default();
        let value = |v: Option<&Value>| crate::energy::setting_value_text(field, v);
        return format!("{} → {}", value(change.old.as_ref()), value(Some(&change.new)));
    }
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
    scope: RwSignal<String>,
    origin: RwSignal<String>,
    unit: RwSignal<String>,
    datapoint: RwSignal<String>,
    page: RwSignal<i64>,
}

impl Filters {
    /// The query of the service; the values come from the address and are encoded.
    fn query(self) -> String {
        let mut parts = vec![format!("page={}", self.page.get())];
        for (name, value) in [("scope", self.scope.get()), ("origin", self.origin.get()), ("unit", self.unit.get()), ("datapoint", self.datapoint.get())] {
            if !value.is_empty() {
                parts.push(format!("{name}={}", String::from(js_sys::encode_uri_component(&value))));
            }
        }
        parts.join("&")
    }
}

fn unit_label(key: &str) -> String {
    match key {
        SERVICE => t("changes.service"),
        ENERGY => t("changes.energy"),
        SETTINGS => t("changes.settings"),
        _ => Unit::parse(key).map(unit_name).unwrap_or_else(|| key.to_owned()),
    }
}

/// The name of the changed thing: the datapoint, the setting, or the settings of one save.
fn entry_label(change: &Change) -> String {
    match (&change.setting, &change.items) {
        (Some(setting), _) if change.unit == SERVICE => t(&format!("operating.{setting}")),
        (Some(setting), None) if change.unit == ENERGY => crate::energy::field_label(setting),
        (_, Some(items)) => tf("changes.settings_saved", &[("count", items.len().to_string())]),
        _ => datapoint_label(&change.unit, change.datapoint),
    }
}

fn datapoint_label(key: &str, datapoint: u32) -> String {
    Unit::parse(key)
        .and_then(|u| Catalogue::embedded().find(u, datapoint))
        .map(datapoint_name)
        .unwrap_or_else(|| datapoint.to_string())
}

/// A choice of a filter; changing it starts again at the first page.
fn select(name: &'static str, label: &'static str, value: RwSignal<String>, options: Vec<(String, String)>, on_change: impl Fn() + 'static) -> impl IntoView {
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
                        view! { <option value=key selected=move || value.get() == selected>{text}</option> }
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
        scope: RwSignal::new(String::new()),
        origin: RwSignal::new(String::new()),
        unit: RwSignal::new(String::new()),
        datapoint: RwSignal::new(String::new()),
        page: RwSignal::new(0i64),
    };
    let answer = RwSignal::new(None::<Result<ChangesAnswer, Failure>>);
    let generation = RwSignal::new(0u32);

    // a link from a unit page or the settings page sets the filters through the address
    Effect::new(move |_| {
        let map = query.read();
        filters.scope.set(map.get("scope").unwrap_or_default());
        filters.origin.set(map.get("origin").unwrap_or_default());
        filters.unit.set(map.get("unit").unwrap_or_default());
        filters.datapoint.set(map.get("datapoint").unwrap_or_default());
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
        let is_local = |unit: &str| a.local_units.iter().any(|u| u == unit);
        let mut units: Vec<String> = a.keys.iter().map(|k| k.unit.clone()).collect();
        let scope = filters.scope.get();
        if let Some(Ok(discovery)) = crate::state::units() {
            units.extend(discovery.enabled().into_iter().map(|unit| unit.key().to_string()));
        }
        units.sort();
        units.dedup();
        // the kinds and origins the log holds, each choice only where an entry has it
        let mut scopes = vec![(String::new(), t("changes.all_scopes"))];
        if units.iter().any(|u| !is_local(u)) {
            scopes.push(("device".into(), t("changes.scope_device")));
        }
        if units.iter().any(|u| is_local(u)) {
            scopes.push(("local".into(), t("changes.scope_local")));
        }
        let mut origins = vec![(String::new(), t("changes.all_origins"))];
        for origin in &a.origins {
            let label = if origin == "tool" { t("changes.origin_tool") } else { t("changes.outside") };
            origins.push((origin.clone(), label));
        }
        units.retain(|u| match scope.as_str() {
            "device" => !is_local(u),
            "local" => is_local(u),
            _ => true,
        });
        let selected = filters.unit.get();
        let mut unit_options = vec![(String::new(), t("changes.all_units"))];
        unit_options.extend(units.into_iter().map(|key| (key.clone(), unit_label(&key))));
        // the settings of this service have no datapoint to filter by
        let mut datapoint_options = vec![(String::new(), t("changes.all_datapoints"))];
        datapoint_options.extend(a.keys.iter().filter(|k| !is_local(&k.unit) && scope != "local" && (selected.is_empty() || k.unit == selected)).map(|k| {
            let label = if selected.is_empty() { format!("{} · {}", datapoint_label(&k.unit, k.datapoint), unit_label(&k.unit)) } else { datapoint_label(&k.unit, k.datapoint) };
            (k.datapoint.to_string(), format!("{label} ({})", k.datapoint))
        }));
        let first_page = move || filters.page.set(0);
        view! {
            <div class="filters">
                {select("scope", "changes.filter_scope", filters.scope, scopes, move || {
                    filters.unit.set(String::new());
                    filters.datapoint.set(String::new());
                    first_page();
                })}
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
                    let local = c.scope == "local";
                    let scope = if local { t("changes.scope_local") } else { t("changes.scope_device") };
                    let part = unit_label(&c.unit);
                    let name = entry_label(c);
                    let id = c.setting.clone().unwrap_or_else(|| if c.items.is_some() { String::new() } else { c.datapoint.to_string() });
                    // the settings of one save open below the entry
                    let items = c.items.clone().map(|items| {
                        view! {
                            <details class="items">
                                <summary>{tf("changes.show_items", &[("count", items.len().to_string())])}</summary>
                                <ul class="items">
                                    {items
                                        .iter()
                                        .map(|item| view! {
                                            <li data-part=item.part.clone() data-setting=item.setting.clone() data-secret=item.secret.to_string()>
                                                <span class="name">{item_label(item)}</span>
                                                " "
                                                <span class="value">{item_text(item)}</span>
                                            </li>
                                        })
                                        .collect_view()}
                                </ul>
                            </details>
                        }
                    });
                    let sign_in = sign_in_text(c).map(|text| view! { <span class="sign-in">{text}</span> });
                    view! {
                        <tr
                            data-unit=c.unit.clone()
                            data-datapoint=c.datapoint.to_string()
                            data-setting=c.setting.clone().unwrap_or_default()
                            data-origin=c.origin.clone()
                            data-scope=if local { "local" } else { "device" }
                        >
                            // a row stacked on a phone names its cells with `data-label` (style.css)
                            <td class="time" data-label=t("changes.time")>{change_time(c)}</td>
                            <td data-label=t("changes.unit")>
                                <span class="scope">{scope}</span>
                                " · "
                                <span class="part">{part}</span>
                            </td>
                            <th scope="row">{ui_kit::text::table_label(&name)}<span class="id">{id}</span></th>
                            <td class="change">{change_text(c)}{items}</td>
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
    let name = move || Catalogue::embedded().find(unit, datapoint).map(datapoint_name).unwrap_or_else(|| datapoint.to_string());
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
