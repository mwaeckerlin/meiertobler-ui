//! Shared page header with navigation, installation status, running commands and an account
//! menu containing language, display level, settings and sign-out controls.
//!
//! The header measures the space needed by the one-row `wide` and `compact` layouts. It
//! remeasures when the window or header changes size, navigation text or the current page
//! changes, or the user, status, language or display level changes. `wide` shows page links,
//! including the links in each group when their combined width fits. The next candidate keeps groups;
//! `compact` places them in a panel opened by «Menü» before the brand.
//! If neither fits, `tight` uses two rows: «Menü» and the brand, then status, running commands
//! and the account icon. All navigation destinations remain reachable. The account menu shows
//! the full user name in every layout.

use crate::icons::{Icon, icon, menu_item_label};
use crate::popover::Popover;
use crate::text::{Language, abbreviated, languages, language, set_language, t, tf};
use crate::view::{Level, LevelChoice, SaveNote, level};
use leptos::html;
use leptos::prelude::*;
use std::cell::RefCell;
use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;
use web_sys::HtmlElement;

/// The observers of the header, with their callbacks: the pages (a new current page, a new label)
/// and the width the header has (a scroll bar that comes or goes, not only a resized window).
struct Watch {
    pages: web_sys::MutationObserver,
    width: web_sys::ResizeObserver,
    _callbacks: (Closure<dyn FnMut()>, Closure<dyn FnMut()>),
}

thread_local! {
    static WATCH: RefCell<Option<Watch>> = const { RefCell::new(None) };
}

/// Stops the observers of the header.
fn unwatch() {
    if let Some(watch) = WATCH.with(|w| w.borrow_mut().take()) {
        watch.pages.disconnect();
        watch.width.disconnect();
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct NavLink {
    pub label: String,
    pub href: String,
    /// Icon beside the label in a menu.
    pub icon: Icon,
}

/// Whether an application link addresses the route currently shown.
pub fn current_route(base: &str, pathname: &str, href: &str) -> bool {
    let base = base.trim_end_matches('/');
    fn relative<'a>(base: &str, path: &'a str) -> &'a str {
        let path = path.split(['?', '#']).next().unwrap_or(path);
        path.strip_prefix(base)
            .filter(|rest| rest.is_empty() || rest.starts_with('/'))
            .unwrap_or(path)
            .trim_end_matches('/')
    }
    relative(base, pathname) == relative(base, href)
}

/// Highlights the current route and returns the main scroll area to the top on page changes.
pub fn navigation_route(base: String, pathname: Signal<String>, hash: Signal<String>) -> Callback<String, bool> {
    Effect::new(move |_| {
        pathname.track();
        if hash.get_untracked().is_empty()
            && let Some(main) = document().get_element_by_id("main")
        {
            main.set_scroll_top(0);
        }
    });
    Callback::new(move |href: String| current_route(&base, &pathname.get(), &href))
}

/// The fault log link used in the account and status menus.
pub fn device_error_link(href: impl Fn(&str) -> String) -> NavLink {
    NavLink { label: t("nav.errors"), href: href("errors"), icon: Icon::Errors }
}

/// Account destinations shared by device applications.
pub fn device_account_links(href: impl Fn(&str) -> String, settings: String) -> Vec<NavLink> {
    let mut links = Vec::new();
    if level() >= Level::Standard {
        links.extend([
            NavLink { label: t("nav.changes"), href: href("changes"), icon: Icon::Changes },
            device_error_link(&href),
            NavLink { label: t("nav.system"), href: href("system"), icon: Icon::System },
        ]);
    }
    links.push(NavLink { label: t("operating.title"), href: settings, icon: Icon::Settings });
    links
}

/// An entry of the navigation: a page, or a group of pages behind one menu.
#[derive(Clone, Debug, PartialEq)]
pub enum NavEntry {
    Link(NavLink),
    Group { label: String, icon: Icon, links: Vec<NavLink> },
}

/// A line of the status panel, or a running command beside the status button; `state` is one
/// of `ok`, `info`, `warning`, `error` and `loading`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StatusRow {
    pub state: &'static str,
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct StatusGroup {
    pub title: String,
    pub rows: Vec<StatusRow>,
}

/// What the status button shows: the state of its dot, its short text, the groups of its panel,
/// the running commands that get a button of their own, and the links at the foot of the panel.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    pub state: &'static str,
    pub text: String,
    pub groups: Vec<StatusGroup>,
    pub commands: Vec<StatusRow>,
    pub links: Vec<NavLink>,
}

/// Header layouts in selection order, used as `data-layout` values. The final layout is the
/// fallback when neither one-row layout fits.
pub const LAYOUTS: [&str; 3] = ["wide", "compact", "tight"];

/// A native select with language names in their own language. The compact variant uses the
/// language icon and a translated accessible name. A surrounding heading can label the field
/// through `labelled_by`. Without `on_change`, a selection applies through `set_language`.
///
/// Draft mode, for a page that saves the language with its other settings: `value` is the code
/// the control shows (the page's draft), and `on_change` receives the chosen code instead of
/// `set_language`. The language in effect changes only when the page applies its draft.
#[component]
pub fn LanguageChoice(
    name: &'static str,
    #[prop(optional)] compact: bool,
    #[prop(optional)] labelled_by: Option<&'static str>,
    #[prop(optional, into)] value: Option<Signal<String>>,
    #[prop(optional)] on_change: Option<Callback<String>>,
) -> impl IntoView {
    let id = format!("{name}-select");
    let label = (labelled_by.is_none() && !compact).then(|| view! { <label for=id.clone()>{move || t("ui.nav.language")}</label> });
    let shown = move || value.map_or_else(language, |v| v.get());
    view! {
        <div class="language-choice">
            {label}
            <span class="language-field">
                {icon(Icon::Languages)}
                <select
                    id=id.clone()
                    name=name
                    aria-labelledby=labelled_by
                    aria-label=move || (compact && labelled_by.is_none()).then(|| t("ui.nav.language"))
                    prop:value=shown
                    on:change=move |ev| {
                        let chosen = event_target_value(&ev);
                        if let Some(found) = languages().into_iter().find(|l| l.code == chosen) {
                            match on_change {
                                Some(change) => change.run(found.code.to_owned()),
                                None => set_language(found.code),
                            }
                        }
                    }
                >
                    {languages()
                        .into_iter()
                        .map(|Language { code, name: native, .. }| view! { <option value=code lang=code selected=move || shown() == code>{native}</option> })
                        .collect_view()}
                </select>
                {icon(Icon::Chevron)}
            </span>
        </div>
    }
}

/// Reads a computed CSS length in pixels, returning zero when it cannot be read or parsed.
fn length(style: &web_sys::CssStyleDeclaration, property: &str) -> f64 {
    style.get_property_value(property).ok().and_then(|v| v.trim_end_matches("px").parse().ok()).unwrap_or(0.0)
}

/// Whether the parts of the header stand in one line of its width in the layout it has now. A
/// part out of the flow (none, or the open menu panel) takes no place; the navigation of the wide
/// layout needs the width of all its pages in one line.
fn fits(header: &HtmlElement, parts: &[HtmlElement], nav: &HtmlElement, list: &HtmlElement) -> bool {
    let Some(window) = web_sys::window() else { return true };
    let Some(style) = window.get_computed_style(header).ok().flatten() else { return true };
    let mut needed = length(&style, "padding-left") + length(&style, "padding-right");
    let mut count = 0;
    for part in parts {
        let Some(own) = window.get_computed_style(part).ok().flatten() else { continue };
        let display = own.get_property_value("display").unwrap_or_default();
        let position = own.get_property_value("position").unwrap_or_default();
        if display == "none" || position == "absolute" || position == "fixed" {
            continue;
        }
        needed += if part == nav { f64::from(list.scroll_width()) } else { part.get_bounding_client_rect().width() };
        count += 1;
    }
    needed += length(&style, "column-gap") * f64::from(count.max(1) - 1);
    needed <= f64::from(header.client_width()) + 1.0
}

#[component]
pub fn Header(
    brand: Signal<String>,
    #[prop(optional)] brand_image: Option<String>,
    home: String,
    nav: Signal<Vec<NavEntry>>,
    /// Whether an address is the page shown now.
    is_current: Callback<String, bool>,
    status: Signal<Status>,
    user: Signal<String>,
    /// The pages reached through the account menu.
    account_links: Signal<Vec<NavLink>>,
    #[prop(optional)] account_notice: Option<ViewFn>,
    #[prop(optional)] logout_available: Option<Signal<bool>>,
    on_logout: Callback<()>,
    /// Optional page actions immediately before the installation status.
    #[prop(optional)] children: Option<Children>,
) -> impl IntoView {
    // the menu of a narrow window, the open group, the status panel and the account menu
    let menu = RwSignal::new(false);
    let group = RwSignal::new(None::<String>);
    let status_open = RwSignal::new(false);
    let account_open = RwSignal::new(false);
    let header = NodeRef::<html::Header>::new();
    let brand_link = NodeRef::<html::A>::new();
    let menu_button = NodeRef::<html::Button>::new();
    let navigation = NodeRef::<html::Nav>::new();
    let list = NodeRef::<html::Ul>::new();
    let status_area = NodeRef::<html::Div>::new();
    let account = NodeRef::<html::Div>::new();
    // Apply and measure each candidate synchronously, then keep the first fitting layout
    // or the final fallback.
    let fit = move || {
        let (Some(h), Some(b), Some(m), Some(n), Some(l), Some(s), Some(a)) = (
            header.get_untracked(),
            brand_link.get_untracked(),
            menu_button.get_untracked(),
            navigation.get_untracked(),
            list.get_untracked(),
            status_area.get_untracked(),
            account.get_untracked(),
        ) else {
            return;
        };
        let h: HtmlElement = h.unchecked_into();
        let n: HtmlElement = n.unchecked_into();
        let l: HtmlElement = l.unchecked_into();
        let menu_scroll = menu.get_untracked().then(|| n.scroll_top());
        let parts = [b.unchecked_into::<HtmlElement>(), m.unchecked_into(), n.clone(), s.unchecked_into(), a.unchecked_into()];
        // Prefer the full account name. If an alert needs that space, keep its text in
        // the row and use the account icon before moving the whole page down a row.
        let alert = matches!(status.get_untracked().state, "warning" | "error");
        let _ = h.remove_attribute("data-account-icon");
        let _ = h.set_attribute("data-layout", LAYOUTS[0]);
        let _ = h.set_attribute("data-inline-groups", "");
        let inline = fits(&h, &parts, &n, &l);
        if !inline { let _ = h.remove_attribute("data-inline-groups"); }
        let last = LAYOUTS.len() - 1;
        let wide = inline || LAYOUTS.into_iter().enumerate().find(|(i, layout)| {
            let _ = h.set_attribute("data-layout", layout);
            if *i == last || fits(&h, &parts, &n, &l) {
                return true;
            }
            if *layout == "compact" && alert {
                let _ = h.set_attribute("data-account-icon", "");
                if fits(&h, &parts, &n, &l) {
                    return true;
                }
                let _ = h.remove_attribute("data-account-icon");
            }
            false
        }) == Some((0, LAYOUTS[0]));
        if inline && group.get_untracked().is_some() {
            group.set(None);
        }
        if let Some(scroll_top) = menu_scroll {
            if wide {
                menu.set(false);
            } else if scroll_top > 0 {
                // Measuring the wide layout temporarily removes the menu's scroll container.
                n.set_scroll_top(scroll_top);
            }
        }
    };
    // measured anew when the window changes its width and when the parts change their text
    Effect::new(move |_| {
        nav.track();
        user.track();
        status.track();
        brand.track();
        let _ = (language(), level());
        fit();
    });
    // measured anew when the current page or a label of the pages changes: the current tab is set
    // in bold, so a change of the page alone changes the width the pages need; and when the width
    // of the header changes without a resized window. A change of the pages is measured before the
    // next paint; a change of the width in the frame after it, so the observer never sees its own
    // change of the layout within one round.
    Effect::new(move |_| {
        let (Some(h), Some(l), Some(s)) = (header.get(), list.get(), status_area.get()) else { return };
        unwatch();
        let on_pages = Closure::<dyn FnMut()>::new(move || fit());
        let on_width = Closure::<dyn FnMut()>::new(move || request_animation_frame(fit));
        let (Ok(pages), Ok(width)) = (
            web_sys::MutationObserver::new(on_pages.as_ref().unchecked_ref()),
            web_sys::ResizeObserver::new(on_width.as_ref().unchecked_ref()),
        ) else {
            return;
        };
        let options = web_sys::MutationObserverInit::new();
        options.set_subtree(true);
        options.set_child_list(true);
        options.set_character_data(true);
        options.set_attributes(true);
        options.set_attribute_filter(&js_sys::Array::of2(&"aria-current".into(), &"data-current".into()));
        let _ = pages.observe_with_options(&l, &options);
        let actions = web_sys::MutationObserverInit::new();
        actions.set_child_list(true);
        let _ = pages.observe_with_options(&s, &actions);
        width.observe(&h);
        WATCH.with(|w| *w.borrow_mut() = Some(Watch { pages, width, _callbacks: (on_pages, on_width) }));
    });
    let resized = window_event_listener(leptos::ev::resize, move |_| fit());
    let escape = window_event_listener(leptos::ev::keydown, move |event| {
        if event.key() == "Escape" {
            let _ = menu.try_set(false);
            let _ = group.try_set(None);
        }
    });
    // a click outside an open group closes it; a click outside the open menu closes the menu
    let outside = window_event_listener(leptos::ev::pointerdown, move |event| {
        let target = event.target().and_then(|t| t.dyn_into::<web_sys::Element>().ok());
        let within = |selector: &str| target.as_ref().is_some_and(|e| e.closest(selector).ok().flatten().is_some());
        if !within("li.group") {
            let _ = group.try_set(None);
        }
        if !within("nav.tabs, .menu-button") {
            let _ = menu.try_set(false);
        }
    });
    on_cleanup(move || {
        resized.remove();
        escape.remove();
        outside.remove();
        unwatch();
    });
    let close_all = move || {
        menu.set(false);
        group.set(None);
    };
    let label = |symbol, text: &str| menu_item_label(symbol, abbreviated(text)).into_any();
    let link = move |entry: NavLink| {
        let href = entry.href.clone();
        let current = move || is_current.run(href.clone()).then_some("page");
        view! {
            <li>
                <a href=entry.href on:click=move |_| close_all() aria-current=current>
                    {label(entry.icon, &entry.label)}
                </a>
            </li>
        }
    };
    let entries = move || {
        nav.get()
            .into_iter()
            .map(|entry| match entry {
                NavEntry::Link(l) => link(l).into_any(),
                NavEntry::Group { label: name, icon: group_icon, links } => {
                    let key = name.clone();
                    let toggle_key = key.clone();
                    let open = move || group.get().as_deref() == Some(key.as_str());
                    let open_attr = open.clone();
                    let hrefs: Vec<String> = links.iter().map(|l| l.href.clone()).collect();
                    let holds_current = move || hrefs.iter().any(|h| is_current.run(h.clone()));
                    view! {
                        <li class="group" data-open=move || open_attr().to_string()>
                            <button
                                type="button"
                                class="group-toggle"
                                aria-expanded=move || open().to_string()
                                data-current=move || holds_current().to_string()
                                on:click=move |_| group.update(|g| *g = if g.as_deref() == Some(toggle_key.as_str()) { None } else { Some(toggle_key.clone()) })
                            >
                                 {label(group_icon, &name)}
                                <span class="chevron">{icon(Icon::Chevron)}</span>
                            </button>
                            <ul class="group-links">{links.into_iter().map(link).collect_view()}</ul>
                        </li>
                    }
                    .into_any()
                }
            })
            .collect_view()
    };
    let status_button = NodeRef::<leptos::html::Button>::new();
    let account_button = NodeRef::<leptos::html::Button>::new();
    let close_status = Callback::new(move |_: ()| status_open.set(false));
    let close_account = Callback::new(move |_: ()| account_open.set(false));
    let status_label = Signal::derive(move || tf("ui.status.label", &[("state", status.get().text)]));
    let account_label = Signal::derive(move || t("ui.nav.account"));
    let user_text = move || {
        let level = level();
        if level == Level::Standard { user.get() } else { format!("{} · {}", user.get(), level.name()) }
    };
    view! {
        // the order of the document is the order on the screen in every layout: «Menü» (hidden in
        // the wide layout), the brand, the pages, the status and the account
        <header class="top" node_ref=header data-layout=LAYOUTS[0]>
            <button
                type="button"
                class="menu-button"
                node_ref=menu_button
                aria-controls="primary-navigation"
                aria-expanded=move || menu.get().to_string()
                on:click=move |_| menu.update(|open| *open = !*open)
            >
                {move || icon(if menu.get() { Icon::Close } else { Icon::Menu })}
                <span class="label">{move || t("ui.nav.menu")}</span>
            </button>
            <a class="brand" href=home node_ref=brand_link>
                <span class="mark">{
                    brand_image.map(|src| view! { <img src=src alt="" width="32" height="32" /> }.into_any())
                        .unwrap_or_else(|| icon(Icon::Brand).into_any())
                }</span>
                <span class="name">{move || abbreviated(&brand.get())}</span>
            </a>
            <nav
                id="primary-navigation"
                class="tabs"
                node_ref=navigation
                data-open=move || menu.get().to_string()
                aria-label=move || t("ui.nav.label")
            >
                <ul node_ref=list>{entries}</ul>
            </nav>
            <div class="status-area" node_ref=status_area>
                {children.map(|actions| actions())}
                <button
                    type="button"
                    class="status"
                    node_ref=status_button
                    data-state=move || status.get().state
                    aria-expanded=move || status_open.get().to_string()
                    aria-label=move || status_label.get()
                    title=move || status.get().text
                    on:click=move |_| status_open.update(|o| *o = !*o)
                >
                    <span class="text">{move || abbreviated(&status.get().text)}</span>
                    <span class="short" aria-hidden="true">{move || t("ui.status.short")}</span>
                    <span class="status-ok-symbol">{icon(Icon::CircleCheck)}</span>
                </button>
                {move || {
                    status
                        .get()
                        .commands
                        .into_iter()
                        .map(|c| view! {
                            <button type="button" class="command" data-state=c.state on:click=move |_| status_open.set(true)>
                                <span class="label">{abbreviated(&c.text)}</span>
                            </button>
                        })
                        .collect_view()
                }}
                <Popover anchor=status_button open=status_open.into() on_dismiss=close_status label=status_label closable=Signal::derive(|| true)>
                    {move || {
                        let s = status.get();
                        view! {
                            <div class="status-panel">
                                {s.groups
                                    .into_iter()
                                    .map(|g| view! {
                                        <section>
                                            <h2>{abbreviated(&g.title)}</h2>
                                            {g.rows.into_iter().map(|r| view! { <p class="dot" data-state=r.state>{abbreviated(&r.text)}</p> }).collect_view()}
                                        </section>
                                    })
                                    .collect_view()}
                                <p class="links">
                                    {s.links
                                        .into_iter()
                                        .map(|l| view! {
                                            <a href=l.href on:click=move |_| status_open.set(false)>
                                                 {label(l.icon, &l.label)}
                                            </a>
                                        })
                                        .collect_view()}
                                </p>
                            </div>
                        }
                    }}
                </Popover>
            </div>
            <div class="account" node_ref=account>
                <button
                    type="button"
                    class="account-button"
                    node_ref=account_button
                    aria-label=user_text
                    aria-expanded=move || account_open.get().to_string()
                    on:click=move |_| account_open.update(|o| *o = !*o)
                >
                    {icon(Icon::Account)}
                    <span class="label">{user_text}</span>
                </button>
                <Popover anchor=account_button open=account_open.into() on_dismiss=close_account label=account_label
                    closable=Signal::derive(|| true) omit_close=Signal::derive(|| true)>
                    <div class="account-panel">
                        <p class="account-name">{icon(Icon::Account)}<span>{user_text}</span></p>
                        <LanguageChoice name="language-menu" compact=true />
                        <LevelChoice compact=true name="level-menu" />
                        <div class="menu-actions">
                            {move || account_links.get().into_iter().map(|entry| {
                                let href = entry.href.clone();
                                view! {
                                    <a class="menu-item" href=entry.href aria-current=move || is_current.run(href.clone()).then_some("page")
                                        on:click=move |_| account_open.set(false)>
                                        {label(entry.icon, &entry.label)}
                                    </a>
                                }
                            }).collect_view()}
                            {move || logout_available.is_none_or(|available| available.get()).then(|| view! {
                                <button type="button" class="menu-item logout" on:click=move |_| on_logout.run(())>
                                    {menu_item_label(Icon::Logout, move || t("ui.nav.logout"))}
                                </button>
                            })}
                        </div>
                        {account_notice.map(|notice| notice.run())}
                    </div>
                </Popover>
            </div>
        </header>
        <SaveNote />
    }
}
