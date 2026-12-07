//! Installation names and personal display choices for the heating and cooling circuits.

use crate::state::{configured_unit_label, t, units};
use catalogue::{Unit, UnitKind};
use leptos::prelude::*;
use ui_kit::view::{CircuitPreference, CircuitRole, Level, layout, level, update_layout};

fn preference(unit: Unit) -> CircuitPreference {
    PREFERENCES.with(|prefs| prefs.with(|map| map.get(&unit.key()).cloned().unwrap_or_default()))
}

thread_local! {
    static PREFERENCES: ArcMemo<std::collections::BTreeMap<String, CircuitPreference>> = ArcMemo::new(|_| layout().circuits);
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
        CircuitRole::Auto => labelled_role(&configured_unit_label(unit).unwrap_or_default()),
        explicit => explicit,
    }
}

pub fn name(unit: Unit) -> Option<String> {
    let name = preference(unit).name;
    (!name.trim().is_empty()).then_some(name)
}

pub fn pool_view(unit: Unit) -> bool {
    level() != Level::Expert && role(unit) == CircuitRole::Pool
}

/// SmartGuard Netzwerk und Datenzugangspunkte, p. 20. Flow, return and circuit state are shared.
pub fn visible(unit: Unit, id: u32) -> bool {
    if unit.kind() != UnitKind::Circuit || level() == Level::Expert { return true; }
    match role(unit) {
        CircuitRole::Pool => !matches!(id, 5071 | 5072 | 5201..=5211 | 5222..=5225 | 5252 | 5256..=5258),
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

#[component]
fn CircuitName(unit: Unit) -> impl IntoView {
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
        let name = input.value().trim().to_owned();
        if name != untrack(|| preference(unit).name) { change(unit, |p| p.name = name); }
    };
    Effect::new(move |_| {
        let saved = preference(unit).name;
        if let Some(input) = field.get() && !focused.get_untracked() && input.value() != saved { input.set_value(&saved); }
    });
    view! {
        <input type="text" node_ref=field on:focus=move |_| focused.set(true)
            on:input=move |_| {
                cancel();
                timer.set_value(set_timeout_with_handle(flush, std::time::Duration::from_millis(700)).ok());
            }
            on:blur=move |_| { cancel(); flush(); focused.set(false); }
            on:keydown=move |ev| { if ev.key() == "Enter" { ev.prevent_default(); if let Some(input) = field.get_untracked() { let _ = input.blur(); } } } />
    }
}

#[component]
pub fn CircuitPreferences() -> impl IntoView {
    let circuits = Memo::new(move |_| units().and_then(Result::ok).map(|d| d.enabled().into_iter().filter(|u| u.kind() == UnitKind::Circuit).collect::<Vec<_>>()).unwrap_or_default());
    move || {
        let items = circuits.get();
        (!items.is_empty()).then(|| view! {
            <section class="circuit-preferences" aria-labelledby="circuit-preferences-title"
                on:change=|ev| ev.stop_propagation() on:input=|ev| ev.stop_propagation()>
                <h2 id="circuit-preferences-title">{t("circuit.preferences")}</h2>
                <p>{t("circuit.intro")}</p>
                {items.into_iter().map(|unit| {
                    let technical = crate::format::circuit_number(unit);
                    let caption = crate::format::circuit_labels(&technical, None, configured_unit_label(unit).as_deref());
                    view! {
                        <fieldset data-circuit-preference=unit.key()>
                            <legend>{caption}</legend>
                            <label>{t("circuit.name")}<CircuitName unit=unit /></label>
                            <label>{t("circuit.use")}<select prop:value=move || match preference(unit).role { CircuitRole::Auto => "auto", CircuitRole::Building => "building", CircuitRole::Pool => "pool" }
                                on:change=move |ev| { let role = match event_target_value(&ev).as_str() { "building" => CircuitRole::Building, "pool" => CircuitRole::Pool, _ => CircuitRole::Auto }; change(unit, |p| p.role = role); }>
                                <option value="auto">{t("circuit.auto")}</option><option value="building">{t("circuit.building")}</option><option value="pool">{t("circuit.pool")}</option>
                            </select></label>
                        </fieldset>
                    }
                }).collect_view()}
            </section>
        })
    }
}
