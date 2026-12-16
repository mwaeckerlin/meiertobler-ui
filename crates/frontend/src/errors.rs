//! The page «Fehler»: every datapoint the SmartGuard did not answer at its last read, with the reason.

use crate::format::{date_time, failure_text, unit_name};
use crate::state::{ErrorBody, Failure, get, t};
use crate::widgets::ErrorBox;
use catalogue::Unit;
use leptos::prelude::*;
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
    let updates = crate::live::updates();
    let answer = ui_kit::live::watch(move || updates.track(), |initial| {
        get::<ProblemsAnswer>(if initial { "/api/problems" } else { "/api/problems?renew=false" })
    });
    view! {
        <ui_kit::pages::ProblemsPage>
            {move || match answer.get() {
                None => view! { <p class="message info" role="status">{t("value.loading")}</p> }.into_any(),
                Some(Err(failure)) => view! { <ErrorBox failure=failure /> }.into_any(),
                Some(Ok(a)) if a.problems.is_empty() => view! { <ui_kit::pages::EmptyErrors /> }.into_any(),
                Some(Ok(a)) => {
                    let rows = a
                        .problems
                        .into_iter()
                        .map(|p| {
                            let unit = Unit::parse(&p.unit);
                            let part = unit.map(unit_name).unwrap_or_else(|| p.unit.clone());
                            let name = crate::widgets::editable_datapoint_name(unit, p.id);
                            let message = failure_text(&Failure::from(ErrorBody { code: p.code.clone(), message: String::new(), params: p.params.clone() }));
                            view! {
                                <tr data-unit=p.unit.clone() data-datapoint=p.id.to_string() data-code=p.code.clone()>
                                    // a row stacked on a phone names its cells with `data-label` (style.css)
                                    <td data-label=t("changes.unit")>{ui_kit::text::abbreviated(&part)}</td>
                                    <th scope="row">{name}<span class="id">{p.id}</span></th>
                                    <td>{ui_kit::text::abbreviated(&message)}</td>
                                    <td class="time" data-label=t("changes.time")>{date_time(p.at)}</td>
                                </tr>
                            }
                        })
                        .collect_view();
                    view! {
                        <ui_kit::pages::ScrollTable kind=ui_kit::pages::ListKind::Problems columns=vec![
                            ("col-part", "changes.unit"),
                            ("col-datapoint", "changes.datapoint"),
                            ("col-message", "errors.message"),
                            ("col-time", "changes.time"),
                        ]>
                            {rows}
                        </ui_kit::pages::ScrollTable>
                    }
                    .into_any()
                }
            }}
        </ui_kit::pages::ProblemsPage>
    }
}
