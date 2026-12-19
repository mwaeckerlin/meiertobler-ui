//! The login, the page of one unit with all its datapoints, and the system page.

use crate::format::{heat_pump_model, unit_href, unit_name};
use crate::state::{
    Failure, SessionInfo, UnitConfig, get, load_units, post, set_login_reason, set_session, t, tf,
    unit_path, units, url,
};
use crate::widgets::{DatapointRow, ErrorBox, read_time};
use catalogue::{Catalogue, DataType, Datapoint, Unit};
use leptos::prelude::*;
use leptos::task::spawn_local;
use leptos_router::hooks::use_params_map;
use serde_json::{Value, json};
use ui_kit::pages::{LoadingMessage, RecorderPanel, RecorderReading, SystemDocument, SystemFacts, SystemFrame};
use ui_kit::system::{CatalogueSummary, DeviceInventory, InactiveDatapoint, InactiveDatapoints, InventoryLayout, InventoryUnit, ModelCatalogue, ModelLinks, SystemFields, system_field};

/// The reason a login page names: its own text, or the message of the failure behind it.
fn reason() -> Signal<Option<(String, String)>> {
    ui_kit::pages::session_reason(|key| i18n::table(crate::state::lang()).contains_key(key), crate::format::failure_text)
}

#[component]
pub fn OidcStatus() -> impl IntoView {
    view! { <ui_kit::pages::OidcStatus reason=reason() on_retry=Callback::new(|()| crate::auth::browser().retry(None)) /> }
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
        Some(view! { <ui_kit::pages::TextLink href=href.to_owned() label=label external=true /> }.into_any())
    }
}

#[component]
pub fn Login() -> impl IntoView {
    let setup_links: std::sync::Arc<dyn ui_kit::help::HelpLinks> = std::sync::Arc::new(LoginHelpLinks);
    let username = RwSignal::new(String::new());
    let password = RwSignal::new(String::new());
    let busy = RwSignal::new(false);
    let failure = RwSignal::new(None::<Failure>);
    let submit = Callback::new(move |()| {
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
    });
    view! {
        <ui_kit::pages::LoginFrame title=Signal::derive(|| t("app.title")) reason=reason()>
            <ui_kit::pages::LoginIntroduction>
                <ui_kit::help::Help
                    name=Signal::derive(|| t("login.setup_name"))
                    text=Signal::derive(|| t("login.setup_help"))
                    links=setup_links.clone()
                    caption=Some(ui_kit::help::paragraph_caption(Signal::derive(|| t("login.intro"))))
                />
            </ui_kit::pages::LoginIntroduction>
            <ui_kit::pages::CredentialsForm user=username password=password busy=busy.into() on_submit=submit
                user_label=Signal::derive(|| t("login.username"))
                password_label=Signal::derive(|| t("login.password"))
                submit_label=Signal::derive(move || t(if busy.get() { "login.checking" } else { "login.submit" })) />
            {move || failure.get().map(|f| view! { <ErrorBox failure=f /> })}
        </ui_kit::pages::LoginFrame>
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
        view! { <ui_kit::system::DeviceIndicator state=state label=label tooltip=indicator /> }
    }
}

#[component]
pub fn UnitView(unit: Unit) -> impl IntoView {
    let catalogue = Catalogue::embedded();
    let refresh = RwSignal::new(0u32);
    let config = RwSignal::new(crate::state::cached::<UnitConfig>(&format!("{}/config", unit_path(unit))).map(Ok));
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
    let updates = crate::live::updates();
    let config_version = Memo::new(move |_| (refresh.get(), crate::live::metadata(), updates.get().1));
    Effect::new(move |previous: Option<()>| {
        let requested = config_version.get();
        spawn_local(async move {
            let path = format!("{}/config", unit_path(unit));
            let request_path = if previous.is_none() { path.clone() } else { format!("{path}?renew=false") };
            let result = get::<UnitConfig>(&request_path).await;
            if config_version.try_get_untracked() == Some(requested) {
                if result.as_ref().is_err_and(crate::state::awaiting_device_snapshot) { return; }
                if let Ok(current) = &result
                    && crate::state::cached_path_at(&path).is_none() {
                    crate::state::update_unit_config(unit, current);
                }
                let _ = config.try_set(Some(result));
            }
        });
    });
    // the last change of every setting, read again after each write and each refresh
    let latest = RwSignal::new(crate::state::cached::<crate::state::ChangesAnswer>(&format!("/api/changes/latest?unit={}", unit.key())));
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
            Some(view! {
                <ui_kit::system::DatapointTable heading_id=heading title=Signal::derive(move || t(group)) columns=vec![
                    ("col-name", "table.datapoint"), ("col-value", "table.value"), ("col-range", "table.range"),
                ] hidden=Signal::derive(move || visible.with(Vec::is_empty))>
                    <For each=move || visible.get() key=|dp| dp.id
                        children=move |dp| view! { <DatapointRow unit=unit dp=dp refresh=refresh.read_only() latest=latest written=written /> } />
                </ui_kit::system::DatapointTable>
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
            show_details.then(|| view! { <ui_kit::pages::ErrorDetails label=Signal::derive(|| t("error.details")) detail=detail /> }).into_any()
        }
        Some(Ok(_)) => read_time(&format!("{}/config", unit_path(unit))).into_any(),
        None => ().into_any(),
    };
    view! {
        <ui_kit::system::DeviceLayout key=unit.key() heading=view! { <crate::circuit_preferences::UnitHeading unit=unit /> }.into_any()
            status=ViewFn::from(move || status().into_any()) detail=ViewFn::from(move || detail().into_any())
            designation=Signal::derive(move || crate::format::unit_designation(unit, &unit_name(unit)))
            groups=tables.into_any()
            history=ViewFn::from(move || (unit.kind() == catalogue::UnitKind::Circuit)
                .then(|| view! { <crate::energy_history::CircuitHistory unit=unit /> }).into_any()) />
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
            None => view! { <ui_kit::pages::NotFound home=url("") /> }.into_any(),
        }
    }
}

#[component]
pub fn ControllerPage() -> impl IntoView {
    view! { <UnitView unit=Unit::Controller /> }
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
    let answer = RwSignal::new(crate::state::cached::<Value>(url).map(Ok));
    let request = RwSignal::new(0u64);
    let load = move |renew: bool| {
        let id = request.get_untracked().wrapping_add(1);
        request.set(id);
        spawn_local(async move {
            let path = if renew { url.to_owned() } else { format!("{url}?renew=false") };
            let result = get::<Value>(&path).await;
            if request.try_get_untracked() == Some(id) && !result.as_ref().is_err_and(crate::state::awaiting_device_snapshot) {
                let _ = answer.try_set(Some(result));
            }
        });
    };
    let updates = crate::live::updates();
    let version = Memo::new(move |_| (crate::live::metadata(), updates.get().1));
    Effect::new(move |previous: Option<()>| {
        let _ = version.get();
        load(previous.is_none());
    });
    on_connection_restored(move || load(false));
    view! {
        <SystemDocument title=Signal::derive(move || t(title)) document=title>
            {move || match answer.get() {
                None => view! { <LoadingMessage text=Signal::derive(|| t("value.loading")) /> }.into_any(),
                Some(Err(failure)) => view! { <ErrorBox failure=failure /> }.into_any(),
                Some(Ok(value)) => view! {
                    <SystemFields>
                        {document_rows(&value)
                            .into_iter()
                            .map(|(k, v)| {
                                let label = t(&format!("field.{k}"));
                                system_field(k, ui_kit::text::abbreviated(&label), ui_kit::text::abbreviated(&v))
                            })
                            .collect_view()}
                    </SystemFields>
                    {move || read_time(url)}
                }
                .into_any(),
            }}
        </SystemDocument>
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

fn recorder_reading(info: RecorderInfo) -> RecorderReading {
    if !info.active {
        return RecorderReading::Inactive;
    }
    let problem = info.status.last_error.as_ref().map(|error| {
        let detail = error.get("message")
            .or_else(|| error.get("error").and_then(|nested| nested.get("kind")))
            .map(Value::to_string)
            .unwrap_or_default();
        tf("system.recorder_error", &[("detail", detail.trim_matches('"').to_owned())])
    });
    // A recorder without a login reports the login state because no round runs.
    let without_login = info.login.state != "recording";
    let state = if problem.is_some() || without_login { "warning" } else { "success" };
    let summary = if without_login {
        crate::operating::login_text(&info.login)
    } else {
        problem.unwrap_or_else(|| t("system.recorder_ok"))
    };
    RecorderReading::Active {
        state,
        summary,
        login: Some(info.login.state),
        interval_seconds: info.interval_seconds,
        times: vec![
            ("system.recorder_last_round", "last_round", info.status.last_round),
            ("system.recorder_last_settings", "last_settings_round", info.status.last_settings_round),
            ("system.recorder_last_maintenance", "last_maintenance", info.status.last_maintenance),
        ],
    }
}

/// Explains when the installation disables changes to the server settings.
#[component]
fn OperatingNotice() -> impl IntoView {
    let info = RwSignal::new(crate::state::cached::<crate::operating::OperatingAnswer>("/api/operating").map(Ok));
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
            Some(view! { <ui_kit::pages::Notice kind=ui_kit::pages::NoticeKind::Info text=t(&format!("operating.off_{reason}")) attr:data-operating="off" attr:data-reason=reason.clone() /> }.into_any())
        }
        Ok(_) => None,
    }
}

#[component]
pub fn SystemPage() -> impl IntoView {
    load_units(true);
    let recorded = RwSignal::new(crate::state::cached::<std::collections::BTreeMap<String, i64>>("/api/units/inactive").unwrap_or_default());
    let inventory_error = RwSignal::new(None::<Failure>);
    let inventory_request = RwSignal::new(0u32);
    let load_inactive = move || {
        let request = inventory_request.get_untracked().wrapping_add(1);
        inventory_request.set(request);
        spawn_local(async move {
            let result = get::<std::collections::BTreeMap<String, i64>>("/api/units/inactive?renew=false").await;
            if inventory_request.try_get_untracked() != Some(request) { return }
            match result {
                Ok(snapshot) => { recorded.set(snapshot); inventory_error.set(None); }
                Err(error) => inventory_error.set(Some(error)),
            }
        });
    };
    let updates = crate::live::updates();
    let recorder = ui_kit::live::watch_seeded(crate::state::cached::<RecorderInfo>("/api/recorder").map(Ok), move || {
        let _ = updates.get();
        let _ = crate::state::offline_target();
    }, |initial| get::<RecorderInfo>(if initial { "/api/recorder" } else { "/api/recorder?renew=false" }));
    on_connection_restored(load_inactive);
    Effect::new(move |_| {
        let _ = updates.get();
        load_inactive();
    });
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
                        let _ = crate::state::refresh_reading(unit, id).await;
                    }
                }
            }
            let _ = probe_round.try_update(|round| *round += 1);
        });
    });
    let inactive_points = move || {
        probe_round.track();
        let _ = crate::live::round();
        let Some(Ok(discovery)) = units() else { return None; };
        let rows = discovery.enabled().into_iter().flat_map(|unit| {
            catalogue.datapoints_of(unit)
                .filter(move |dp| {
                    let at = recorded.with(|entries| entries.get(&catalogue::graphs::Series::new(unit, dp.id).key()).copied());
                    crate::status::confirmed_inactive(unit, dp.id, at)
                })
                .map(move |dp| InactiveDatapoint {
                    unit: unit.key(), id: dp.id, unit_name: Signal::derive(move || unit_name(unit)),
                    label: crate::widgets::editable_datapoint_name(Some(unit), dp.id),
                })
        }).collect::<Vec<_>>();
        Some(view! { <InactiveDatapoints columns=[t("table.unit"), t("table.datapoint")] rows=rows /> })
    };
    let unit_list = move || match units() {
        None => view! { <LoadingMessage text=Signal::derive(|| t("system.units_loading")) /> }.into_any(),
        Some(Err(failure)) => view! { <ErrorBox failure=failure /> }.into_any(),
        Some(Ok(discovery)) => {
            let row = |state: &crate::state::UnitState| {
                let unit = state.unit()?;
                let label = state.config.as_ref().and_then(|c| c.label.clone()).unwrap_or_default();
                // a row stacked on a phone names its cells with `data-label` (style.css); an empty label names none
                let name = unit_name(unit);
                let designation = crate::format::unit_designation(unit, &name);
                let original = (!label.trim().is_empty() && label.trim() != name && name != crate::format::default_unit_name(unit)).then_some(label);
                Some(InventoryUnit {
                    key: state.key.clone(), href: unit_href(unit), name, designation,
                    address: unit.key(), label: original,
                    status: view! { <DeviceStatus config=state.config.clone() failure=state.error.clone().map(Failure::from) inventory=true /> }.into_any(),
                })
            };
            let enabled: Vec<_> = discovery.units.iter().filter(|u| u.enabled()).filter_map(&row).collect();
            let disabled: Vec<_> = discovery.units.iter().filter(|u| !u.enabled()).filter_map(&row).collect();
            let heat_pump_error = discovery.heat_pump_error.map(|error| tf("system.heat_pump_failed", &[("reason", crate::format::failure_text(&Failure::from(error)))]));
            view! {
                <DeviceInventory titles=[t("system.units_operating"), t("system.units_absent")]
                    columns=[t("table.unit"), t("table.address"), t("table.label"), t("table.state")]
                    enabled=enabled disabled=disabled warning=heat_pump_error
                    enabled_details=ViewFn::from(|| move || read_time("/api/units"))
                    disabled_details=ViewFn::from(move || view! {
                        {inactive_points}
                        {move || inventory_error.get().map(|failure| view! { <ErrorBox failure=failure /> })}
                    }) />
            }
            .into_any()
        }
    };
    let models = catalogue
        .heat_pump_subsystems()
        .into_iter()
        .map(|s| ModelLinks {
            key: s.to_string(), summary: format!("{s} · {}", heat_pump_model(s)),
            links: catalogue::HEAT_PUMP_INSTANCES.into_iter()
                .map(|i| (unit_href(Unit::sub(s, i)), tf("system.instance", &[("number", i.to_string())])))
                .collect(),
        })
        .collect();
    let primary = view! {
        <crate::export::ExportPanel database=Signal::derive(move || recorder.get().and_then(Result::ok).map(|r| r.active)) />
        <SystemFacts>
            <Document title="system.identity" url="/api/device/identity" />
            <Document title="system.versions" url="/api/device/versions" />
            <RecorderPanel reading=Signal::derive(move || recorder.get().map(|result| result.map(recorder_reading)))
                show_error=Callback::new(|failure| view! { <ErrorBox failure=failure /> }.into_any())
                extra=ViewFn::from(|| view! { <OperatingNotice /> }) />
        </SystemFacts>
    }.into_any();
    let model_catalogue = view! {
        <ModelCatalogue title=Signal::derive(|| t("system.models")) models=models />
        <CatalogueSummary title=Signal::derive(|| t("system.catalogue"))
            summary=Signal::derive(move || tf("system.catalogue_text", &[("count", catalogue.datapoints.len().to_string()), ("writable", catalogue.datapoints.iter().filter(|d| d.writable()).count().to_string())])) />
    }.into_any();
    view! {
        <SystemFrame>
            <InventoryLayout primary=primary catalogue=model_catalogue>{unit_list}</InventoryLayout>
        </SystemFrame>
    }
}
