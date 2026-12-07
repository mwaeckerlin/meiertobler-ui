//! The page «Raumtemperatur»: for every circuit in use, the shift of the room setpoint for heating
//! and for cooling, moved one step down or up at a time and written like every other setting.

use crate::changes::LastChange;
use crate::format::{circuit_name, datapoint_name, is_refused, reading_text, signed_text};
use ui_kit::popover::Popover;
use crate::state::{ChangesAnswer, DatapointAnswer, Failure, WriteAnswer, get, read, t, tf, units, write};
use crate::widgets::{ErrorBox, Help, WriteResult, refusal_text};
use catalogue::{Datapoint, Refusal, Unit, UnitKind, shift, validate};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::Value;

fn mode_key(id: u32) -> &'static str {
    if id == shift::COOLING { "shift.cooling" } else { "shift.heating" }
}

fn explanation_key(id: u32) -> &'static str {
    if id == shift::COOLING { "shift.explain_cooling" } else { "shift.explain_heating" }
}

fn number_of(answer: &Option<Result<DatapointAnswer, Failure>>) -> Option<f64> {
    match answer {
        Some(Ok(answer)) => answer.reading.number(),
        _ => None,
    }
}

/// One shift of one circuit: the value the device reports, a button for one step down and one for
/// one step up, «Übernehmen» to write the new value; the answer stands in a popover at the button.
#[component]
fn ShiftControl(unit: Unit, dp: &'static Datapoint, latest: RwSignal<Option<ChangesAnswer>>, written: RwSignal<u32>) -> impl IntoView {
    let current = RwSignal::new(None::<Result<DatapointAnswer, Failure>>);
    let draft = RwSignal::new(None::<f64>);
    let busy = RwSignal::new(false);
    let refusal = RwSignal::new(None::<Refusal>);
    let outcome = RwSignal::new(None::<Result<WriteAnswer, Failure>>);
    let apply_button = NodeRef::<leptos::html::Button>::new();
    let load = move || spawn_local(async move {
        let result = read(unit, dp.id).await;
        let _ = current.try_set(Some(result));
    });
    load();
    crate::pages::on_connection_restored(load);

    let reported = move || current.with(number_of);
    // the value between the buttons: the one the user stepped to, else the one the device reports
    let shown = move || draft.get().or_else(reported);
    let changed = move || matches!((draft.get(), reported()), (Some(d), Some(r)) if (d - r).abs() > 1e-6);
    let at = move |limit: Option<f64>| matches!((shown(), limit), (Some(v), Some(l)) if (v - l).abs() < 1e-6);
    let step = move |steps: i32| {
        if crate::state::offline_target().is_some() { return }
        let Some(value) = draft.get_untracked().or_else(|| current.with_untracked(number_of)) else { return };
        draft.set(Some(shift::stepped(dp, value, steps)));
        refusal.set(None);
        outcome.set(None);
    };
    let apply = move |_| {
        if crate::state::offline_target().is_some() { return }
        let Some(value) = draft.get_untracked() else { return };
        outcome.set(None);
        let valid = match validate(dp, &Value::from(value)) {
            Ok(valid) => valid,
            Err(r) => {
                refusal.set(Some(r));
                return;
            }
        };
        refusal.set(None);
        busy.set(true);
        spawn_local(async move {
            let result = write(unit, dp.id, valid).await;
            if let Ok(answer) = &result {
                // the device's read-back is the value; one it could not read back is never shown as measured
                if let Some(reading) = &answer.reading {
                    let _ = current.try_set(Some(Ok(DatapointAnswer { reading: reading.clone(), raw: Value::Null })));
                }
                let _ = draft.try_set(None);
                let _ = written.try_update(|n| *n += 1);
            }
            let _ = outcome.try_set(Some(result));
            let _ = busy.try_set(false);
        });
    };

    let open = Signal::derive(move || refusal.get().is_some() || busy.get() || outcome.get().is_some());
    let closable = Signal::derive(move || !busy.get());
    let dismiss = Callback::new(move |_: ()| {
        if !busy.get_untracked() {
            refusal.set(None);
            outcome.set(None);
        }
    });
    // a shift the device refuses or does not offer on this circuit has no control
    let refused = Memo::new(move |_| matches!(current.get(), Some(Err(failure)) if is_refused(&failure)));
    let known = Memo::new(move |_| reported().is_some());
    let heading = format!("shift-{}-{}", unit.key().replace('/', "-"), dp.id);
    let unknown = move || match current.get() {
        None => view! { <p class="loading" data-state="loading">{t("value.loading")}</p> }.into_any(),
        Some(Err(failure)) => view! { <ErrorBox failure=failure /> }.into_any(),
        Some(Ok(answer)) => view! { <p class="message warning">{reading_text(dp, &answer.reading).0}</p> }.into_any(),
    };

    move || {
        let heading = heading.clone();
        (!refused.get()).then(|| {
            let group = heading.clone();
            view! {
                <section class="shift" data-unit=unit.key() data-datapoint=dp.id.to_string() aria-labelledby=heading.clone()>
                    <header class="with-help">
                        <h3 id=heading.clone()>{move || t(mode_key(dp.id))}</h3>
                        <Help text_key=format!("help.circuit.{}", dp.id) name=Signal::derive(move || datapoint_name(dp)) unit=unit />
                        <LastChange unit=unit datapoint=dp.id latest=latest />
                    </header>
                    <p class="explain">{move || t(explanation_key(dp.id))}</p>
                    <Show when=move || known.get() fallback=move || unknown>
                        <div class="stepper" role="group" aria-labelledby=group.clone()>
                            <button type="button" class="down" disabled=move || busy.get() || crate::state::offline_target().is_some() || at(dp.min) on:click=move |_| step(-1)>
                                {move || signed_text(dp, -shift::STEP)}
                            </button>
                            <output class="shift-value" aria-live="polite">{move || shown().map(|v| signed_text(dp, v)).unwrap_or_default()}</output>
                            <button type="button" class="up" disabled=move || busy.get() || crate::state::offline_target().is_some() || at(dp.max) on:click=move |_| step(1)>
                                {move || signed_text(dp, shift::STEP)}
                            </button>
                            <button type="button" class="primary apply" node_ref=apply_button disabled=move || busy.get() || crate::state::offline_target().is_some() || !changed() on:click=apply>
                                {move || t("shift.apply")}
                            </button>
                        </div>
                        <p class="reported">
                            {move || tf("shift.reported", &[("value", reported().map(|v| signed_text(dp, v)).unwrap_or_default())])}
                            {move || crate::widgets::read_time(&format!("{}/datapoints/{}", crate::state::unit_path(unit), dp.id))}
                        </p>
                    </Show>
                    <Popover anchor=apply_button open=open on_dismiss=dismiss label=Signal::derive(move || datapoint_name(dp)) closable=closable>
                        {move || refusal.get().map(|r| view! { <p class="message error" role="alert">{refusal_text(&r)}</p> })}
                        {move || busy.get().then(|| view! { <p class="message info" role="status">{t("edit.writing")}</p> })}
                        {move || outcome.get().map(|result| view! { <WriteResult dp=dp result=result signed=true /> })}
                    </Popover>
                </section>
            }
        })
    }
}

/// The shifts of one circuit, with the last change of each read again after every write.
#[component]
fn CircuitShift(unit: Unit, label: Option<String>) -> impl IntoView {
    let latest = RwSignal::new(None::<ChangesAnswer>);
    let written = RwSignal::new(0u32);
    Effect::new(move |_| {
        written.track();
        spawn_local(async move {
            if let Ok(answer) = get::<ChangesAnswer>(&format!("/api/changes/latest?unit={}", unit.key())).await {
                let _ = latest.try_set(Some(answer));
            }
        });
    });
    let heading = format!("shift-{}", unit.key().replace('/', "-"));
    let title = move || circuit_name(unit, label.as_deref());
    let controls = shift::DATAPOINTS
        .into_iter()
        .filter_map(|id| shift::datapoint(unit, id))
        .map(|dp| view! { <ShiftControl unit=unit dp=dp latest=latest written=written /> })
        .collect_view();
    view! {
        <section class="shift-circuit" data-unit=unit.key() aria-labelledby=heading.clone()>
            <h2 id=heading.clone()>{title}</h2>
            {controls}
        </section>
    }
}

#[component]
pub fn ShiftPage() -> impl IntoView {
    // a link of a help text leads here with `#shift-<subsystem>-<instance>`: once the circuits are
    // drawn, that circuit comes into view, marked
    let hash = leptos_router::hooks::use_location().hash;
    Effect::new(move |_| {
        let target = hash.get().trim_start_matches('#').to_owned();
        if target.starts_with("shift-") && matches!(units(), Some(Ok(_))) {
            crate::widgets::reveal(target);
        }
    });
    let circuits = move || match units() {
        None => view! { <p class="message info" role="status">{t("overview.loading")}</p> }.into_any(),
        Some(Err(failure)) => view! { <ErrorBox failure=failure /> }.into_any(),
        Some(Ok(discovery)) => {
            let circuits: Vec<(Unit, Option<String>)> = discovery
                .units
                .iter()
                .filter(|u| u.enabled())
                .filter_map(|u| {
                    let unit = u.unit().filter(|unit| unit.kind() == UnitKind::Circuit)?;
                    if crate::circuit_preferences::pool_view(unit) { return None; }
                    Some((unit, u.config.as_ref().and_then(|c| c.label.clone()).filter(|l| !l.is_empty())))
                })
                .collect();
            if circuits.is_empty() {
                return view! { <p class="message info" data-shift="none">{t("shift.no_circuit")}</p> }.into_any();
            }
            circuits.into_iter().map(|(unit, label)| view! { <CircuitShift unit=unit label=label /> }).collect_view().into_any()
        }
    };
    view! {
        <section class="shift-page">
            <h1>{move || t("shift.title")}</h1>
            <p class="message info" data-shift="settle">{move || t("shift.settle")}</p>
            <div class="shift-circuits">{circuits}</div>
        </section>
    }
}
