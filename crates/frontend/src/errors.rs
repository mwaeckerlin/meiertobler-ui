//! The page «Fehler»: every datapoint the SmartGuard did not answer at its last read, with the reason.

use crate::format::{date_time, failure_text, unit_name};
use crate::state::{ErrorBody, Failure, get};
use crate::widgets::ErrorBox;
use catalogue::Unit;
use leptos::attr::{any_attribute::IntoAnyAttribute, custom::custom_attribute};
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
    let answer = ui_kit::live::watch_seeded(crate::state::cached::<ProblemsAnswer>("/api/problems").map(Ok), move || { let _ = updates.get(); }, |initial| {
        get::<ProblemsAnswer>(if initial { "/api/problems" } else { "/api/problems?renew=false" })
    });
    let body = ui_kit::pages::request_view(answer, "value.loading",
        |failure| view! { <ErrorBox failure=failure /> }.into_any(),
        |a| {
            let empty = a.problems.is_empty();
            let rows = a
                .problems
                .into_iter()
                .map(|p| {
                    let unit = Unit::parse(&p.unit);
                    let part = unit.map(unit_name).unwrap_or_else(|| p.unit.clone());
                    let name = crate::widgets::editable_datapoint_name(unit, p.id);
                    let message = failure_text(&Failure::from(ErrorBody { code: p.code.clone(), message: String::new(), params: p.params.clone() }));
                    view! {
                        <ui_kit::pages::TableRow attributes=vec![
                            custom_attribute("data-unit", p.unit.clone()).into_any_attr(),
                            custom_attribute("data-datapoint", p.id.to_string()).into_any_attr(),
                            custom_attribute("data-code", p.code.clone()).into_any_attr(),
                        ]>
                            <ui_kit::pages::ProblemCells name=name part=(part,"changes.unit") id=p.id.to_string()
                                message=message time=date_time(p.at) time_label="changes.time" />
                        </ui_kit::pages::TableRow>
                    }
                })
                .collect_view();
            view! {
                <ui_kit::pages::ProblemsTable empty=empty columns=ui_kit::pages::problem_columns(&[
                    ("col-part", "changes.unit"),
                    ("col-datapoint", "changes.datapoint"),
                ], "changes.time")>
                    {rows}
                </ui_kit::pages::ProblemsTable>
            }
            .into_any()
        },
    );
    view! { <ui_kit::pages::ProblemsPage>{body}</ui_kit::pages::ProblemsPage> }
}
