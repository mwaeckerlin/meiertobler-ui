//! The browser's return destination and recovery state for the server's OIDC flow.

use crate::state::{Failure, base, url};
use web_sys::{Storage, Url, Window};

fn tab(window: &Window) -> Option<Storage> {
    window.session_storage().ok().flatten()
}

fn key(field: &str) -> String {
    format!("meiertobler-ui.oidc.{field}:{}", base())
}

fn target(window: &Window, address: &str) -> Option<Url> {
    let parsed = Url::new(address).ok()?;
    let origin = window.location().origin().ok()?;
    (parsed.origin() == origin && parsed.username().is_empty() && parsed.password().is_empty()
        && parsed.pathname().starts_with(&base())).then_some(parsed)
}

#[derive(Default)]
pub(crate) struct OidcLanding {
    pub completed: bool,
    pub failure: Option<String>,
}

pub(crate) fn landing() -> OidcLanding {
    let Some(window) = web_sys::window() else { return OidcLanding::default() };
    let location = window.location();
    if location.pathname().ok().as_deref() != Some(base().as_str()) { return OidcLanding::default(); }
    let search = location.search().unwrap_or_default();
    let parameters = search.trim_start_matches('?').split('&');
    let completed = parameters.clone().any(|pair| pair == "oidc_complete=1");
    let failure = parameters.filter_map(|pair| pair.strip_prefix("login_error=")).find(|code| {
        !code.is_empty() && code.chars().all(|ch| ch.is_ascii_lowercase() || ch == '_')
    }).map(str::to_owned);
    OidcLanding { completed, failure }
}

pub(crate) fn remember_destination() {
    let Some(window) = web_sys::window() else { return };
    let callback = landing();
    if callback.completed || callback.failure.is_some() { return; }
    if let (Some(storage), Some(address)) = (tab(&window), window.location().href().ok().and_then(|address| target(&window, &address))) {
        let _ = storage.set_item(&key("destination"), &address.href());
    }
}

pub(crate) fn may_start() -> bool {
    web_sys::window().and_then(|window| tab(&window)).is_none_or(|storage| {
        ["signed-out", "destination"].into_iter().all(|field| storage.get_item(&key(field)).ok().flatten().is_none())
    })
}

pub(crate) fn start() -> Result<(), Failure> {
    remember_destination();
    web_sys::window().and_then(|window| window.location().replace(&url("auth/login")).ok())
        .ok_or_else(|| Failure::Unreachable("could not open OpenID Connect sign-in".into()))
}

pub(crate) fn signed_out() {
    if let Some(storage) = web_sys::window().and_then(|window| tab(&window)) {
        let _ = storage.remove_item(&key("destination"));
        let _ = storage.set_item(&key("signed-out"), "1");
    }
}

/// Use the remembered destination only after the service confirms a session from the callback.
/// Returns true when the browser is loading a different page.
pub(crate) fn signed_in(completed: bool) -> bool {
    let Some(window) = web_sys::window() else { return false };
    let destination = tab(&window).and_then(|storage| {
        let destination = storage.get_item(&key("destination")).ok().flatten();
        let _ = storage.remove_item(&key("destination"));
        let _ = storage.remove_item(&key("signed-out"));
        destination.and_then(|address| target(&window, &address))
    });
    if completed {
        if let Some(destination) = destination.filter(|url| url.pathname() != base() || !url.search().is_empty() || !url.hash().is_empty())
            && window.location().replace(&destination.href()).is_ok() {
            return true;
        }
        if let Ok(history) = window.history() {
            let _ = history.replace_state_with_url(&wasm_bindgen::JsValue::NULL, "", Some(&base()));
        }
    }
    false
}
