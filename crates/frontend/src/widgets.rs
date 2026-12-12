//! The shared pieces of every page: messages, the datapoint row with its actions and its editor,
//! and the help of a datapoint with the links of its text.

use crate::format::{
    Shown, date_time, datapoint_label, failure_text, number_plain, range_text, reading_parts, reading_text, unit_href,
    value_text,
};
use crate::state::{DatapointAnswer, Failure, WriteAnswer, cached_at, offline_target, read, read_failure, t, tf, unsupported, url, write};
use catalogue::levels::write_level;
use catalogue::{Catalogue, DataType, Datapoint, Reading, Refusal, Unit, UnitKind, validate};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::Value;
use std::sync::Arc;
use ui_kit::actions::{ActionButton, Symbol};
use ui_kit::editors::{ChoiceField, NumberField, SwitchField};
use ui_kit::popover::Popover;
use ui_kit::view::{Level, level, set_level};
use wasm_bindgen::JsCast;

/// The display level of ui-kit that may change a datapoint of this level class.
pub fn kit_level(level: catalogue::levels::Level) -> Level {
    match level {
        catalogue::levels::Level::Beginner => Level::Beginner,
        catalogue::levels::Level::Standard => Level::Standard,
        catalogue::levels::Level::Expert => Level::Expert,
    }
}

/// The level from which the user may change a datapoint of a part; `None` where it is read-only.
pub fn needed_level(unit: Unit, dp: &Datapoint) -> Option<Level> {
    if unit.kind() == catalogue::UnitKind::Circuit && crate::circuit_preferences::role(unit) == ui_kit::view::CircuitRole::Pool {
        match dp.id {
            5801 if crate::circuit_preferences::pool_control(unit) == catalogue::circuit_label::PoolControl::External => return None,
            5801 => return Some(Level::Beginner),
            5802 | 5803 => return Some(Level::Standard),
            _ => {}
        }
    }
    write_level(unit, dp).map(kit_level)
}

fn unit_setting_level(unit: Unit, dp: &Datapoint) -> Option<Level> {
    needed_level(unit, dp).or_else(|| {
        // An externally controlled pool's setpoint is still a setting on its expert unit page.
        (unit.kind() == catalogue::UnitKind::Circuit && dp.id == 5801 && dp.writable())
            .then_some(Level::Expert)
    })
}

/// A failed call: the sentence for the user, the technical detail below it.
#[component]
pub fn ErrorBox(failure: Failure, #[prop(optional)] write_failure: bool) -> impl IntoView {
    let shared = !write_failure && failure.is_connection_loss() && crate::state::session().is_some();
    let detail = failure.detail();
    move || {
        if shared && offline_target().is_some() {
            return view! { <span class="unavailable" data-state="unavailable">{t("value.no_reading")}</span> }.into_any();
        }
        view! {
            <div class="message error" role="alert">
                <p>{failure_text(&failure)}</p>
                {(!detail.is_empty()).then(|| view! { <details>
                    <summary>{move || t("error.details")}</summary>
                    <p class="detail">{detail.clone()}</p>
                </details> })}
            </div>
        }.into_any()
    }
}

#[component]
pub fn ReadingDiagnostic(state: &'static str, message: String, #[prop(optional)] detail: String) -> impl IntoView {
    let anchor = NodeRef::<leptos::html::Button>::new();
    let open = RwSignal::new(false);
    let pinned = RwSignal::new(false);
    let hovering = RwSignal::new(false);
    let dismissing = RwSignal::new(false);
    let dismiss = Callback::new(move |()| {
        dismissing.set(true);
        open.set(false);
        pinned.set(false);
        request_animation_frame(move || { let _ = dismissing.try_set(false); });
    });
    let label = Signal::derive(|| t("error.details"));
    view! {
        <span class="reading-diagnostic"
            on:pointerenter=move |_| { hovering.set(true); open.set(true); }
            on:pointerleave=move |_| {
                hovering.set(false);
                set_timeout(move || {
                    if hovering.try_get_untracked() == Some(false) && pinned.try_get_untracked() == Some(false) {
                        let focused = anchor.try_get_untracked().flatten().is_some_and(|marker| marker.matches(":focus-visible").unwrap_or(false));
                        if !focused { let _ = open.try_set(false); }
                    }
                }, std::time::Duration::from_millis(180));
            }>
            <button type="button" class="reading-diagnostic-marker" data-state=state data-reading-diagnostic=state
                node_ref=anchor aria-label=move || label.get() aria-expanded=move || open.get().to_string()
                on:focus=move |_| { if !dismissing.get_untracked() { open.set(true); } }
                on:blur=move |_| { if !hovering.get_untracked() && !pinned.get_untracked() { open.set(false); } }
                on:click=move |_| {
                    if pinned.get_untracked() { dismiss.run(()); }
                    else { pinned.set(true); open.set(true); }
                } />
            <Popover anchor=anchor open=open.into() on_dismiss=dismiss label=label closable=Signal::derive(|| true) top_layer=true>
                <p>{message}</p>
                {(!detail.is_empty()).then(|| view! { <p class="detail">{detail}</p> })}
            </Popover>
        </span>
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

/// The JSON value the user typed or chose, before validation: a number with either minus sign and
/// either decimal mark.
fn draft_value(dp: &Datapoint, draft: &str, checked: bool) -> Value {
    match dp.data_type {
        DataType::Boolean => Value::Bool(checked),
        _ => match i18n::parse_number(draft) {
            Some(n) if dp.data_type == DataType::Integer && n.fract() == 0.0 => Value::from(n as i64),
            Some(n) => Value::from(n),
            None => Value::String(draft.to_owned()),
        },
    }
}

/// The text of a value in its input: a number as the language writes it, without a thousands separator.
/// An integer datapoint that the device answers with `false` or `true` stands as 0 or 1, so a select
/// shows the option of that number and Save compares a number with the device.
fn draft_text(dp: &Datapoint, value: &Value) -> String {
    let number = if dp.data_type == DataType::Integer { as_number(value) } else { value.as_f64() };
    match (number, value.as_bool()) {
        (Some(n), _) if dp.labels.is_none() => {
            let decimals = if dp.data_type == DataType::Integer { 0 } else { n.to_string().split_once('.').map_or(1, |(_, f)| f.len().clamp(1, 4)) };
            number_plain(n, decimals)
        }
        (Some(n), _) => (n as i64).to_string(),
        (None, Some(b)) => b.to_string(),
        _ => value.to_string(),
    }
}

/// A value as a number, `true` as 1 and `false` as 0, so a switch compares with a device that
/// answers a boolean as a number.
fn as_number(value: &Value) -> Option<f64> {
    value.as_f64().or_else(|| value.as_bool().map(|b| if b { 1.0 } else { 0.0 }))
}

/// Whether the value of an editor is the value the device holds: equal numbers are equal however
/// they are written (21, 21.0, 21,00).
fn same_value(a: &Value, b: &Value) -> bool {
    match (as_number(a), as_number(b)) {
        (Some(x), Some(y)) => (x - y).abs() < 1e-9,
        _ => a == b,
    }
}

/// The widget that fits the type: a number input with range and unit, a select for an enum, a
/// switch for a boolean; saving asks for confirmation, writes and reads back. Save waits while the
/// value of the widget is the value the device holds, so no write sets a value to itself. The
/// editor puts the focus into its field when it opens. `engaged` follows whether its popover
/// stands open, with a refusal, a question, a running write or its answer.
#[component]
pub fn Editor(
    unit: Unit,
    dp: &'static Datapoint,
    current: RwSignal<Option<Result<DatapointAnswer, Failure>>>,
    written: RwSignal<u32>,
    #[prop(optional)] engaged: Option<RwSignal<bool>>,
) -> impl IntoView {
    let draft = RwSignal::new(String::new());
    let checked = RwSignal::new(false);
    let dirty = RwSignal::new(false);
    let pending = RwSignal::new(None::<Value>);
    let refusal = RwSignal::new(None::<Refusal>);
    let busy = RwSignal::new(false);
    let outcome = RwSignal::new(None::<Result<WriteAnswer, Failure>>);
    let save_button = NodeRef::<leptos::html::Button>::new();
    // every message of the editor stands in one popover at the button, so no row moves
    let open = Signal::derive(move || refusal.get().is_some() || pending.get().is_some() || busy.get() || outcome.get().is_some());
    let closable = Signal::derive(move || pending.get().is_none() && !busy.get());
    if let Some(engaged) = engaged {
        Effect::new(move |_| engaged.set(open.get()));
    }
    let dismiss = Callback::new(move |_: ()| {
        if pending.get_untracked().is_some() {
            pending.set(None);
        } else if !busy.get_untracked() {
            refusal.set(None);
            outcome.set(None);
        }
    });
    let control_id = format!("edit-{}-{}", unit.key().replace('/', "-"), dp.id);
    let label = Signal::derive(move || datapoint_label(unit, dp));
    let edited = Callback::new(move |_: ()| {
        dirty.set(true);
        refusal.set(None);
    });

    Effect::new(move |_| {
        // the text of the input follows the language until the user types
        crate::state::lang();
        if dirty.get_untracked() {
            return;
        }
        if let Some(Ok(answer)) = current.get() {
            if let Reading::Value { value, .. } = &answer.reading {
                draft.set(draft_text(dp, value));
                checked.set(value.as_bool().unwrap_or(false));
            }
        }
    });

    // unknown while the device has not answered: Save stays usable, the write reads back
    let unchanged = move || match current.get() {
        Some(Ok(answer)) => match &answer.reading {
            Reading::Value { value, .. } => same_value(&draft_value(dp, &draft.get(), checked.get()), value),
            _ => false,
        },
        _ => false,
    };

    let save = move |_| {
        if offline_target().is_some() { return }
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
        if offline_target().is_some() { return }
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
                // the last change that «Verlauf» names is read again
                let _ = written.try_update(|n| *n += 1);
            }
            let _ = outcome.try_set(Some(result));
            let _ = busy.try_set(false);
        });
    };

    let control = match (dp.data_type, dp.labels.is_some()) {
        (DataType::Boolean, _) => {
            let text = Signal::derive(move || crate::format::boolean_text(dp, checked.get()));
            view! { <SwitchField id=control_id.clone() label=label checked=checked text=text on_edit=edited /> }.into_any()
        }
        (_, true) => {
            let options = dp.options().into_iter().map(|(key, _)| (key.to_string(), Signal::derive(move || crate::format::option_label(dp, key)))).collect::<Vec<_>>();
            view! { <ChoiceField id=control_id.clone() label=label draft=draft options=options on_edit=edited /> }.into_any()
        }
        _ => view! { <NumberField id=control_id.clone() label=label draft=draft unit=crate::format::unit_label(dp.unit.as_deref()) on_edit=edited /> }.into_any(),
    };

    let from_text = move || match current.get() {
        Some(Ok(answer)) => reading_text(dp, &answer.reading).0,
        _ => t("value.unknown"),
    };

    // the editor opens on a request of the user («Bearbeiten», a help link, an address with the
    // row): its field takes the focus once it stands
    let field_id = control_id.clone();
    Effect::new(move |_| {
        let id = field_id.clone();
        request_animation_frame(move || focus_element(&id));
    });

    view! {
        <div class="editor">
            {control}
            <button type="button" class="save" node_ref=save_button on:click=save disabled=move || offline_target().is_some() || busy.get() || unchanged()>
                {move || t("edit.save")}
            </button>
            <Popover anchor=save_button open=open on_dismiss=dismiss label=label closable=closable explicit_dismiss=write_feedback_needs_dismissal(refusal, outcome)>
                {move || refusal.get().map(|r| view! { <p class="message error" role="alert">{refusal_text(&r)}</p> })}
                {move || {
                    pending
                        .get()
                        .map(|value| {
                            let to = value_text(dp, &value);
                            let question = tf(
                                "edit.confirm_question",
                                &[("name", datapoint_label(unit, dp)), ("from", from_text()), ("to", to)],
                            );
                            let label = question.clone();
                            view! {
                                <div class="confirm" role="alertdialog" aria-label=label aria-live="assertive">
                                    <p>{question}</p>
                                    <button type="button" class="primary" data-popover-focus="true" on:click=confirm disabled=move || offline_target().is_some()>{t("edit.confirm")}</button>
                                    <button type="button" on:click=move |_| pending.set(None)>{t("edit.cancel")}</button>
                                </div>
                            }
                        })
                }}
                {move || busy.get().then(|| view! { <p class="message info" role="status">{t("edit.writing")}</p> })}
                {move || outcome.get().map(|result| view! { <WriteResult dp=dp result=result /> })}
            </Popover>
        </div>
    }
}

/// Keep refusals, deviations and recording problems readable until corrected, retried or dismissed.
pub(crate) fn write_feedback_needs_dismissal(
    refusal: RwSignal<Option<Refusal>>,
    outcome: RwSignal<Option<Result<WriteAnswer, Failure>>>,
) -> Signal<bool> {
    Signal::derive(move || refusal.with(Option::is_some) || outcome.with(|result| match result {
        Some(Err(_)) => true,
        Some(Ok(answer)) => !answer.confirmed || answer.reading.is_none() || answer.change_log_failed || answer.change_log_unavailable,
        None => false,
    }))
}

/// The answer to a write: the value the device confirmed, the other value it reports, the failed
/// read-back, or why the write failed. `signed` writes a number with its sign, as a shift reads.
#[component]
pub fn WriteResult(dp: &'static Datapoint, result: Result<WriteAnswer, Failure>, #[prop(optional)] signed: bool) -> impl IntoView {
    let text_of = move |reading: &Reading| match reading.number().filter(|_| signed) {
        Some(value) => crate::format::signed_text(dp, value),
        None => reading_text(dp, reading).0,
    };
    let answer = match result {
        Ok(answer) => answer,
        Err(failure) => return view! { <ErrorBox failure=failure write_failure=true /> }.into_any(),
    };
    let (class, text) = match (&answer.reading, &answer.readback_error) {
        (Some(reading), _) if answer.confirmed => ("write-outcome message success", tf("edit.confirmed", &[("value", text_of(reading))])),
        (Some(reading), _) => ("write-outcome message warning", tf("edit.differs", &[("value", text_of(reading))])),
        (None, Some(error)) => ("write-outcome message warning", tf("edit.readback_failed", &[("reason", failure_text(&Failure::from(error.clone())))])),
        (None, None) => ("write-outcome message warning", t("edit.readback_failed_plain")),
    };
    let audit = if answer.change_log_failed {
        Some("edit.change_log_failed")
    } else if answer.change_log_unavailable {
        Some("changes.no_database")
    } else {
        None
    };
    view! {
        <p class=class role="status">{text}</p>
        {audit.map(|key| view! { <p class="write-audit message warning" role="status">{t(key)}</p> })}
    }.into_any()
}

/// The cells of a value: number and unit each in a column of their own, a text across both.
fn reading_cells(shown: Shown) -> AnyView {
    match shown {
        Shown::Number { number, unit } => view! {
            <span class="num">{number}</span>
            {(!unit.is_empty()).then(|| view! { " " <span class="unit">{unit}</span> })}
        }
        .into_any(),
        Shown::Text(text) => view! { <span class="text">{text}</span> }.into_any(),
    }
}

/// The time the original reading was taken, in the user's local time.
#[component]
pub fn ReadTime(at: f64) -> impl IntoView {
    let iso: String = js_sys::Date::new(&wasm_bindgen::JsValue::from_f64(at * 1000.0)).to_iso_string().into();
    view! { <time class="read-at" datetime=iso>{move || tf("value.last_read", &[("time", date_time(at))])}</time> }
}

pub(crate) fn read_time(path: &str) -> Option<AnyView> {
    let at = crate::state::cached_path_at(path).or_else(|| offline_target().and_then(|_| crate::state::last_path_at(path)))?;
    Some(view! { <ReadTime at=at /> }.into_any())
}

#[derive(Clone)]
struct ReadingProblem {
    state: &'static str,
    message: String,
    detail: String,
}

impl ReadingProblem {
    fn failure(failure: &Failure) -> Self {
        Self { state: "error", message: failure_text(failure), detail: failure.detail() }
    }

    fn render(self) -> AnyView {
        view! { <ReadingDiagnostic state=self.state message=self.message detail=self.detail /> }.into_any()
    }
}

#[component]
fn StaleReading(dp: &'static Datapoint, answer: DatapointAnswer, at: f64, problem: Option<ReadingProblem>) -> impl IntoView {
    let parts = reading_parts(dp, &answer.reading);
    let problem = problem.or_else(|| (!parts.notes.is_empty()).then(|| ReadingProblem {
        state: parts.state, message: parts.notes.join("\n"), detail: String::new(),
    }));
    let diagnosed = problem.is_some();
    view! {
        {problem.map(ReadingProblem::render)}
        <span class="reading" class:diagnosed=diagnosed data-state="stale">{reading_cells(parts.shown)}</span>
        <ReadTime at=at />
        {diagnosed.then(|| {
            let now = RwSignal::new(crate::format::now_seconds());
            if let Ok(timer) = set_interval_with_handle(move || { let _ = now.try_set(crate::format::now_seconds()); }, std::time::Duration::from_secs(30)) {
                on_cleanup(move || timer.clear());
            }
            view! {
                <span class="age">{move || crate::format::age_text(now.get() - at)}</span>
            }
        })}
    }
}

fn device_reading(unit: Unit, dp: &'static Datapoint, reading: &Reading) -> AnyView {
    let parts = reading_parts(dp, reading);
    if !matches!(reading, Reading::Value { .. }) {
        let (message, state) = reading_text(dp, reading);
        let problem = ReadingProblem { state, message, detail: String::new() };
        if let Some((answer, at)) = crate::state::last_valid(unit, dp.id) {
            return view! { <StaleReading dp=dp answer=answer at=at problem=Some(problem) /> }.into_any();
        }
        return problem.render();
    }
    let problem = (!parts.notes.is_empty()).then(|| ReadingProblem {
        state: parts.state, message: parts.notes.join("\n"), detail: String::new(),
    });
    let diagnosed = problem.is_some();
    view! {
        {problem.map(ReadingProblem::render)}
        <span class="reading" class:diagnosed=diagnosed data-state=parts.state>{reading_cells(parts.shown)}</span>
    }.into_any()
}

/// The key of the help text of a datapoint, `help.<kind of the part>.<number>`, when the German
/// file, which holds every key, has one.
fn help_key(unit: Unit, dp: &Datapoint) -> Option<String> {
    if unit.kind() == UnitKind::Circuit && crate::circuit_preferences::role(unit) == ui_kit::view::CircuitRole::Pool {
        match dp.id {
            1001 => {
                use catalogue::circuit_label::PoolControl;
                let key = match crate::circuit_preferences::pool_control(unit) {
                    PoolControl::Internal => "help.pool_flow_internal",
                    PoolControl::External => "help.pool_flow_external",
                    PoolControl::Auto => "help.pool_flow",
                };
                return Some(key.to_owned());
            }
            1002 => return Some("help.pool_return".to_owned()),
            _ => {}
        }
    }
    let kind = match unit.kind() {
        UnitKind::Controller => "controller",
        UnitKind::Circuit => "circuit",
        UnitKind::HeatingBuffer => "heating_buffer",
        UnitKind::HotWater => "hot_water",
        UnitKind::CoolingBuffer => "cooling_buffer",
        UnitKind::Circulation => "circulation",
        UnitKind::HeatPump => "heat_pump",
    };
    let key = format!("help.{kind}.{}", dp.id);
    i18n::table(i18n::Lang::De).contains_key(&key).then_some(key)
}

/// Puts the focus on the element with this id; without it nothing happens.
fn focus_element(id: &str) {
    let element = web_sys::window().and_then(|w| w.document()).and_then(|d| d.get_element_by_id(id)).and_then(|e| e.dyn_into::<web_sys::HtmlElement>().ok());
    if let Some(element) = element {
        let _ = element.focus();
    }
}

/// Scrolls the row of a datapoint (`dp-<id>`) into view, marks it for two seconds
/// (`data-revealed`) and opens its editor with the focus in its field; below the level of the
/// setting it offers the level switch instead. Without the row nothing happens.
pub fn reveal_datapoint(id: u32) {
    reveal(format!("dp-{id}"));
}

/// Scrolls the element with this id into view and marks it for two seconds (`data-revealed`).
/// Where it holds an open editor, the field of the editor takes the focus; where it holds a closed
/// one, its button «Bearbeiten» opens it, and the editor takes the focus as it opens, or, below
/// the level of the setting, the level switch does. Without the element nothing happens.
pub fn reveal(element_id: String) {
    request_animation_frame(move || {
        let Some(document) = web_sys::window().and_then(|w| w.document()) else { return };
        let Some(row) = document.get_element_by_id(&element_id) else { return };
        row.scroll_into_view();
        let _ = row.set_attribute("data-revealed", "true");
        let find = |selector: &str| row.query_selector(selector).ok().flatten().and_then(|e| e.dyn_into::<web_sys::HtmlElement>().ok());
        match (find(".editor input, .editor select"), find("button[data-action=\"edit\"]")) {
            (Some(field), _) => {
                let _ = field.focus();
            }
            // a second press would close what the first opened
            (None, Some(edit)) if edit.get_attribute("aria-expanded").as_deref() != Some("true") => edit.click(),
            _ => {}
        }
        gloo_timers::callback::Timeout::new(2000, move || {
            let _ = row.remove_attribute("data-revealed");
        })
        .forget();
    });
}

/// The caption and the route of a page a help text names with `[[page:<name>]]` (`i18n::HELP_PAGES`).
fn help_page(name: &str) -> (&'static str, &'static str) {
    match name {
        "temperature" => ("shift.title", "temperature"),
        "energy" => ("nav.energy", "energy"),
        "changes" => ("nav.changes", "changes"),
        "errors" => ("nav.errors", "errors"),
        "system" => ("nav.system", "system"),
        "settings" => ("operating.title", crate::operating::SETTINGS_ALL),
        _ => ("nav.overview", ""),
    }
}

/// The links of the help texts of this interface: `[[dp:<number>]]` names a datapoint in the
/// language of the user and leads to its row on the page of `unit`, the part the help belongs to;
/// a datapoint this part does not have, cannot write, or does not offer on this installation
/// (status 416) stands as its name without a link. `[[page:<name>]]` leads to a page; on the help
/// of a circuit the page «Raumtemperatur» opens at that circuit.
pub struct Links {
    pub unit: Option<Unit>,
}

impl ui_kit::help::HelpLinks for Links {
    fn link(&self, kind: &str, value: &str, close: Callback<()>) -> Option<AnyView> {
        // Route changes reveal the target through the destination page's hash effect. Reopen it
        // explicitly when the address already points to it.
        let follow = move |page: String, target: Option<String>| {
            move |ev: leptos::ev::MouseEvent| {
                if ev.ctrl_key() || ev.meta_key() || ev.shift_key() || ev.alt_key() {
                    return;
                }
                close.run(());
                let (Some(window), Some(target)) = (web_sys::window(), target.as_ref()) else { return };
                let location = window.location();
                if location.pathname().is_ok_and(|p| p.trim_end_matches('/') == page.trim_end_matches('/'))
                    && location.hash().is_ok_and(|hash| hash.trim_start_matches('#') == target)
                {
                    reveal(target.clone());
                }
            }
        };
        let unit = self.unit;
        match kind {
            "page" if i18n::HELP_PAGES.contains(&value) => {
                let (label, path) = help_page(value);
                let section = unit.filter(|u| value == "temperature" && u.kind() == UnitKind::Circuit).map(|u| format!("shift-{}", u.key().replace('/', "-")));
                let page = url(path);
                let href = section.as_ref().map_or_else(|| page.clone(), |s| format!("{page}#{s}"));
                let name = value.to_owned();
                Some(view! { <a href=href data-page=name on:click=follow(page, section)>{t(label)}</a> }.into_any())
            }
            "dp" => {
                let id = datapoint_number(value)?;
                let (u, dp) = unit.and_then(|u| Catalogue::embedded().find(u, id).map(|dp| (u, dp)))?;
                if !dp.writable() || unsupported(u, id) {
                    return None;
                }
                let page = unit_href(u);
                let href = format!("{page}#dp-{id}");
                Some(view! { <a href=href data-datapoint=id.to_string() on:click=follow(page, Some(format!("dp-{id}")))>{ui_kit::text::abbreviated(&datapoint_label(u, dp))}</a> }.into_any())
            }
            _ => None,
        }
    }

    /// A datapoint of this part that has no link (read only, or not offered here) keeps its name;
    /// every other token stays as written.
    fn text(&self, kind: &str, value: &str) -> Option<String> {
        let id = (kind == "dp").then(|| datapoint_number(value)).flatten()?;
        self.unit.and_then(|unit| Catalogue::embedded().find(unit, id).map(|dp| datapoint_label(unit, dp)))
    }
}

/// The number of a `[[dp:<number>]]` token: digits only, as the help texts write it.
fn datapoint_number(value: &str) -> Option<u32> {
    (!value.is_empty() && value.bytes().all(|b| b.is_ascii_digit())).then(|| value.parse().ok()).flatten()
}

/// The (i) button of a name and the popover with the name and the help text of `key` in the
/// language of the user; `unit` is the part whose datapoints the links of the text name. At the
/// level «Einsteiger» the help shows its first paragraph and «Mehr dazu». The help of a writable
/// datapoint `dp` says how it is changed and from which level; at «Profi» it also names its
/// number and type.
#[component]
pub fn Help(
    text_key: String,
    name: Signal<String>,
    #[prop(optional)] unit: Option<Unit>,
    #[prop(optional)] dp: Option<&'static Datapoint>,
    #[prop(optional)] change_level: Option<Signal<Option<Level>>>,
    #[prop(optional_no_strip)] caption: Option<ui_kit::help::HelpCaption>,
) -> impl IntoView {
    let text = Signal::derive(move || t(&text_key));
    let brief = Signal::derive(move || level() == Level::Beginner);
    let needed = unit.zip(dp).and_then(|(unit, dp)| needed_level(unit, dp));
    let facts = Signal::derive(move || {
        let change = change_level.map_or(needed, |setting| setting.get())
            .map(|needed| tf("row.help_edit", &[("level", needed.name())]));
        let register = dp.filter(|dp| dp.name != name.get())
            .map(|dp| tf("help.register_name", &[("name", dp.name.clone())]));
        let operator = unit.zip(dp).filter(|(unit, point)| *unit == Unit::Controller && [2052, 2053].contains(&point.id))
            .and_then(|_| crate::status::operator_notice());
        let expert = match (level(), dp) {
            (Level::Expert, Some(dp)) => Some(tf("help.expert_facts", &[("id", dp.id.to_string()), ("type", format!("{:?}", dp.data_type))])),
            _ => None,
        };
        change.into_iter().chain(register).chain(expert).chain(operator).collect::<Vec<_>>()
    });
    let links: Arc<dyn ui_kit::help::HelpLinks> = Arc::new(Links { unit });
    view! { <ui_kit::help::Help name=name text=text links=links brief=brief facts=facts caption=caption /> }
}

pub fn editable_datapoint_name(unit: Option<Unit>, id: u32) -> AnyView {
    let Some((unit, dp)) = unit.and_then(|unit| Catalogue::embedded().find(unit, id).map(|dp| (unit, dp))) else {
        return ui_kit::text::table_label(&id.to_string());
    };
    let value = Signal::derive(move || datapoint_label(unit, dp));
    let label_key = catalogue::graphs::Series::new(unit, id).key();
    view! { <ui_kit::board::EditableLabel value=value label_key=label_key /> }.into_any()
}

/// What «Bearbeiten» of a setting the current level does not change shows at the button: the
/// level that changes it, and the button that switches to that level.
#[component]
fn LevelNote(needed: Level, on_switch: Callback<()>) -> impl IntoView {
    view! {
        <p class="level-note">{move || tf("ui.level.write_needs", &[("level", needed.name())])}</p>
        <button type="button" class="primary" data-popover-focus="true" on:click=move |_| on_switch.run(())>
            {move || tf("ui.level.switch_to", &[("level", needed.name())])}
        </button>
    }
}

/// One datapoint: name and number, value or state, and documented range. A writable datapoint has
/// two small actions beside its value: «Bearbeiten» (`data-action="edit"`) opens the editor under
/// the value, or, below the level that changes it, a note with the level switch, which switches
/// and opens the editor; «Verlauf» (`data-action="history"`) leads to its change log. At «Profi»
/// the name is followed by the numeric datapoint identifier.
#[component]
pub fn DatapointRow(
    unit: Unit,
    dp: &'static Datapoint,
    refresh: ReadSignal<u32>,
    latest: RwSignal<Option<crate::state::ChangesAnswer>>,
    written: RwSignal<u32>,
) -> impl IntoView {
    let current = RwSignal::new(None::<Result<DatapointAnswer, Failure>>);
    let read_failed_at = RwSignal::new(None::<f64>);
    Effect::new(move |_| {
        let requested = refresh.get();
        spawn_local(async move {
            let result = read(unit, dp.id).await;
            if refresh.try_get_untracked() == Some(requested) {
                read_failed_at.set(result.is_err().then(crate::format::now_seconds));
                let _ = current.try_set(Some(result));
            }
        });
    });
    let expert = move || level() == Level::Expert;
    let live_reading = Memo::new(move |_| {
        if offline_target().is_some() { return None; }
        if let Some(at) = read_failed_at.get() && crate::live::round().is_none_or(|round| round as f64 <= at) { return None; }
        crate::live::reading(unit, dp.id)
    });
    let value = move || {
        if let Some(reading) = live_reading.get() { return device_reading(unit, dp, &reading); }
        let direct = current.get();
        match direct {
        None => view! { <span class="loading" data-state="loading">{t("value.loading")}</span> }.into_any(),
        Some(Ok(answer)) => {
            let offline = offline_target().is_some();
            if (offline || cached_at(unit, dp.id).is_some()) && let Some((last, at)) = crate::state::last_valid(unit, dp.id) {
                let problem = read_failure(unit, dp.id).filter(|_| !offline).map(|(failure, _)| ReadingProblem::failure(&failure));
                return view! { <StaleReading dp=dp answer=last at=at problem=problem /> }.into_any();
            }
            device_reading(unit, dp, &answer.reading)
        }
        // a read that fails while an earlier one of this datapoint succeeded keeps that value, with its age
        Some(Err(failure)) => match crate::state::last_valid(unit, dp.id) {
            Some((answer, at)) => {
                let problem = (!failure.is_connection_loss() || offline_target().is_none()).then(|| ReadingProblem::failure(&failure));
                view! { <StaleReading dp=dp answer=answer at=at problem=problem /> }.into_any()
            }
            None if failure.is_connection_loss() && offline_target().is_some() => view! { <ErrorBox failure=failure /> }.into_any(),
            None => ReadingProblem::failure(&failure).render(),
        },
        }
    };
    let needed = Memo::new(move |_| unit_setting_level(unit, dp));
    let offered = Memo::new(move |_| {
        let answer = current.get();
        live_reading.with(Option::is_some) || (!unsupported(unit, dp.id)
            && !matches!(answer, Some(Err(failure)) if failure.code() == "device_not_available"))
    });
    // whether the current level changes the datapoint; the editor stands while the user keeps it open
    let allowed = Memo::new(move |_| offered.get() && needed.get().is_some_and(|needed| level() >= needed));
    let editing = RwSignal::new(false);
    let asking = RwSignal::new(false);
    // the editor stays open while its question waits or its write runs
    let engaged = RwSignal::new(false);
    Effect::new(move |_| {
        if offline_target().is_some() {
            asking.set(false);
            if !engaged.get() { editing.set(false); }
        } else if allowed.get() {
            asking.set(false);
        } else {
            editing.set(false);
        }
    });
    let actions = move || {
        let needed = needed.get().filter(|_| offered.get())?;
        let button = NodeRef::<leptos::html::Button>::new();
        let name = Signal::derive(move || datapoint_label(unit, dp));
        let label = Signal::derive(move || tf("row.edit", &[("name", datapoint_label(unit, dp))]));
        let tip = Signal::derive(move || if allowed.get() { t("row.edit_tip") } else { tf("ui.level.write_needs", &[("level", needed.name())]) });
        let expanded = Signal::derive(move || if allowed.get() { editing.get() } else { asking.get() });
        let edit = Callback::new(move |_: ()| {
            if allowed.get_untracked() {
                if !(editing.get_untracked() && engaged.get_untracked()) {
                    editing.update(|open| *open = !*open);
                }
            } else {
                asking.update(|open| *open = !*open);
            }
        });
        // the level changes only on this explicit choice, never by «Bearbeiten» alone
        let switch = Callback::new(move |_: ()| {
            asking.set(false);
            set_level(needed);
            editing.set(true);
        });
        Some(view! {
            <span class="row-actions">
                <ActionButton symbol=Symbol::Pencil action="edit" label=label tip=tip expanded=expanded on_click=edit anchor=button disabled=Signal::derive(|| offline_target().is_some()) />
                <crate::changes::LastChange unit=unit datapoint=dp.id latest=latest />
            </span>
            <Popover anchor=button open=asking.into() on_dismiss=Callback::new(move |_: ()| asking.set(false)) label=name closable=Signal::derive(|| true)>
                <LevelNote needed=needed on_switch=switch />
            </Popover>
        })
    };
    let hash = leptos_router::hooks::use_location().hash;
    let anchor = format!("#dp-{}", dp.id);
    let supported = Memo::new(move |_| {
        crate::live::round();
        let direct = current.get();
        let live = live_reading.get();
        if live.is_none() && let Some(Err(failure)) = &direct { return failure.code() != "device_not_available"; }
        let reading = live.as_ref().or_else(|| direct.as_ref().and_then(|answer| answer.as_ref().ok()).map(|answer| &answer.reading));
        !crate::status::uninstalled_datapoint(unit, dp.id, reading)
            && (expert() || hash.get() == anchor || !crate::status::inactive_datapoint(unit, dp.id))
    });
    let change_level = Signal::derive(move || needed.get().filter(|_| offered.get()));
    move || {
        supported.get().then(|| {
            let name = Signal::derive(move || datapoint_label(unit, dp));
            let number = Signal::derive(move || expert().then_some(dp.id));
            let render = move |trigger| ui_kit::text::editable_datapoint_label(
                name, number, trigger, catalogue::graphs::Series::new(unit, dp.id).key());
            let caption = Callback::new(move |trigger| render(Some(trigger)));
            view! {
                // `dp-<id>`: the address a link of a help text leads to (`reveal_datapoint`)
                <tr
                    id=format!("dp-{}", dp.id)
                    data-datapoint=dp.id.to_string()
                    data-access=if dp.writable() { "rw" } else { "r" }
                    data-editable=move || needed.get().map(|_| allowed.get().to_string())
                >
                    <th scope="row">
                        <span class="point-label">
                            {match help_key(unit, dp) {
                                Some(text_key) => view! { <Help text_key=text_key name=name unit=unit dp=dp change_level=change_level caption=Some(caption) /> }.into_any(),
                                None => render(None),
                            }}
                        </span>
                    </th>
                    <td class="value">
                        <div class="value-line">{value}{actions()}</div>
                        <Show when=move || editing.get() && allowed.get()>
                            <Editor unit=unit dp=dp current=current written=written engaged=engaged />
                        </Show>
                    </td>
                    <td class="range">{move || range_text(dp)}</td>
                </tr>
            }
        })
    }
}
