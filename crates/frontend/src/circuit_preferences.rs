//! Personal names of installation units and display choices for the heating and cooling circuits.

use crate::format::{default_unit_name, unit_designation};
use crate::state::{configured_unit_label, t, units};
use catalogue::{Unit, UnitKind};
use catalogue::circuit_label::{PoolControl, pool_control_label};
use leptos::prelude::*;
use ui_kit::view::{CircuitPreference, CircuitRole, layout, update_layout};

fn preference(unit: Unit) -> CircuitPreference {
    PREFERENCES.with(|prefs| prefs.with(|map| map.get(&unit.key()).cloned().unwrap_or_default()))
}

thread_local! {
    static PREFERENCES: ArcMemo<std::collections::BTreeMap<String, CircuitPreference>> = ArcMemo::new(|_| layout().circuits);
    static UNIT_NAMES: ArcMemo<std::collections::BTreeMap<String, String>> = ArcMemo::new(|_| layout().unit_names);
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
        let value = view.circuits.entry(key.clone()).or_default();
        edit(value);
        if value == &CircuitPreference::default() { view.circuits.remove(&key); }
    });
}

fn set_name(unit: Unit, entered: String) {
    if entered == untrack(|| name(unit)).unwrap_or_default() { return; }
    if unit.kind() == UnitKind::Circuit {
        change(unit, |p| p.name = entered);
    } else {
        update_layout(|view| {
            if entered.is_empty() { view.unit_names.remove(&unit.key()); }
            else { view.unit_names.insert(unit.key(), entered); }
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
    view! { <h1 class="unit-title"><ui_kit::board::EditableTitle value=title save=save /></h1> }
}

#[component]
fn UnitName(unit: Unit) -> impl IntoView {
    let field = NodeRef::<leptos::html::Input>::new();
    let timer = StoredValue::new_local(None::<TimeoutHandle>);
    let focused = RwSignal::new(false);
    let cancel = move || {
        if let Some(Some(handle)) = timer.try_get_value() { handle.clear(); }
        let _ = timer.try_set_value(None);
    };
    on_cleanup(cancel);
    let flush = move || {
        let Some(input) = field.get_untracked() else { return };
        let entered = input.value().trim().to_owned();
        set_name(unit, entered);
    };
    Effect::new(move |_| {
        let saved = name(unit).unwrap_or_default();
        if let Some(input) = field.get() && !focused.get_untracked() && input.value() != saved { input.set_value(&saved); }
    });
    view! {
        <input type="text" data-unit-name=unit.key() node_ref=field placeholder=move || default_unit_name(unit) on:focus=move |_| focused.set(true)
            on:input=move |_| {
                cancel();
                timer.set_value(set_timeout_with_handle(flush, std::time::Duration::from_millis(700)).ok());
            }
            on:blur=move |_| { cancel(); flush(); focused.set(false); }
            on:keydown=move |ev| { if ev.key() == "Enter" { ev.prevent_default(); if let Some(input) = field.get_untracked() { let _ = input.blur(); } } } />
    }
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
    view! {
        <fieldset data-circuit-preference=(unit.kind() == UnitKind::Circuit).then(|| unit.key())>
            <legend>{move || {
                let device = crate::format::unit_name(unit);
                match unit_designation(unit, &device) {
                    Some(kind) => format!("{device} · {kind}"),
                    None => device,
                }
            }}</legend>
            <label>{move || t("circuit.name")}<UnitName unit=unit /></label>
            {(unit.kind() == UnitKind::Circuit).then(|| view! {
                <label>{move || t("circuit.use")}<select name="circuit-role" prop:value=move || match preference(unit).role { CircuitRole::Auto => "auto", CircuitRole::Building => "building", CircuitRole::Pool => "pool" }
                    on:change=move |ev| {
                        let role = match event_target_value(&ev).as_str() {
                            "building" => CircuitRole::Building, "pool" => CircuitRole::Pool, _ => CircuitRole::Auto,
                        };
                        change(unit, |p| p.role = role);
                    }>
                    <option value="auto">{automatic_role}</option>
                    <option value="building">{move || t("circuit.building")}</option>
                    <option value="pool">{move || t("circuit.pool")}</option>
                </select></label>
                <Show when=move || is_pool(unit)>
                    <label>{move || t("circuit.pool_control")}<select name="pool-control"
                        prop:value=move || match preference(unit).pool_control { PoolControl::Auto => "auto", PoolControl::External => "external", PoolControl::Internal => "internal" }
                        on:change=move |ev| {
                            let mode = match event_target_value(&ev).as_str() {
                                "external" => PoolControl::External, "internal" => PoolControl::Internal, _ => PoolControl::Auto,
                            };
                            change(unit, |p| p.pool_control = mode);
                        }>
                        <option value="auto">{automatic_control}</option>
                        <option value="external">{move || t("circuit.external")}</option>
                        <option value="internal">{move || t("circuit.internal")}</option>
                    </select></label>
                </Show>
            })}
        </fieldset>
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
            <section class="circuit-preferences" aria-labelledby="circuit-preferences-title"
                on:change=|ev| ev.stop_propagation() on:input=|ev| ev.stop_propagation()>
                <header class="with-help">
                    <crate::widgets::Help text_key="unit.name_hint".to_owned() name=title
                        caption=Some(Callback::new(move |trigger| view! {
                            <h2 id="circuit-preferences-title" aria-label=move || title.get()>
                                {ui_kit::help::label_with_help(title, trigger)}
                            </h2>
                        }.into_any())) />
                </header>
                <div class="enabled-preferences">{enabled.into_iter().map(preferences_for).collect_view()}</div>
                {(!disabled.is_empty()).then(|| view! {
                    <details class="inactive-preferences">
                        <summary>{t("system.disabled_units")}</summary>
                        <div>{disabled.into_iter().map(preferences_for).collect_view()}</div>
                    </details>
                })}
            </section>
        })
    }
}
