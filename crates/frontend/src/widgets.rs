//! The shared pieces of every page: messages, the datapoint row with its actions and its editor,
//! and the help of a datapoint with the links of its text.

use crate::format::{
    Shown, datapoint_label, failure_text, number_plain, range_text, reading_parts, reading_text, unit_href,
    value_text,
};
use crate::state::{DatapointAnswer, Failure, WriteAnswer, cached_at, last_known, offline_target, read, read_failure, refresh_reading, t, tf, unsupported, url, write};
use catalogue::levels::write_level;
use catalogue::{Catalogue, DataType, Datapoint, Reading, Refusal, Unit, UnitKind, validate};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::Value;
use std::sync::Arc;
use ui_kit::control::{LevelledEditState, LevelledValueCell};
use ui_kit::editors::{ChoiceField, NumberField, SwitchField, WriteEditor, WriteFlow};
use ui_kit::feedback::{HelpLink, HelpTarget, LoadingReading, ReadBack, ReadingCells, ReadingTime, ReadingValue, StaleReadingValue, UnavailableReading, WriteReadBack};
use ui_kit::view::{Level, level};

pub use ui_kit::editors::reveal;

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
    if unit.kind() == catalogue::UnitKind::Circuit && crate::circuit_preferences::role(unit) == crate::circuit_preferences::CircuitRole::Pool {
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
            return view! { <UnavailableReading text=t("value.no_reading") /> }.into_any();
        }
        let failure = failure.clone();
        view! {
            <ui_kit::pages::ErrorMessage text=Signal::derive(move || failure_text(&failure))
                detail_label=Signal::derive(|| t("error.details")) detail=detail.clone() />
        }.into_any()
    }
}

pub use ui_kit::reading::ReadingDiagnostic;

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
    reading: Signal<Option<Reading>>,
    on_readback: Callback<()>,
    written: RwSignal<u32>,
    #[prop(optional)] engaged: Option<RwSignal<bool>>,
) -> impl IntoView {
    let draft = RwSignal::new(String::new());
    let checked = RwSignal::new(false);
    let dirty = RwSignal::new(false);
    let flow = WriteFlow::<Refusal, Result<WriteAnswer, Failure>>::default();
    let refusal = flow.refusal;
    let outcome = flow.outcome;
    let control_id = format!("edit-{}-{}", unit.key().replace('/', "-"), dp.id);
    let label = Signal::derive(move || datapoint_label(unit, dp));
    let edited = Callback::new(move |_: ()| {
        dirty.set(true);
        refusal.set(None);
    });

    Effect::new(move |_| {
        // the text of the input follows the language until the user types
        crate::state::lang();
        if !dirty.get() && let Some(Reading::Value { value, .. }) = reading.get() {
            draft.set(draft_text(dp, &value));
            checked.set(value.as_bool().unwrap_or(false));
        }
    });

    // unknown while the device has not answered: Save stays usable, the write reads back
    let unchanged = Signal::derive(move || match reading.get() {
        Some(Reading::Value { value, .. }) => same_value(&draft_value(dp, &draft.get(), checked.get()), &value),
        _ => false,
    });

    let save = Callback::new(move |_: ()| {
        if offline_target().is_some() || cached_at(unit, dp.id).is_some() { return }
        let value = draft_value(dp, &draft.get_untracked(), checked.get_untracked());
        flow.prepare(|| validate(dp, &value));
    });
    let confirm = Callback::new(move |_: ()| {
        if offline_target().is_some() || cached_at(unit, dp.id).is_some() { return }
        let Some(value) = flow.begin() else { return };
        spawn_local(async move {
            let result = write(unit, dp.id, value.clone()).await;
            if let Ok(answer) = &result {
                if answer.reading.is_some() {
                    let _ = on_readback.try_run(());
                    let still_submitted = draft.try_get_untracked().zip(checked.try_get_untracked())
                        .is_some_and(|(draft, checked)| same_value(&draft_value(dp, &draft, checked), &value));
                    if still_submitted { let _ = dirty.try_set(false); }
                }
                // the last change that «Verlauf» names is read again
                let _ = written.try_update(|n| *n += 1);
            }
            flow.finish(result);
        });
    });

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

    let from_text = move || match reading.get() {
        Some(reading) => reading_text(dp, &reading).0,
        _ => t("value.unknown"),
    };

    let question = flow.question(label, from_text, move |value| value_text(dp, value));

    view! {
        <WriteEditor
            field_id=control_id label=label question=question busy=flow.busy.into() unchanged=unchanged
            feedback_visible=flow.feedback_visible() explicit_dismiss=write_feedback_needs_dismissal(refusal, outcome)
            blocked=Signal::derive(move || offline_target().is_some() || cached_at(unit, dp.id).is_some()) engaged=engaged
            on_save=save on_confirm=confirm on_cancel=Callback::new(move |_: ()| flow.cancel())
            on_dismiss_feedback=Callback::new(move |_: ()| flow.dismiss())
            feedback=flow.feedback(refusal_text, move |result| view! { <WriteResult dp=dp result=result /> }.into_any())
        >
            {control}
        </WriteEditor>
    }
}

/// Keep refusals, deviations and recording problems readable until corrected, retried or dismissed.
pub(crate) fn write_feedback_needs_dismissal(
    refusal: RwSignal<Option<Refusal>>,
    outcome: RwSignal<Option<Result<WriteAnswer, Failure>>>,
) -> Signal<bool> {
    ui_kit::editors::write_feedback_needs_dismissal(refusal, outcome, |result| match result {
        Err(_) => true,
        Ok(answer) => !answer.confirmed || answer.reading.is_none() || answer.change_log_failed || answer.change_log_unavailable,
    })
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
    let readback = match (&answer.reading, &answer.readback_error) {
        (Some(reading), _) if answer.confirmed => ReadBack::Confirmed(text_of(reading)),
        (Some(reading), _) => ReadBack::Differs(text_of(reading)),
        (None, error) => ReadBack::Failed(error.as_ref().map(|error| failure_text(&Failure::from(error.clone())))),
    };
    let audit = if answer.change_log_failed {
        Some("edit.change_log_failed")
    } else if answer.change_log_unavailable {
        Some("changes.no_database")
    } else {
        None
    };
    view! { <WriteReadBack result=readback audit=audit.map(t) /> }.into_any()
}

/// The cells of a value: number and unit each in a column of their own, a text across both.
fn reading_cells(shown: Shown) -> AnyView {
    let (text, unit) = match shown {
        Shown::Number { number, unit } => (number, Some(unit)),
        Shown::Text(text) => (text, None),
    };
    view! { <ReadingCells text=text unit=unit /> }.into_any()
}

pub(crate) fn read_time(path: &str) -> Option<AnyView> {
    let at = crate::state::cached_path_at(path).or_else(|| offline_target().and_then(|_| crate::state::last_path_at(path)))?;
    Some(view! { <ReadingTime at=at /> }.into_any())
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

fn stale_reading(dp: &'static Datapoint, answer: DatapointAnswer, at: f64, problem: Option<ReadingProblem>) -> AnyView {
    let parts = reading_parts(dp, &answer.reading);
    let problem = problem.or_else(|| (!parts.notes.is_empty()).then(|| ReadingProblem {
        state: parts.state, message: parts.notes.join("\n"), detail: String::new(),
    }));
    view! {
        <StaleReadingValue at=at diagnostic=problem.map(ReadingProblem::render)>{reading_cells(parts.shown)}</StaleReadingValue>
    }.into_any()
}

fn device_reading(unit: Unit, dp: &'static Datapoint, reading: &Reading) -> AnyView {
    let parts = reading_parts(dp, reading);
    if !matches!(reading, Reading::Value { .. }) {
        let (message, state) = reading_text(dp, reading);
        let problem = ReadingProblem { state, message, detail: String::new() };
        if let Some((answer, at)) = crate::state::last_valid(unit, dp.id) {
            return stale_reading(dp, answer, at, Some(problem));
        }
        return problem.render();
    }
    let problem = (!parts.notes.is_empty()).then(|| ReadingProblem {
        state: parts.state, message: parts.notes.join("\n"), detail: String::new(),
    });
    view! {
        <ReadingValue state=parts.state diagnostic=problem.map(ReadingProblem::render)>{reading_cells(parts.shown)}</ReadingValue>
    }.into_any()
}

/// The key of the help text of a datapoint, `help.<kind of the part>.<number>`, when the German
/// file, which holds every key, has one.
fn help_key(unit: Unit, dp: &Datapoint) -> Option<String> {
    if unit.kind() == UnitKind::Circuit && crate::circuit_preferences::role(unit) == crate::circuit_preferences::CircuitRole::Pool {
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

/// Scrolls the row of a datapoint (`dp-<id>`) into view, marks it for two seconds
/// (`data-revealed`) and opens its editor with the focus in its field; below the level of the
/// setting it offers the level switch instead. Without the row nothing happens.
pub fn reveal_datapoint(id: u32) {
    reveal(format!("dp-{id}"));
}

/// The caption and the route of a page a help text names with `[[page:<name>]]` (`i18n::HELP_PAGES`).
fn help_page(name: &str) -> (&'static str, &'static str) {
    match name {
        "temperature" => ("shift.title", "temperature"),
        "energy" => ("nav.energy", "energy"),
        _ => ui_kit::help::device_help_page(name, crate::operating::SETTINGS_ALL),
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

pub fn page_help_links() -> Arc<dyn ui_kit::help::HelpLinks> {
    Arc::new(Links { unit: None })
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
                Some(view! {
                    <HelpLink href=href target=HelpTarget::Page(value.to_owned()) on_follow=Callback::new(follow(page, section))>{t(label)}</HelpLink>
                }.into_any())
            }
            "dp" => {
                let id = datapoint_number(value)?;
                let (u, dp) = unit.and_then(|u| Catalogue::embedded().find(u, id).map(|dp| (u, dp)))?;
                if !dp.writable() || unsupported(u, id) {
                    return None;
                }
                let page = unit_href(u);
                let href = format!("{page}#dp-{id}");
                Some(view! {
                    <HelpLink href=href target=HelpTarget::Datapoint(id.to_string()) on_follow=Callback::new(follow(page, Some(format!("dp-{id}"))))>
                        {ui_kit::text::abbreviated(&datapoint_label(u, dp))}
                    </HelpLink>
                }.into_any())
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
    let current = RwSignal::new(last_known(unit, dp.id).map(|(answer, _)| Ok(answer)));
    let read_failed_at = RwSignal::new(None::<f64>);
    let reading_pending = RwSignal::new(false);
    Effect::new(move |previous: Option<u32>| {
        let requested = refresh.get();
        let _ = crate::status::round_number();
        let interactive = previous != Some(requested);
        if !interactive && (reading_pending.get_untracked()
            || untrack(|| crate::live::is_fresh(crate::status::interval()) && crate::live::supplies(unit, dp.id))) {
            return requested;
        }
        reading_pending.set(true);
        spawn_local(async move {
            let result = if interactive { read(unit, dp.id).await } else { refresh_reading(unit, dp.id).await };
            if refresh.try_get_untracked() == Some(requested) {
                let _ = reading_pending.try_set(false);
                read_failed_at.set(result.as_ref().is_err_and(|error| !crate::state::awaiting_device_snapshot(error)).then(crate::format::now_seconds));
                let _ = current.try_set(Some(result));
            }
        });
        requested
    });
    let expert = move || level() == Level::Expert;
    let observation = Memo::new(move |_| {
        let direct = current.get().map(|answer| answer.map(|answer| answer.reading));
        if offline_target().is_some() { return (direct, false); }
        let failed_at = read_failed_at.get();
        let round = crate::live::round();
        if failed_at.is_none_or(|failed_at| round.is_some_and(|at| at as f64 > failed_at))
            && let Some(reading) = crate::live::reading(unit, dp.id)
        {
            return (Some(Ok(reading)), true);
        }
        if let Some(failed_at) = failed_at
            && let Some((answer, _)) = last_known(unit, dp.id).filter(|(_, at)| *at > failed_at)
        {
            return (Some(Ok(answer.reading)), true);
        }
        (direct, false)
    });
    let reading = Signal::derive(move || observation.with(|(answer, _)| {
        answer.as_ref().and_then(|answer| answer.as_ref().ok()).cloned()
    }));
    let on_readback = Callback::new(move |()| {
        if let Some((answer, _)) = last_known(unit, dp.id) { let _ = current.try_set(Some(Ok(answer))); }
    });
    let value = move || {
        let (answer, live) = observation.get();
        if offline_target().is_some() {
            let _ = crate::live::round();
            return match crate::state::last_valid(unit, dp.id) {
                Some((answer, at)) => stale_reading(dp, answer, at, None),
                None => view! { <UnavailableReading text=t("value.no_reading") /> }.into_any(),
            };
        }
        match answer {
            None => view! { <LoadingReading text=t("value.loading") /> }.into_any(),
            Some(Err(ref failure)) if crate::state::awaiting_device_snapshot(failure) => view! { <LoadingReading text=t("value.loading") /> }.into_any(),
            Some(Ok(reading)) => {
                if !live && cached_at(unit, dp.id).is_some() && let Some((last, at)) = crate::state::last_valid(unit, dp.id) {
                    let problem = read_failure(unit, dp.id).map(|(failure, _)| ReadingProblem::failure(&failure));
                    return stale_reading(dp, last, at, problem);
                }
                device_reading(unit, dp, &reading)
            }
            Some(Err(failure)) => match crate::state::last_valid(unit, dp.id) {
                Some((answer, at)) => stale_reading(dp, answer, at, Some(ReadingProblem::failure(&failure))),
                None => ReadingProblem::failure(&failure).render(),
            },
        }
    };
    let needed = Memo::new(move |_| unit_setting_level(unit, dp));
    let offered = Memo::new(move |_| {
        let (answer, live) = observation.get();
        live || (!unsupported(unit, dp.id)
            && !matches!(answer, Some(Err(failure)) if failure.code() == "device_not_available"))
    });
    // whether the current level changes the datapoint; the editor stands while the user keeps it open
    let allowed = Memo::new(move |_| offered.get() && needed.get().is_some_and(|needed| level() >= needed));
    let editor_state = LevelledEditState::new(allowed.into(), Signal::derive(|| offline_target().is_some()));
    let hash = leptos_router::hooks::use_location().hash;
    let anchor = format!("#dp-{}", dp.id);
    let supported = Memo::new(move |_| {
        crate::live::round();
        let (answer, _) = observation.get();
        let reading = answer.as_ref().and_then(|answer| answer.as_ref().ok());
        if crate::status::uninstalled_datapoint(unit, dp.id, reading) { return false; }
        if let Some(Err(failure)) = &answer { return failure.code() != "device_not_available"; }
        expert() || hash.get() == anchor || !crate::status::inactive_datapoint(unit, dp.id)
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
                <ui_kit::system::DatapointRow
                    attr:id=format!("dp-{}", dp.id)
                    attr:data-datapoint=dp.id.to_string()
                    attr:data-access=if dp.writable() { "rw" } else { "r" }
                    attr:data-editable=move || needed.get().map(|_| allowed.get().to_string())
                    range=Signal::derive(move || range_text(dp))
                    label=match help_key(unit, dp) {
                        Some(text_key) => view! { <Help text_key=text_key name=name unit=unit dp=dp change_level=change_level caption=Some(caption) /> }.into_any(),
                        None => render(None),
                    }
                >
                    <LevelledValueCell name=name needed=change_level state=editor_state
                        value=ViewFn::from(move || view! { {value} })
                        history=ViewFn::from(move || view! { <crate::changes::LastChange unit=unit datapoint=dp.id latest=latest /> })
                        edit_value=Callback::new(move |engaged| view! {
                            <Editor unit=unit dp=dp reading=reading on_readback=on_readback written=written engaged=engaged />
                        }.into_any())
                    />
                </ui_kit::system::DatapointRow>
            }
        })
    }
}
