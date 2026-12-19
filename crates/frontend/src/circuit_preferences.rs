//! Personal names of installation units and display choices for the heating and cooling circuits.

use crate::format::{default_unit_name, unit_designation};
use crate::state::{configured_unit_label, t, units};
use catalogue::{Unit, UnitKind};
use catalogue::circuit_label::{PoolControl, pool_control_label};
use leptos::attr::{any_attribute::IntoAnyAttribute, custom::custom_attribute};
use leptos::prelude::*;
use serde::{Serialize, de::DeserializeOwned};
use std::collections::BTreeMap;
use ui_kit::view::{Layout, layout, update_layout};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CircuitRole {
    #[default]
    Auto,
    #[serde(alias = "house")]
    Building,
    Pool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CircuitPreference {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub role: CircuitRole,
    #[serde(default, skip_serializing_if = "catalogue::circuit_label::PoolControl::is_auto")]
    pub pool_control: catalogue::circuit_label::PoolControl,
}

fn saved_map<T: DeserializeOwned>(layout: &Layout, key: &str) -> BTreeMap<String, T> {
    layout.properties.get(key).and_then(|value| serde_json::from_value(value.clone()).ok()).unwrap_or_default()
}

fn store_map<T: Serialize>(layout: &mut Layout, key: &str, values: BTreeMap<String, T>) {
    if values.is_empty() {
        layout.properties.remove(key);
    } else if let Ok(value) = serde_json::to_value(values) {
        layout.properties.insert(key.to_owned(), value);
    }
}


fn preference(unit: Unit) -> CircuitPreference {
    PREFERENCES.with(|prefs| prefs.with(|map| map.get(&unit.key()).cloned().unwrap_or_default()))
}

thread_local! {
    static PREFERENCES: ArcMemo<std::collections::BTreeMap<String, CircuitPreference>> = ArcMemo::new(|_| saved_map(&layout(), "circuits"));
    static UNIT_NAMES: ArcMemo<std::collections::BTreeMap<String, String>> = ArcMemo::new(|_| saved_map(&layout(), "unit_names"));
}

/// Use an explicit manufacturer description where available. A circuit number alone has no use.
fn labelled_role(label: &str) -> CircuitRole {
    use catalogue::circuit_label::{CircuitLabel, circuit_label};
    match circuit_label(label) {
        Some(CircuitLabel::Building) => CircuitRole::Building,
        Some(CircuitLabel::Pool) => CircuitRole::Pool,
        Some(CircuitLabel::HeatingCooling) | None => CircuitRole::Auto,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn f36_circuit_numbers_and_ambiguous_names_do_not_assign_a_use() {
        for name in ["50", "Heizkreis 70", "Heizen/Kühlen", "Haus und Pool", "kein Pool", "Carpool"] {
            assert_eq!(labelled_role(name), CircuitRole::Auto, "{name}");
        }
        assert_eq!(labelled_role("50: Pool Anforderung extern"), CircuitRole::Pool);
        assert_eq!(labelled_role("Gebäude Ost"), CircuitRole::Building);
    }
}

pub fn role(unit: Unit) -> CircuitRole {
    if unit.kind() != UnitKind::Circuit { return CircuitRole::Auto; }
    match preference(unit).role {
        CircuitRole::Auto => detected_role(unit),
        explicit => explicit,
    }
}

fn detected_role(unit: Unit) -> CircuitRole {
    labelled_role(&configured_unit_label(unit).unwrap_or_default())
}

pub fn name(unit: Unit) -> Option<String> {
    let name = if unit.kind() == UnitKind::Circuit {
        preference(unit).name
    } else {
        UNIT_NAMES.with(|names| names.with(|map| map.get(&unit.key()).cloned()))?
    };
    (!name.trim().is_empty()).then_some(name)
}

pub fn is_pool(unit: Unit) -> bool {
    role(unit) == CircuitRole::Pool
}

pub fn pool_view(unit: Unit) -> bool {
    is_pool(unit)
}

pub fn pool_control(unit: Unit) -> PoolControl {
    match preference(unit).pool_control {
        PoolControl::Auto => detected_pool_control(unit),
        explicit => explicit,
    }
}

fn detected_pool_control(unit: Unit) -> PoolControl {
    pool_control_label(&configured_unit_label(unit).unwrap_or_default())
}

fn automatic_label(detected: Option<&str>) -> String {
    let automatic = t("circuit.auto");
    match detected {
        Some(key) => format!("{automatic} · {}", t(key)),
        None => automatic,
    }
}

pub fn temperature_control(unit: Unit) -> bool {
    unit.kind() == UnitKind::Circuit && (!is_pool(unit) || pool_control(unit) == PoolControl::Internal)
}

/// SmartGuard Netzwerk und Datenzugangspunkte, p. 20. Flow, return and circuit state are shared.
pub fn visible(unit: Unit, id: u32) -> bool {
    if unit.kind() != UnitKind::Circuit { return true; }
    match role(unit) {
        CircuitRole::Pool => !matches!(id, 5071 | 5072 | 5201..=5211 | 5222..=5225 | 5252 | 5256..=5258)
            && (id != 5801 || pool_control(unit) != PoolControl::External),
        CircuitRole::Building => !matches!(id, 5801..=5804),
        CircuitRole::Auto => true,
    }
}

fn change(unit: Unit, edit: impl FnOnce(&mut CircuitPreference)) {
    update_layout(|view| {
        let key = unit.key();
        let mut circuits = saved_map(view, "circuits");
        let value = circuits.entry(key.clone()).or_default();
        edit(value);
        if value == &CircuitPreference::default() { circuits.remove(&key); }
        store_map(view, "circuits", circuits);
    });
}

fn set_name(unit: Unit, entered: String) {
    if entered == untrack(|| name(unit)).unwrap_or_default() { return; }
    if unit.kind() == UnitKind::Circuit {
        change(unit, |p| p.name = entered);
    } else {
        update_layout(|view| {
            let mut names = saved_map(view, "unit_names");
            if entered.is_empty() { names.remove(&unit.key()); }
            else { names.insert(unit.key(), entered); }
            store_map(view, "unit_names", names);
        });
    }
}

#[component]
pub fn UnitHeading(unit: Unit) -> impl IntoView {
    let title = Signal::derive(move || crate::format::unit_name(unit));
    let save = Callback::new(move |value: String| {
        if value == title.get_untracked() { return; }
        set_name(unit, if value == untrack(|| default_unit_name(unit)) { String::new() } else { value });
    });
    view! { <ui_kit::preferences::EditableUnitHeading value=title on_save=save /> }
}

fn preferences_for(unit: Unit) -> impl IntoView {
    let automatic_role = move || automatic_label(match detected_role(unit) {
        CircuitRole::Building => Some("circuit.building"),
        CircuitRole::Pool => Some("circuit.pool"),
        CircuitRole::Auto => None,
    });
    let automatic_control = move || automatic_label(match detected_pool_control(unit) {
        PoolControl::External => Some("circuit.external"),
        PoolControl::Internal => Some("circuit.internal"),
        PoolControl::Auto => None,
    });
    let title = Signal::derive(move || {
        let device = crate::format::unit_name(unit);
        match unit_designation(unit, &device) {
            Some(kind) => format!("{device} · {kind}"),
            None => device,
        }
    });
    let roles = vec![
        ("auto".into(), Signal::derive(automatic_role)),
        ("building".into(), Signal::derive(|| t("circuit.building"))),
        ("pool".into(), Signal::derive(|| t("circuit.pool"))),
    ];
    let pool_controls = move || vec![
        ("auto".into(), Signal::derive(automatic_control)),
        ("external".into(), Signal::derive(|| t("circuit.external"))),
        ("internal".into(), Signal::derive(|| t("circuit.internal"))),
    ];
    view! {
        <ui_kit::preferences::PreferenceGroup title=title disabled=Signal::derive(|| !ui_kit::view::layout_editable()) attributes=vec![
            custom_attribute("data-circuit-preference", (unit.kind() == UnitKind::Circuit).then(|| unit.key())).into_any_attr(),
        ]>
            <ui_kit::preferences::DeviceNameField key=unit.key() value=Signal::derive(move || name(unit).unwrap_or_default())
                label=Signal::derive(|| t("circuit.name")) placeholder=Signal::derive(move || default_unit_name(unit))
                delay=std::time::Duration::from_millis(700) on_save=Callback::new(move |entered| set_name(unit, entered)) />
            {(unit.kind() == UnitKind::Circuit).then(|| view! {
                <ui_kit::editors::LabeledChoice name="circuit-role" label=Signal::derive(|| t("circuit.use")) options=roles
                    value=Signal::derive(move || match preference(unit).role {
                        CircuitRole::Auto => "auto", CircuitRole::Building => "building", CircuitRole::Pool => "pool",
                    }.into())
                    on_change=Callback::new(move |value: String| {
                        let role = match value.as_str() {
                            "building" => CircuitRole::Building, "pool" => CircuitRole::Pool, _ => CircuitRole::Auto,
                        };
                        change(unit, |p| p.role = role);
                    }) />
                <Show when=move || is_pool(unit)>
                    <ui_kit::editors::LabeledChoice name="pool-control" label=Signal::derive(|| t("circuit.pool_control"))
                        options=pool_controls() value=Signal::derive(move || match preference(unit).pool_control {
                            PoolControl::Auto => "auto", PoolControl::External => "external", PoolControl::Internal => "internal",
                        }.into())
                        on_change=Callback::new(move |value: String| {
                            let mode = match value.as_str() {
                                "external" => PoolControl::External, "internal" => PoolControl::Internal, _ => PoolControl::Auto,
                            };
                            change(unit, |p| p.pool_control = mode);
                        }) />
                </Show>
            })}
        </ui_kit::preferences::PreferenceGroup>
    }
}

#[component]
pub fn CircuitPreferences() -> impl IntoView {
    let devices = Memo::new(move |_| {
        let Some(Ok(discovery)) = units() else { return (Vec::new(), Vec::new()) };
        let enabled = discovery.enabled();
        let disabled = discovery.units.iter().filter(|s| s.config.is_some() && !s.enabled()).filter_map(|s| s.unit()).collect();
        (enabled, disabled)
    });
    let title = Signal::derive(|| t("nav.parts"));
    move || {
        let (enabled, disabled) = devices.get();
        (!enabled.is_empty() || !disabled.is_empty()).then(|| view! {
            <ui_kit::preferences::DevicePreferences heading_id="circuit-preferences-title"
                heading=view! {
                    <crate::widgets::Help text_key="unit.name_hint".to_owned() name=title
                        caption=Some(ui_kit::help::section_caption(title, "circuit-preferences-title")) />
                }.into_any()
                enabled=enabled.into_iter().map(preferences_for).collect_view().into_any()
                disabled=(!disabled.is_empty()).then(|| disabled.into_iter().map(preferences_for).collect_view().into_any())
                disabled_title=t("system.disabled_units") />
        })
    }
}
