//! The shared pieces of every page: messages, the datapoint row and its editor.

use crate::format::{datapoint_name, failure_text, range_text, reading_text, value_text};
use crate::state::{DatapointAnswer, Failure, WriteAnswer, read, t, tf, write};
use catalogue::{DataType, Datapoint, Reading, Refusal, Unit, validate};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::Value;

/// The choice of the interface language, remembered in this browser.
#[component]
pub fn LanguageSwitch() -> impl IntoView {
    view! {
        <label class="language">
            <span>{move || t("nav.language")}</span>
            <select
                prop:value=move || crate::state::lang().code()
                on:change=move |ev| {
                    if let Some(l) = i18n::Lang::parse(&event_target_value(&ev)) {
                        crate::state::set_lang(l);
                    }
                }
            >
                <option value="de" selected=move || crate::state::lang() == i18n::Lang::De>"Deutsch"</option>
                <option value="en" selected=move || crate::state::lang() == i18n::Lang::En>"English"</option>
            </select>
        </label>
    }
}

/// A failed call: the sentence for the user, the technical detail below it.
#[component]
pub fn ErrorBox(failure: Failure) -> impl IntoView {
    let detail = failure.detail();
    let text = move || failure_text(&failure);
    view! {
        <div class="message error" role="alert">
            <p>{text}</p>
            <Show when={
                let detail = detail.clone();
                move || !detail.is_empty()
            }>
                <details>
                    <summary>{move || t("error.details")}</summary>
                    <p class="detail">{detail.clone()}</p>
                </details>
            </Show>
        </div>
    }
}

pub fn refusal_text(refusal: &Refusal) -> String {
    match refusal {
        Refusal::ReadOnly => t("refusal.read_only"),
        Refusal::WrongType { .. } => t("refusal.wrong_type"),
        Refusal::NotFinite => t("refusal.not_finite"),
        Refusal::BelowMinimum { min } => tf("refusal.below_minimum_value", &[("min", crate::format::number(*min, 1))]),
        Refusal::AboveMaximum { max } => tf("refusal.above_maximum_value", &[("max", crate::format::number(*max, 1))]),
        Refusal::NotAnOption => t("refusal.not_an_option"),
    }
}

/// The JSON value the user typed or chose, before validation.
fn draft_value(dp: &Datapoint, draft: &str, checked: bool) -> Value {
    match dp.data_type {
        DataType::Boolean => Value::Bool(checked),
        _ => {
            let text = draft.trim().replace(',', ".").replace('−', "-");
            match text.parse::<f64>() {
                Ok(n) if dp.data_type == DataType::Integer && n.fract() == 0.0 => Value::from(n as i64),
                Ok(n) => Value::from(n),
                Err(_) => Value::String(draft.to_owned()),
            }
        }
    }
}

fn draft_text(value: &Value) -> String {
    match value {
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        other => other.to_string(),
    }
}

/// The widget that fits the type: a number input with range and unit, a select for an enum, a
/// switch for a boolean; saving asks for confirmation, writes and reads back.
#[component]
pub fn Editor(
    unit: Unit,
    dp: &'static Datapoint,
    current: RwSignal<Option<Result<DatapointAnswer, Failure>>>,
    written: RwSignal<u32>,
) -> impl IntoView {
    let draft = RwSignal::new(String::new());
    let checked = RwSignal::new(false);
    let dirty = RwSignal::new(false);
    let pending = RwSignal::new(None::<Value>);
    let refusal = RwSignal::new(None::<Refusal>);
    let busy = RwSignal::new(false);
    let outcome = RwSignal::new(None::<Result<WriteAnswer, Failure>>);
    let name = datapoint_name(dp);
    let control_id = format!("edit-{}-{}", unit.key().replace('/', "-"), dp.id);

    Effect::new(move |_| {
        if dirty.get_untracked() {
            return;
        }
        if let Some(Ok(answer)) = current.get() {
            if let Reading::Value { value, .. } = &answer.reading {
                draft.set(draft_text(value));
                checked.set(value.as_bool().unwrap_or(false));
            }
        }
    });

    let save = move |_| {
        let value = draft_value(dp, &draft.get_untracked(), checked.get_untracked());
        outcome.set(None);
        match validate(dp, &value) {
            Ok(valid) => {
                refusal.set(None);
                pending.set(Some(valid));
            }
            Err(r) => {
                pending.set(None);
                refusal.set(Some(r));
            }
        }
    };
    let confirm = move |_| {
        let Some(value) = pending.get_untracked() else { return };
        pending.set(None);
        busy.set(true);
        spawn_local(async move {
            let result = write(unit, dp.id, value).await;
            if let Ok(answer) = &result {
                if let Some(reading) = &answer.reading {
                    let _ = current.try_set(Some(Ok(DatapointAnswer { reading: reading.clone(), raw: Value::Null })));
                }
                let _ = dirty.try_set(false);
                // the last change under the field is read again
                let _ = written.try_update(|n| *n += 1);
            }
            let _ = outcome.try_set(Some(result));
            let _ = busy.try_set(false);
        });
    };

    let control = match (dp.data_type, dp.labels.is_some()) {
        (DataType::Boolean, _) => view! {
            <label class="switch">
                <input
                    id=control_id.clone()
                    type="checkbox"
                    role="switch"
                    aria-label=name.clone()
                    prop:checked=move || checked.get()
                    on:change=move |ev| {
                        dirty.set(true);
                        checked.set(event_target_checked(&ev));
                    }
                />
                <span>{move || crate::format::boolean_text(dp, checked.get())}</span>
            </label>
        }
        .into_any(),
        (_, true) => {
            let options = dp.options().into_iter().map(|(key, _)| key).collect::<Vec<i64>>();
            view! {
                <select
                    id=control_id.clone()
                    aria-label=name.clone()
                    prop:value=move || draft.get()
                    on:change=move |ev| {
                        dirty.set(true);
                        draft.set(event_target_value(&ev));
                    }
                >
                    {options
                        .into_iter()
                        .map(|key| {
                            view! {
                                <option value=key.to_string() selected=move || draft.get() == key.to_string()>
                                    {move || crate::format::option_label(dp, key)}
                                </option>
                            }
                        })
                        .collect_view()}
                </select>
            }
            .into_any()
        }
        _ => view! {
            <span class="number">
                <input
                    id=control_id.clone()
                    type="number"
                    inputmode="decimal"
                    step=if dp.data_type == DataType::Integer { "1" } else { "any" }
                    min=dp.min.map(|m| m.to_string())
                    max=dp.max.map(|m| m.to_string())
                    aria-label=name.clone()
                    prop:value=move || draft.get()
                    on:input=move |ev| {
                        dirty.set(true);
                        draft.set(event_target_value(&ev));
                    }
                />
                <span class="unit">{crate::format::unit_label(dp.unit.as_deref())}</span>
            </span>
        }
        .into_any(),
    };

    let from_text = move || match current.get() {
        Some(Ok(answer)) => reading_text(dp, &answer.reading).0,
        _ => t("value.unknown"),
    };

    view! {
        <div class="editor">
            {control}
            <button type="button" class="save" on:click=save disabled=move || busy.get()>
                {move || t("edit.save")}
            </button>
            {move || refusal.get().map(|r| view! { <p class="message error" role="alert">{refusal_text(&r)}</p> })}
            {move || {
                pending
                    .get()
                    .map(|value| {
                        let to = value_text(dp, &value);
                        let question = tf(
                            "edit.confirm_question",
                            &[("name", datapoint_name(dp)), ("from", from_text()), ("to", to)],
                        );
                        view! {
                            <div class="confirm" role="alertdialog" aria-live="assertive">
                                <p>{question}</p>
                                <button type="button" class="primary" on:click=confirm>{t("edit.confirm")}</button>
                                <button type="button" on:click=move |_| pending.set(None)>{t("edit.cancel")}</button>
                            </div>
                        }
                    })
            }}
            {move || busy.get().then(|| view! { <p class="message info" role="status">{t("edit.writing")}</p> })}
            {move || {
                outcome
                    .get()
                    .map(|result| match result {
                        Ok(answer) if answer.confirmed => {
                            let shown = answer.reading.as_ref().map(|r| reading_text(dp, r).0).unwrap_or_default();
                            let missing = answer.change_log_failed.then(|| {
                                view! { <p class="message warning" role="status">{t("edit.change_log_failed")}</p> }
                            });
                            view! {
                                <p class="message success" role="status">{tf("edit.confirmed", &[("value", shown)])}</p>
                                {missing}
                            }
                                .into_any()
                        }
                        Ok(answer) => {
                            let text = match (&answer.reading, &answer.readback_error) {
                                (Some(reading), _) => tf("edit.differs", &[("value", reading_text(dp, reading).0)]),
                                (None, Some(error)) => tf(
                                    "edit.readback_failed",
                                    &[("reason", failure_text(&Failure::from(error.clone())))],
                                ),
                                (None, None) => t("edit.readback_failed_plain"),
                            };
                            view! { <p class="message warning" role="status">{text}</p> }.into_any()
                        }
                        Err(failure) => view! { <ErrorBox failure=failure /> }.into_any(),
                    })
            }}
        </div>
    }
}

/// One datapoint: name and number, value or state, documented range, and the editor if writable.
#[component]
pub fn DatapointRow(
    unit: Unit,
    dp: &'static Datapoint,
    refresh: ReadSignal<u32>,
    latest: RwSignal<Option<crate::state::ChangesAnswer>>,
    written: RwSignal<u32>,
) -> impl IntoView {
    let current = RwSignal::new(None::<Result<DatapointAnswer, Failure>>);
    Effect::new(move |_| {
        refresh.track();
        let _ = current.try_set(None);
        spawn_local(async move {
            let result = read(unit, dp.id).await;
            let _ = current.try_set(Some(result));
        });
    });
    let value = move || match current.get() {
        None => view! { <span class="loading" data-state="loading">{t("value.loading")}</span> }.into_any(),
        Some(Ok(answer)) => {
            let (text, state) = reading_text(dp, &answer.reading);
            view! { <span class="reading" data-state=state>{text}</span> }.into_any()
        }
        Some(Err(failure)) => view! { <ErrorBox failure=failure /> }.into_any(),
    };
    view! {
        <tr data-datapoint=dp.id.to_string() data-access=if dp.writable() { "rw" } else { "r" }>
            <th scope="row">
                <span class="name">{move || datapoint_name(dp)}</span>
                <span class="id">{dp.id}</span>
            </th>
            <td class="value">
                {value}
                {dp.writable().then(|| view! {
                    <Editor unit=unit dp=dp current=current written=written />
                    <crate::changes::LastChange unit=unit datapoint=dp.id latest=latest />
                })}
            </td>
            <td class="range">{move || range_text(dp)}</td>
        </tr>
    }
}
