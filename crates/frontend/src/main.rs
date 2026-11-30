//! The browser application: Leptos, rendered on the client, served by the backend.

mod changes;
mod charts;
mod format;
mod operating;
mod overview;
mod pages;
mod state;
mod widgets;

use crate::format::{unit_href, unit_name};
use crate::state::{
    Failure, SessionInfo, base, get, load_units, post, session, set_auth_mode, set_lang, set_login_reason, set_session, t, units, url,
};
use crate::widgets::LanguageSwitch;
use leptos::prelude::*;
use leptos::task::spawn_local;
use leptos_router::components::{Route, Router, Routes};
use leptos_router::path;
use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize)]
struct LogoutAnswer {
    logout_url: Option<String>,
}

#[derive(Deserialize)]
struct AuthAnswer {
    mode: String,
}

#[component]
fn Navigation() -> impl IntoView {
    let logout = move |_| {
        spawn_local(async move {
            let answer = post::<LogoutAnswer>("/api/logout", &json!({})).await;
            set_session(None);
            if let Some(target) = answer.ok().and_then(|a| a.logout_url) {
                if let Some(window) = web_sys::window() {
                    let _ = window.location().set_href(&target);
                }
            }
        });
    };
    let unit_links = move || match units() {
        Some(Ok(discovery)) => discovery
            .enabled()
            .into_iter()
            .map(|u| view! { <li><a href=unit_href(u)>{unit_name(u)}</a></li> })
            .collect_view()
            .into_any(),
        _ => ().into_any(),
    };
    view! {
        <header class="top">
            <a class="brand" href=url("")>{move || t("app.title")}</a>
            <nav aria-label=move || t("nav.label")>
                <ul>
                    <li><a href=url("")>{move || t("nav.overview")}</a></li>
                    {unit_links}
                    <li><a href=url("changes")>{move || t("nav.changes")}</a></li>
                    <li><a href=url("system")>{move || t("nav.system")}</a></li>
                </ul>
            </nav>
            <div class="account">
                <LanguageSwitch />
                <span class="user">{move || session().map(|s| s.username).unwrap_or_default()}</span>
                <button type="button" class="logout" on:click=logout>{move || t("nav.logout")}</button>
            </div>
        </header>
    }
}

/// Takes `?login_error=<code>` of a failed sign-in into the login page and removes it from the address.
fn take_login_error() {
    let Some(window) = web_sys::window() else { return };
    let search = window.location().search().unwrap_or_default();
    let code = search
        .trim_start_matches('?')
        .split('&')
        .find_map(|pair| pair.strip_prefix("login_error="))
        .filter(|c| c.chars().all(|ch| ch.is_ascii_lowercase() || ch == '_'))
        .map(str::to_owned);
    if let Some(code) = code {
        set_login_reason(Some(code));
        if let Ok(history) = window.history() {
            let _ = history.replace_state_with_url(&wasm_bindgen::JsValue::NULL, "", Some(&base()));
        }
    }
}

#[component]
fn App() -> impl IntoView {
    let checked = RwSignal::new(false);
    take_login_error();
    spawn_local(async move {
        if let Ok(auth) = get::<AuthAnswer>("/api/auth").await {
            set_auth_mode(auth.mode);
        }
        let result: Result<SessionInfo, Failure> = get("/api/session").await;
        match result {
            Ok(info) => {
                set_session(Some(info));
                load_units(false);
            }
            Err(Failure::Api { body, .. }) if body.code == "session_expired" => set_login_reason(Some(body.code)),
            Err(_) => {}
        }
        checked.set(true);
    });
    let router_base = base().trim_end_matches('/').to_owned();
    view! {
        <Router base=router_base>
            {move || {
                if !checked.get() {
                    return view! { <p class="message info" role="status">{t("app.starting")}</p> }.into_any();
                }
                if session().is_none() {
                    return view! { <pages::Login /> }.into_any();
                }
                view! {
                    <Navigation />
                    <main id="main">
                        <Routes fallback=|| view! { <pages::NotFound /> }>
                            <Route path=path!("/") view=overview::Overview />
                            <Route path=path!("/controller") view=pages::ControllerPage />
                            <Route path=path!("/unit/:subsystem/:instance") view=pages::UnitPage />
                            <Route path=path!("/changes") view=changes::ChangesPage />
                            <Route path=path!("/system") view=pages::SystemPage />
                            <Route path=path!("/settings") view=operating::OperatingPage />
                        </Routes>
                    </main>
                }
                .into_any()
            }}
        </Router>
    }
}

fn main() {
    console_error_panic_hook();
    set_lang(state::lang_untracked());
    leptos::mount::mount_to_body(App);
}

fn console_error_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        web_sys_log(&info.to_string());
    }));
}

#[wasm_bindgen::prelude::wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = console, js_name = error)]
    fn web_sys_log(message: &str);
}
