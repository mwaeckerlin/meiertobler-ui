//! The browser application: Leptos, rendered on the client, served by the backend.

mod changes;
mod circuit_preferences;
mod energy;
mod energy_history;
mod energy_summary;
mod errors;
mod export;
mod format;
mod operating;
mod overview;
mod pages;
mod shift;
mod state;
mod status;
mod userview;
mod widgets;

use crate::format::{unit_href, unit_name};
use crate::state::{Failure, SessionInfo, base, get, load_units, post, session, set_auth_mode, set_login_reason, set_session, t, units, url};
use leptos::prelude::*;
use leptos::task::spawn_local;
use leptos_router::components::{Route, Router, Routes};
use leptos_router::hooks::use_location;
use leptos_router::path;
use serde::Deserialize;
use serde_json::json;
use ui_kit::header::{Header, NavEntry, NavLink};
use ui_kit::icons::Icon;
use ui_kit::view::{Level, level};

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
    let logout = move |_: ()| {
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
    let pathname = use_location().pathname;
    // a link is the current page when its path, below the base path, is the path of the address
    let is_current = Callback::new(move |href: String| {
        let prefix = base().trim_end_matches('/').to_owned();
        let relative = |path: &str| {
            let rest = path.strip_prefix(prefix.as_str()).filter(|r| r.is_empty() || r.starts_with('/')).unwrap_or(path);
            let rest = rest.trim_end_matches('/');
            if rest.is_empty() { "/".to_owned() } else { rest.to_owned() }
        };
        relative(&pathname.get()) == relative(&href)
    });
    // the pages of the level: «Einsteiger» the overview, the room temperature and the costs;
    // «Standard» also the parts, the changes, the errors and the system; «Profi» also the settings
    let nav = Signal::derive(move || {
        let page = |key: &str, path: &str, symbol: Icon| NavEntry::Link(NavLink { label: t(key), href: url(path), icon: Some(symbol) });
        let level = level();
        let mut entries = vec![page("nav.overview", "", Icon::Overview)];
        let room_controls = units().and_then(Result::ok).is_none_or(|discovery| discovery.enabled().into_iter().any(|u| u.kind() == catalogue::UnitKind::Circuit && !circuit_preferences::pool_view(u)));
        if room_controls { entries.push(page("shift.title", "temperature", Icon::Temperature)); }
        if level >= Level::Standard {
            let parts: Vec<NavLink> = match units() {
                Some(Ok(discovery)) => discovery.enabled().into_iter().map(|u| NavLink { label: unit_name(u), href: unit_href(u), icon: None }).collect(),
                _ => Vec::new(),
            };
            if !parts.is_empty() {
                entries.push(NavEntry::Group { label: t("nav.parts"), icon: Some(Icon::Parts), links: parts });
            }
        }
        entries.push(page("nav.energy", "energy", Icon::Energy));
        if level >= Level::Standard {
            entries.extend([page("nav.changes", "changes", Icon::Changes), page("nav.errors", "errors", Icon::Errors), page("nav.system", "system", Icon::System)]);
        }
        if level == Level::Expert {
            entries.push(page("operating.title", "settings", Icon::Settings));
        }
        entries
    });
    view! {
        <Header
            brand=Signal::derive(|| t("app.title"))
            home=url("")
            nav=nav
            is_current=is_current
            status=Signal::derive(status::status)
            user=Signal::derive(|| session().map(|s| s.username).unwrap_or_default())
            settings=Signal::derive(|| NavLink { label: t("nav.all_settings"), href: url(&format!("settings?{}", operating::SHOW_ALL)), icon: Some(Icon::Settings) })
            on_logout=Callback::new(logout)
        />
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
    let online = window_event_listener(leptos::ev::online, |_| state::check_connection());
    let offline = window_event_listener(leptos::ev::offline, |_| state::check_connection());
    on_cleanup(move || { online.remove(); offline.remove(); });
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
    // the navigation lists the parts in use: the page appears with the first answer of the unit list
    // (or its failure), so the header does not grow and move the page when that answer arrives
    let units_arrived = RwSignal::new(false);
    // with each session: the view of the user and the reads of the status of the header; the tasks
    // of an earlier session stop on their own (`state::is_current`)
    Effect::new(move |was: Option<u64>| {
        let signed_in = session().is_some();
        let now = state::generation();
        if signed_in && was != Some(now) {
            userview::load();
            status::start();
        }
        now
    });
    Effect::new(move |_| {
        if session().is_none() {
            units_arrived.set(false);
        } else if units().is_some() {
            units_arrived.set(true);
        }
    });
    let view_ready = Memo::new(move |_| ui_kit::view::stored().is_some());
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
                // Wait for the initial component list and user view before showing the header.
                if !units_arrived.get() || !view_ready.get() {
                    return view! { <p class="message info" role="status">{t("app.starting")}</p> }.into_any();
                }
                view! {
                    <Navigation />
                    <main id="main">
                        <Routes fallback=|| view! { <pages::NotFound /> }>
                            <Route path=path!("/") view=overview::Overview />
                            <Route path=path!("/temperature") view=shift::ShiftPage />
                            <Route path=path!("/controller") view=pages::ControllerPage />
                            <Route path=path!("/unit/:subsystem/:instance") view=pages::UnitPage />
                            <Route path=path!("/energy") view=energy::EnergyPage />
                            <Route path=path!("/energy/settings") view=energy::EnergySettingsPage />
                            <Route path=path!("/changes") view=changes::ChangesPage />
                            <Route path=path!("/errors") view=errors::ErrorsPage />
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
    ui_kit::text::install(state::languages(), state::translate, state::LANGUAGE_KEY);
    ui_kit::text::install_glossary(i18n::abbreviations());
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
