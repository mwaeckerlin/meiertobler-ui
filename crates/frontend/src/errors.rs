//! The page «Fehler»: every datapoint the SmartGuard did not answer at its last read, with the reason.

use crate::format::{date_time, datapoint_name, failure_text, unit_name};
use crate::state::{ErrorBody, Failure, get, t};
use crate::widgets::ErrorBox;
use catalogue::{Catalogue, Unit};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::Deserialize;
use serde_json::Value;

#[derive(Clone, Debug, Deserialize, PartialEq)]
struct Problem {
    unit: String,
    id: u32,
    code: String,
    #[serde(default)]
    params: Value,
    at: f64,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
struct ProblemsAnswer {
    problems: Vec<Problem>,
}

#[component]
pub fn ErrorsPage() -> impl IntoView {
    let answer = RwSignal::new(None::<Result<ProblemsAnswer, Failure>>);
    spawn_local(async move {
        let result = get::<ProblemsAnswer>("/api/problems").await;
        let _ = answer.try_set(Some(result));
    });
    view! {
        <section class="errors-page">
            <h1>{move || t("nav.errors")}</h1>
            <p>{move || t("errors.intro")}</p>
            {move || match answer.get() {
                None => view! { <p class="message info" role="status">{t("value.loading")}</p> }.into_any(),
                Some(Err(failure)) => view! { <ErrorBox failure=failure /> }.into_any(),
                Some(Ok(a)) if a.problems.is_empty() => view! { <p class="message success" data-errors="empty">{t("errors.empty")}</p> }.into_any(),
                Some(Ok(a)) => {
                    let rows = a
                        .problems
                        .into_iter()
                        .map(|p| {
                            let unit = Unit::parse(&p.unit);
                            let part = unit.map(unit_name).unwrap_or_else(|| p.unit.clone());
                            let name = unit
                                .and_then(|u| Catalogue::embedded().find(u, p.id))
                                .map(datapoint_name)
                                .unwrap_or_else(|| p.id.to_string());
                            let message = failure_text(&Failure::from(ErrorBody { code: p.code.clone(), message: String::new(), params: p.params.clone() }));
                            view! {
                                <tr data-unit=p.unit.clone() data-datapoint=p.id.to_string() data-code=p.code.clone()>
                                    // a row stacked on a phone names its cells with `data-label` (style.css)
                                    <td data-label=t("changes.unit")>{ui_kit::text::abbreviated(&part)}</td>
                                    <th scope="row">{ui_kit::text::table_label(&name)}<span class="id">{p.id}</span></th>
                                    <td>{ui_kit::text::abbreviated(&message)}</td>
                                    <td class="time" data-label=t("changes.time")>{date_time(p.at)}</td>
                                </tr>
                            }
                        })
                        .collect_view();
                    view! {
                        <div class="scroll">
                            <table class="problems" data-errors="active">
                                <colgroup>
                                    <col class="col-part" />
                                    <col class="col-datapoint" />
                                    <col class="col-message" />
                                    <col class="col-time" />
                                </colgroup>
                                <thead>
                                    <tr>
                                        <th scope="col">{t("changes.unit")}</th>
                                        <th scope="col">{t("changes.datapoint")}</th>
                                        <th scope="col">{t("errors.message")}</th>
                                        <th scope="col">{t("changes.time")}</th>
                                    </tr>
                                </thead>
                                <tbody>{rows}</tbody>
                            </table>
                        </div>
                    }
                    .into_any()
                }
            }}
        </section>
    }
}
