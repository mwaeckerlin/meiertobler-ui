//! The view of the signed-in user for ui-kit: the display level and his overview, stored by the
//! service per sign-in, or in this browser where the service has no database.

use crate::state::{Failure, base, generation, get, is_current, post, session, t};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::Deserialize;
use serde_json::{Value, json};
use ui_kit::view::{Done, Layout, Level, Stored, install, install_reload, loaded, local_load, local_save};

/// The old unscoped item has no record of its original user and is left untouched.
const LOCAL_KEY: &str = "meiertobler-ui.view";

#[derive(Clone, Debug, Deserialize, PartialEq)]
struct ViewAnswer {
    stored: bool,
    user: String,
    #[serde(default)]
    browser_scope: Option<String>,
    level: Option<String>,
    #[serde(default)]
    layout: Value,
    /// The distance in kelvin within which two sensors count as running together.
    together_k: f64,
}

thread_local! {
    static TOGETHER: ArcRwSignal<f64> = ArcRwSignal::new(0.5);
    static LOCAL_PROFILE: std::cell::RefCell<Option<(u64, String)>> = const { std::cell::RefCell::new(None) };
}

fn profile_key() -> Option<String> {
    LOCAL_PROFILE.with(|profile| profile.borrow().as_ref()
        .filter(|(owner, _)| is_current(*owner)).map(|(_, key)| key.clone()))
}

/// The threshold of the setting «Gleichlaufende Fühler zusammenfassen bis», in kelvin.
pub fn together_k() -> f64 {
    TOGETHER.with(|t| t.get())
}


/// Builds browser settings for the configuration export: the current language and, when stored
/// locally, the display level and overview under `LOCAL_KEY`.
/// Reads no other browser-storage entry.
pub fn export_preferences() -> String {
    let mut preferences = json!({ "language": ui_kit::text::language_untracked() });
    if let Some(key) = profile_key() && let Some((level, layout)) = local_load(&key) {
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
    if let Some(key) = profile_key() {
        done(local_save(&key, level, layout));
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
    LOCAL_PROFILE.with(|p| *p.borrow_mut() = None);
    spawn_local(async move {
        let answer: Result<ViewAnswer, Failure> = get("/api/view").await;
        if !is_current(started) || session().is_none() {
            return;
        }
        let user = session().map(|s| s.username).unwrap_or_default();
        let stored = match answer {
            Ok(a) if a.stored => {
                set_together_k(a.together_k);
                Stored {
                    on_server: true,
                    user: a.user,
                    level: a.level.as_deref().and_then(Level::parse),
                    layout: serde_json::from_value(a.layout).unwrap_or_default(),
                    load_error: None,
                }
            }
            Ok(a) => match a.browser_scope {
                Some(scope) if !scope.is_empty() => {
                    set_together_k(a.together_k);
                    let key = format!("{LOCAL_KEY}:{}:{scope}", base());
                    let (level, layout) = local_load(&key).unwrap_or_default();
                    LOCAL_PROFILE.with(|p| *p.borrow_mut() = Some((started, key)));
                    Stored { on_server: false, user, level, layout, load_error: None }
                }
                _ => Stored { on_server: false, user, level: None, layout: Layout::default(), load_error: Some(t("ui.view.browser_failed")) },
            },
            Err(failure) => {
                Stored { on_server: true, user, level: None, layout: Layout::default(), load_error: Some(crate::format::failure_text(&failure)) }
            }
        };
        loaded(stored);
    });
}
