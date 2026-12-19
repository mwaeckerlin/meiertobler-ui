//! Changes to the heating system, newest first, and the last change of a datapoint.

use crate::format::{date_time, datapoint_label, unit_name, value_text};
use crate::state::{Change, ChangesAnswer, get, t, tf, url};
use crate::widgets::ErrorBox;
use catalogue::{Catalogue, Unit};
use leptos::attr::{any_attribute::IntoAnyAttribute, custom::custom_attribute};
use leptos::prelude::*;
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
fn select(name: &'static str, label: &'static str, value: RwSignal<String>, options: Vec<(String, Signal<String>)>, on_change: impl Fn() + Send + Sync + 'static) -> impl IntoView {
    view! { <ui_kit::pages::FilterSelect name=name label=Signal::derive(move || t(label)) value=value
        options=options on_change=Callback::new(move |()| on_change()) /> }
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
    let answer = ui_kit::live::request_latest_seeded(move || {
        let path = format!("/api/changes?{}", filters.query());
        let cached = crate::state::cached::<ChangesAnswer>(&path).map(Ok);
        (cached, async move { get::<ChangesAnswer>(&path).await })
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
            <ui_kit::pages::ChangeLogFilters>
                {select("origin", "changes.filter_origin", filters.origin, origins, first_page)}
                {select("unit", "changes.filter_unit", filters.unit, unit_options, move || {
                    filters.datapoint.set(String::new());
                    first_page();
                })}
                {select("datapoint", "changes.filter_datapoint", filters.datapoint, datapoint_options, first_page)}
            </ui_kit::pages::ChangeLogFilters>
        }
    };

    let body = ui_kit::pages::request_view(answer, "changes.loading",
        |failure| view! { <ErrorBox failure=failure /> }.into_any(),
        move |a| {
            if !a.active {
                return view! { <ui_kit::pages::InactiveChangeLog reason=a.reason /> }.into_any();
            }
            let rows = a
                .entries
                .iter()
                .map(|c| {
                    let part = unit_label(&c.unit);
                    let name = crate::widgets::editable_datapoint_name(Unit::parse(&c.unit), c.datapoint);
                    let id = c.datapoint.to_string();
                    let attributes = vec![
                        custom_attribute("data-unit", c.unit.clone()).into_any_attr(),
                        custom_attribute("data-datapoint", id.clone()).into_any_attr(),
                        custom_attribute("data-origin", c.origin.clone()).into_any_attr(),
                        custom_attribute("data-scope", c.scope.clone()).into_any_attr(),
                    ];
                    let change = change_text(c);
                    let time = change_time(c);
                    let user = change_user(c);
                    let sign_in = sign_in_text(c);
                    view! {
                        <ui_kit::pages::TableRow attributes=attributes>
                            <ui_kit::pages::ChangeCells name=name id=id part=(part,"changes.unit")
                                change=change time=time user=user sign_in=sign_in />
                        </ui_kit::pages::TableRow>
                    }
                })
                .collect_view();
            let empty = a.entries.is_empty();
            view! {
                <ui_kit::pages::ChangeLogTable filters=filter_view(&a).into_any() page=filters.page
                    current=a.page page_size=a.page_size total=a.total empty=empty columns=ui_kit::pages::change_log_columns(&[
                    ("col-part", "changes.unit"),
                    ("col-datapoint", "changes.datapoint"),
                ])>
                    {rows}
                </ui_kit::pages::ChangeLogTable>
            }
            .into_any()
        },
    );

    view! {
        <ui_kit::pages::ChangeLogFrame heading=ui_kit::pages::change_log_heading(crate::widgets::page_help_links())>
            {body}
        </ui_kit::pages::ChangeLogFrame>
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
