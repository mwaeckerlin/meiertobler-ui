//! The view of the signed-in user: the display level and his changes of the overview, stored per
//! user in the history database, so they follow him to every device. Without a database the
//! browser keeps them itself, and the answer says so.

use crate::app::{AppState, session, session_with_csrf};
use crate::session::Active;
use crate::error::ApiError;
use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use catalogue::levels::Level;
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;

type Shared = Arc<AppState>;

/// The longest stored overview, in bytes of JSON: far above what any arrangement of the cards of
/// one installation needs, and small enough for the column.
pub const MAX_LAYOUT_BYTES: usize = 65_000;

async fn answer(state: &AppState, active: &Active) -> Result<Value, ApiError> {
    let together = state.operating().chart_together_k;
    let user = &active.user;
    let Some(store) = &state.store else {
        return Ok(json!({ "stored": false, "user": user, "level": null, "layout": null, "changed_at": null, "together_k": together }));
    };
    let stored = store.user_view(&active.identity).await.map_err(|e| ApiError::internal(e.to_string()))?;
    let (level, layout, changed_at) = match stored {
        Some(view) => {
            // a stored document that no longer reads as an object counts as no change of the overview
            let layout: Value = serde_json::from_str(&view.layout).ok().filter(Value::is_object).unwrap_or(Value::Null);
            (Level::parse(&view.level).map(Level::code), layout, Some(view.changed_at))
        }
        None => (None, Value::Null, None),
    };
    Ok(json!({ "stored": true, "user": user, "level": level, "layout": layout, "changed_at": changed_at, "together_k": together }))
}

pub async fn view(State(state): State<Shared>, headers: HeaderMap) -> Result<Json<Value>, ApiError> {
    let active = session(&state, &headers)?;
    Ok(Json(answer(&state, &active).await?))
}

#[derive(Deserialize)]
pub struct ViewChange {
    level: String,
    layout: Value,
}

pub(crate) fn no_database() -> ApiError {
    ApiError::new(StatusCode::CONFLICT, "view_no_database", "the view is kept in the database, and none is set up", json!({}))
}

/// The level and the overview of a change as they are stored, or why they are refused.
pub(crate) fn checked(change: &ViewChange) -> Result<(Level, String), ApiError> {
    let level = Level::parse(&change.level).ok_or_else(|| {
        ApiError::new(StatusCode::BAD_REQUEST, "view_bad_level", format!("{} is none of beginner, standard and expert", change.level), json!({ "value": change.level }))
    })?;
    let layout = checked_layout(&change.layout)?;
    Ok((level, layout))
}

/// Checks the JSON-object layout shape shared by saved views and browser-preference exports.
pub(crate) fn layout_shape(layout: &Value) -> Result<(), ApiError> {
    if layout.is_object() {
        Ok(())
    } else {
        Err(ApiError::new(StatusCode::BAD_REQUEST, "view_bad_layout", "the overview must be a JSON object", json!({})))
    }
}

/// Validates a stored layout and enforces `MAX_LAYOUT_BYTES`.
/// Browser-preference exports use `layout_shape` without this stored-view limit.
pub(crate) fn checked_layout(layout: &Value) -> Result<String, ApiError> {
    layout_shape(layout)?;
    let layout = layout.to_string();
    if layout.len() > MAX_LAYOUT_BYTES {
        return Err(ApiError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "view_too_large",
            format!("the overview takes {} bytes, more than {MAX_LAYOUT_BYTES}", layout.len()),
            json!({ "max": MAX_LAYOUT_BYTES }),
        ));
    }
    Ok(layout)
}

/// Stores the level and the overview of the signed-in user as a save of the view alone and answers
/// with the stored view: the arranging of the overview, the level in the account menu and the
/// count of the visits store through here. A changed level or overview is one entry of the change
/// log (`settings_api`); the count of the visits alone is none.
pub async fn change_view(State(state): State<Shared>, headers: HeaderMap, Json(change): Json<ViewChange>) -> Result<Json<Value>, ApiError> {
    let active = session_with_csrf(&state, &headers)?;
    let request = crate::settings_api::SaveRequest { view: Some(change), ..Default::default() };
    crate::settings_api::save(&state, &active, request).await.map_err(crate::settings_api::Refused::single)?;
    Ok(Json(answer(&state, &active).await?))
}
