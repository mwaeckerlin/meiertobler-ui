//! Preserve the browser's destination through a server-managed OpenID Connect flow.

use web_sys::{Storage, Url, Window};

thread_local! {
    static LOGOUT_PENDING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// While the application ends its session, a poll may already see the session is gone. The
/// pending logout owns the subsequent navigation.
pub fn logout_pending() -> bool {
    LOGOUT_PENDING.with(std::cell::Cell::get)
}

pub struct PendingLogout(());

impl PendingLogout {
    pub fn begin() -> Option<Self> {
        (!LOGOUT_PENDING.with(|pending| pending.replace(true))).then(|| Self(()))
    }
}

impl Drop for PendingLogout {
    fn drop(&mut self) {
        LOGOUT_PENDING.with(|pending| pending.set(false));
    }
}

#[derive(Default)]
pub struct Landing {
    pub completed: bool,
    pub failure: Option<String>,
}

pub struct BrowserOidc {
    namespace: &'static str,
    base: String,
    login_url: String,
}

impl BrowserOidc {
    pub fn new(namespace: &'static str, base: String, login_url: String) -> Self {
        Self { namespace, base, login_url }
    }

    fn key(&self) -> String {
        format!("{}.oidc.destination:{}", self.namespace, self.base)
    }

    fn target(&self, window: &Window, address: &str) -> Option<Url> {
        let parsed = Url::new(address).ok()?;
        let origin = window.location().origin().ok()?;
        (parsed.origin() == origin && parsed.username().is_empty() && parsed.password().is_empty()
            && parsed.pathname().starts_with(&self.base)).then_some(parsed)
    }

    pub fn landing(&self) -> Landing {
        let location = web_sys::window().map(|window| window.location());
        let search = location.filter(|location| location.pathname().ok().as_deref() == Some(self.base.as_str()))
            .and_then(|location| location.search().ok()).unwrap_or_default();
        let parameters = search.trim_start_matches('?').split('&');
        let completed = parameters.clone().any(|parameter| parameter == "oidc_complete=1");
        let failure = parameters.filter_map(|parameter| parameter.strip_prefix("login_error="))
            .find(|code| !code.is_empty() && code.chars().all(|ch| ch.is_ascii_lowercase() || ch == '_'))
            .map(str::to_owned);
        Landing { completed, failure }
    }

    fn remember_destination(&self, window: &Window) {
        let landing = self.landing();
        if landing.completed || landing.failure.is_some() { return; }
        if let (Some(storage), Some(address)) = (tab(window), window.location().href().ok().and_then(|href| self.target(window, &href))) {
            let _ = storage.set_item(&self.key(), &address.href());
        }
    }

    pub fn start(&self) -> bool {
        let Some(window) = web_sys::window() else { return false };
        self.remember_destination(&window);
        window.location().replace(&self.login_url).is_ok()
    }

    /// Start sign-in at the home page after the application has ended its own session.
    pub fn after_logout(&self) -> bool {
        self.clear_destination();
        web_sys::window().is_some_and(|window| window.location().replace(&self.login_url).is_ok())
    }

    fn clear_destination(&self) {
        if let Some(storage) = web_sys::window().as_ref().and_then(tab) {
            let _ = storage.remove_item(&self.key());
        }
    }

    /// Call only after the service confirms a session. Returns true while the browser is
    /// loading the remembered destination.
    pub fn signed_in(&self, completed: bool) -> bool {
        let Some(window) = web_sys::window() else { return false };
        let address = tab(&window).and_then(|storage| storage.get_item(&self.key()).ok().flatten());
        self.clear_destination();
        if !completed { return false; }
        if let Some(target) = address.and_then(|address| self.target(&window, &address))
            && (target.pathname() != self.base || !target.search().is_empty() || !target.hash().is_empty())
            && window.location().replace(&target.href()).is_ok() {
            return true;
        }
        if let Ok(history) = window.history() {
            let _ = history.replace_state_with_url(&wasm_bindgen::JsValue::NULL, "", Some(&self.base));
        }
        false
    }
}

fn tab(window: &Window) -> Option<Storage> {
    window.session_storage().ok().flatten()
}
