//! The view of the signed-in user for ui-kit: the display level and his overview, stored by the
//! service per sign-in, or in this browser where the service has no database.

use crate::state::{Failure, base, cached, generation, get_observed, is_current, post, session, t};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use ui_kit::view::{Done, Layout, Level, Stored, install, install_reload, loaded, local_load, local_save};

/// The old unscoped item has no record of its original user and is left untouched.
const LOCAL_KEY: &str = "meiertobler-ui.view";

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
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
            if let Ok(answer) = &result { crate::state::cache_confirmed("/api/view", answer); }
            done(result.map(|_| ()).map_err(|f| crate::format::failure_text(&f)));
        }
    });
}

fn stored_view(a: ViewAnswer, user: String, started: u64) -> Stored {
    set_together_k(a.together_k);
    LOCAL_PROFILE.with(|p| *p.borrow_mut() = None);
    if a.stored {
        return Stored {
            on_server: true,
            user: a.user,
            level: a.level.as_deref().and_then(Level::parse),
            layout: serde_json::from_value(a.layout).unwrap_or_default(),
            load_error: None,
        };
    }
    match a.browser_scope.filter(|scope| !scope.is_empty()) {
        Some(scope) => {
            let key = format!("{LOCAL_KEY}:{}:{scope}", base());
            let (level, layout) = local_load(&key).unwrap_or_default();
            LOCAL_PROFILE.with(|p| *p.borrow_mut() = Some((started, key)));
            Stored { on_server: false, user, level, layout, load_error: None }
        }
        None => Stored { on_server: false, user, level: None, layout: Layout::default(), load_error: Some(t("ui.view.browser_failed")) },
    }
}

/// Shows the cached account view while the server confirms its current layout and display level.
pub fn load() {
    install(save);
    install_reload(load);
    let started = generation();
    LOCAL_PROFILE.with(|p| *p.borrow_mut() = None);
    let user = session().map(|s| s.username).unwrap_or_default();
    let previous = cached::<ViewAnswer>("/api/view").map_or_else(
        || Stored { user: user.clone(), ..Stored::default() },
        |answer| stored_view(answer, user.clone(), started),
    );
    ui_kit::view::preview(previous, t("value.loading"));
    spawn_local(async move {
        let answer = get_observed::<ViewAnswer>("/api/view", "/api/view").await;
        if !is_current(started) || session().is_none() {
            return;
        }
        let stored = match answer {
            Ok((a, _, failure)) => {
                let mut view = stored_view(a, user, started);
                if let Some(failure) = failure { view.load_error = Some(crate::format::failure_text(&failure)); }
                view
            }
            Err(failure) => {
                Stored { on_server: true, user, level: None, layout: Layout::default(), load_error: Some(crate::format::failure_text(&failure)) }
            }
        };
        loaded(stored);
    });
}
