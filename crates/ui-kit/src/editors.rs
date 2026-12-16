//! Value fields and the shared interaction for confirming changes to a device. The application
//! validates the draft, writes the value and supplies the result.

use crate::help::{HelpCaption, attach_help};
use crate::popover::Popover;
use crate::text::t;
use leptos::prelude::*;
use wasm_bindgen::JsCast;

/// Puts the value, its actions and the open editor in the same table cell.
#[component]
pub fn ValueCell(value: ViewFn, #[prop(optional)] actions: ViewFn, #[prop(optional)] editor: ViewFn) -> impl IntoView {
    view! {
        <td class="value">
            <div class="value-line">{value.run()}{actions.run()}</div>
            {editor.run()}
        </td>
    }
}

/// Keeps the question, write progress and feedback at the save button. A value editor focuses its
/// field on opening; the popover takes care of focusing the confirmation and restoring focus.
#[component]
pub fn WriteEditor(
    field_id: String,
    label: Signal<String>,
    question: Signal<Option<String>>,
    busy: Signal<bool>,
    unchanged: Signal<bool>,
    feedback_visible: Signal<bool>,
    explicit_dismiss: Signal<bool>,
    feedback: ViewFn,
    on_save: Callback<()>,
    on_confirm: Callback<()>,
    on_cancel: Callback<()>,
    on_dismiss_feedback: Callback<()>,
    #[prop(optional)] blocked: Signal<bool>,
    #[prop(optional_no_strip)] engaged: Option<RwSignal<bool>>,
    children: Children,
) -> impl IntoView {
    let save_button = NodeRef::<leptos::html::Button>::new();
    let open = Signal::derive(move || question.with(Option::is_some) || busy.get() || feedback_visible.get());
    let closable = Signal::derive(move || question.with(Option::is_none) && !busy.get());
    if let Some(engaged) = engaged {
        Effect::new(move |_| engaged.set(open.get()));
    }
    let dismiss = Callback::new(move |_: ()| {
        if question.with_untracked(Option::is_some) {
            on_cancel.run(());
        } else if !busy.get_untracked() {
            on_dismiss_feedback.run(());
        }
    });
    Effect::new(move |_| {
        let id = field_id.clone();
        request_animation_frame(move || {
            if let Some(field) = document().get_element_by_id(&id).and_then(|element| element.dyn_into::<web_sys::HtmlElement>().ok()) {
                let _ = field.focus();
            }
        });
    });
    view! {
        <div class="editor">
            {children()}
            <button type="button" class="save" node_ref=save_button on:click=move |_| on_save.run(())
                disabled=move || blocked.get() || busy.get() || unchanged.get()>
                {move || t("edit.save")}
            </button>
            <Popover anchor=save_button open=open on_dismiss=dismiss label=label closable=closable explicit_dismiss=explicit_dismiss>
                {move || question.get().map(|text| {
                    let label = text.clone();
                    view! {
                        <div class="confirm" role="alertdialog" aria-label=label aria-live="assertive">
                            <p>{text}</p>
                            <button type="button" class="primary" data-popover-focus="true" on:click=move |_| on_confirm.run(())
                                disabled=move || blocked.get()>{move || t("edit.confirm")}</button>
                            <button type="button" on:click=move |_| on_cancel.run(())>{move || t("edit.cancel")}</button>
                        </div>
                    }
                })}
                {move || busy.get().then(|| view! { <p class="message info" role="status">{t("edit.writing")}</p> })}
                {feedback.run()}
            </Popover>
        </div>
    }
}

/// A label that ends in a unit in brackets, «Preis (Rp./kWh)», as its name and its unit; any
/// other label stays whole, without a unit.
pub fn split_unit(label: &str) -> (String, Option<String>) {
    match label.strip_suffix(')').and_then(|rest| rest.rsplit_once(" (")) {
        Some((name, unit)) if !name.trim().is_empty() && !unit.trim().is_empty() && !unit.contains(['(', ')']) => (name.to_owned(), Some(unit.to_owned())),
        _ => (label.to_owned(), None),
    }
}

/// A form row aligns label/help and control/unit/`after` columns. Rows narrower than 35rem stack the control below its label.
///
/// - `label`: the name in the current language. A name that ends in a unit in brackets,
///   «Preis (Rp./kWh)», shows its name in the label and its unit beside the control (`split_unit`).
/// - `unit`: the unit beside the control where the name carries none, such as «%».
/// - `control`: the id of the control the label names. Without one the row holds several
///   controls with labels of their own, such as the days of a week, and the label names them as
///   a group.
/// - `help`: the help of the label, which receives the caption that lays out its button.
/// - `after`: what follows the control and its unit: buttons on the same line, a paragraph, a
///   message or a list on a line of its own.
/// - `field`: the `data-field` of the line, by which the application finds it.
#[component]
pub fn FormRow(
    label: Signal<String>,
    #[prop(optional)] unit: Option<String>,
    #[prop(optional)] control: Option<String>,
    #[prop(optional_no_strip)] help: Option<Callback<HelpCaption, AnyView>>,
    #[prop(optional, into)] after: ViewFn,
    #[prop(optional)] field: Option<String>,
    children: Children,
) -> impl IntoView {
    let parts = Memo::new(move |_| {
        let (name, named) = split_unit(&label.get());
        (name, unit.clone().or(named))
    });
    let name = Signal::derive(move || parts.get().0);
    let group = control.is_none();
    let caption = match help {
        Some(help) => {
            let control = StoredValue::new(control);
            let label = NodeRef::<leptos::html::Label>::new();
            help.run(Callback::new(move |trigger| view! {
                {control.get_value().map(|id| view! {
                    <label class="control-name" for=id node_ref=label>{move || name.get()}</label>
                })}
                <span class="name">{attach_help(name, trigger, move |part| {
                    let part = part.to_owned();
                    if control.with_value(Option::is_some) {
                        view! {
                            <span aria-hidden="true" on:click=move |event| {
                                event.stop_propagation();
                                if let Some(label) = label.get_untracked() {
                                    if let Some(field) = label.control() { let _ = field.focus(); }
                                    label.click();
                                }
                            }>{part}</span>
                        }.into_any()
                    } else {
                        part.into_any()
                    }
                })}</span>
            }.into_any()))
        }
        None => match control {
            Some(id) => view! { <label for=id><span class="name">{move || name.get()}</span></label> }.into_any(),
            None => view! { <span class="label"><span class="name">{move || name.get()}</span></span> }.into_any(),
        }
    };
    view! {
        <div class="form-row" data-field=field>
            <div class="form-label">{caption}</div>
            <div class="form-value" role=group.then_some("group") aria-label=move || group.then(|| name.get())>
                {children()}
                {move || parts.get().1.map(|unit| view! { <span class="unit">{unit}</span> })}
                {after.run()}
            </div>
        </div>
    }
}

/// A number field with its unit beside it: a text input, so the minus sign and the decimal mark of
/// the language can be typed and pasted as they are shown.
#[component]
pub fn NumberField(id: String, label: Signal<String>, draft: RwSignal<String>, unit: String, on_edit: Callback<()>) -> impl IntoView {
    view! {
        <span class="number">
            <input
                id=id
                class="amount"
                type="text"
                inputmode="decimal"
                autocomplete="off"
                spellcheck="false"
                aria-label=move || label.get()
                prop:value=move || draft.get()
                on:input=move |ev| {
                    draft.set(event_target_value(&ev));
                    on_edit.run(());
                }
            />
            <span class="unit">{unit}</span>
        </span>
    }
}

/// A time of day in the browser's local display format.
#[component]
pub fn TimeField(id: String, label: Signal<String>, draft: RwSignal<String>, on_edit: Callback<()>) -> impl IntoView {
    view! {
        <input id=id class="time" type="time" aria-label=move || label.get() prop:value=move || draft.get()
            on:input=move |ev| {
                draft.set(event_target_value(&ev));
                on_edit.run(());
            }
        />
    }
}

/// A choice of options: each with the value it writes and its label in the current language.
#[component]
pub fn ChoiceField(
    id: String, label: Signal<String>, draft: RwSignal<String>, options: Vec<(String, Signal<String>)>, on_edit: Callback<()>,
    #[prop(optional)] name: Option<&'static str>,
) -> impl IntoView {
    view! {
        <select
            id=id
            name=name
            aria-label=move || label.get()
            prop:value=move || draft.get()
            on:change=move |ev| {
                draft.set(event_target_value(&ev));
                on_edit.run(());
            }
        >
            {options
                .into_iter()
                .map(|(value, text)| {
                    let selected = value.clone();
                    view! { <option value=value selected=move || draft.get() == selected>{move || text.get()}</option> }
                })
                .collect_view()}
        </select>
    }
}

/// A switch with the text of its state beside it.
#[component]
pub fn SwitchField(id: String, label: Signal<String>, checked: RwSignal<bool>, text: Signal<String>, on_edit: Callback<()>) -> impl IntoView {
    view! {
        <label class="switch">
            <input
                id=id
                type="checkbox"
                role="switch"
                aria-label=move || label.get()
                prop:checked=move || checked.get()
                on:change=move |ev| {
                    checked.set(event_target_checked(&ev));
                    on_edit.run(());
                }
            />
            <span>{move || text.get()}</span>
        </label>
    }
}

#[cfg(test)]
mod tests {
    use super::split_unit;

    #[test]
    fn a_unit_in_brackets_at_the_end_of_a_label_stands_apart_and_every_other_label_stays_whole() {
        assert_eq!(split_unit("Preis (Rp./kWh)"), ("Preis".to_owned(), Some("Rp./kWh".to_owned())));
        assert_eq!(split_unit("Temperaturfühler zusammenfassen bis (Kelvin)"), ("Temperaturfühler zusammenfassen bis".to_owned(), Some("Kelvin".to_owned())));
        assert_eq!(split_unit("Taux de taxe sur la valeur ajoutée (%)"), ("Taux de taxe sur la valeur ajoutée".to_owned(), Some("%".to_owned())));
        for whole in ["Bezeichnung", "(kW)", "Preis ()", "Preis (Rp./kWh", "Preis (a (b))", "Preis (Rp.) netto"] {
            assert_eq!(split_unit(whole), (whole.to_owned(), None), "{whole}");
        }
    }
}
