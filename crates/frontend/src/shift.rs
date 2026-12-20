//! Temperature adjustments for building circuits and internally controlled pools.

use crate::changes::LastChange;
use crate::format::{datapoint_label, is_refused, reading_text, signed_text, unit_name};
use ui_kit::popover::Popover;
use crate::state::{ChangesAnswer, DatapointAnswer, Failure, WriteAnswer, get, read_datapoint, t, tf, units, write};
use crate::widgets::{ErrorBox, Help, WriteResult, refusal_text, write_feedback_needs_dismissal};
use ui_kit::adjustments::{Adjustment, AdjustmentPanel, Stepper, StepperAction};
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
    let current = RwSignal::new(crate::state::last_known(unit, dp.id).map(|(answer, _)| Ok(answer)));
    let draft = RwSignal::new(None::<f64>);
    let busy = RwSignal::new(false);
    let refusal = RwSignal::new(None::<Refusal>);
    let outcome = RwSignal::new(None::<Result<WriteAnswer, Failure>>);
    let apply_button = NodeRef::<leptos::html::Button>::new();
    let load = move |renew| spawn_local(async move {
        let result = read_datapoint(unit, dp.id, renew).await;
        if !result.as_ref().is_err_and(crate::state::awaiting_device_snapshot) { let _ = current.try_set(Some(result)); }
    });
    let updates = crate::live::updates();
    Effect::new(move |previous: Option<()>| {
        let _ = updates.get();
        if let Some(reading) = crate::live::reading(unit, dp.id) {
            current.set(Some(Ok(DatapointAnswer { reading, raw: Value::Null })));
        } else { load(previous.is_none()); }
    });
    crate::pages::on_connection_restored(move || load(false));

    let reported = move || current.with(number_of);
    // the value between the buttons: the one the user stepped to, else the one the device reports
    let shown = move || draft.get().or_else(reported);
    let changed = move || matches!((draft.get(), reported()), (Some(d), Some(r)) if (d - r).abs() > 1e-6);
    let at = move |limit: Option<f64>| matches!((shown(), limit), (Some(v), Some(l)) if (v - l).abs() < 1e-6);
    let step = move |steps: i32| {
        if crate::state::offline_target().is_some() || crate::state::cached_at(unit, dp.id).is_some() { return }
        let Some(value) = draft.get_untracked().or_else(|| current.with_untracked(number_of)) else { return };
        draft.set(Some(shift::stepped(dp, value, steps)));
        refusal.set(None);
        outcome.set(None);
    };
    let apply = move |()| {
        if crate::state::offline_target().is_some() || crate::state::cached_at(unit, dp.id).is_some() { return }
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
    let busy_or_offline = move || busy.get() || crate::state::offline_target().is_some() || crate::state::cached_at(unit, dp.id).is_some();
    let decrease = StepperAction {
        label: Signal::derive(move || signed_text(dp, -shift::STEP)),
        disabled: Signal::derive(move || busy_or_offline() || at(dp.min)),
        on_click: Callback::new(move |()| step(-1)),
    };
    let increase = StepperAction {
        label: Signal::derive(move || signed_text(dp, shift::STEP)),
        disabled: Signal::derive(move || busy_or_offline() || at(dp.max)),
        on_click: Callback::new(move |()| step(1)),
    };
    let apply = StepperAction {
        label: Signal::derive(move || t("shift.apply")),
        disabled: Signal::derive(move || busy_or_offline() || !changed()),
        on_click: Callback::new(apply),
    };
    let value = Signal::derive(move || shown().map(|value| signed_text(dp, value)).unwrap_or_default());
    let mode = Signal::derive(move || crate::labels::label(&catalogue::graphs::Series::new(unit, dp.id).key(), t(mode_key(dp.id))));
    let name = Signal::derive(move || datapoint_label(unit, dp));
    let unknown = move || match current.get() {
        None => view! { <ui_kit::pages::ValueLoading text=t("value.loading") /> }.into_any(),
        Some(Err(failure)) => view! { <ErrorBox failure=failure /> }.into_any(),
        Some(Ok(answer)) => view! { <ui_kit::pages::Notice kind=ui_kit::pages::NoticeKind::Warning text=reading_text(dp, &answer.reading).0 /> }.into_any(),
    };

    move || {
        let heading = heading.clone();
        (!refused.get()).then(|| {
            let group = heading.clone();
            let id = heading.clone();
            let caption = ui_kit::help::subsection_caption(mode, Some(id));
            let header = view! {
                <Help text_key=format!("help.circuit.{}", dp.id) name=name unit=unit caption=Some(caption) />
                <LastChange unit=unit datapoint=dp.id latest=latest />
            }.into_any();
            view! {
                <Adjustment heading=header attr:data-unit=unit.key() attr:data-datapoint=dp.id.to_string() attr:aria-labelledby=heading>
                    <Show when=move || known.get() fallback=move || unknown>
                        <Stepper labelled_by=group.clone() value=value decrease=decrease increase=increase apply=apply apply_button=apply_button />
                        {move || changed().then(|| view! { <ui_kit::adjustments::ReportedValue text=tf("shift.reported", &[("value", reported().map(|v| signed_text(dp, v)).unwrap_or_default())]) /> })}
                        {move || crate::widgets::read_time(&format!("{}/datapoints/{}", crate::state::unit_path(unit), dp.id))}
                    </Show>
                    <Popover anchor=apply_button open=open on_dismiss=dismiss label=name closable=closable explicit_dismiss=write_feedback_needs_dismissal(refusal, outcome)>
                        {move || refusal.get().map(|r| view! { <ui_kit::pages::Notice kind=ui_kit::pages::NoticeKind::Error text=refusal_text(&r) /> })}
                        {move || busy.get().then(|| view! { <ui_kit::pages::LoadingMessage text=Signal::derive(|| t("edit.writing")) /> })}
                        {move || outcome.get().map(|result| view! { <WriteResult dp=dp result=result signed=true /> })}
                    </Popover>
                </Adjustment>
            }
        })
    }
}

/// SmartGuard can regulate the pool setpoint only on an internally controlled circuit.
#[component]
fn PoolTemperature(unit: Unit) -> impl IntoView {
    let dp = catalogue::Catalogue::embedded().find(unit, 5801).expect("catalogued pool setpoint");
    let current = RwSignal::new(crate::state::last_known(unit, dp.id).map(|(answer, _)| Ok(answer)));
    let has_sensor = RwSignal::new(current.with_untracked(Option::is_some) && crate::state::last_known(unit, 5804).is_none_or(|(sensor, _)| {
        sensor.reading.number().is_some_and(|n| n > 0.0)
    }));
    let written = RwSignal::new(0u32);
    let editing = RwSignal::new(false);
    let engaged = RwSignal::new(false);
    let load = move |renew| spawn_local(async move {
        let sensor = read_datapoint(unit, 5804, renew).await;
        // Older installations may expose the setpoint without a sensor-presence datapoint.
        let usable = match sensor {
            Ok(answer) => answer.reading.number().is_some_and(|n| n > 0.0),
            Err(error) if error.code() == "device_not_available" => true,
            Err(error) if crate::state::awaiting_device_snapshot(&error) => return,
            Err(error) => {
                let _ = has_sensor.try_set(false);
                let _ = current.try_set(Some(Err(error)));
                return;
            }
        };
        let _ = has_sensor.try_set(usable);
        if usable {
            let answer = read_datapoint(unit, dp.id, renew).await;
            if !answer.as_ref().is_err_and(crate::state::awaiting_device_snapshot) { let _ = current.try_set(Some(answer)); }
        } else {
            let _ = current.try_set(None);
        }
    });
    let updates = crate::live::updates();
    Effect::new(move |previous: Option<()>| {
        let _ = updates.get();
        load(previous.is_none());
    });
    crate::pages::on_connection_restored(move || load(false));
    let reading = Signal::derive(move || current.with(|answer| {
        answer.as_ref().and_then(|answer| answer.as_ref().ok()).map(|answer| answer.reading.clone())
    }));
    let title = Signal::derive(move || datapoint_label(unit, dp));
    let heading = format!("shift-{}", unit.key().replace('/', "-"));
    let header = move || view! {
        <Help text_key="help.circuit.5801".to_owned() name=title unit=unit
            caption=Some(ui_kit::help::subsection_caption(title, None)) />
    }.into_any();
    view! {
        {move || match current.get() {
            Some(Err(error)) if error.code() != "device_not_available" => Some(view! { <ErrorBox failure=error /> }),
            _ => None,
        }}
        <Show when=move || has_sensor.get() && current.with(number_of).is_some()>
            <AdjustmentPanel heading=heading.clone() title=Signal::derive(move || unit_name(unit))
                attr:data-unit=unit.key() attr:data-pool-control="internal">
                <Adjustment heading=header() attr:data-datapoint=dp.id>
                    <ui_kit::adjustments::EditableValue editing=editing label=Signal::derive(|| t("row.edit_tip"))
                        blocked=Signal::derive(move || engaged.get() || crate::state::offline_target().is_some() || crate::state::cached_at(unit, dp.id).is_some())
                        value=ViewFn::from(move || (move || reading.get().map(|value| reading_text(dp, &value).0)).into_any()) />
                    <Show when=move || editing.get()>
                        <crate::widgets::Editor unit=unit dp=dp current=current reading=reading written=written engaged=engaged />
                    </Show>
                </Adjustment>
            </AdjustmentPanel>
        </Show>
    }
}

/// The shifts of one circuit, with the last change of each read again after every write.
#[component]
fn CircuitShift(unit: Unit) -> impl IntoView {
    let latest = RwSignal::new(crate::state::cached::<ChangesAnswer>(&format!("/api/changes/latest?unit={}", unit.key())));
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
    let title = Signal::derive(move || unit_name(unit));
    let controls = shift::DATAPOINTS
        .into_iter()
        .filter_map(|id| shift::datapoint(unit, id))
        .map(|dp| view! { <ShiftControl unit=unit dp=dp latest=latest written=written /> })
        .collect_view();
    view! {
        <AdjustmentPanel heading=heading.clone() title=title attr:data-unit=unit.key() attr:aria-labelledby=heading>
            {controls}
        </AdjustmentPanel>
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
        None => view! { <ui_kit::pages::LoadingMessage text=Signal::derive(|| t("overview.loading")) /> }.into_any(),
        Some(Err(failure)) => view! { <ErrorBox failure=failure /> }.into_any(),
        Some(Ok(discovery)) => {
            let circuits: Vec<Unit> = discovery.enabled().into_iter()
                .filter(|u| crate::circuit_preferences::temperature_control(*u)).collect();
            if circuits.is_empty() {
                return view! { <ui_kit::pages::Notice kind=ui_kit::pages::NoticeKind::Info text=t("shift.no_circuit") attr:data-shift="none" /> }.into_any();
            }
            circuits.into_iter().map(|unit| {
                if crate::circuit_preferences::is_pool(unit) { view! { <PoolTemperature unit=unit /> }.into_any() }
                else { view! { <CircuitShift unit=unit /> }.into_any() }
            }).collect_view().into_any()
        }
    };
    let title = Signal::derive(|| t("shift.title"));
    view! {
        <ui_kit::adjustments::AdjustmentPage heading=view! {
            <Help text_key="shift.settle".to_owned() name=title caption=Some(ui_kit::help::heading_caption(title)) />
        }.into_any()>
            {circuits}
        </ui_kit::adjustments::AdjustmentPage>
    }
}
