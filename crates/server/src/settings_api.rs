//! One save of the settings page: the values of the settings dialog, the energy settings and the
//! view of the user, checked together, stored in one transaction and logged in one entry of the
//! change log with every changed setting. None of them reaches the SmartGuard.

use crate::app::{AppState, session_with_csrf};
use crate::error::ApiError;
use crate::operating::{self, DialogRefusal, OperatingError, Refusal};
use crate::recorder::{Actor, Change, ENERGY_UNIT, LocalSave, SERVICE_UNIT, SettingItem, VIEW_PART, ViewSave, unix_now};
use crate::session::Active;
use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;

type Shared = Arc<AppState>;

/// What one save changes; a part left out stays as it is.
#[derive(Default, Deserialize)]
pub struct SaveRequest {
    /// The changed values of the settings dialog by the name of their variable; `null` lets the
    /// variable or the default apply again.
    #[serde(default)]
    pub operating: BTreeMap<String, Option<String>>,
    /// The whole energy settings.
    #[serde(default)]
    pub energy: Option<Value>,
    /// The `version` of the energy settings the form was loaded with; where it is given and the
    /// stored settings changed since, the save is refused.
    #[serde(default)]
    pub energy_version: Option<String>,
    /// The display level and the overview of the signed-in user.
    #[serde(default)]
    pub view: Option<crate::view_api::ViewChange>,
}

/// Why a save stored nothing.
#[derive(Debug)]
pub enum Refused {
    /// Every refused value, each with its code and the setting it names.
    Values(Vec<ApiError>),
    /// No permission, no database, or a failure of the database.
    Other(ApiError),
}

impl Refused {
    /// The answer to a request of one part, as before one save took every part: its only refusal
    /// as it is, several together.
    pub fn single(self) -> ApiError {
        match self {
            Refused::Values(mut errors) if errors.len() == 1 => errors.remove(0),
            other => other.combined(),
        }
    }

    /// The answer to a save of the settings page: every refused value in `params.errors`.
    pub fn combined(self) -> ApiError {
        match self {
            Refused::Other(error) => error,
            Refused::Values(errors) => {
                let message = errors.iter().map(|e| e.message.as_str()).collect::<Vec<_>>().join("; ");
                let list: Vec<Value> = errors.iter().map(|e| json!({ "code": e.code, "message": e.message, "params": e.params })).collect();
                ApiError::new(StatusCode::BAD_REQUEST, "settings_refused", format!("nothing is stored: {message}"), json!({ "errors": list }))
            }
        }
    }
}

/// A refused value of the dialog as a code with the setting, the value and its bounds, which the
/// frontend turns into the sentence of the user's language.
pub(crate) fn setting_refusal(error: &OperatingError) -> ApiError {
    let params = json!({ "setting": error.setting, "value": error.value, "min": error.min, "max": error.max });
    let message = error.to_string();
    match error.refusal {
        Refusal::NotDuration => ApiError::new(StatusCode::BAD_REQUEST, "setting_not_duration", message, params),
        Refusal::NotNumber => ApiError::new(StatusCode::BAD_REQUEST, "setting_not_number", message, params),
        Refusal::BelowMinimum => ApiError::new(StatusCode::BAD_REQUEST, "setting_below_minimum", message, params),
        Refusal::AboveMaximum => ApiError::new(StatusCode::BAD_REQUEST, "setting_above_maximum", message, params),
        Refusal::MaxAgeBelowIdle => ApiError::new(StatusCode::BAD_REQUEST, "setting_max_age_below_idle", message, params),
        Refusal::IdleAboveMaxAge => ApiError::new(StatusCode::BAD_REQUEST, "setting_idle_above_max_age", message, params),
    }
}

fn dialog_refusal(refusal: &DialogRefusal) -> ApiError {
    match refusal {
        DialogRefusal::Refused(error) => setting_refusal(error),
        DialogRefusal::Unknown(name) => {
            ApiError::new(StatusCode::BAD_REQUEST, "unknown_setting", format!("{name} is no setting of the dialog"), json!({ "name": name, "setting": name }))
        }
    }
}

fn forbidden(code: &'static str, message: &str) -> Refused {
    Refused::Other(ApiError::new(StatusCode::FORBIDDEN, code, message, json!({})))
}

/// The JSON value of a stored overview; a document that no longer reads counts as none.
fn layout_value(text: &str) -> Option<Value> {
    serde_json::from_str(text).ok()
}

/// The arrangement of an overview, the JSON of `ui_kit::view::Layout`, whose field names the list
/// below repeats; a new field there is an arrangement unless it is added to the list. Its fields
/// without the ones the overview keeps by itself (the
/// format, the count of visits, the cards it knew, whether a level was chosen), without the
/// switches of the series and limits of its charts (F7), which a click stores at once, and without
/// empty fields, so no stored overview and an overview without changes are the same.
fn chosen_layout(layout: &Option<Value>) -> Value {
    let mut fields = layout.as_ref().and_then(Value::as_object).cloned().unwrap_or_default();
    fields.retain(|name, value| {
        let kept_by_itself = ["version", "visits", "known", "chosen", "series_off", "series_on", "single", "references"].contains(&name.as_str());
        let empty = match value {
            Value::Null => true,
            Value::Array(list) => list.is_empty(),
            Value::Object(map) => map.is_empty(),
            _ => false,
        };
        !kept_by_itself && !empty
    });
    Value::Object(fields)
}

/// The level of a user who never chose one (FEATURES A33).
const DEFAULT_LEVEL: &str = "standard";

/// Checks every part of the request, then stores what changed and its entry of the change log in
/// one transaction and puts it into effect. Answers with the entry, `None` where nothing changed.
pub async fn save(state: &Shared, active: &Active, request: SaveRequest) -> Result<Option<Change>, Refused> {
    let operating = !request.operating.is_empty();
    if operating {
        if !state.settings.settings_dialog {
            return Err(forbidden("settings_dialog_off", "SETTINGS_DIALOG is off, so only the variables apply"));
        }
        if state.store.is_none() {
            return Err(forbidden("settings_no_database", "the settings dialog keeps its values in the database, and none is set up"));
        }
    }
    if request.energy.is_some() && state.store.is_none() {
        return Err(Refused::Other(crate::energy_api::no_database()));
    }
    if request.view.is_some() && state.store.is_none() {
        return Err(Refused::Other(crate::view_api::no_database()));
    }
    if (operating || request.energy.is_some()) && !active.may_configure {
        return Err(forbidden("settings_forbidden", "only members of OIDC_ADMIN_GROUP may change the settings"));
    }
    let Some(store) = &state.store else { return Ok(None) };
    // one save at a time, so no two saves name the same old values; no save touches the device,
    // so none waits for the lock of the device writes
    let _local = store.local_lock.lock().await;
    let _energy = store.energy_change_lock().await;

    let mut refused = Vec::new();
    let dialog = state.dialog_values();
    let next_dialog = match operating::apply_changes(&state.settings.variables, &dialog, &request.operating) {
        Ok(next) => Some(next),
        Err(list) => {
            refused.extend(list.iter().map(dialog_refusal));
            None
        }
    };
    let energy = match request.energy {
        Some(body) => crate::energy_api::checked(body).map_err(|list| refused.extend(list)).ok(),
        None => None,
    };
    let view = match &request.view {
        Some(change) => crate::view_api::checked(change).map_err(|e| refused.push(e)).ok(),
        None => None,
    };
    if !refused.is_empty() {
        return Err(Refused::Values(refused));
    }

    let mut items = Vec::new();
    let mut writes = Vec::new();
    let next_dialog = next_dialog.unwrap_or_else(|| dialog.clone());
    for field in &operating::FIELDS {
        if dialog.get(field.name) == next_dialog.get(field.name) {
            continue;
        }
        writes.push((field.name.to_owned(), next_dialog.get(field.name).cloned()));
        let effective = |values: &BTreeMap<String, String>| Some(Value::String(operating::effective(field, &state.settings.variables, values).0.to_owned()));
        items.push(SettingItem::value(SERVICE_UNIT, field.name, effective(&dialog), effective(&next_dialog)));
    }
    let old_energy = store.energy_settings();
    if let Some(loaded) = request.energy_version.as_deref().filter(|_| energy.is_some()) {
        if loaded != crate::energy_api::version(&old_energy) {
            return Err(Refused::Other(ApiError::new(
                StatusCode::CONFLICT,
                "settings_conflict",
                "the energy settings changed since this form was loaded; nothing is stored",
                json!({}),
            )));
        }
    }
    let energy_items: Vec<SettingItem> = energy
        .as_ref()
        .map(|new| crate::energy::diff(&old_energy, new).into_iter().map(|c| SettingItem::value(ENERGY_UNIT, &c.field, c.old, c.new)).collect())
        .unwrap_or_default();
    let new_energy = energy.as_ref().filter(|_| !energy_items.is_empty());
    items.extend(energy_items);
    let mut new_view = None;
    if let Some((level, layout)) = &view {
        let old = store.user_view(&active.identity).await.map_err(|e| Refused::Other(ApiError::internal(e.to_string())))?;
        let old_level = old.as_ref().map(|v| v.level.clone());
        let old_layout = old.as_ref().and_then(|v| layout_value(&v.layout));
        let new_layout = layout_value(layout);
        if old_level.as_deref().unwrap_or(DEFAULT_LEVEL) != level.code() {
            items.push(SettingItem::value(VIEW_PART, "level", old_level.clone().map(Value::String), Some(Value::String(level.code().to_owned()))));
        }
        if chosen_layout(&old_layout) != chosen_layout(&new_layout) {
            items.push(SettingItem::value(VIEW_PART, "layout", old_layout.clone(), new_layout.clone()));
        }
        // the count of the visits alone is stored without an entry
        if old_level.as_deref() != Some(level.code()) || old_layout != new_layout {
            new_view = Some(ViewSave { level: level.code(), layout: layout.as_str() });
        }
    }
    if writes.is_empty() && new_energy.is_none() && new_view.is_none() {
        return Ok(None);
    }
    let local = LocalSave { operating: writes, energy: new_energy, view: new_view, items };
    let actor = Actor::of(active);
    let change = store.save_settings(unix_now(), &local, &actor).await.map_err(|e| Refused::Other(ApiError::internal(e.to_string())))?;
    if !local.operating.is_empty() {
        // checked together with the variables above, so the values apply
        state.apply_dialog(next_dialog).map_err(|e| Refused::Other(ApiError::internal(e.0)))?;
    }
    if let Some(new) = new_energy {
        crate::energy_api::after_change(state, &old_energy, new);
    }
    tracing::info!(changes = local.items.len(), user = %actor.name, "settings saved");
    Ok(change)
}

/// `POST /api/settings`: one save of the settings page.
pub async fn change(State(state): State<Shared>, headers: HeaderMap, Json(request): Json<SaveRequest>) -> Result<Json<Value>, ApiError> {
    let active = session_with_csrf(&state, &headers)?;
    let change = save(&state, &active, request).await.map_err(Refused::combined)?;
    Ok(Json(json!({ "saved": change.is_some(), "change": change })))
}
