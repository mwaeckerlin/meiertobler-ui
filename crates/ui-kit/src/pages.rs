//! Shared page frames and messages.

use crate::{board::{CardTitle, CardTitleLevel}, header::LanguageChoice, text::{abbreviated, t, tf}};
use leptos::prelude::*;

#[component]
pub fn SystemFrame(children: Children) -> impl IntoView {
    view! { <section class="system"><h1>{move || t("system.title")}</h1>{children()}</section> }
}

#[component]
pub fn SystemFacts(children: Children) -> impl IntoView {
    view! { <div class="system-facts">{children()}</div> }
}

#[component]
pub fn SystemDocument(
    title: Signal<String>,
    #[prop(optional)] document: Option<&'static str>,
    #[prop(optional)] source: Option<String>,
    children: Children,
) -> impl IntoView {
    let level = if source.is_some() { CardTitleLevel::Subsection } else { CardTitleLevel::Section };
    view! {
        <section class="document" data-document=document data-source=source>
            <CardTitle level=level>{move || title.get()}</CardTitle>
            {children()}
        </section>
    }
}

#[component]
pub fn SystemRecorder(children: Children) -> impl IntoView {
    view! {
        <section class="document recorder" data-document="recorder">
            <CardTitle level=CardTitleLevel::Section>{move || t("system.recorder")}</CardTitle>
            {children()}
        </section>
    }
}

#[component]
pub fn RecorderDetails(
    state: &'static str,
    summary: String,
    interval_seconds: f64,
    times: Vec<(&'static str, &'static str, Option<f64>)>,
    #[prop(optional)] login: Option<String>,
) -> impl IntoView {
    let times = times.into_iter().map(|(name, field, at)| view! {
        <dt>{t(name)}</dt>
        <dd data-field=field>{at.map(|time| crate::format::date_time(time).replace('\u{a0}', " "))
            .unwrap_or_else(|| t("system.recorder_never"))}</dd>
    }).collect_view();
    view! {
        <dl data-recorder="active">
            <dt>{t("system.recorder_state")}</dt><dd class="dot" data-state=state data-login=login>{summary}</dd>
            <dt>{t("system.recorder_interval")}</dt>
            <dd>{tf("system.recorder_seconds", &[("seconds", crate::format::number(interval_seconds, 0))])}</dd>
            {times}
        </dl>
    }
}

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
pub fn ProblemCells(
    name: AnyView,
    message: String,
    time: String,
    time_label: &'static str,
    #[prop(optional)] part: Option<(String, &'static str)>,
    #[prop(optional)] id: Option<String>,
) -> impl IntoView {
    view! {
        {part.map(|(part, label)| view! { <td data-label=t(label)>{abbreviated(&part)}</td> })}
        <th scope="row">{name}{id.map(|id| view! { <span class="id">{id}</span> })}</th>
        <td>{abbreviated(&message)}</td>
        <td class="time" data-label=t(time_label)>{time}</td>
    }
}

#[component]
pub fn ChangeCells(
    name: AnyView,
    id: String,
    change: String,
    time: String,
    user: String,
    #[prop(optional)] part: Option<(String, &'static str)>,
    #[prop(optional_no_strip)] sign_in: Option<String>,
) -> impl IntoView {
    view! {
        <td class="time" data-label=t("changes.time")>{time}</td>
        {part.map(|(part, label)| view! { <td class="part" data-label=t(label)>{part}</td> })}
        <th scope="row">{name}<span class="id">{id}</span></th>
        <td class="change">{change}</td>
        <td class="user" data-label=t("changes.user")>
            <span class="actor">{user}</span>
            {sign_in.map(|text| view! { <span class="sign-in">{text}</span> })}
        </td>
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
