//! Shared page frames and messages.

use crate::{header::LanguageChoice, text::t};
use leptos::prelude::*;

#[component]
pub fn ProblemsPage(children: Children) -> impl IntoView {
    view! {
        <section class="errors-page">
            <h1>{move || crate::text::t("nav.errors")}</h1>
            {children()}
        </section>
    }
}

#[component]
pub fn EmptyErrors() -> impl IntoView {
    view! { <p data-errors="empty" role="status">{move || crate::text::t("errors.empty")}</p> }
}

#[component]
pub fn LoginFrame(
    title: Signal<String>,
    reason: Signal<Option<(String, String)>>,
    children: Children,
) -> impl IntoView {
    view! {
        <main class="login" id="main">
            <div class="login-heading">
                <h1>{move || title.get()}</h1>
                <LanguageChoice name="language-login" compact=true />
            </div>
            {move || reason.get().map(|(code, text)| view! {
                <p class="message warning" role="alert" data-reason=code>{text}</p>
            })}
            {children()}
        </main>
    }
}

#[component]
pub fn OidcStatus(
    pending: Signal<String>,
    reason: Signal<Option<(String, String)>>,
    on_retry: Callback<()>,
) -> impl IntoView {
    view! {
        <main id="main" class="oidc-status">
            {move || match reason.get() {
                Some((code, text)) => view! {
                    <p class="message warning" role="alert" data-reason=code>{text}</p>
                    <button type="button" on:click=move |_| on_retry.run(())>{move || t("ui.view.retry")}</button>
                }.into_any(),
                None => view! { <p class="message info" role="status">{move || pending.get()}</p> }.into_any(),
            }}
        </main>
    }
}

#[component]
pub fn NotFound(title: Signal<String>, label: Signal<String>, home: String) -> impl IntoView {
    view! {
        <section>
            <h1>{move || title.get()}</h1>
            <p><a href=home>{move || label.get()}</a></p>
        </section>
    }
}

#[component]
pub fn FilterSelect(
    name: &'static str,
    label: Signal<String>,
    value: RwSignal<String>,
    options: Vec<(String, Signal<String>)>,
    on_change: Callback<()>,
) -> impl IntoView {
    let id = format!("filter-{name}");
    let field_id = id.clone();
    view! {
        <label for=id>
            <span>{move || label.get()}</span>
            <crate::editors::ChoiceField id=field_id name=name label=label draft=value options=options on_edit=on_change />
        </label>
    }
}

#[component]
pub fn ErrorMessage(text: Signal<String>, detail_label: Signal<String>, detail: String) -> impl IntoView {
    view! {
        <div class="message error" role="alert">
            <p>{move || text.get()}</p>
            {(!detail.is_empty()).then(|| view! {
                <details>
                    <summary>{move || detail_label.get()}</summary>
                    <p class="detail">{detail}</p>
                </details>
            })}
        </div>
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ListKind {
    Changes,
    Problems,
}

#[component]
pub fn ScrollTable(kind: ListKind, columns: Vec<(&'static str, &'static str)>, children: Children) -> impl IntoView {
    let changes = kind == ListKind::Changes;
    let class = if changes { "changes" } else { "problems" };
    let colgroup = columns.iter().map(|&(class, _)| view! { <col class=class /> }).collect_view();
    let headings = columns.into_iter().map(|(_, label)| view! { <th scope="col">{move || t(label)}</th> }).collect_view();
    view! {
        <div class="scroll">
            <table class=class data-changes=changes.then_some("active") data-errors=(!changes).then_some("active")>
                <colgroup>{colgroup}</colgroup>
                <thead><tr>{headings}</tr></thead>
                <tbody>{children()}</tbody>
            </table>
        </div>
    }
}

#[component]
pub fn Pagination(
    page: RwSignal<i64>,
    current: i64,
    pages: i64,
    label: Signal<String>,
    summary: Signal<String>,
    newer: Signal<String>,
    older: Signal<String>,
) -> impl IntoView {
    view! {
        <nav class="pages" aria-label=move || label.get()>
            <button type="button" disabled={current == 0} on:click=move |_| page.update(|p| *p = (*p - 1).max(0))>{move || newer.get()}</button>
            <span>{move || summary.get()}</span>
            <button type="button" disabled={current + 1 >= pages} on:click=move |_| page.update(|p| *p += 1)>{move || older.get()}</button>
        </nav>
    }
}
