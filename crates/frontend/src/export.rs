//! Start an export, follow the job across page visits, and hand the finished file to the browser.

use crate::format::{failure_text, number};
use crate::state::{ErrorBody, Failure, generation, get, is_current, post_form, session, t, tf, url};
use gloo_timers::future::TimeoutFuture;
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::Deserialize;
use wasm_bindgen::{JsCast, JsValue};

const JOBS: &str = "/api/export/jobs";
const POLL_MS: u32 = 1000;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Status { Idle, Waiting, Running, Ready, Downloading, Downloaded, Failed }

#[derive(Clone, Debug, Deserialize, PartialEq)]
struct Job {
    state: Status,
    phase: String,
    completed: u64,
    total: Option<u64>,
    bytes: u64,
    file: Option<String>,
    id: Option<String>,
    error: Option<ErrorBody>,
    areas: Vec<String>,
    csv: bool,
    #[serde(default)]
    created: bool,
}

/// The tab that requested the file resumes its download after navigation or a reload.
/// Other tabs can see the job and retrieve its file explicitly.
fn pending_download() -> Option<(web_sys::Storage, String)> {
    let storage = web_sys::window()?.session_storage().ok()??;
    Some((storage, format!("{}:export:{}", url(""), session()?.username)))
}

fn remember(id: Option<&str>) {
    if let Some((storage, key)) = pending_download() {
        if let Some(id) = id { let _ = storage.set_item(&key, id); }
        else { let _ = storage.remove_item(&key); }
    }
}

fn requested_here(id: &str) -> bool {
    pending_download().and_then(|(store, key)| store.get_item(&key).ok().flatten()).as_deref() == Some(id)
}

fn file_url(id: &str) -> String {
    url(&format!("{JOBS}/{}/file", js_sys::encode_uri_component(id)))
}

fn connection_interrupted(problem: &Failure) -> bool {
    matches!(problem, Failure::Offline | Failure::Unreachable(_) | Failure::Api { status: 502..=504, .. })
}

fn quantity(bytes: u64) -> String {
    let (divisor, unit) = if bytes >= 1_000_000_000 { (1_000_000_000, "GB") }
        else if bytes >= 1_000_000 { (1_000_000, "MB") }
        else if bytes >= 1_000 { (1_000, "kB") }
        else { (1, "B") };
    format!("{}\u{a0}{unit}", number(bytes as f64 / divisor as f64, if divisor == 1 { 0 } else { 1 }))
}

#[derive(Clone, Copy)]
struct Monitor {
    session: u64,
    revision: RwSignal<u64>,
    busy: RwSignal<bool>,
    job: RwSignal<Option<Job>>,
    reconnecting: RwSignal<bool>,
    failure: RwSignal<Option<Failure>>,
    browser_error: RwSignal<Option<String>>,
}

enum Observation {
    Current,
    Started(Job),
    NoConfirmation { previous: Option<String>, problem: Failure },
}

impl Monitor {
    fn alive(self) -> bool {
        is_current(self.session) && self.busy.try_get_untracked().is_some()
    }

    fn send_file(self, id: &str) -> bool {
        // The download attribute keeps the system page open even if the file request fails.
        let click = || -> Result<(), JsValue> {
            let document = web_sys::window().and_then(|window| window.document()).ok_or_else(|| JsValue::from_str("document unavailable"))?;
            let anchor = document.create_element("a")?;
            anchor.set_attribute("href", &file_url(id))?;
            anchor.set_attribute("download", "")?;
            let method = js_sys::Reflect::get(&anchor, &"click".into())?.dyn_into::<js_sys::Function>()?;
            method.call0(&anchor)?;
            Ok(())
        };
        match click() {
            Ok(()) => true,
            Err(error) => {
                let message = js_sys::Reflect::get(&error, &"message".into()).ok().and_then(|text| text.as_string()).or_else(|| error.as_string()).unwrap_or_default();
                self.browser_error.set(Some(message));
                false
            }
        }
    }

    fn restart(self) -> u64 {
        let next = self.revision.get_untracked().wrapping_add(1);
        self.revision.set(next);
        next
    }

    /// A local action supersedes any GET already in flight. Passive checks pick up work
    /// started in another tab; failed polling never cancels the export itself.
    async fn watch(self, revision: u64, initial: Observation) {
        let (mut answer, mut uncertain) = match initial {
            Observation::Current => (None, None),
            Observation::Started(job) => (Some(job), None),
            Observation::NoConfirmation { previous, problem } => (None, Some((previous, problem))),
        };
        let mut automatic = answer.as_ref().filter(|job| job.created).and_then(|job| job.id.clone());
        let current = || self.alive() && self.revision.try_get_untracked() == Some(revision);
        while current() {
            let next = match answer.take() { Some(job) => Ok(job), None => get::<Job>(JOBS).await };
            if !current() { return; }
            let mut delay = POLL_MS;
            match next {
                Ok(job) => {
                    if self.reconnecting.get_untracked() { self.reconnecting.set(false); }
                    if let Some((previous, problem)) = uncertain.as_ref() {
                        if job.id.is_some() && &job.id != previous {
                            self.failure.set(None);
                            uncertain = None;
                        } else if self.failure.get_untracked().is_none() {
                            self.failure.set(Some(problem.clone()));
                        }
                    }
                    let id = job.id.as_deref();
                    let changed = self.job.with_untracked(|previous| previous.as_ref() != Some(&job));
                    let busy = match job.state {
                        Status::Waiting | Status::Running | Status::Downloading => true,
                        Status::Ready => {
                            if job.phase == "interrupted" {
                                remember(None);
                                automatic = None;
                                false
                            } else if let Some(id) = id.filter(|id| automatic.as_deref() == Some(*id) || requested_here(id)) {
                                remember(None);
                                automatic = None;
                                self.send_file(id)
                            } else { false }
                        }
                        Status::Failed => {
                            if changed { self.failure.set(job.error.clone().map(Failure::from)); }
                            false
                        }
                        Status::Idle | Status::Downloaded => false,
                    };
                    if changed { self.job.set(Some(job)); }
                    if self.busy.get_untracked() != busy { self.busy.set(busy); }
                    if !busy { delay = 5000; }
                }
                Err(problem) if connection_interrupted(&problem) => {
                    if !self.reconnecting.get_untracked() { self.reconnecting.set(true); }
                }
                Err(failure) => {
                    self.reconnecting.set(false);
                    self.failure.set(Some(failure));
                    self.busy.set(false);
                    return;
                }
            }
            TimeoutFuture::new(delay).await;
        }
    }
}

#[component]
pub fn ExportPanel(database: Signal<Option<bool>>) -> impl IntoView {
    let actions = NodeRef::<leptos::html::Div>::new();
    let pressed = StoredValue::new(None::<i32>);
    // A status message above the form may need another line between pointerdown and pointerup.
    // Keep the native button at the press position. The browser still decides whether it was clicked.
    let hold_button = move |event: web_sys::PointerEvent| {
        if !event.is_primary() || event.button() != 0 { return; }
        let Some(row) = actions.get_untracked() else { return };
        let Some(button) = row.first_element_child() else { return };
        if button.has_attribute("disabled") { return; }
        let bounds = button.get_bounding_client_rect();
        let style = web_sys::HtmlElement::style(&row);
        for (property, value) in [("--press-left", bounds.x()), ("--press-top", bounds.y()), ("--press-width", bounds.width()), ("--press-height", bounds.height())] {
            let _ = style.set_property(property, &format!("{value}px"));
        }
        pressed.set_value(Some(event.pointer_id()));
        let _ = row.set_attribute("data-pressed", "");
    };
    let release = move || {
        pressed.set_value(None);
        if let Some(row) = actions.get_untracked() { let _ = row.remove_attribute("data-pressed"); }
    };
    let end_pointer = move |event: web_sys::PointerEvent| {
        if pressed.get_value() == Some(event.pointer_id()) { release(); }
    };
    let up = window_event_listener(leptos::ev::pointerup, end_pointer);
    let cancel = window_event_listener(leptos::ev::pointercancel, end_pointer);
    let blur = window_event_listener(leptos::ev::blur, move |_| release());
    on_cleanup(move || { up.remove(); cancel.remove(); blur.remove(); });
    let current = RwSignal::new(false);
    let series = RwSignal::new(false);
    let log = RwSignal::new(false);
    let config = RwSignal::new(false);
    let csv = RwSignal::new(false);
    let monitor = Monitor {
        session: generation(), revision: RwSignal::new(0), busy: RwSignal::new(true), job: RwSignal::new(None), reconnecting: RwSignal::new(false),
        failure: RwSignal::new(None), browser_error: RwSignal::new(None),
    };
    let restored = RwSignal::new(None::<String>);
    Effect::new(move |_| {
        let Some(job) = monitor.job.get() else { return };
        if job.id == restored.get_untracked() { return; }
        restored.set(job.id);
        if matches!(job.state, Status::Waiting | Status::Running | Status::Ready | Status::Downloading) {
            for (choice, name) in [(current, "current"), (series, "series"), (log, "log"), (config, "config")] {
                choice.set(job.areas.iter().any(|area| area == name));
            }
            csv.set(job.csv);
        }
    });
    spawn_local(monitor.watch(0, Observation::Current));
    let selected = move || [(current, "current"), (series, "series"), (log, "log"), (config, "config")]
        .into_iter().filter_map(|(choice, name)| choice.get().then_some(name)).collect::<Vec<_>>();
    let start = move |_| {
        let areas = selected();
        if areas.is_empty() || monitor.busy.get_untracked() { return; }
        let mut fields = vec![("areas".into(), areas.join(",")), ("csrf".into(), session().map(|s| s.csrf).unwrap_or_default())];
        if config.get_untracked() { fields.push(("prefs".into(), crate::userview::export_preferences())); }
        if series.get_untracked() && csv.get_untracked() { fields.push(("csv".into(), "1".into())); }
        let previous = monitor.job.get_untracked().and_then(|job| job.id);
        if let Some(id) = &previous { fields.push(("previous".into(), id.clone())); }
        let revision = monitor.restart();
        monitor.busy.set(true);
        monitor.job.set(None);
        monitor.browser_error.set(None);
        monitor.failure.set(None);
        spawn_local(async move {
            let started = post_form::<Job>(JOBS, &fields).await;
            if !is_current(monitor.session) { return; }
            let requested = started.as_ref().ok().filter(|job| job.created).and_then(|job| job.id.clone());
            if let Some(id) = &requested { remember(Some(id)); }
            if !monitor.alive() { return; }
            match started {
                Ok(job) => monitor.watch(revision, Observation::Started(job)).await,
                Err(problem) if connection_interrupted(&problem) => {
                    // A lost response may still correspond to an accepted POST.
                    // Read the current state without submitting another job.
                    monitor.reconnecting.set(true);
                    monitor.watch(revision, Observation::NoConfirmation { previous, problem }).await;
                }
                Err(problem) => {
                    monitor.failure.set(Some(problem));
                    monitor.watch(revision, Observation::Current).await;
                }
            }
        });
    };
    let retrieve = move |_| {
        // The real link works with a trusted user gesture if automatic downloads are blocked.
        let revision = monitor.restart();
        monitor.browser_error.set(None);
        monitor.busy.set(true);
        spawn_local(async move {
            // Let the link's default action start the file request before checking its state.
            TimeoutFuture::new(POLL_MS).await;
            monitor.watch(revision, Observation::Current).await;
        });
    };
    let choice = move |key: &'static str, value: RwSignal<bool>, unavailable: Signal<bool>| view! {
        <label>
            <input type="checkbox" data-export-choice=key prop:checked=move || value.get()
                disabled=move || unavailable.get() on:change=move |ev| {
                    let checked = event_target_checked(&ev);
                    value.set(checked);
                    if key == "series" && !checked { csv.set(false); }
                }/>
            <span>{move || ui_kit::text::abbreviated(&t(&format!("system.export.{key}")))}</span>
        </label>
    };
    let offline_choice = Signal::derive(move || database.get() != Some(true));
    let phase = Memo::new(move |_| {
        if monitor.reconnecting.get() {
            Some(t("system.export.reconnecting"))
        } else if let Some(job) = monitor.job.get() {
            job_phase(&job).map(t)
        } else {
            monitor.busy.get().then(|| t("system.export.preparing"))
        }
    });
    let counts = Memo::new(move |_| {
        monitor.job.with(|job| job.as_ref().map(progress_counts).unwrap_or_default())
    });
    let show_bar = move || monitor.job.with(|job| {
        job.as_ref().is_some_and(|job| matches!(job.state, Status::Waiting | Status::Running | Status::Downloading))
    });
    view! {
        <section class="export" aria-labelledby="export-title">
            <div class="export-intro">
                <h2 id="export-title">{move || t("system.export.title")}</h2>
            </div>
            <div class="export-form">
                <div class="export-choices">
                    <fieldset class="choices" aria-labelledby="export-title" disabled=move || monitor.busy.get()>
                        {choice("current", current, Signal::derive(|| false))}
                        {choice("series", series, offline_choice)}
                        {choice("log", log, offline_choice)}
                        {choice("config", config, Signal::derive(|| false))}
                        {choice("csv", csv, Signal::derive(move || offline_choice.get() || !series.get()))}
                    </fieldset>
                </div>
                <p data-export="format">{move || ui_kit::text::abbreviated(&t(if csv.get() { "system.export.zip" } else { "system.export.json" }))}</p>
                {move || (database.get() == Some(false)).then(|| view! {
                    <p class="message info" data-export="needs-database">{ui_kit::text::abbreviated(&t("system.export.needs_database"))}</p>
                })}
                <div class="export-actions" node_ref=actions>
                    <button type="button" class="button primary" data-export="download" on:pointerdown=hold_button on:click=start
                        disabled=move || selected().is_empty() || monitor.busy.get()
                        aria-busy=move || monitor.busy.get().to_string()>{move || t("system.export.download")}</button>
                    {move || (selected().is_empty() && !monitor.busy.get()).then(|| view! {
                        <span data-export="empty">{t("system.export.empty")}</span>
                    })}
                </div>
                <div class="export-meter" data-export=move || phase.get().map(|_| if monitor.busy.get() { "preparing" } else { "result" })>
                    <span id="export-phase" class="export-phase" role="status" aria-live="polite" aria-atomic="true">
                        {move || phase.get().unwrap_or_default()}
                    </span>
                    <span class="export-count">{move || counts.get().text}</span>
                    <progress tabindex="0" aria-labelledby="export-phase" hidden=move || !show_bar()
                        aria-valuetext=move || { let text = counts.get().text; (!text.is_empty()).then_some(text) }
                        max=move || counts.get().total.unwrap_or(1).to_string()
                        value=move || counts.get().completed.map(|v| v.to_string())></progress>
                </div>
                {move || monitor.job.get().filter(|job| job.state == Status::Ready).and_then(|job| job.id.map(|id| view! {
                    <a class="export-retrieve" data-export="retrieve" href=file_url(&id) download="" on:click=retrieve>
                        {t("system.export.retrieve")} {job.file.unwrap_or_default()}
                    </a>
                }))}
                {move || {
                    let reason = monitor.browser_error.get().map(|detail| tf("system.export.browser_error", &[("detail", detail)]))
                        .or_else(|| monitor.failure.get().as_ref().map(failure_text));
                    reason.map(|reason| view! { <p class="message error" role="alert" data-export="failed">{tf("system.export.failed", &[("reason", reason)])}</p> })
                }}
            </div>
            <details class="export-privacy" data-export="details">
                <summary>{move || t("system.export.details")}</summary>
                <p>{move || t("system.export.intro")}</p>
                <p data-export="who">{move || t("system.export.who")}</p>
            </details>
        </section>
    }
}

fn job_phase(job: &Job) -> Option<&'static str> {
    Some(match (job.state, job.phase.as_str()) {
        (Status::Idle | Status::Failed, _) => return None,
        (Status::Downloaded, _) => "system.export.downloaded",
        (Status::Ready, "interrupted") => "system.export.interrupted",
        (Status::Ready, _) => "system.export.ready",
        (Status::Downloading, _) => "system.export.transfer",
        (Status::Waiting, _) => "system.export.waiting",
        (Status::Running, "device") => "system.export.device",
        (Status::Running, "database") => "system.export.database",
        (Status::Running, "writing") => "system.export.writing",
        _ => "system.export.preparing",
    })
}

#[derive(Clone, Default, PartialEq)]
struct ProgressCounts {
    completed: Option<u64>,
    total: Option<u64>,
    text: String,
}

fn progress_counts(job: &Job) -> ProgressCounts {
    if matches!(job.state, Status::Idle | Status::Failed) { return ProgressCounts::default(); }
    let total = job.total.filter(|total| *total > 0);
    let completed = job.completed;
    let values = if let Some(total) = total.filter(|_| job.state == Status::Downloading) {
        tf("system.export.count", &[("done", quantity(completed)), ("total", quantity(total))])
    } else if let Some(total) = total.filter(|_| job.state == Status::Running) {
        tf("system.export.count", &[("done", number(completed as f64, 0)), ("total", number(total as f64, 0))])
    } else if job.bytes > 0 && job.state != Status::Waiting { quantity(job.bytes) } else { String::new() };
    ProgressCounts { completed: total.map(|_| completed), total, text: values }
}
