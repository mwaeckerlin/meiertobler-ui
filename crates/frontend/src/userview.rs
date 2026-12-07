//! The view of the signed-in user for ui-kit: the display level and his overview, stored by the
//! service per sign-in, or in this browser where the service has no database.

use crate::state::{Failure, generation, get, is_current, post, session};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::Deserialize;
use serde_json::{Value, json};
use ui_kit::view::{Done, Layout, Level, Stored, install, install_reload, loaded, local_load, local_save};

/// Where this browser keeps the view where the service cannot.
const LOCAL_KEY: &str = "meiertobler-ui.view";

#[derive(Clone, Debug, Deserialize, PartialEq)]
struct ViewAnswer {
    stored: bool,
    user: String,
    level: Option<String>,
    #[serde(default)]
    layout: Value,
    /// The distance in kelvin within which two sensors count as running together.
    together_k: f64,
}

thread_local! {
    static TOGETHER: ArcRwSignal<f64> = ArcRwSignal::new(0.5);
    static ON_SERVER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The threshold of the setting «Gleichlaufende Fühler zusammenfassen bis», in kelvin.
pub fn together_k() -> f64 {
    TOGETHER.with(|t| t.get())
}

/// Keeps a view the settings page saved in this browser, where the service has no database; the
/// error is the text `ui.view.browser_failed` where the browser refuses it.
pub fn keep_in_browser(level: Level, layout: &Layout) -> Result<(), String> {
    local_save(LOCAL_KEY, level, layout)
}

/// Builds browser settings for the configuration export: the current language and, when stored
/// locally, the display level and overview under `LOCAL_KEY`.
/// Reads no other browser-storage entry.
pub fn export_preferences() -> String {
    let mut preferences = json!({ "language": ui_kit::text::language_untracked() });
    if !ON_SERVER.with(|s| s.get())
        && let Some((level, layout)) = local_load(LOCAL_KEY)
    {
        preferences["view"] = json!({ "level": level.map(Level::code), "layout": layout });
    }
    preferences.to_string()
}

/// Takes the threshold the service answered after a change of the settings, so the charts follow
/// it at once; the view of the user stays as it is.
pub fn set_together_k(kelvin: f64) {
    TOGETHER.with(|t| {
        if t.get_untracked() != kelvin {
            t.set(kelvin);
        }
    });
}

fn save(level: Level, layout: &Layout, done: Done) {
    if !ON_SERVER.with(|s| s.get()) {
        done(local_save(LOCAL_KEY, level, layout));
        return;
    }
    let body = json!({ "level": level.code(), "layout": layout });
    let started = generation();
    spawn_local(async move {
        let result: Result<ViewAnswer, Failure> = post("/api/view", &body).await;
        if is_current(started) {
            done(result.map(|_| ()).map_err(|f| crate::format::failure_text(&f)));
        }
    });
}

/// Reads the view of the signed-in user once per session and hands it to ui-kit. Only a service
/// that answers `stored: false` (no database) leaves the view to this browser. A failed read
/// shows the default view with the reason and «Erneut versuchen», and stores no change, so the
/// stored view is never replaced by the default.
pub fn load() {
    install(save);
    install_reload(load);
    let started = generation();
    spawn_local(async move {
        let answer: Result<ViewAnswer, Failure> = get("/api/view").await;
        if !is_current(started) || session().is_none() {
            return;
        }
        let user = session().map(|s| s.username).unwrap_or_default();
        let stored = match answer {
            Ok(a) if a.stored => {
                ON_SERVER.with(|s| s.set(true));
                set_together_k(a.together_k);
                Stored {
                    on_server: true,
                    user: a.user,
                    level: a.level.as_deref().and_then(Level::parse),
                    layout: serde_json::from_value(a.layout).unwrap_or_default(),
                    load_error: None,
                }
            }
            Ok(a) => {
                ON_SERVER.with(|s| s.set(false));
                set_together_k(a.together_k);
                let (level, layout) = local_load(LOCAL_KEY).unwrap_or_default();
                Stored { on_server: false, user, level, layout, load_error: None }
            }
            Err(failure) => {
                ON_SERVER.with(|s| s.set(true));
                Stored { on_server: true, user, level: None, layout: Layout::default(), load_error: Some(crate::format::failure_text(&failure)) }
            }
        };
        loaded(stored);
    });
}
