//! Temperature adjustments for building circuits and internally controlled pools.

use crate::changes::LastChange;
use crate::format::{datapoint_label, is_refused, reading_text, signed_text, unit_name};
use ui_kit::popover::Popover;
use crate::state::{ChangesAnswer, DatapointAnswer, Failure, WriteAnswer, get, read, t, tf, units, write};
use crate::widgets::{ErrorBox, Help, WriteResult, refusal_text, write_feedback_needs_dismissal};
use catalogue::{Datapoint, Refusal, Unit, shift, validate};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::Value;

fn mode_key(id: u32) -> &'static str {
    if id == shift::COOLING { "shift.cooling" } else { "shift.heating" }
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
    let mode = Signal::derive(move || crate::labels::label(&catalogue::graphs::Series::new(unit, dp.id).key(), t(mode_key(dp.id))));
    let name = Signal::derive(move || datapoint_label(unit, dp));
    let unknown = move || match current.get() {
        None => view! { <p class="loading" data-state="loading">{t("value.loading")}</p> }.into_any(),
        Some(Err(failure)) => view! { <ErrorBox failure=failure /> }.into_any(),
        Some(Ok(answer)) => view! { <p class="message warning">{reading_text(dp, &answer.reading).0}</p> }.into_any(),
    };

    move || {
        let heading = heading.clone();
        (!refused.get()).then(|| {
            let group = heading.clone();
            let id = heading.clone();
            let caption = Callback::new(move |trigger| view! {
                <h3 id=id.clone() aria-label=move || mode.get()>
                    {ui_kit::help::label_with_help(mode, trigger)}
                </h3>
            }.into_any());
            view! {
                <section class="shift" data-unit=unit.key() data-datapoint=dp.id.to_string() aria-labelledby=heading.clone()>
                    <header class="with-help">
                        <Help text_key=format!("help.circuit.{}", dp.id) name=name unit=unit caption=Some(caption) />
                        <LastChange unit=unit datapoint=dp.id latest=latest />
                    </header>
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
                        {move || changed().then(|| view! { <p class="reported">
                            {tf("shift.reported", &[("value", reported().map(|v| signed_text(dp, v)).unwrap_or_default())])}
                        </p> })}
                        {move || crate::widgets::read_time(&format!("{}/datapoints/{}", crate::state::unit_path(unit), dp.id))}
                    </Show>
                    <Popover anchor=apply_button open=open on_dismiss=dismiss label=name closable=closable explicit_dismiss=write_feedback_needs_dismissal(refusal, outcome)>
                        {move || refusal.get().map(|r| view! { <p class="message error" role="alert">{refusal_text(&r)}</p> })}
                        {move || busy.get().then(|| view! { <p class="message info" role="status">{t("edit.writing")}</p> })}
                        {move || outcome.get().map(|result| view! { <WriteResult dp=dp result=result signed=true /> })}
                    </Popover>
                </section>
            }
        })
    }
}

/// SmartGuard can regulate the pool setpoint only on an internally controlled circuit.
#[component]
fn PoolTemperature(unit: Unit) -> impl IntoView {
    let dp = catalogue::Catalogue::embedded().find(unit, 5801).expect("catalogued pool setpoint");
    let current = RwSignal::new(None::<Result<DatapointAnswer, Failure>>);
    let has_sensor = RwSignal::new(false);
    let written = RwSignal::new(0u32);
    let editing = RwSignal::new(false);
    let engaged = RwSignal::new(false);
    let load = move || spawn_local(async move {
        let sensor = read(unit, 5804).await;
        // Older installations may expose the setpoint without a sensor-presence datapoint.
        let usable = match sensor {
            Ok(answer) => answer.reading.number().is_some_and(|n| n > 0.0),
            Err(error) if error.code() == "device_not_available" => true,
            Err(error) => {
                let _ = has_sensor.try_set(false);
                let _ = current.try_set(Some(Err(error)));
                return;
            }
        };
        let _ = has_sensor.try_set(usable);
        if usable {
            let answer = read(unit, dp.id).await;
            let _ = current.try_set(Some(answer));
        } else {
            let _ = current.try_set(None);
        }
    });
    load();
    crate::pages::on_connection_restored(load);
    let title = Signal::derive(move || datapoint_label(unit, dp));
    view! {
        {move || match current.get() {
            Some(Err(error)) if error.code() != "device_not_available" => Some(view! { <ErrorBox failure=error /> }),
            _ => None,
        }}
        <Show when=move || has_sensor.get() && current.with(number_of).is_some()>
            <section class="shift-circuit" data-unit=unit.key() data-pool-control="internal">
                <h2 id=format!("shift-{}", unit.key().replace('/', "-"))>{move || unit_name(unit)}</h2>
                <section class="shift" data-datapoint=dp.id>
                    <header class="with-help">
                        <Help text_key="help.circuit.5801".to_owned() name=title unit=unit
                            caption=Some(Callback::new(move |trigger| view! {
                                <h3 aria-label=move || title.get()>
                                    {ui_kit::help::label_with_help(title, trigger)}
                                </h3>
                            }.into_any())) />
                    </header>
                    <span>{move || current.with(|answer| answer.as_ref().and_then(|r| r.as_ref().ok()).map(|a| reading_text(dp, &a.reading).0))}</span>
                    <button type="button" disabled=move || engaged.get() || crate::state::offline_target().is_some()
                        aria-expanded=move || editing.get().to_string() on:click=move |_| editing.update(|shown| *shown = !*shown)>{move || t("row.edit_tip")}</button>
                    <Show when=move || editing.get()>
                        <crate::widgets::Editor unit=unit dp=dp current=current written=written engaged=engaged />
                    </Show>
                </section>
            </section>
        </Show>
    }
}

/// The shifts of one circuit, with the last change of each read again after every write.
#[component]
fn CircuitShift(unit: Unit) -> impl IntoView {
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
    let title = move || unit_name(unit);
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
            let circuits: Vec<Unit> = discovery.enabled().into_iter()
                .filter(|u| crate::circuit_preferences::temperature_control(*u)).collect();
            if circuits.is_empty() {
                return view! { <p class="message info" data-shift="none">{t("shift.no_circuit")}</p> }.into_any();
            }
            circuits.into_iter().map(|unit| {
                if crate::circuit_preferences::is_pool(unit) { view! { <PoolTemperature unit=unit /> }.into_any() }
                else { view! { <CircuitShift unit=unit /> }.into_any() }
            }).collect_view().into_any()
        }
    };
    let title = Signal::derive(|| t("shift.title"));
    view! {
        <section class="shift-page">
            <header class="with-help" data-shift="settle">
                <Help text_key="shift.settle".to_owned() name=title
                    caption=Some(Callback::new(move |trigger| view! {
                        <h1 aria-label=move || title.get()>
                            {ui_kit::help::label_with_help(title, trigger)}
                        </h1>
                    }.into_any())) />
            </header>
            <div class="shift-circuits">{circuits}</div>
        </section>
    }
}
