//! The browser application: Leptos, rendered on the client, served by the backend.

mod auth;
mod changes;
mod circuit_preferences;
mod energy;
mod energy_history;
mod energy_summary;
mod errors;
mod export;
mod format;
mod labels;
mod live;
mod operating;
mod overview;
mod pages;
mod period;
mod shift;
mod state;
mod status;
mod userview;
mod widgets;

use crate::format::{unit_href, unit_name};
use crate::state::{Failure, SessionInfo, auth_mode, base, get, load_units, post, session, set_auth_mode, set_login_reason, set_session, t, units, url};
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

/// Connects the header refresh control to the page currently on screen.
#[derive(Clone, Copy)]
struct ActivePageRefresh(RwSignal<Option<RwSignal<u32>>>);

fn page_refresh() -> RwSignal<u32> {
    let refresh = RwSignal::new(0);
    let active = expect_context::<ActivePageRefresh>().0;
    active.set(Some(refresh));
    on_cleanup(move || {
        if active.try_get_untracked() == Some(Some(refresh)) {
            let _ = active.try_set(None);
        }
    });
    refresh
}

#[component]
fn Navigation() -> impl IntoView {
    let active_refresh = expect_context::<ActivePageRefresh>().0;
    let logout_failure = RwSignal::new(None::<Failure>);
    let logout = move |_: ()| {
        let oidc = auth_mode().as_deref() == Some("oidc");
        let generation = state::generation();
        logout_failure.set(None);
        spawn_local(async move {
            let answer = post::<LogoutAnswer>("/api/logout", &json!({})).await;
            if session().is_some() && !state::is_current(generation) { return; }
            let answer = match answer {
                Ok(answer) => Some(answer),
                Err(failure) if oidc && session().is_some() => {
                    let _ = logout_failure.try_set(Some(failure));
                    return;
                }
                Err(_) => None,
            };
            if oidc { auth::signed_out(); }
            set_session(None);
            if let Some(target) = answer.and_then(|a| a.logout_url) {
                if let Some(window) = web_sys::window() {
                    let _ = window.location().set_href(&target);
                }
            }
        });
    };
    let location = use_location();
    let pathname = location.pathname;
    Effect::new(move |_| {
        pathname.track();
        if location.hash.get_untracked().is_empty()
            && let Some(main) = document().get_element_by_id("main")
        {
            main.set_scroll_top(0);
        }
    });
    // a link is the current page when its path, below the base path, is the path of the address
    let is_current = Callback::new(move |href: String| {
        let prefix = base().trim_end_matches('/').to_owned();
        let relative = |path: &str| {
            let path = path.split(['?', '#']).next().unwrap_or(path);
            let rest = path.strip_prefix(prefix.as_str()).filter(|r| r.is_empty() || r.starts_with('/')).unwrap_or(path);
            let rest = rest.trim_end_matches('/');
            if rest.is_empty() { "/".to_owned() } else { rest.to_owned() }
        };
        relative(&pathname.get()) == relative(&href)
    });
    let system_page = move || is_current.run(url("system"));
    let refresh_label = move || t(if system_page() { "system.units_reload" } else { "unit.refresh" });
    let page = |key: &str, path: &str, icon| NavLink { label: t(key), href: url(path), icon };
    let nav = Signal::derive(move || {
        let link = |key, path, symbol| NavEntry::Link(page(key, path, symbol));
        let level = level();
        let mut entries = vec![link("nav.overview", "", Icon::Overview)];
        let room_controls = units().and_then(Result::ok).is_none_or(|discovery| discovery.enabled().into_iter().any(circuit_preferences::temperature_control));
        if room_controls { entries.push(link("shift.title", "temperature", Icon::Temperature)); }
        if level >= Level::Standard {
            let parts: Vec<NavLink> = match units() {
                Some(Ok(discovery)) => discovery.enabled().into_iter().map(|unit| {
                    let symbol = match unit.kind() {
                        catalogue::UnitKind::Controller => Icon::System,
                        catalogue::UnitKind::Circuit | catalogue::UnitKind::Circulation => Icon::Circuit,
                        catalogue::UnitKind::HeatPump => Icon::Brand,
                        catalogue::UnitKind::HotWater => Icon::Water,
                        _ => Icon::Parts,
                    };
                    NavLink { label: unit_name(unit), href: unit_href(unit), icon: symbol }
                }).collect(),
                _ => Vec::new(),
            };
            if !parts.is_empty() {
                entries.push(NavEntry::Group { label: t("nav.parts"), icon: Icon::Parts, links: parts });
            }
        }
        entries.push(link("nav.energy", "energy", Icon::Energy));
        entries
    });
    let account_links = Signal::derive(move || {
        let mut entries = Vec::new();
        if level() >= Level::Standard {
            entries.extend([
                page("nav.changes", "changes", Icon::Changes),
                page("nav.errors", "errors", Icon::Errors),
                page("nav.system", "system", Icon::System),
            ]);
        }
        entries.push(page("operating.title", &format!("settings?{}", operating::SHOW_ALL), Icon::Settings));
        entries
    });
    view! {
        <Header
            brand=Signal::derive(|| t("app.title"))
            brand_image=url("mrw-heating.png")
            home=url("")
            nav=nav
            is_current=is_current
            status=Signal::derive(status::status)
            user=Signal::derive(|| session().map(|s| s.username).unwrap_or_default())
            account_links=account_links
            account_notice=ViewFn::from(move || {
                (move || logout_failure.get().map(|failure| view! { <widgets::ErrorBox failure=failure write_failure=true /> })).into_any()
            })
            on_logout=Callback::new(logout)
        >
            {move || active_refresh.get().map(|refresh| view! {
                <button type="button" class="refresh-unit" aria-label=refresh_label title=refresh_label
                    disabled=move || system_page() && state::units_loading()
                    on:click=move |_| refresh.update(|n| *n += 1)>
                    {ui_kit::icons::icon(Icon::Refresh)}
                </button>
            })}
        </Header>
    }
}

#[component]
fn App() -> impl IntoView {
    provide_context(ActivePageRefresh(RwSignal::new(None)));
    provide_context(ui_kit::board::LabelEdits(Callback::new(labels::save)));
    provide_context(ui_kit::board::LabelDrafts(Callback::new(labels::draft)));
    let checked = RwSignal::new(false);
    let startup_failure = RwSignal::new(None::<Failure>);
    let online = window_event_listener(leptos::ev::online, |_| state::check_connection());
    let offline = window_event_listener(leptos::ev::offline, |_| state::check_connection());
    on_cleanup(move || { online.remove(); offline.remove(); });
    spawn_local(async move {
        let mode = get::<AuthAnswer>("/api/auth").await;
        let oidc = mode.as_ref().is_ok_and(|auth| auth.mode == "oidc");
        if let Ok(auth) = &mode { set_auth_mode(auth.mode.clone()); }
        let landing = auth::landing();
        let result: Result<SessionInfo, Failure> = get("/api/session").await;
        match result {
            Ok(info) => {
                if oidc && auth::signed_in(landing.completed) { return; }
                set_login_reason(None);
                set_session(Some(info));
                load_units(false);
            }
            Err(Failure::Api { status: 401, body }) if matches!(body.code.as_str(), "session_expired" | "no_session") => {
                if let Err(failure) = mode {
                    startup_failure.set(Some(failure));
                } else if let Some(failure) = landing.failure.filter(|_| oidc) {
                    set_login_reason(Some(failure));
                } else if body.code == "session_expired" {
                    set_login_reason(Some(body.code));
                } else if oidc && landing.completed {
                    set_login_reason(Some("oidc_session".into()));
                } else if oidc && auth::may_start() {
                    match auth::start() {
                        Ok(()) => return,
                        Err(failure) => startup_failure.set(Some(failure)),
                    }
                }
            }
            Err(failure) => startup_failure.set(Some(failure)),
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
    let opening = Memo::new(move |_| !checked.get() || startup_failure.get().is_some()
        || (session().is_some() && (!units_arrived.get() || !view_ready.get())));
    // Keep the brand and progress indicator from the first browser paint through the first API reads.
    Effect::new(move |_| {
        let Some(document) = web_sys::window().and_then(|window| window.document()) else { return };
        let Some(shell) = document.get_element_by_id("startup") else { return };
        if !opening.get() {
            let _ = shell.set_attribute("hidden", "");
            return;
        }
        let _ = shell.remove_attribute("hidden");
        let failure = startup_failure.get();
        if let Some(status) = document.get_element_by_id("startup-status") {
            let (state, role, label) = match failure {
                Some(failure) => ("failed", "alert", format::failure_text(&failure)),
                None => ("loading", "status", t("app.starting")),
            };
            let _ = shell.set_attribute("data-state", state);
            let _ = status.set_attribute("role", role);
            status.set_text_content(Some(&label));
        }
        if let Ok(Some(retry)) = shell.query_selector("button") {
            retry.set_text_content(Some(&t("ui.view.retry")));
        }
    });
    let router_base = base().trim_end_matches('/').to_owned();
    view! {
        <Router base=router_base>
            {move || {
                if opening.get() {
                    return ().into_any();
                }
                if session().is_none() {
                    return view! { <pages::Login /> }.into_any();
                }
                view! {
                    <div class="app-layout">
                    <Navigation />
                    <main id="main" class="app-main">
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
                    </div>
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
