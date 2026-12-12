//! The login, the page of one unit with all its datapoints, and the system page.

use crate::format::{heat_pump_model, unit_href, unit_name};
use crate::state::{
    Failure, SessionInfo, UnitConfig, auth_mode, get, load_units, login_reason, post, set_login_reason, set_session, t, tf,
    unit_path, units, url,
};
use crate::widgets::{DatapointRow, ErrorBox, read_time};
use catalogue::{Catalogue, DataType, Datapoint, Unit};
use leptos::prelude::*;
use leptos::task::spawn_local;
use leptos_router::hooks::use_params_map;
use serde_json::{Value, json};
use ui_kit::board::{CardTitle, CardTitleLevel};

fn oidc() -> bool {
    auth_mode().as_deref() == Some("oidc")
}

/// The reason a login page names: its own text, or the message of the failure behind it.
fn reason_text(code: &str) -> String {
    let key = format!("reason.{code}");
    if i18n::table(crate::state::lang()).contains_key(&key) {
        t(&key)
    } else {
        crate::format::failure_text(&Failure::from(crate::state::ErrorBody { code: code.to_owned(), message: String::new(), params: Value::Null }))
    }
}

struct LoginHelpLinks;

impl ui_kit::help::HelpLinks for LoginHelpLinks {
    fn link(&self, kind: &str, value: &str, _close: Callback<()>) -> Option<AnyView> {
        let href = match (kind, value) {
            ("setup", "device") => "http://192.168.8.1",
            ("setup", "video") => "https://vimeo.com/1196581175/b0731c6dd2?fe=ec&fl=ip",
            _ => return None,
        };
        let label = if value == "video" { t("login.setup_video") } else { href.into() };
        Some(view! { <a href=href rel="external noopener" target="_blank">{label}</a> }.into_any())
    }
}

#[component]
pub fn Login() -> impl IntoView {
    let setup_links: std::sync::Arc<dyn ui_kit::help::HelpLinks> = std::sync::Arc::new(LoginHelpLinks);
    let username = RwSignal::new(String::new());
    let password = RwSignal::new(String::new());
    let busy = RwSignal::new(false);
    let failure = RwSignal::new(None::<Failure>);
    let submit = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        busy.set(true);
        failure.set(None);
        let body = json!({ "username": username.get_untracked(), "password": password.get_untracked() });
        spawn_local(async move {
            let result = post::<SessionInfo>("/api/login", &body).await;
            let _ = busy.try_set(false);
            match result {
                Ok(info) => {
                    set_login_reason(None);
                    set_session(Some(info));
                    load_units(true);
                }
                Err(error) => {
                    let _ = failure.try_set(Some(error));
                }
            }
        });
    };
    view! {
        <main class="login" id="main">
            <div class="login-heading">
                <h1>{move || t("app.title")}</h1>
                <ui_kit::header::LanguageChoice name="language-login" compact=true />
            </div>
            {move || login_reason().map(|code| view! { <p class="message warning" role="alert" data-reason=code.clone()>{reason_text(&code)}</p> })}
            <Show
                when=move || !oidc()
                fallback=move || {
                    view! {
                        <p>
                            // rel="external": the router of the page leaves the click to the browser, which asks the server
                            <a class="button primary" rel="external" href=url("auth/login")
                                on:click=move |_| crate::auth::remember_destination()>{move || t("login.oidc")}</a>
                        </p>
                    }
                }
            >
            <div class="login-intro">
                <ui_kit::help::Help
                    name=Signal::derive(|| t("login.setup_name"))
                    text=Signal::derive(|| t("login.setup_help"))
                    links=setup_links.clone()
                    caption=Some(Callback::new(|trigger| view! {
                        <p>{ui_kit::help::label_with_help(Signal::derive(|| t("login.intro")), trigger)}</p>
                    }.into_any()))
                />
            </div>
            <form on:submit=submit>
                <label>
                    <span>{move || t("login.username")}</span>
                    <input
                        name="username"
                        autocomplete="username"
                        required
                        prop:value=move || username.get()
                        on:input=move |ev| username.set(event_target_value(&ev))
                    />
                </label>
                <label>
                    <span>{move || t("login.password")}</span>
                    <input
                        name="password"
                        type="password"
                        autocomplete="current-password"
                        required
                        prop:value=move || password.get()
                        on:input=move |ev| password.set(event_target_value(&ev))
                    />
                </label>
                <button type="submit" class="primary" disabled=move || busy.get()>
                    {move || t(if busy.get() { "login.checking" } else { "login.submit" })}
                </button>
            </form>
            </Show>
            {move || failure.get().map(|f| view! { <ErrorBox failure=f /> })}
        </main>
    }
}

/// Which group of the unit page a datapoint belongs to.
fn group_of(dp: &Datapoint) -> &'static str {
    if dp.writable() {
        "group.settings"
    } else if dp.labels.is_some() || dp.data_type == DataType::Boolean {
        "group.states"
    } else {
        "group.readings"
    }
}

#[component]
fn DeviceStatus(config: Option<UnitConfig>, failure: Option<Failure>, #[prop(optional)] loading: bool, #[prop(optional)] indicator: bool, #[prop(optional)] inventory: bool) -> impl IntoView {
    move || {
        let (state, label) = match (&config, &failure) {
            (Some(c), _) if c.enabled => ("success", t("unit.enabled")),
            (Some(_), _) => ("warning", t("system.disabled_units")),
            (None, Some(Failure::Api { body, .. })) if inventory && matches!(body.code.as_str(), "device_not_available" | "device_not_found") => ("quiet", t("system.unit_absent")),
            (_, Some(e)) if crate::state::offline_target().is_some() && e.is_connection_loss() => ("quiet", t("value.no_reading")),
            (_, Some(e)) => ("error", crate::format::failure_text(e)),
            _ if loading => ("loading", t("unit.config_loading")),
            _ => ("quiet", t("value.unknown")),
        };
        if indicator {
            let accessible_label = label.clone();
            view! {
                <span class="device-status device-indicator dot" data-state=state role="img" tabindex="0" aria-label=accessible_label>
                    <span class="device-status-tip" aria-hidden="true">{label}</span>
                </span>
            }.into_any()
        } else {
            view! { <span class="device-status dot" data-state=state>{label}</span> }.into_any()
        }
    }
}

#[component]
pub fn UnitView(unit: Unit) -> impl IntoView {
    let catalogue = Catalogue::embedded();
    let refresh = crate::page_refresh();
    let config = RwSignal::new(None::<Result<UnitConfig, Failure>>);
    // a link of a help text leads here with `#dp-<id>`: that row comes into view, marked
    let hash = leptos_router::hooks::use_location().hash;
    Effect::new(move |_| {
        if let Some(id) = hash.get().trim_start_matches('#').strip_prefix("dp-").and_then(|n| n.parse::<u32>().ok()) {
            crate::widgets::reveal_datapoint(id);
        }
    });
    on_connection_restored(move || {
        refresh.update(|n| *n += 1);
    });
    Effect::new(move |_| {
        let requested = refresh.get();
        spawn_local(async move {
            let result = get::<UnitConfig>(&format!("{}/config", unit_path(unit))).await;
            if refresh.try_get_untracked() == Some(requested) {
                if let Ok(current) = &result
                    && crate::state::cached_path_at(&format!("{}/config", unit_path(unit))).is_none() {
                    crate::state::update_unit_config(unit, current);
                }
                let _ = config.try_set(Some(result));
            }
        });
    });
    // the last change of every setting, read again after each write and each refresh
    let latest = RwSignal::new(None::<crate::state::ChangesAnswer>);
    let written = RwSignal::new(0u32);
    Effect::new(move |_| {
        written.track();
        refresh.track();
        spawn_local(async move {
            if let Ok(answer) = get::<crate::state::ChangesAnswer>(&format!("/api/changes/latest?unit={}", unit.key())).await {
                let _ = latest.try_set(Some(answer));
            }
        });
    });
    let groups = ["group.readings", "group.states", "group.settings"];
    let tables = groups
        .into_iter()
        .filter_map(|group| {
            let datapoints: Vec<&'static Datapoint> = catalogue.datapoints_of(unit).filter(|dp| group_of(dp) == group).collect();
            if datapoints.is_empty() {
                return None;
            }
            let visible = Memo::new(move |_| {
                let requested = hash.get().trim_start_matches("#dp-").parse::<u32>().ok();
                let expert = ui_kit::view::level() == ui_kit::view::Level::Expert;
                datapoints.iter().copied().filter(|dp| expert || requested == Some(dp.id)
                    || (dp.id == 5801 && crate::circuit_preferences::is_pool(unit))
                    || crate::circuit_preferences::visible(unit, dp.id)).collect::<Vec<_>>()
            });
            let heading = format!("{}-{}", unit.key().replace('/', "-"), group.replace('.', "-"));
            let labelled_by = heading.clone();
            Some(view! {
                <section class="datapoints" aria-labelledby=labelled_by hidden=move || visible.with(Vec::is_empty)>
                    <h2 id=heading>{move || t(group)}</h2>
                    <div class="scroll">
                        <table class="datapoints-table">
                            // one column definition for all three tables of every unit page
                            <colgroup>
                                <col class="col-name" />
                                <col class="col-value" />
                                <col class="col-range" />
                            </colgroup>
                            <thead>
                                <tr>
                                    <th scope="col">{move || t("table.datapoint")}</th>
                                    <th scope="col">{move || t("table.value")}</th>
                                    <th scope="col">{move || t("table.range")}</th>
                                </tr>
                            </thead>
                            <tbody>
                                <For each=move || visible.get() key=|dp| dp.id
                                    children=move |dp| view! { <DatapointRow unit=unit dp=dp refresh=refresh.read_only() latest=latest written=written /> } />
                            </tbody>
                        </table>
                    </div>
                </section>
            })
        })
        .collect_view();
    let status = move || match config.get() {
        None => view! { <DeviceStatus config=None failure=None loading=true indicator=true /> }.into_any(),
        Some(Err(failure)) => view! { <DeviceStatus config=None failure=Some(failure) indicator=true /> }.into_any(),
        Some(Ok(config)) => view! { <DeviceStatus config=Some(config) failure=None indicator=true /> }.into_any(),
    };
    let detail = move || match config.get() {
        Some(Err(failure)) => {
            let detail = failure.detail();
            let show_details = !detail.is_empty() && !(failure.is_connection_loss() && crate::state::offline_target().is_some());
            show_details.then(|| view! { <details><summary>{move || t("error.details")}</summary><p class="detail">{detail}</p></details> }).into_any()
        }
        Some(Ok(_)) => read_time(&format!("{}/config", unit_path(unit))).into_any(),
        None => ().into_any(),
    };
    view! {
        <section class="unit" data-unit=unit.key()>
            <header class="device-heading">
                <div class="device-identity">
                    <div class="device-name">
                        <crate::circuit_preferences::UnitHeading unit=unit />
                        <span class="device-operation" role="status">{status}</span>
                    </div>
                    {move || crate::format::unit_designation(unit, &unit_name(unit)).map(|kind| view! { <small class="unit-designation">{kind}</small> })}
                    {detail}
                </div>
            </header>
            <div class="unit-groups">{tables}</div>
            {(unit.kind() == catalogue::UnitKind::Circuit).then(|| view! { <crate::energy_history::CircuitHistory unit=unit /> })}
        </section>
    }
}

#[component]
pub fn UnitPage() -> impl IntoView {
    let params = use_params_map();
    move || {
        let map = params.read();
        let unit = match (map.get("subsystem"), map.get("instance")) {
            (Some(s), Some(i)) => s.parse().ok().zip(i.parse().ok()).map(|(s, i)| Unit::sub(s, i)),
            _ => Some(Unit::Controller),
        };
        match unit.filter(|u| *u == Unit::Controller || Catalogue::embedded().knows(*u)) {
            Some(unit) => view! { <UnitView unit=unit /> }.into_any(),
            None => view! { <NotFound /> }.into_any(),
        }
    }
}

#[component]
pub fn ControllerPage() -> impl IntoView {
    view! { <UnitView unit=Unit::Controller /> }
}

#[component]
pub fn NotFound() -> impl IntoView {
    view! {
        <section>
            <h1>{move || t("notfound.title")}</h1>
            <p><a href=url("")>{move || t("nav.overview")}</a></p>
        </section>
    }
}

fn document_rows(value: &Value) -> Vec<(String, String)> {
    match value.as_object() {
        Some(map) => map.iter().map(|(k, v)| (k.clone(), v.as_str().map(str::to_owned).unwrap_or_else(|| v.to_string()))).collect(),
        None => vec![(String::new(), value.to_string())],
    }
}

/// A returning server may have newer readings even while the heating system is still offline.
pub(crate) fn on_connection_restored(f: impl Fn() + 'static) {
    use crate::state::OfflineTarget;
    let link = Memo::new(move |_| crate::state::offline_target());
    Effect::new(move |previous: Option<Option<OfflineTarget>>| {
        let current = link.get();
        if matches!((previous.flatten(), current), (Some(_), None) | (Some(OfflineTarget::Backend), Some(OfflineTarget::Device))) {
            f();
        }
        current
    });
}

#[component]
fn Document(title: &'static str, url: &'static str) -> impl IntoView {
    let answer = RwSignal::new(None::<Result<Value, Failure>>);
    let load = move || spawn_local(async move {
        let result = get::<Value>(url).await;
        let _ = answer.try_set(Some(result));
    });
    load();
    on_connection_restored(load);
    view! {
        <section class="document" data-document=title>
            <CardTitle level=CardTitleLevel::Section>{move || t(title)}</CardTitle>
            {move || match answer.get() {
                None => view! { <p class="message info" role="status">{t("value.loading")}</p> }.into_any(),
                Some(Err(failure)) => view! { <ErrorBox failure=failure /> }.into_any(),
                Some(Ok(value)) => view! {
                    <dl>
                        {document_rows(&value)
                            .into_iter()
                            .map(|(k, v)| {
                                let label = t(&format!("field.{k}"));
                                view! { <dt>{ui_kit::text::abbreviated(&label)}</dt><dd data-field=k>{ui_kit::text::abbreviated(&v)}</dd> }
                            })
                            .collect_view()}
                    </dl>
                    {move || read_time(url)}
                }
                .into_any(),
            }}
        </section>
    }
}

#[derive(Clone, Debug, serde::Deserialize, PartialEq)]
struct RecorderStatus {
    last_round: Option<f64>,
    #[serde(default)]
    last_settings_round: Option<f64>,
    last_maintenance: Option<f64>,
    last_error: Option<Value>,
}

#[derive(Clone, Debug, serde::Deserialize, PartialEq)]
struct RecorderInfo {
    active: bool,
    interval_seconds: f64,
    login: crate::operating::RecorderLogin,
    status: RecorderStatus,
}

/// Whether the history is recorded, when the last sample was taken, and the last failure.
#[component]
fn RecorderPanel(info: RwSignal<Option<Result<RecorderInfo, Failure>>>) -> impl IntoView {
    let when = |at: Option<f64>| at.map(|time| crate::format::date_time(time).replace('\u{a0}', " ")).unwrap_or_else(|| t("system.recorder_never"));
    view! {
        <section class="recorder">
            <CardTitle level=CardTitleLevel::Section>{move || t("system.recorder")}</CardTitle>
            {move || match info.get() {
                None => view! { <p class="message info" role="status">{t("value.loading")}</p> }.into_any(),
                Some(Err(failure)) => view! { <ErrorBox failure=failure /> }.into_any(),
                Some(Ok(info)) if !info.active => {
                    view! { <p class="message info" data-recorder="inactive">{t("system.recorder_inactive")}</p> }.into_any()
                }
                Some(Ok(info)) => {
                    let problem = info.status.last_error.clone().map(|e| {
                        let detail = e.get("message").or_else(|| e.get("error").and_then(|d| d.get("kind"))).map(|v| v.to_string()).unwrap_or_default();
                        tf("system.recorder_error", &[("detail", detail.trim_matches('"').to_owned())])
                    });
                    // without a working login the state is the login's, because no round runs
                    let without_login = info.login.state != "recording";
                    let state = if problem.is_some() || without_login { "warning" } else { "success" };
                    let shown = if without_login {
                        crate::operating::login_text(&info.login)
                    } else {
                        problem.unwrap_or_else(|| t("system.recorder_ok"))
                    };
                    view! {
                        <dl data-recorder="active">
                            <dt>{t("system.recorder_state")}</dt>
                            <dd data-state=state data-login=info.login.state.clone()>{shown}</dd>
                            <dt>{t("system.recorder_interval")}</dt>
                            <dd>{tf("system.recorder_seconds", &[("seconds", crate::format::number(info.interval_seconds, 0))])}</dd>
                            <dt>{t("system.recorder_last_round")}</dt>
                            <dd data-field="last_round">{when(info.status.last_round)}</dd>
                            <dt>{t("system.recorder_last_settings")}</dt>
                            <dd data-field="last_settings_round">{when(info.status.last_settings_round)}</dd>
                            <dt>{t("system.recorder_last_maintenance")}</dt>
                            <dd>{when(info.status.last_maintenance)}</dd>
                        </dl>
                    }
                    .into_any()
                }
            }}
            <OperatingNotice />
        </section>
    }
}

/// Explains when the installation disables changes to the server settings.
#[component]
fn OperatingNotice() -> impl IntoView {
    let info = RwSignal::new(None::<Result<crate::operating::OperatingAnswer, Failure>>);
    let load = move || spawn_local(async move {
        let result = get::<crate::operating::OperatingAnswer>("/api/operating").await;
        let _ = info.try_set(Some(result));
    });
    load();
    on_connection_restored(load);
    move || match info.get()? {
        Err(failure) => Some(view! { <ErrorBox failure=failure /> }.into_any()),
        Ok(answer) if !answer.enabled => {
            let reason = answer.reason.unwrap_or_default();
            Some(view! { <p class="message info" data-operating="off" data-reason=reason.clone()>{t(&format!("operating.off_{reason}"))}</p> }.into_any())
        }
        Ok(_) => None,
    }
}

#[component]
pub fn SystemPage() -> impl IntoView {
    let refresh = crate::page_refresh();
    let recorded = RwSignal::new(std::collections::BTreeMap::<String, i64>::new());
    let inventory_error = RwSignal::new(None::<Failure>);
    let inventory_request = RwSignal::new(0u32);
    let load_inactive = move || {
        let request = inventory_request.get_untracked().wrapping_add(1);
        inventory_request.set(request);
        spawn_local(async move {
            let result = crate::status::read_inactive_datapoints().await;
            if inventory_request.try_get_untracked() != Some(request) { return }
            match result {
                Ok(snapshot) => { recorded.set(snapshot); inventory_error.set(None); }
                Err(error) => inventory_error.set(Some(error)),
            }
        });
    };
    load_inactive();
    on_connection_restored(load_inactive);
    Effect::new(move |_| {
        if refresh.get() != 0 {
            load_units(true);
            load_inactive();
        }
    });
    let recorder = RwSignal::new(None::<Result<RecorderInfo, Failure>>);
    let load = move || spawn_local(async move {
        let result = get::<RecorderInfo>("/api/recorder").await;
        let _ = recorder.try_set(Some(result));
    });
    load();
    on_connection_restored(load);
    let catalogue = Catalogue::embedded();
    let probes = Memo::new(move |_| units().and_then(Result::ok).map(|discovery| discovery.enabled()));
    let probe_round = RwSignal::new(0u32);
    Effect::new(move |_| {
        let Some(enabled) = probes.get() else { return };
        let session = crate::state::generation();
        spawn_local(async move {
            for unit in enabled {
                let ids: &[u32] = match unit {
                    Unit::Controller => &[crate::status::LOCK, crate::status::GRID],
                    _ if unit.kind() == catalogue::UnitKind::Circuit => &[catalogue::graphs::RETURN, 5804],
                    _ => &[],
                };
                for &id in ids {
                    if !crate::state::is_current(session) || probe_round.try_get_untracked().is_none() { return }
                    if crate::state::last_known(unit, id).is_none() && !crate::state::unsupported(unit, id) {
                        let _ = crate::state::read(unit, id).await;
                    }
                }
            }
            let _ = probe_round.try_update(|round| *round += 1);
        });
    });
    let inactive_points = move || {
        probe_round.track();
        let Some(Ok(discovery)) = units() else { return None; };
        let rows = discovery.enabled().into_iter().flat_map(|unit| {
            catalogue.datapoints_of(unit)
                .filter(move |dp| {
                    let at = recorded.with(|entries| entries.get(&catalogue::graphs::Series::new(unit, dp.id).key()).copied());
                    crate::status::confirmed_inactive(unit, dp.id, at)
                })
                .map(move |dp| view! {
                    <tr data-unit=unit.key() data-datapoint=dp.id>
                        <th scope="row">{move || unit_name(unit)}</th>
                        <td>{crate::widgets::editable_datapoint_name(Some(unit), dp.id)} " " <small class="id">{dp.id}</small></td>
                    </tr>
                })
        }).collect::<Vec<_>>();
        (!rows.is_empty()).then(|| view! {
            <div class="scroll">
                <table class="inactive-datapoints">
                    <thead><tr>
                        <th scope="col">{t("table.unit")}</th>
                        <th scope="col">{t("table.datapoint")}</th>
                    </tr></thead>
                    <tbody>{rows}</tbody>
                </table>
            </div>
        })
    };
    let unit_list = move || match units() {
        None => view! { <p class="message info" role="status">{t("system.units_loading")}</p> }.into_any(),
        Some(Err(failure)) => view! { <ErrorBox failure=failure /> }.into_any(),
        Some(Ok(discovery)) => {
            let row = |state: &crate::state::UnitState| {
                let unit = state.unit()?;
                let label = state.config.as_ref().and_then(|c| c.label.clone()).unwrap_or_default();
                // a row stacked on a phone names its cells with `data-label` (style.css); an empty label names none
                let name = unit_name(unit);
                let designation = crate::format::unit_designation(unit, &name);
                let original = (!label.trim().is_empty() && label.trim() != name && name != crate::format::default_unit_name(unit)).then_some(label);
                let label_name = original.as_ref().map(|_| t("table.label"));
                Some(view! {
                    <tr data-unit=state.key.clone() data-enabled=state.enabled().to_string()>
                        <th scope="row"><a href=unit_href(unit)>{ui_kit::text::table_label(&name)}</a>
                            {designation.map(|kind| view! { <small class="unit-designation">{kind}</small> })}</th>
                        <td data-label=t("table.address")>{unit.key()}</td>
                        <td data-label=label_name>{original.map(|label| ui_kit::text::abbreviated(&label))}</td>
                        <td><DeviceStatus config=state.config.clone() failure=state.error.clone().map(Failure::from) inventory=true /></td>
                    </tr>
                })
            };
            let enabled: Vec<_> = discovery.units.iter().filter(|u| u.enabled()).filter_map(&row).collect();
            let disabled: Vec<_> = discovery.units.iter().filter(|u| !u.enabled()).filter_map(&row).collect();
            let heat_pump_error = discovery.heat_pump_error.map(|error| tf("system.heat_pump_failed", &[("reason", crate::format::failure_text(&Failure::from(error)))]));
            let header = move || {
                view! {
                    <colgroup>
                        <col class="col-unit" />
                        <col class="col-address" />
                        <col class="col-label" />
                        <col class="col-state" />
                    </colgroup>
                    <thead>
                        <tr>
                            <th scope="col">{t("table.unit")}</th>
                            <th scope="col">{t("table.address")}</th>
                            <th scope="col">{t("table.label")}</th>
                            <th scope="col">{t("table.state")}</th>
                        </tr>
                    </thead>
                }
            };
            let enabled = (!enabled.is_empty()).then(|| view! { <div class="scroll"><table class="units enabled">{header()}<tbody>{enabled}</tbody></table></div> });
            let disabled = (!disabled.is_empty()).then(|| view! { <div class="scroll"><table class="units disabled">{header()}<tbody>{disabled}</tbody></table></div> });
            view! {
                {heat_pump_error.map(|text| view! { <p class="message warning">{text}</p> })}
                {enabled.map(|table| view! {
                    <section class="system-unit-card" aria-labelledby="system-enabled">
                        <CardTitle level=CardTitleLevel::Section id="system-enabled">{t("system.units_operating")}</CardTitle>
                        {table}
                        {move || read_time("/api/units")}
                    </section>
                })}
                <section class="system-unit-card" aria-labelledby="system-disabled">
                    <CardTitle level=CardTitleLevel::Section id="system-disabled">{t("system.units_absent")}</CardTitle>
                    {disabled}
                    {inactive_points}
                    {move || inventory_error.get().map(|failure| view! { <ErrorBox failure=failure /> })}
                </section>
            }
            .into_any()
        }
    };
    let models = catalogue
        .heat_pump_subsystems()
        .into_iter()
        .map(|s| {
            let instances = catalogue::HEAT_PUMP_INSTANCES
                .map(|i| view! { <li><a href=unit_href(Unit::sub(s, i))>{tf("system.instance", &[("number", i.to_string())])}</a></li> })
                .collect_view();
            view! {
                <li>
                    <details class="model" data-model=s.to_string()>
                        <summary>{format!("{s} · {}", heat_pump_model(s))}</summary>
                        <ul class="instances">{instances}</ul>
                    </details>
                </li>
            }
        })
        .collect_view();
    view! {
        <section class="system">
            <h1>{move || t("system.title")}</h1>
            <div class="system-tools">
                <div class="system-column">
                    <crate::export::ExportPanel database=Signal::derive(move || recorder.get().and_then(Result::ok).map(|r| r.active)) />
                    <div class="system-facts">
                        <Document title="system.identity" url="/api/device/identity" />
                        <Document title="system.versions" url="/api/device/versions" />
                        <RecorderPanel info=recorder />
                    </div>
                </div>
                <div class="system-column">
                    <section class="system-models">
                        <CardTitle level=CardTitleLevel::Section>{move || t("system.models")}</CardTitle>
                        <ul class="models">{models}</ul>
                    </section>
                    <section class="system-catalogue">
                        <CardTitle level=CardTitleLevel::Section>{move || t("system.catalogue")}</CardTitle>
                        <p>{move || tf("system.catalogue_text", &[("count", catalogue.datapoints.len().to_string()), ("writable", catalogue.datapoints.iter().filter(|d| d.writable()).count().to_string())])}</p>
                    </section>
                </div>
            </div>
            <div class="system-inventory">{unit_list}</div>
        </section>
    }
}
