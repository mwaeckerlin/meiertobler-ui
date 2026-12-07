//! The view of the user: the display level and his changes of the overview against the default
//! of that level. The kit keeps them in signals; the application loads them once (`loaded`) and
//! stores each change (`install`), on its server or in the browser (`local_load`, `local_save`).

use leptos::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// A display level, from the fewest to the most details. A level only shows or hides; it never
/// removes data, and every level may be chosen by every user.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    Beginner,
    #[default]
    Standard,
    Expert,
}

impl Level {
    pub const ALL: [Level; 3] = [Level::Beginner, Level::Standard, Level::Expert];

    pub fn code(self) -> &'static str {
        match self {
            Level::Beginner => "beginner",
            Level::Standard => "standard",
            Level::Expert => "expert",
        }
    }

    pub fn parse(code: &str) -> Option<Level> {
        Level::ALL.into_iter().find(|l| l.code() == code)
    }

    /// The name of the level in the current language: `ui.level.<code>`.
    pub fn name(self) -> String {
        crate::text::t(&format!("ui.level.{}", self.code()))
    }
}

/// The size of a card on the board: one card width, two card widths, or the whole row; every
/// card grows until its row is full.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Size {
    #[default]
    Small,
    Medium,
    Full,
}

impl Size {
    pub const ALL: [Size; 3] = [Size::Small, Size::Medium, Size::Full];

    pub fn code(self) -> &'static str {
        match self {
            Size::Small => "s",
            Size::Medium => "m",
            Size::Full => "l",
        }
    }

    pub fn name(self) -> String {
        crate::text::t(match self {
            Size::Small => "ui.board.size_small",
            Size::Medium => "ui.board.size_medium",
            Size::Full => "ui.board.size_full",
        })
    }
}

/// The changes of one user against the default of his level. Every card is named by a stable key
/// of the application; a key the application no longer knows is ignored, never an error.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Layout {
    #[serde(default)]
    pub version: u32,
    /// The order of the cards of a row, by row, where the user moved one.
    #[serde(default)]
    pub order: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub size: BTreeMap<String, Size>,
    #[serde(default)]
    pub hidden: Vec<String>,
    /// Cards the default of the level does not show.
    #[serde(default)]
    pub added: Vec<String>,
    /// The series of an own chart, by its key.
    #[serde(default)]
    pub custom: BTreeMap<String, Vec<String>>,
    /// The series switched off in a chart, by the key of the chart.
    #[serde(default)]
    pub series_off: BTreeMap<String, Vec<String>>,
    /// The series switched on in a chart that draws them only on request, by the key of the chart.
    #[serde(default)]
    pub series_on: BTreeMap<String, Vec<String>>,
    /// Charts whose series that run together are drawn one by one.
    #[serde(default)]
    pub single: Vec<String>,
    /// Charts that draw every unchanged limit, also one far outside the measured values.
    #[serde(default)]
    pub references: Vec<String>,
    /// The default cards the user had when he last changed the overview; a newer one is marked new.
    #[serde(default)]
    pub known: Vec<String>,
    /// Visits of the overview before the first choice of a level, for the line that offers it.
    #[serde(default)]
    pub visits: u32,
    /// Whether the user chose a level himself.
    #[serde(default)]
    pub chosen: bool,
}

pub const LAYOUT_VERSION: u32 = 1;

impl Layout {
    /// The number of the user's own changes of the overview.
    pub fn changes(&self) -> usize {
        let series = |m: &BTreeMap<String, Vec<String>>| m.values().map(Vec::len).sum::<usize>();
        self.order.len() + self.size.len() + self.hidden.len() + self.added.len() + series(&self.series_off) + series(&self.series_on) + self.single.len() + self.references.len()
    }

    /// Whether the user changed the overview at all.
    pub fn changed(&self) -> bool {
        self.changes() > 0
    }

    /// The layout without the changes of the overview; the level, the visits and the choice stay.
    pub fn reset(&self) -> Layout {
        Layout { version: LAYOUT_VERSION, visits: self.visits, chosen: self.chosen, ..Layout::default() }
    }
}

/// What the application loaded: whether its server keeps the view, the user, the level he chose
/// and his changes. `load_error` holds the reason where the server keeps views but its answer
/// failed: the page then shows the default, and no change is stored, so the stored view of the
/// user is never replaced by the default.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stored {
    pub on_server: bool,
    pub user: String,
    pub level: Option<Level>,
    pub layout: Layout,
    pub load_error: Option<String>,
}

/// Keeps save completion independent of the initiating component's lifetime.
pub type Done = Box<dyn FnOnce(Result<(), String>)>;

/// Stores a view and reports the outcome to `done`.
pub type Save = fn(level: Level, layout: &Layout, done: Done);

/// The state of the stores of the view: whether one waits for its answer, and the reason the
/// latest one failed. A failed store keeps the change in effect on the page until sign-out.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SaveState {
    pub pending: bool,
    pub error: Option<String>,
}

thread_local! {
    static STATE: ArcRwSignal<Option<Stored>> = ArcRwSignal::new(None);
    /// The level in effect apart from the layout, so a change of the overview leaves every view of
    /// the level alone.
    static LEVEL: ArcRwSignal<Level> = ArcRwSignal::new(Level::default());
    static SAVE: std::cell::Cell<Save> = std::cell::Cell::new(|_, _, done| done(Ok(())));
    static RELOAD: std::cell::Cell<fn()> = std::cell::Cell::new(|| {});
    static SAVING: ArcRwSignal<SaveState> = ArcRwSignal::new(SaveState::default());
    /// Counts the views this page loaded and forgot; an answer for an earlier one changes nothing.
    static GENERATION: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// Counts the stores sent; only the answer of the latest one sets the save state.
    static SENT: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Installs the function that stores a changed view.
pub fn install(save: Save) {
    SAVE.with(|s| s.set(save));
}

/// Installs the function that loads the view again, for «Erneut versuchen» after a failed load.
pub fn install_reload(reload: fn()) {
    RELOAD.with(|r| r.set(reload));
}

fn generation() -> u64 {
    GENERATION.with(|g| g.get())
}

fn next_generation() {
    GENERATION.with(|g| g.set(g.get() + 1));
    SAVING.with(|s| s.set(SaveState::default()));
}

/// Sends a view to the installed store; `applied` runs with its outcome while the view of this
/// call is still the view of the page. A store of a choice in effect (`noted`) reports its
/// failure in `SaveNote`; a stored edit reports it in its editor, and its success also ends an
/// earlier failure, since it stored the whole view.
fn send(level: Level, layout: &Layout, noted: bool, applied: impl FnOnce(&Result<(), String>) + 'static) {
    let started = generation();
    let number = noted.then(|| {
        SAVING.with(|s| s.update(|s| s.pending = true));
        SENT.with(|n| {
            n.set(n.get() + 1);
            n.get()
        })
    });
    let finish: Done = Box::new(move |result: Result<(), String>| {
        if generation() != started {
            return;
        }
        applied(&result);
        match number {
            Some(number) if SENT.with(|n| n.get()) == number => SAVING.with(|s| s.set(SaveState { pending: false, error: result.err() })),
            None if result.is_ok() => SAVING.with(|s| s.update(|s| s.error = None)),
            _ => {}
        }
    });
    SAVE.with(|s| s.get())(level, layout, finish);
}

/// The state of the stores of the view.
pub fn save_state() -> SaveState {
    SAVING.with(|s| s.get())
}

/// Stores the view in effect once more, after a failed store; after a failed load it loads the
/// view again.
pub fn retry() {
    if STATE.with(|s| s.with_untracked(|v| v.as_ref().is_some_and(|v| v.load_error.is_some()))) {
        RELOAD.with(|r| r.get())();
    } else {
        store(|_| {});
    }
}

/// Stores the layout of an edit; the view in effect changes only once it is stored, so a failed
/// save leaves the edit open with its draft. An answer that arrives after sign-out or after the
/// view of another sign-in was loaded changes nothing and reports nothing. `done` is a plain
/// closure for the same reason as `Done`.
pub fn commit(next: Layout, done: impl FnOnce(Result<(), String>) + 'static) {
    if let Some(reason) = STATE.with(|s| s.with_untracked(|v| v.as_ref().and_then(|v| v.load_error.clone()))) {
        done(Err(reason));
        return;
    }
    let level = level_untracked();
    let mut next = next;
    next.version = LAYOUT_VERSION;
    let applied = next.clone();
    send(level, &next, false, move |result| {
        if result.is_ok() {
            STATE.with(|s| s.update(|v| {
                if let Some(v) = v.as_mut() {
                    v.layout = applied.clone();
                }
            }));
        }
        done(result.clone());
    });
}

/// Takes the view the application loaded; the board and the levels wait for it.
pub fn loaded(stored: Stored) {
    next_generation();
    LEVEL.with(|l| l.set(stored.level.unwrap_or_default()));
    STATE.with(|s| s.set(Some(stored)));
}

/// Forgets the view, at sign-out.
pub fn forget() {
    next_generation();
    STATE.with(|s| s.set(None));
    LEVEL.with(|l| l.set(Level::default()));
}

/// The loaded view; `None` until the application loaded it.
pub fn stored() -> Option<Stored> {
    STATE.with(|s| s.get())
}

/// The level in effect: the user's choice, else «Standard».
pub fn level() -> Level {
    LEVEL.with(|l| l.get())
}

pub fn level_untracked() -> Level {
    LEVEL.with(|l| l.get_untracked())
}

/// The user's changes of the overview.
pub fn layout() -> Layout {
    STATE.with(|s| s.with(|v| v.as_ref().map(|v| v.layout.clone()).unwrap_or_default()))
}

/// Applies a change to the loaded view and stores the result. Before the view is loaded nothing
/// changes; after a failed load the change applies on the page and is not stored.
fn store(change: impl FnOnce(&mut Stored)) {
    if STATE.with(|s| s.with_untracked(Option::is_none)) {
        return;
    }
    let saved = STATE.with(|s| {
        let mut out = None;
        s.update(|v| {
            let Some(view) = v.as_mut() else { return };
            change(view);
            view.layout.version = LAYOUT_VERSION;
            out = Some((view.level.unwrap_or_default(), view.layout.clone(), view.load_error.is_some()));
        });
        out
    });
    if let Some((level, layout, false)) = saved {
        // a choice made outside an edit stands at once; a failed store shows its reason with
        // «Erneut versuchen» (`SaveNote`)
        send(level, &layout, true, |_| {});
    }
}

/// Chooses a level; the changes of the overview stay and apply to the cards of the new level.
pub fn set_level(level: Level) {
    store(|v| {
        v.level = Some(level);
        v.layout.chosen = true;
    });
    LEVEL.with(|l| l.set(level));
}

/// Changes the overview and stores it.
pub fn update_layout(change: impl FnOnce(&mut Layout)) {
    store(|v| change(&mut v.layout));
}

/// Counts a visit of the overview while the user has not chosen a level, at most `until` times.
pub fn count_visit(until: u32) {
    let counting = STATE.with(|s| s.with_untracked(|v| v.as_ref().is_some_and(|v| !v.layout.chosen && v.layout.visits < until)));
    if counting {
        store(|v| v.layout.visits += 1);
    }
}

/// The view kept in this browser under `key`.
pub fn local_load(key: &str) -> Option<(Option<Level>, Layout)> {
    let storage = web_sys::window()?.local_storage().ok().flatten()?;
    let text = storage.get_item(key).ok().flatten()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    let level = value.get("level").and_then(|l| l.as_str()).and_then(Level::parse);
    let layout = value.get("layout").cloned().and_then(|l| serde_json::from_value(l).ok()).unwrap_or_default();
    Some((level, layout))
}

/// Keeps the view in this browser under `key`; the error is the text `ui.view.browser_failed`
/// where the browser offers no storage or refuses the entry.
pub fn local_save(key: &str, level: Level, layout: &Layout) -> Result<(), String> {
    let refused = || crate::text::t("ui.view.browser_failed");
    let storage = web_sys::window().and_then(|w| w.local_storage().ok().flatten()).ok_or_else(refused)?;
    let document = serde_json::json!({ "level": level.code(), "layout": layout });
    storage.set_item(key, &document.to_string()).map_err(|_| refused())
}

/// The line that names a failed load or store of the view, with «Erneut versuchen». It shows
/// nothing while every store succeeded.
#[component]
pub fn SaveNote() -> impl IntoView {
    let load_error = move || STATE.with(|s| s.with(|v| v.as_ref().and_then(|v| v.load_error.clone())));
    move || {
        let state = save_state();
        let text = match (load_error(), state.error) {
            (Some(reason), _) => crate::text::tf("ui.view.load_failed", &[("reason", reason)]),
            (None, Some(reason)) => crate::text::tf("ui.view.save_failed", &[("reason", reason)]),
            (None, None) => return None,
        };
        Some(view! {
            <p class="message error view-note" role="alert">
                {text}
                " "
                <button type="button" disabled=state.pending on:click=move |_| retry()>{crate::text::t("ui.view.retry")}</button>
            </p>
        })
    }
}

/// The choice of the level: three choices, each with its sentence (`ui.level.<code>_text`).
/// `compact` leaves the sentences out, for a menu. The radio of each level has the id
/// `<name>-<code>`. `labelled_by` names the id of a heading that labels the choices instead of
/// the legend «Darstellung», so a page with that heading does not repeat it. Without `on_change`
/// a choice applies at once through `set_level`.
///
/// Draft mode, for a page that saves the level with its other settings: `value` is the level the
/// choices show (the page's draft), and `on_change` receives the chosen level instead of
/// `set_level`. The level in effect changes only when the page applies its draft.
#[component]
pub fn LevelChoice(
    #[prop(optional)] compact: bool,
    name: &'static str,
    #[prop(optional)] labelled_by: Option<&'static str>,
    #[prop(optional, into)] value: Option<Signal<Level>>,
    #[prop(optional)] on_change: Option<Callback<Level>>,
) -> impl IntoView {
    let shown = move || value.map_or_else(level, |v| v.get());
    let legend = labelled_by.is_none().then(|| view! { <legend>{move || crate::text::t("ui.level.title")}</legend> });
    view! {
        <fieldset class="choices levels" data-compact=compact.to_string() aria-labelledby=labelled_by>
            {legend}
            {Level::ALL
                .into_iter()
                .map(|l| {
                    let choose = move |_: leptos::ev::Event| match on_change {
                        Some(change) => change.run(l),
                        None => set_level(l),
                    };
                    view! {
                        <label data-level=l.code()>
                            <input type="radio" id=format!("{name}-{}", l.code()) name=name value=l.code() prop:checked=move || shown() == l on:change=choose />
                            <span class="choice-name">{move || l.name()}</span>
                            {(!compact).then(|| view! { <span class="choice-text">{move || crate::text::t(&format!("ui.level.{}_text", l.code()))}</span> })}
                        </label>
                    }
                })
                .collect_view()}
        </fieldset>
    }
}
