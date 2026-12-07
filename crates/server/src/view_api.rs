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
    let encoded = layout.to_string();
    if encoded.len() > MAX_LAYOUT_BYTES {
        return Err(ApiError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "view_too_large",
            format!("the overview takes {} bytes, more than {MAX_LAYOUT_BYTES}", encoded.len()),
            json!({ "max": MAX_LAYOUT_BYTES }),
        ));
    }
    for field in ["titles", "chart_series", "chart_groups", "custom"] {
        let Some(changes) = layout.get(field) else { continue };
        let invalid = || ApiError::new(StatusCode::BAD_REQUEST, "view_bad_layout", format!("invalid chart configuration in {field}"), json!({"field":field}));
        for (card, change) in changes.as_object().ok_or_else(invalid)? {
            if !(card.starts_with("custom:") || (field != "custom" && card.starts_with("chart:"))) || card.ends_with(':') {
                return Err(invalid());
            }
            let valid = match field {
                "titles" => change.as_str().is_some_and(|name| !name.trim().is_empty() && !name.chars().any(char::is_control)),
                "chart_groups" => matches!(change.as_str(), Some("temperatures" | "power" | "compressor" | "curve" | "states" | "custom")),
                _ => change.as_array().is_some_and(|keys| {
                    let mut seen = std::collections::BTreeSet::new();
                    keys.iter().all(|key| key.as_str().and_then(catalogue::graphs::Series::parse).is_some_and(|series| seen.insert(series)))
                }),
            };
            if !valid { return Err(invalid()); }
        }
    }
    if let Some(circuits) = layout.get("circuits") {
        let invalid = || ApiError::new(StatusCode::BAD_REQUEST, "view_bad_layout", "invalid circuit preference", json!({"field":"circuits"}));
        for (key, preference) in circuits.as_object().ok_or_else(invalid)? {
            if !matches!(key.as_str(), "1/1" | "1/2" | "1/3") || !preference.is_object()
                || !matches!(preference.get("role").map(Value::as_str), None | Some(Some("auto" | "building" | "house" | "pool")))
                || preference.get("name").is_some_and(|name| name.as_str().is_none_or(|s| s.chars().any(char::is_control)))
            { return Err(invalid()); }
        }
    }
    Ok(encoded)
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

#[cfg(test)]
mod chart_layout_tests {
    use super::*;

    #[test]
    fn f32_saved_charts_keep_independent_titles_groups_and_mixed_series() {
        let layout = json!({
            "version": 2,
            "titles": {"chart:outdoor": "Betrieb", "custom:1": "Betrieb"},
            "custom": {"custom:1": ["controller/1115"]},
            "chart_series": {"chart:outdoor": ["controller/1115", "1/1/5003", "1/1/1001", "1007/1/1049", "3/1/4191"]},
            "chart_groups": {"custom:1": "power"}, "order": {"power": ["custom:1"]}
        });
        assert_eq!(serde_json::from_str::<Value>(&checked_layout(&layout).unwrap()).unwrap(), layout);
        let legacy = json!({"version": 1, "custom": {"custom:1": ["1/1/1001"]}, "hidden": ["chart:outdoor"]});
        assert_eq!(serde_json::from_str::<Value>(&checked_layout(&legacy).unwrap()).unwrap(), legacy);
        for invalid in [
            json!({"titles":{"custom:1":false}}), json!({"titles":{"custom:1":"  "}}),
            json!({"chart_series":{"chart:outdoor":["invalid"]}}), json!({"chart_series":{"chart:outdoor":["controller/1115","controller/1115"]}}),
            json!({"custom":{"custom:1":["bad/device/code"]}}),
            json!({"chart_groups":{"custom:1":"now"}}), json!({"chart_groups":{"custom:1":"made-up"}}),
            json!({"circuits":{"3/1":{"role":"pool"}}}), json!({"circuits":{"1/1":{"role":"electric"}}}),
        ] {
            assert!(checked_layout(&invalid).is_err(), "invalid chart configuration accepted: {invalid}");
        }
        let circuits = json!({"circuits":{"1/1":{"role":"house","name":"Altbau"},"1/2":{"role":"pool","name":"Becken"},"1/3":{"role":"building"}}});
        assert!(checked_layout(&circuits).is_ok());
    }
}
