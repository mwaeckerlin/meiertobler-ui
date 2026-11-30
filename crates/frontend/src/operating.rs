//! The settings dialog: the operating settings with the value in effect and its source, each
//! changeable and resettable to its variable.

use crate::state::{Failure, get, post, t, tf, url};
use crate::widgets::ErrorBox;
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct OperatingField {
    pub name: String,
    pub default: String,
    pub variable: Option<String>,
    pub value: String,
    pub source: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct OperatingAnswer {
    pub enabled: bool,
    pub reason: Option<String>,
    pub may_configure: bool,
    pub fields: Vec<OperatingField>,
}

/// A value as the dialog shows it: an empty retention is «unbefristet».
fn shown(value: &str) -> String {
    if value.trim().is_empty() { t("operating.unlimited") } else { value.to_owned() }
}

#[component]
fn FieldRow(field: OperatingField, editable: bool, answer: RwSignal<Option<Result<OperatingAnswer, Failure>>>) -> impl IntoView {
    let draft = RwSignal::new(field.value.clone());
    let busy = RwSignal::new(false);
    let failure = RwSignal::new(None::<Failure>);
    let name = field.name.clone();
    let send = move |value: Value| {
        let name = name.clone();
        busy.set(true);
        failure.set(None);
        spawn_local(async move {
            let result = post::<OperatingAnswer>("/api/operating", &json!({ "name": name, "value": value })).await;
            let _ = busy.try_set(false);
            match result {
                Ok(next) => {
                    let _ = answer.try_set(Some(Ok(next)));
                }
                Err(error) => {
                    let _ = failure.try_set(Some(error));
                }
            }
        });
    };
    let save = {
        let send = send.clone();
        move |ev: leptos::ev::SubmitEvent| {
            ev.prevent_default();
            send(Value::String(draft.get_untracked()));
        }
    };
    let reset = move |_| send(Value::Null);
    let input_id = format!("operating-{}", field.name);
    let source = t(&format!("operating.source_{}", field.source));
    let from_dialog = field.source == "dialog";
    // a reset lets the variable apply, or the default where no variable is set
    let reset_label = t(if field.variable.is_some() { "operating.reset" } else { "operating.reset_default" });
    // beside a value of the dialog, the value that applies after a reset
    let fallback = from_dialog.then(|| match &field.variable {
        Some(variable) => format!(" · {}", tf("operating.variable_is", &[("value", shown(variable))])),
        None => format!(" · {}", tf("operating.default_is", &[("value", shown(&field.default))])),
    });
    view! {
        <form class="operating-field" data-setting=field.name.clone() data-source=field.source.clone() on:submit=save>
            <label for=input_id.clone()>
                <span class="name">{t(&format!("operating.{}", field.name))}</span>
                <code>{field.name.clone()}</code>
            </label>
            <input
                id=input_id.clone()
                name=field.name.clone()
                placeholder=t("operating.unlimited")
                disabled=!editable
                prop:value=move || draft.get()
                on:input=move |ev| draft.set(event_target_value(&ev))
            />
            {editable.then(|| view! {
                <button type="submit" class="primary" disabled=move || busy.get()>{t("operating.save")}</button>
                {from_dialog.then(|| view! {
                    <button type="button" class="reset" disabled=move || busy.get() on:click=reset>{reset_label}</button>
                })}
            })}
            <p class="source"><span data-field="source">{source}</span>{fallback}</p>
            {move || failure.get().map(|f| view! { <ErrorBox failure=f /> })}
        </form>
    }
}

#[component]
pub fn OperatingPage() -> impl IntoView {
    let answer = RwSignal::new(None::<Result<OperatingAnswer, Failure>>);
    spawn_local(async move {
        let result = get::<OperatingAnswer>("/api/operating").await;
        let _ = answer.try_set(Some(result));
    });
    let body = move || match answer.get() {
        None => view! { <p class="message info" role="status">{t("value.loading")}</p> }.into_any(),
        Some(Err(failure)) => view! { <ErrorBox failure=failure /> }.into_any(),
        Some(Ok(a)) => {
            let note = match (&a.reason, a.may_configure) {
                (Some(reason), _) => Some(view! { <p class="message info" data-operating="off" data-reason=reason.clone()>{t(&format!("operating.off_{reason}"))}</p> }.into_any()),
                (None, false) => Some(view! { <p class="message info" data-operating="read_only" data-reason="forbidden">{t("operating.forbidden")}</p> }.into_any()),
                (None, true) => None,
            };
            let editable = a.enabled && a.may_configure;
            // with the dialog off, its fields are hidden and only the variables apply
            let fields = a.enabled.then(|| {
                a.fields
                    .iter()
                    .cloned()
                    .map(|field| view! { <FieldRow field=field editable=editable answer=answer /> })
                    .collect_view()
            });
            view! {
                {note}
                <div class="operating" data-operating=if a.enabled { "on" } else { "off" }>{fields}</div>
            }
            .into_any()
        }
    };
    view! {
        <section class="operating-page">
            <h1>{move || t("operating.title")}</h1>
            <p>{move || t("operating.intro")}</p>
            {body}
            <p><a href=url("changes?unit=service")>{move || t("operating.changes")}</a></p>
        </section>
    }
}
