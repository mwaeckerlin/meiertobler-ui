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
use crate::state::{Failure, SessionInfo, base, get, load_units, post, session, set_auth_mode, set_login_reason, set_session, t, units, url};
use leptos::prelude::*;
use leptos::task::spawn_local;
use leptos_router::components::{Route, Router, Routes};
use leptos_router::hooks::use_location;
use leptos_router::path;
use serde_json::json;
use ui_kit::header::{Header, NavEntry, NavLink, device_account_links, navigation_route};
use ui_kit::icons::Icon;
use ui_kit::view::{Level, level};

#[component]
fn Navigation() -> impl IntoView {
    let (logout, logout_failure) = ui_kit::oidc::logout_action(
        ui_kit::oidc::LogoutFailure::ReportWithIdentityProvider,
        state::generation,
        state::is_current,
        || async { post::<serde_json::Value>("/api/logout", &json!({})).await.map(drop) },
        || set_session(None),
        auth::browser,
    );
    let location = use_location();
    let is_current = navigation_route(base(), location.pathname.into(), location.hash.into());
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
    let account_links = Signal::derive(move || device_account_links(url, url(&format!("settings?{}", operating::SHOW_ALL))));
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
            on_logout=logout
        />
    }
}

#[component]
fn App() -> impl IntoView {
    labels::install();
    let checked = RwSignal::new(false);
    let startup_failure = RwSignal::new(None::<Failure>);
    let online = window_event_listener(leptos::ev::online, |_| state::check_connection());
    let offline = window_event_listener(leptos::ev::offline, |_| state::check_connection());
    on_cleanup(move || { online.remove(); offline.remove(); });
    spawn_local(async move {
        let mode = get::<ui_kit::session::AuthMode>("/api/auth").await;
        let oidc = mode.as_ref().is_ok_and(|auth| auth.mode == "oidc");
        if let Ok(auth) = &mode { set_auth_mode(auth.mode.clone()); }
        let browser = auth::browser();
        let landing = browser.landing();
        let result: Result<SessionInfo, Failure> = get("/api/session").await;
        match result {
            Ok(info) => {
                if oidc && browser.signed_in(landing.completed) { return; }
                set_login_reason(None);
                set_session(Some(info));
                load_units(false);
            }
            Err(Failure::Api { status: 401, body }) if matches!(body.code.as_str(), "session_expired" | "no_session") => {
                if let Err(failure) = mode {
                    startup_failure.set(Some(failure));
                } else if oidc {
                    if browser.continue_sign_in(landing) { return; }
                } else if body.code == "session_expired" {
                    set_login_reason(Some(body.code));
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
    ui_kit::session::watch_session(
        || session().is_some(), state::generation,
        || { userview::load(); status::start(); }, || (),
    );
    Effect::new(move |_| {
        if session().is_none() {
            units_arrived.set(false);
        } else if units().is_some() {
            units_arrived.set(true);
        }
    });
    let view_ready = Memo::new(move |_| ui_kit::view::stored().is_some());
    let opening = ui_kit::startup::while_opening(checked, startup_failure, || session().is_some(),
        move || units_arrived.get() && view_ready.get(), format::failure_text);
    let router_base = base().trim_end_matches('/').to_owned();
    view! {
        <Router base=router_base>
            <ui_kit::pages::ApplicationShell opening=opening.into() signed_in=Signal::derive(|| session().is_some())
                use_identity_provider=Signal::derive(ui_kit::session::oidc)
                identity_provider=ViewFn::from(|| view! { <pages::OidcStatus /> })
                login=ViewFn::from(|| view! { <pages::Login /> })
                header=ViewFn::from(|| view! { <Navigation /> })
                routes=ViewFn::from(|| view! {
                    <Routes fallback=|| view! { <ui_kit::pages::NotFound home=url("") /> }>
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
                }) />
        </Router>
    }
}

fn main() {
    ui_kit::startup::install_console_panic_hook();
    ui_kit::text::install(ui_kit::text::LANGUAGES_CH.to_vec(), state::translate, state::LANGUAGE_KEY);
    ui_kit::text::install_glossary(i18n::abbreviations());
    leptos::mount::mount_to_body(App);
}
