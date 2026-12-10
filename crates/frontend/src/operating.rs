//! Personal preferences save on input. Shared service and tariff settings use one transaction.

use crate::energy::{EnergyEditor, EnergyForm};
use crate::state::{ErrorBody, Failure, generation, get, is_current, post, t, tf, url};
use crate::widgets::{ErrorBox, Help};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use ui_kit::editors::FormRow;
use ui_kit::header::LanguageChoice;
use ui_kit::text::language;
use ui_kit::view::{Level, LevelChoice, layout, level, stored};
use wasm_bindgen::JsCast;

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct OperatingField {
    pub name: String,
    pub default: String,
    pub variable: Option<String>,
    pub value: String,
    pub source: String,
    /// `{"duration": …}`, `{"retention": …}`, `{"limit": …}` or `{"count": …}`.
    #[serde(default)]
    pub kind: Value,
}

impl OperatingField {
    /// Whether an empty field means no limit: a retention and a time limit.
    fn empty_is_unlimited(&self) -> bool {
        self.kind.get("retention").is_some() || self.kind.get("limit").is_some()
    }

    /// The value after a reset: the variable, else the default.
    fn fallback(&self) -> String {
        self.variable.clone().unwrap_or_else(|| self.default.clone())
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct OperatingAnswer {
    pub enabled: bool,
    pub reason: Option<String>,
    pub may_configure: bool,
    pub fields: Vec<OperatingField>,
}

/// Whose login the recorder reads the SmartGuard with: `state` is `recording`, `paused` or
/// `waiting`, `source` is `stored` or `secrets`.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct RecorderLogin {
    pub state: String,
    pub user: Option<String>,
    pub source: Option<String>,
    /// For `unavailable`: why a sign-in cannot be stored.
    #[serde(default)]
    pub reason: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct RecorderAnswer {
    pub active: bool,
    pub login: RecorderLogin,
}

/// The sentence for the state of the recorder's login.
pub fn login_text(login: &RecorderLogin) -> String {
    match login.state.as_str() {
        "recording" if login.source.as_deref() == Some("secrets") => t("recorder.login_secrets"),
        "recording" => tf("recorder.login_recording", &[("user", login.user.clone().unwrap_or_default())]),
        "paused" => t("recorder.login_paused"),
        "unavailable" => t(&format!("recorder.login_unavailable_{}", login.reason.as_deref().unwrap_or("login_not_stored"))),
        _ => t("recorder.login_waiting"),
    }
}

/// The state of the recording with its user, and the button that removes the stored login; an
/// action of its own, outside the draft of the page.
#[component]
fn RecorderLoginPanel(may_configure: bool) -> impl IntoView {
    let answer = RwSignal::new(None::<Result<RecorderAnswer, Failure>>);
    let busy = RwSignal::new(false);
    let failure = RwSignal::new(None::<Failure>);
    let started = generation();
    spawn_local(async move {
        let result = get::<RecorderAnswer>("/api/recorder").await;
        if is_current(started) {
            let _ = answer.try_set(Some(result));
        }
    });
    let clear = move |_| {
        busy.set(true);
        failure.set(None);
        let started = generation();
        spawn_local(async move {
            let result = post::<RecorderAnswer>("/api/recorder/login/clear", &json!({})).await;
            let _ = busy.try_set(false);
            if !is_current(started) {
                return;
            }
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
    view! {
        {move || match answer.get() {
            Some(Ok(a)) if a.active => {
                let class = if a.login.state == "recording" { "message success" } else { "message warning" };
                let removable = may_configure && a.login.source.as_deref() == Some("stored") && a.login.user.is_some();
                let text = login_text(&a.login);
                view! {
                    <section class="recorder-login" data-recorder-login=a.login.state.clone()>
                        <h2>{t("operating.recorder_login")}</h2>
                        <p class=class data-field="recorder-login">{text}</p>
                        {removable.then(|| view! {
                            <button type="button" class="reset" disabled=move || busy.get() on:click=clear>{t("recorder.login_clear")}</button>
                        })}
                        {move || failure.get().map(|f| view! { <ErrorBox failure=f write_failure=true /> })}
                    </section>
                }
                .into_any()
            }
            Some(Err(f)) => view! { <ErrorBox failure=f /> }.into_any(),
            _ => ().into_any(),
        }}
    }
}

/// The setting of the threshold within which two sensors count as running together.
const TOGETHER_SETTING: &str = "CHART_TOGETHER_THRESHOLD";

/// The threshold in effect after a change of the settings, in kelvin, as the service answered it.
fn together_threshold(answer: &OperatingAnswer) -> Option<f64> {
    // the service keeps a value as typed, with a decimal point or a comma
    answer.fields.iter().find(|f| f.name == TOGETHER_SETTING).and_then(|f| f.value.trim().replace(',', ".").parse::<f64>().ok()).filter(|k| k.is_finite())
}

/// A value as the dialog shows it: an empty retention is «unbefristet».
fn shown(value: &str) -> String {
    if value.trim().is_empty() { t("operating.unlimited") } else { value.to_owned() }
}

/// One field of the dialog in the draft: the text of its input, and whether a save removes its
/// stored value, so the variable or the default applies again.
#[derive(Clone, Debug, Default, PartialEq)]
struct Draft {
    text: String,
    reset: bool,
}

/// The drafts of the fields as the service answered them, unchanged.
fn drafts_of(fields: &[OperatingField]) -> BTreeMap<String, Draft> {
    fields.iter().map(|f| (f.name.clone(), Draft { text: f.value.clone(), reset: false })).collect()
}

/// What a save sends for the fields: a new value, `null` for a reset, nothing for a field the
/// draft leaves as it is.
fn operating_changes(fields: &[OperatingField], drafts: &BTreeMap<String, Draft>) -> BTreeMap<String, Value> {
    let mut changes = BTreeMap::new();
    for field in fields {
        let Some(draft) = drafts.get(&field.name) else { continue };
        if draft.reset {
            if field.source == "dialog" {
                changes.insert(field.name.clone(), Value::Null);
            }
        } else if draft.text.trim() != field.value.trim() {
            changes.insert(field.name.clone(), Value::String(draft.text.clone()));
        }
    }
    changes
}

/// The id of the input of a field of the dialog.
fn input_id(name: &str) -> String {
    format!("operating-{name}")
}

#[component]
fn FieldRow(
    field: OperatingField,
    operating: RwSignal<Option<Result<OperatingAnswer, Failure>>>,
    editable: bool,
    drafts: RwSignal<BTreeMap<String, Draft>>,
    errors: RwSignal<BTreeMap<String, Failure>>,
) -> impl IntoView {
    let name = StoredValue::new(field.name.clone());
    let draft = move || drafts.with(|d| d.get(&name.get_value()).cloned().unwrap_or_default());
    let initial = field.clone();
    let applied = Memo::new(move |_| operating.with(|a| a.as_ref().and_then(|a| a.as_ref().ok())
        .and_then(|a| a.fields.iter().find(|f| f.name == initial.name)).cloned().unwrap_or_else(|| initial.clone())));
    let from_dialog = move || applied.with(|f| f.source == "dialog");
    let fallback = field.fallback();
    // a reset lets the variable apply, or the default where no variable is set
    let reset_label = t(if field.variable.is_some() { "operating.reset" } else { "operating.reset_default" });
    // beside a value of the dialog, the value that applies after a reset
    let fallback_note = move || from_dialog().then(|| match &applied.get().variable {
        Some(variable) => format!(" · {}", tf("operating.variable_is", &[("value", shown(variable))])),
        None => format!(" · {}", tf("operating.default_is", &[("value", shown(&applied.get().default))])),
    });
    let source = move || t(&format!("operating.source_{}", applied.get().source));
    let pending = tf("operating.reset_pending", &[("value", shown(&fallback))]);
    // an empty field means no limit where the setting allows it; elsewhere the hint is the value in effect
    let placeholder = move || applied.with(|f| if f.empty_is_unlimited() { t("operating.unlimited") } else { shown(&f.value) });
    let label_key = format!("operating.{}", field.name);
    let label = Signal::derive(move || t(&label_key));
    let help_key = format!("help.operating.{}", field.name);
    let changed = move || applied.with(|field| drafts.with(|d| operating_changes(std::slice::from_ref(field), d).contains_key(&field.name)));
    let invalid = move || errors.with(|e| e.contains_key(&name.get_value()));
    let edit = move |text: String| drafts.update(|d| *d.entry(name.get_value()).or_default() = Draft { text, reset: false });
    let reset = move |_: leptos::ev::MouseEvent| drafts.update(|d| *d.entry(name.get_value()).or_default() = Draft { text: fallback.clone(), reset: true });
    let variable = field.name.clone();
    // the reset, the source with the variable, and a refusal follow the field in its column
    let after = move || {
        let (reset, reset_label) = (reset.clone(), reset_label.clone());
        let reset_button = move || (editable && from_dialog()).then(|| {
            let (reset, reset_label) = (reset.clone(), reset_label.clone());
            view! { <button type="button" class="reset" disabled=move || draft().reset on:click=reset>{reset_label}</button> }
        });
        let pending = pending.clone();
        view! {
            {reset_button}
            <p class="source note">
                <span data-field="source">{move || if draft().reset { pending.clone() } else { source() }}</span>
                {fallback_note}
                " · "
                <code>{variable.clone()}</code>
            </p>
            {move || errors.with(|e| e.get(&name.get_value()).cloned()).map(|f| view! { <ErrorBox failure=f write_failure=true /> })}
        }
    };
    // the children of `FormRow` are a closure that owns its values
    let (id, input_name) = (input_id(&field.name), field.name.clone());
    let help = Callback::new(move |caption| view! { <Help text_key=help_key.clone() name=label caption=Some(caption) /> }.into_any());
    view! {
        <div class="operating-field" data-setting=field.name.clone() data-source=move || applied.get().source data-changed=move || changed().to_string()>
            <FormRow label=label control=id.clone() help=Some(help) after=after>
                <input
                    id=id.clone()
                    name=input_name.clone()
                    placeholder=placeholder
                    disabled=!editable
                    aria-invalid=move || invalid().then_some("true")
                    prop:value=move || draft().text
                    on:input=move |ev| edit(event_target_value(&ev))
                />
            </FormRow>
        </div>
    }
}

/// The groups of the settings page with the variables of their fields, in the order of the page.
const GROUPS: [(&str, &[&str]); 5] = [
    ("operating.group_recording", &["RECORDER_INTERVAL", "RECORDER_KEEPALIVE", "SETTINGS_INTERVAL"]),
    ("operating.group_retention", &["RECORDER_RAW_RETENTION", "RECORDER_AGGREGATE_RETENTION", "CHANGES_RETENTION"]),
    ("operating.group_charts", &["HISTORY_MAX_POINTS", "CHART_TOGETHER_THRESHOLD"]),
    ("operating.group_device", &["SMARTGUARD_MIN_GAP", "SMARTGUARD_TIMEOUT"]),
    ("operating.group_sessions", &["SESSION_IDLE_TIMEOUT", "SESSION_MAX_AGE"]),
];

/// The fields of the service in their groups; a field of no group stands in a last group of its
/// own, so a setting the service adds is never left out. Empty groups are dropped.
fn grouped(mut rest: Vec<OperatingField>) -> Vec<(&'static str, Vec<OperatingField>)> {
    let mut groups: Vec<(&'static str, Vec<OperatingField>)> = GROUPS
        .iter()
        .map(|(key, names)| {
            let members = names.iter().filter_map(|name| rest.iter().position(|f| f.name == *name).map(|i| rest.remove(i))).collect();
            (*key, members)
        })
        .collect();
    groups.push(("operating.group_other", rest));
    groups.retain(|(_, members)| !members.is_empty());
    groups
}

const LEVEL_NAME: &str = "level-settings";

/// Marks the controls a refusal names, which other code than this page draws, and focuses the
/// first; the marks of the save before are removed.
fn mark_invalid(ids: &[String], marked: StoredValue<Vec<String>>) {
    let Some(document) = web_sys::window().and_then(|w| w.document()) else { return };
    for id in marked.get_value() {
        if let Some(element) = document.get_element_by_id(&id) {
            let _ = element.remove_attribute("aria-invalid");
        }
    }
    let ids = ids.to_vec();
    marked.set_value(ids.clone());
    request_animation_frame(move || {
        let Some(document) = web_sys::window().and_then(|w| w.document()) else { return };
        for id in &ids {
            if let Some(element) = document.get_element_by_id(id) {
                let _ = element.set_attribute("aria-invalid", "true");
            }
        }
        // the first marked control in the order of the page
        let Ok(Some(first)) = document.query_selector("form.settings-form [aria-invalid=\"true\"]") else { return };
        first.scroll_into_view();
        if let Ok(first) = first.dyn_into::<web_sys::HtmlElement>() {
            let _ = first.focus();
        }
    });
}

#[component]
pub fn OperatingPage() -> impl IntoView {
    let operating = RwSignal::new(None::<Result<OperatingAnswer, Failure>>);
    let initial_operating = RwSignal::new(None::<Result<OperatingAnswer, Failure>>);
    let drafts = RwSignal::new(BTreeMap::<String, Draft>::new());
    let errors = RwSignal::new(BTreeMap::<String, Failure>::new());
    let energy = EnergyForm::load();
    // every input and choice of the form counts as an edit; the energy editor changes its draft
    // without a signal, so the state of the action bar is read again after each
    let edits = RwSignal::new(0u32);
    let busy = RwSignal::new(false);
    let saved = RwSignal::new(false);
    let failure = RwSignal::new(None::<Failure>);
    let marked = StoredValue::new(Vec::<String>::new());
    // the stored values become the draft again, as after loading the page
    let load_operating = move || async move {
        let started = generation();
        let result = get::<OperatingAnswer>("/api/operating").await;
        if !is_current(started) {
            return;
        }
        if let Ok(a) = &result {
            let _ = drafts.try_set(drafts_of(&a.fields));
        }
        let _ = initial_operating.try_set(Some(result.clone()));
        let _ = operating.try_set(Some(result));
    };
    spawn_local(load_operating());

    let operating_draft = move || {
        operating.with(|a| match a {
            Some(Ok(a)) if a.enabled && a.may_configure => drafts.with(|d| operating_changes(&a.fields, d)),
            _ => BTreeMap::new(),
        })
    };
    let dirty = move || {
        edits.track();
        !operating_draft().is_empty() || energy.changed().is_some()
    };
    let clear_refusals = move || {
        failure.set(None);
        errors.set(BTreeMap::new());
        energy.refuse(Vec::new());
        mark_invalid(&[], marked);
    };
    // the refusals of a save, each at the control it names
    let refused = move |f: Failure| {
        let list: Vec<ErrorBody> = match &f {
            Failure::Api { body, .. } if body.code == "settings_refused" => {
                body.params.get("errors").cloned().and_then(|e| serde_json::from_value(e).ok()).unwrap_or_default()
            }
            _ => Vec::new(),
        };
        let mut by_setting = BTreeMap::new();
        let mut of_energy = Vec::new();
        let mut ids = Vec::new();
        for body in list {
            let param = |name: &str| body.params.get(name).and_then(Value::as_str).map(str::to_owned);
            let one = Failure::Api { status: 400, body: body.clone() };
            if body.code.starts_with("energy_") {
                if let Some(field) = param("field") {
                    ids.push(EnergyForm::control_of(&field));
                }
                of_energy.push(one);
            } else if let Some(setting) = param("setting") {
                ids.push(input_id(&setting));
                by_setting.insert(setting, one);
            }
        }
        errors.set(by_setting);
        energy.refuse(of_energy);
        failure.set(Some(f));
        mark_invalid(&ids, marked);
    };
    // number fields of the energy costs that hold a text that is no number, refused before a save
    // and before the newer settings of a refused save are taken over: each named and marked
    let refuse_unreadable = Callback::new(move |unreadable: Vec<Failure>| {
        let ids: Vec<String> = unreadable.iter().filter_map(|f| f.params().get("field").and_then(Value::as_str).map(EnergyForm::control_of)).collect();
        energy.refuse(unreadable);
        failure.set(Some(Failure::Api { status: 0, body: ErrorBody { code: "settings_refused".into(), message: "nothing sent: a number field of the energy costs holds no number".into(), params: Value::Null } }));
        mark_invalid(&ids, marked);
    });
    energy.on_unreadable(refuse_unreadable);
    // the draft carried over to the newer energy settings: the refusal of the save no longer applies
    energy.on_applied(Callback::new(move |_: ()| clear_refusals()));
    let retry = Trigger::new();
    let save = move || {
        if busy.try_get_untracked() != Some(false) || !dirty() || energy.awaiting_conflict_resolution()
            || crate::state::offline_target() == Some(crate::state::OfflineTarget::Backend) {
            return;
        }
        clear_refusals();
        saved.set(false);
        // a text typed into a number field of the energy costs is refused before anything is sent,
        // so it never reaches the service as a removed value
        let unreadable = energy.unreadable();
        if !unreadable.is_empty() {
            refuse_unreadable.run(unreadable);
            return;
        }
        let mut body = Map::new();
        let changes = operating_draft();
        let sent_drafts = drafts.get_untracked();
        let revision = edits.get_untracked();
        if !changes.is_empty() {
            body.insert("operating".into(), json!(changes));
        }
        let sent_energy = energy.changed();
        if let Some(settings) = sent_energy.as_ref() {
            body.insert("energy".into(), serde_json::to_value(&settings).unwrap_or(Value::Null));
            if let Some(version) = energy.version() {
                body.insert("energy_version".into(), Value::String(version));
            }
        }
        if body.is_empty() { return; }
        busy.set(true);
        let started = generation();
        spawn_local(async move {
            let finish = || {
                let _ = busy.try_set(false);
                if edits.try_get_untracked().is_some_and(|now| now != revision) { retry.notify(); }
            };
            let result = post::<Value>("/api/settings", &Value::Object(body)).await;
            if !is_current(started) || busy.try_get_untracked().is_none() {
                let _ = busy.try_set(false);
                return;
            }
            match result {
                Ok(_) => {
                    if !changes.is_empty() {
                        match get::<OperatingAnswer>("/api/operating").await {
                            Ok(answer) if is_current(started) && busy.try_get_untracked().is_some() => {
                                if let Some(kelvin) = together_threshold(&answer) { crate::userview::set_together_k(kelvin); }
                                let accepted = drafts_of(&answer.fields);
                                drafts.update(|current| {
                                    for (name, new) in accepted {
                                        if current.get(&name) == sent_drafts.get(&name) && current.get(&name) != Some(&new) { current.insert(name, new); }
                                    }
                                });
                                operating.set(Some(Ok(answer)));
                            }
                            Err(error) => { let _ = failure.try_set(Some(error)); finish(); return; }
                            _ => return,
                        }
                    }
                    if let Some(sent) = sent_energy {
                        if let Err(error) = energy.acknowledge(sent).await {
                            let _ = failure.try_set(Some(error));
                            finish();
                            return;
                        }
                        spawn_local(crate::status::refresh());
                    }
                    let _ = saved.try_set(true);
                }
                Err(f) => {
                    // the energy costs changed elsewhere: the draft stays as it is, and every save is
                    // refused until the user took over the newer settings with his choices
                    if f.code() == "settings_conflict" {
                        energy.rebase().await;
                    }
                    if f.code() == "settings_conflict" || edits.get_untracked() == revision { refused(f); }
                }
            }
            finish();
        });
    };
    Effect::new(move |_| { retry.track(); untrack(save); });

    let body = move || match initial_operating.get() {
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
                grouped(a.fields.clone())
                    .into_iter()
                    .map(|(key, members)| {
                        let heading = format!("operating-{}", key.trim_start_matches("operating."));
                        view! {
                            <section class="operating-group" aria-labelledby=heading.clone()>
                                <h2 id=heading.clone()>{t(key)}</h2>
                                <div class="operating-fields">
                                    {members.into_iter().map(|field| view! { <FieldRow field=field operating=operating editable=editable drafts=drafts errors=errors /> }).collect_view()}
                                </div>
                            </section>
                        }
                    })
                    .collect_view()
            });
            view! {
                {note}
                <div class="operating" data-operating=if a.enabled { "on" } else { "off" }>{fields}</div>
            }
            .into_any()
        }
    };
    // memos, so a save that reads the operating settings again leaves the recorder panel standing
    let may_configure = Memo::new(move |_| operating.with(|a| matches!(a, Some(Ok(a)) if a.may_configure)));
    let operating_loaded = Memo::new(move |_| operating.with(Option::is_some));
    // `#energy` in the address leads to the group of the energy costs: once the groups above it
    // stand, it comes into view and its heading takes the focus; a later answer moves nothing
    let location = leptos_router::hooks::use_location();
    let hash = location.hash;
    let search = location.search;
    Effect::new(move |shown: Option<bool>| {
        let wanted = hash.get().trim_start_matches('#') == ENERGY_GROUP && operating.with(Option::is_some);
        if wanted && shown != Some(true) {
            focus_target(ENERGY_HEADING);
        }
        wanted
    });
    // «Einsteiger» shows the language and the level only; a direct request shows every setting
    // without changing the level: an address with `#<target>` (a help link, the energy page),
    // `?all` («Alle Einstellungen»), or the button below
    let shown_on_request = RwSignal::new(false);
    let requested = move || {
        shown_on_request.get()
            || !hash.get().trim_start_matches('#').is_empty()
            || search.get().trim_start_matches('?').split('&').any(|p| p == SHOW_ALL || p.starts_with(&format!("{SHOW_ALL}=")))
    };
    let beginner = move || level() == Level::Beginner;
    let full = move || !beginner() || requested();
    let timer = StoredValue::new_local(None::<TimeoutHandle>);
    let clear_timer = move || {
        if let Some(Some(handle)) = timer.try_get_value() { handle.clear(); }
        let _ = timer.try_set_value(None);
    };
    on_cleanup(clear_timer);
    let edited = move || {
        edits.update(|n| *n += 1);
        clear_timer();
        if dirty() {
            saved.set(false);
            timer.set_value(set_timeout_with_handle(save, std::time::Duration::from_millis(700)).ok());
        } else if failure.with_untracked(|failure| failure.as_ref().is_some_and(|f| f.code() == "settings_refused")) {
            clear_refusals();
        }
    };
    view! {
        <section class="operating-page">
            <h1>{move || t("operating.title")}</h1>
            <ViewSettings />
            <crate::circuit_preferences::CircuitPreferences />
            <Show when=move || beginner() && !requested()>
                <p class="actions">
                    <button type="button" data-action="show-all-settings" on:click=move |_| shown_on_request.set(true)>{move || t("nav.all_settings")}</button>
                </p>
            </Show>
            <Show when=full>
                <form class="settings-form" novalidate=true on:submit=move |ev| { ev.prevent_default(); clear_timer(); save(); }
                    on:input=move |_| edited() on:change=move |_| edited() on:click=move |_| edited()
                    on:focusout=move |ev| {
                        let inside = ev.related_target().and_then(|target| target.dyn_into::<web_sys::Element>().ok())
                            .is_some_and(|element| element.closest(".settings-form").ok().flatten().is_some());
                        if !inside { clear_timer(); save(); }
                    }>
                    <fieldset class="settings-draft" disabled=move || crate::state::offline_target() == Some(crate::state::OfflineTarget::Backend)>
                        <div class="service-settings">
                            {body}
                            {move || operating_loaded.get().then(|| view! { <RecorderLoginPanel may_configure=may_configure.get() /> })}
                        </div>
                        // the energy costs stay with the dialog off (SETTINGS_DIALOG=false)
                        <section class="energy-settings-group" id=ENERGY_GROUP aria-labelledby=ENERGY_HEADING>
                            <h2 id=ENERGY_HEADING tabindex="-1">{move || t("energy.settings_title")}</h2>
                            <EnergyEditor form=energy />
                        </section>
                    </fieldset>
                    <p class="form-state" role="status" data-state=move || if dirty() { "unsaved" } else if saved.get() { "saved" } else { "clean" }>
                        {move || if dirty() { t("operating.unsaved") } else if saved.get() { t("operating.saved") } else { String::new() }}
                    </p>
                    {move || failure.get().map(|f| view! { <ErrorBox failure=f write_failure=true /> })}
                </form>
            </Show>
        </section>
    }
}

/// Personal preferences apply immediately. Shared service settings have their own form.
#[component]
fn ViewSettings() -> impl IntoView {
    let scope = move || match stored() {
        Some(s) if s.on_server => tf("view.scope_user", &[("user", s.user)]),
        _ => t("view.scope_browser"),
    };
    let chosen_language = Signal::derive(language);
    let chosen_level = Signal::derive(level);
    let choose_language = Callback::new(move |code: String| ui_kit::text::set_language(&code));
    let choose_level = Callback::new(ui_kit::view::set_level);
    let confirm_reset = RwSignal::new(false);
    view! {
        <div class="view-settings">
            <section aria-labelledby="view-language">
                <h2 id="view-language">{move || t("ui.nav.language")}</h2>
                <LanguageChoice name="language-settings" labelled_by="view-language" value=chosen_language on_change=choose_language />
            </section>
            <section aria-labelledby="view-level">
                <h2 id="view-level">{move || t("ui.level.title")}</h2>
                <LevelChoice name=LEVEL_NAME labelled_by="view-level" value=chosen_level on_change=choose_level />
                <p>{scope}</p>
            </section>
            <Show when=move || level() != Level::Beginner>
                <section aria-labelledby="view-board">
                    <h2 id="view-board">{move || t("overview.title")}</h2>
                    <p class="actions">
                        <a class="button" href=format!("{}#add", url(""))>{move || t("ui.board.add_tile")}</a>
                        <button type="button" disabled=move || !layout().changed() on:click=move |_| confirm_reset.set(true)>
                            {move || t("ui.board.reset")}
                        </button>
                    </p>
                    <Show when=move || confirm_reset.get()>
                        <p class="confirm" role="alertdialog">
                            {move || tf("ui.board.reset_question", &[("level", level().name())])}
                            <button type="button" on:click=move |_| {
                                confirm_reset.set(false);
                                ui_kit::view::update_layout(|l| *l = l.reset());
                            }>{move || t("ui.board.reset_confirm")}</button>
                            <button type="button" on:click=move |_| confirm_reset.set(false)>{move || t("ui.board.cancel")}</button>
                        </p>
                    </Show>
                </section>
            </Show>
        </div>
    }
}

/// The id of the group of the energy costs, the part of the address after `#` that leads to it.
const ENERGY_GROUP: &str = "energy";

/// The query of the address of «Alle Einstellungen»: `settings?all` shows every setting also at
/// «Einsteiger».
pub const SHOW_ALL: &str = "all";

/// The address of «Alle Einstellungen», below the base path.
pub const SETTINGS_ALL: &str = "settings?all";
const ENERGY_HEADING: &str = "operating-energy";

/// Follows a settings link after the asynchronously loaded fields have been rendered.
pub(crate) fn focus_target(id: &'static str) {
    request_animation_frame(move || {
        let Some(target) = web_sys::window().and_then(|w| w.document()).and_then(|d| d.get_element_by_id(id)) else { return };
        target.scroll_into_view();
        if let Ok(target) = target.dyn_into::<web_sys::HtmlElement>() {
            let _ = target.focus();
        }
    });
}
