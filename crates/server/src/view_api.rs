//! The view of the signed-in user: the display level and his changes of the overview, stored per
//! user in the history database, so they follow him to every device. Without a database the
//! browser keeps them itself, and the answer says so.

use crate::app::{AppState, session, session_with_csrf};
use crate::session::Active;
use crate::error::ApiError;
use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use catalogue::graphs::{DerivedSeries, ReportSeries, Series};
use catalogue::levels::Level;
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;

type Shared = Arc<AppState>;

/// The longest stored overview, in bytes of JSON: far above what any arrangement of the cards of
/// one installation needs, and small enough for the column.
pub const MAX_LAYOUT_BYTES: usize = 65_000;

/// Local display preferences outlive a session on the same device and account.
fn browser_scope(serial: u64, issuer: &str, identity: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    hash.update(b"smartguard-local-view-v1\0");
    hash.update(serial.to_be_bytes());
    hash.update((issuer.len() as u64).to_be_bytes());
    hash.update(issuer.as_bytes());
    hash.update(identity.as_bytes());
    crate::trust::hex(&hash.finalize())
}

async fn answer(state: &AppState, active: &Active) -> Result<Value, ApiError> {
    let together = state.operating().chart_together_k;
    let user = &active.user;
    let Some(store) = &state.store else {
        let issuer = state.settings.oidc.as_ref().map(|provider| provider.issuer.as_str()).unwrap_or_default();
        return Ok(json!({ "stored": false, "user": user, "level": null, "layout": null, "changed_at": null,
            "together_k": together, "browser_scope": browser_scope(active.serial, issuer, &active.identity) }));
    };
    let stored = store.user_view(&active.identity).await.map_err(|e| ApiError::internal(e.to_string()))?;
    let (level, layout, changed_at) = match stored {
        Some(view) => {
            // a stored document that no longer reads as an object counts as no change of the overview
            let layout = serde_json::from_str(&view.layout).ok().filter(Value::is_object)
                .map(without_obsolete_energy_sources).unwrap_or(Value::Null);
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
        check_dashboard_order(layout)?;
        check_card_display(layout)?;
        check_chart_axes(layout)?;
        check_source_labels(layout)
    } else {
        Err(ApiError::new(StatusCode::BAD_REQUEST, "view_bad_layout", "the overview must be a JSON object", json!({})))
    }
}

/// The flat dashboard permits any stable card key, including parts temporarily absent from the device.
fn check_dashboard_order(layout: &Value) -> Result<(), ApiError> {
    let Some(orders) = layout.get("order") else { return Ok(()) };
    let invalid = || ApiError::new(StatusCode::BAD_REQUEST, "view_bad_layout", "invalid dashboard card order", json!({"field": "order.dashboard"}));
    for (row, order) in orders.as_object().ok_or_else(invalid)? {
        let mut seen = std::collections::BTreeSet::new();
        for key in order.as_array().ok_or_else(invalid)? {
            let key = key.as_str().ok_or_else(invalid)?;
            if row == "dashboard" && (key.is_empty() || key.ends_with(':') || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_:/.".contains(&b)) || !seen.insert(key)) {
                return Err(invalid());
            }
        }
    }
    Ok(())
}

/// Value cards can refer to any supported unit, including one currently out of service.
fn value_card(key: &str) -> bool {
    let catalogue = catalogue::Catalogue::embedded();
    let Some((kind, id)) = key.split_once(':') else { return matches!(key, "outdoor" | "hot_water" | "cost" | "consumption" | "grid") };
    if kind == "value" {
        return catalogue::graphs::Series::parse(id).is_some_and(|s| s.key() == id && catalogue.knows(s.unit) && catalogue.find(s.unit, s.id).is_some());
    }
    catalogue::Unit::parse(id).is_some_and(|u| u.key() == id && catalogue.knows(u) && matches!((kind, u.kind()),
        ("pump", catalogue::UnitKind::HeatPump) | ("circuit", catalogue::UnitKind::Circuit)))
}

fn chart_card(key: &str) -> bool {
    key.strip_prefix("chart:").or_else(|| key.strip_prefix("custom:"))
        .is_some_and(|id| !id.is_empty() && !id.ends_with(':')
            && id.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_:/.".contains(&b)))
}

fn check_card_display(layout: &Value) -> Result<(), ApiError> {
    for field in ["display", "daily_extrema", "feature_value", "feature_labels", "card_sums"] {
        let Some(entries) = layout.get(field) else { continue };
        let invalid = || ApiError::new(StatusCode::BAD_REQUEST, "view_bad_layout",
            format!("invalid dashboard preference in {field}"), json!({"field": field}));
        for (card, value) in entries.as_object().ok_or_else(invalid)? {
            let valid_value = match field {
                "display" => match value.as_str() {
                    Some("values" | "history" | "distribution") => true,
                    _ => false,
                },
                "card_sums" => matches!(value.as_str(), Some("disabled" | "footer" | "featured"))
                    && !(value.as_str() == Some("featured")
                        && layout.get("feature_value").and_then(|features| features.get(card)).and_then(Value::as_bool) == Some(true)),
                _ => value.is_boolean(),
            };
            if !valid_value || (!chart_card(card) && !value_card(card)) { return Err(invalid()); }
        }
    }
    Ok(())
}

fn check_chart_axes(layout: &Value) -> Result<(), ApiError> {
    let Some(axes) = layout.get("chart_x") else { return Ok(()) };
    let invalid = || ApiError::new(StatusCode::BAD_REQUEST, "view_bad_layout",
        "invalid chart configuration in chart_x", json!({"field": "chart_x"}));
    let catalogue = catalogue::Catalogue::embedded();
    for (card, axis) in axes.as_object().ok_or_else(invalid)? {
        if !chart_card(card) && !value_card(card) { return Err(invalid()); }
        if !axis.is_null() && !axis.as_str().is_some_and(|key| {
            ReportSeries::parse(key).is_some()
                || DerivedSeries::parse(key).is_some_and(|series| series.key() == key)
                || Series::parse(key).is_some_and(|series| catalogue.find(series.unit, series.id).is_some())
        }) {
            return Err(invalid());
        }
    }
    Ok(())
}

fn check_source_labels(layout: &Value) -> Result<(), ApiError> {
    let Some(labels) = layout.get("labels") else { return Ok(()) };
    let invalid = || ApiError::new(StatusCode::BAD_REQUEST, "view_bad_layout", "invalid data source label", json!({"field":"labels"}));
    let catalogue = catalogue::Catalogue::embedded();
    for (key, name) in labels.as_object().ok_or_else(invalid)? {
        let pump_reading = key.rsplit_once('/').is_some_and(|(unit_key, reading)| {
            matches!(reading, "hours" | "cycles")
                && catalogue::Unit::parse(unit_key).is_some_and(|unit| unit.key() == unit_key
                    && unit.kind() == catalogue::UnitKind::HeatPump && catalogue.knows(unit))
        });
        let known = pump_reading || ReportSeries::parse(key).is_some_and(|series| series.key() == *key)
            || DerivedSeries::parse(key).is_some_and(|series| series.key() == *key)
            || Series::parse(key).is_some_and(|series| series.key() == *key
                && catalogue.knows(series.unit) && catalogue.find(series.unit, series.id).is_some());
        if !known || name.as_str().is_none_or(|s| s.trim().is_empty() || s.chars().any(char::is_control)) {
            return Err(invalid());
        }
    }
    Ok(())
}

/// Validates a stored layout and enforces `MAX_LAYOUT_BYTES`.
/// Browser-preference exports use `layout_shape` without this stored-view limit.
pub(crate) fn checked_layout(layout: &Value) -> Result<String, ApiError> {
    let layout = without_obsolete_energy_sources(layout.clone());
    layout_shape(&layout)?;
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
            let allowed = card.starts_with("custom:") || (field != "custom" && card.starts_with("chart:"))
                || (matches!(field, "titles" | "chart_series") && value_card(card));
            if !allowed || card.ends_with(':') {
                return Err(invalid());
            }
            let valid = match field {
                "titles" => change.as_str().is_some_and(|name| !name.trim().is_empty() && !name.chars().any(char::is_control)),
                "chart_groups" => matches!(change.as_str(), Some("temperatures" | "power" | "compressor" | "curve" | "states" | "custom")),
                _ => change.as_array().is_some_and(|keys| {
                    let mut seen = std::collections::BTreeSet::new();
                    keys.iter().all(|key| key.as_str().and_then(|key| {
                        ReportSeries::parse(key).map(ReportSeries::key)
                            .or_else(|| DerivedSeries::parse(key).map(|series| series.key()))
                            .or_else(|| Series::parse(key).map(|series| series.key()))
                    }).is_some_and(|key| seen.insert(key)))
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
                || !matches!(preference.get("pool_control").map(Value::as_str), None | Some(Some("auto" | "external" | "internal")))
                || preference.get("name").is_some_and(|name| name.as_str().is_none_or(|s| s.chars().any(char::is_control)))
            { return Err(invalid()); }
        }
    }
    if let Some(names) = layout.get("unit_names") {
        let invalid = || ApiError::new(StatusCode::BAD_REQUEST, "view_bad_layout", "invalid unit name", json!({"field":"unit_names"}));
        for (key, name) in names.as_object().ok_or_else(invalid)? {
            let Some(unit) = catalogue::Unit::parse(key) else { return Err(invalid()) };
            if unit.key() != *key || unit.kind() == catalogue::UnitKind::Circuit || !catalogue::Catalogue::embedded().knows(unit)
                || name.as_str().is_none_or(|s| s.trim().is_empty() || s.chars().any(char::is_control))
            { return Err(invalid()); }
        }
    }
    Ok(encoded)
}

/// Remove the old report categories while retaining the user's other chart settings.
pub(crate) fn without_obsolete_energy_sources(mut layout: Value) -> Value {
    fn obsolete(key: &str) -> bool {
        matches!(key.strip_prefix("report/kwh/").or_else(|| key.strip_prefix("report/chf/")),
            Some("other" | "heating" | "cooling" | "pool"))
    }

    for field in ["custom", "chart_series", "series_off"] {
        if let Some(charts) = layout.get_mut(field).and_then(Value::as_object_mut) {
            for sources in charts.values_mut().filter_map(Value::as_array_mut) {
                sources.retain(|key| !key.as_str().is_some_and(obsolete));
            }
        }
    }
    if let Some(axes) = layout.get_mut("chart_x").and_then(Value::as_object_mut) {
        for axis in axes.values_mut() {
            if axis.as_str().is_some_and(obsolete) {
                *axis = Value::Null;
            }
        }
    }
    if let Some(labels) = layout.get_mut("labels").and_then(Value::as_object_mut) {
        labels.retain(|key, _| !obsolete(key));
    }
    layout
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
    fn data_source_labels_accept_only_known_keys_and_nonempty_text() {
        assert!(checked_layout(&json!({"labels": {
            "1/1/1001": "Vorlauf West",
            "1/1/effective_heating_target": "Heizvorgabe",
            "controller/1115": "Aussenluft",
            "1007/1/cop": "Effizienz",
            "report/chf/tariff_low": "Nachttarif"
        }, "chart_series":{"custom:1":["1007/1/cop","1/1/effective_heating_target"]},
            "chart_x":{"custom:1":"1/1/effective_heating_target"}})).is_ok());
        for labels in [
            json!([]),
            json!({"1/1/999999": "Vorlauf"}),
            json!({"1/1/01001": "Vorlauf"}),
            json!({"1/1/cop": "Effizienz"}),
            json!({"1007/1/effective_heating_target": "Heizvorgabe"}),
            json!({"1/1/1001": "   "}),
            json!({"1/1/1001": "Vorlauf\nWest"}),
            json!({"1/1/1001": 4}),
        ] {
            assert!(checked_layout(&json!({"labels": labels})).is_err(), "{labels}");
        }
    }
    #[test]
    fn f36_card_display_and_extrema_survive_profile_storage_and_export_validation() {
        let layout = json!({
            "display": {"outdoor": "history", "chart:outdoor": "values", "custom:1": "distribution", "cost": "distribution", "consumption": "distribution", "chart:cost_day": "distribution", "chart:energy_day": "distribution"},
            "daily_extrema": {"outdoor": false, "value:controller/1115": true, "custom:1": true},
            "feature_value": {"cost": false, "consumption": true, "hot_water": true, "custom:1": true},
            "feature_labels": {"cost": true, "custom:1": true},
            "card_sums": {"cost": "featured", "custom:1": "footer", "consumption": "disabled"}
        });
        let change = ViewChange { level: "standard".into(), layout: layout.clone() };
        assert_eq!(serde_json::from_str::<Value>(&checked(&change).unwrap().1).unwrap(), layout);
        for invalid in [
            json!({"card_sums":{"cost":"both"}}),
            json!({"card_sums":{"unknown":"footer"}}),
            json!({"card_sums":{"cost":"featured"},"feature_value":{"cost":true}}),
            json!({"display": []}), json!({"display": {"outdoor":"plot"}}),
            json!({"display":{"unknown":"values"}}), json!({"display":{"chart:":"history"}}),
            json!({"display":{"unknown":"distribution"}}),
            json!({"daily_extrema":{"outdoor":"true"}}), json!({"daily_extrema":{"pump:1/1":true}}),
            json!({"feature_value":{"hot_water":"true"}}), json!({"feature_value":{"unknown":true}}),
        ] {
            assert!(checked_layout(&invalid).is_err(), "{invalid}");
            assert!(layout_shape(&invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn obsolete_energy_sources_are_removed_from_saved_views_and_old_saves() {
        let old = json!({
            "custom": {"custom:1": ["report/kwh/heating", "controller/1115", "report/kwh/pool"]},
            "chart_series": {"cost": ["report/chf/other", "report/chf/total"]},
            "chart_x": {"custom:1": "report/kwh/cooling", "cost": "report/kwh/total"},
            "series_off": {"cost": ["report/chf/other", "report/chf/hot_water"]},
            "labels": {"report/chf/other": "Alt", "report/chf/total": "Strom"},
            "titles": {"custom:1": "Verlauf"}
        });
        let expected = json!({
            "custom": {"custom:1": ["controller/1115"]},
            "chart_series": {"cost": ["report/chf/total"]},
            "chart_x": {"custom:1": null, "cost": "report/kwh/total"},
            "series_off": {"cost": ["report/chf/hot_water"]},
            "labels": {"report/chf/total": "Strom"},
            "titles": {"custom:1": "Verlauf"}
        });
        assert_eq!(without_obsolete_energy_sources(old.clone()), expected);
        assert_eq!(serde_json::from_str::<Value>(&checked_layout(&old).unwrap()).unwrap(), expected);
        assert!(checked_layout(&json!({"chart_series": {"cost": ["report/chf/pump_total"]}})).is_err());
    }

    #[test]
    fn local_view_scope_follows_the_device_and_the_signed_in_identity() {
        let first = browser_scope(1, "provider", "oidc:subject-a");
        assert_eq!(first, browser_scope(1, "provider", "oidc:subject-a"));
        assert_ne!(first, browser_scope(2, "provider", "oidc:subject-a"));
        assert_ne!(first, browser_scope(1, "other provider", "oidc:subject-a"));
        assert_ne!(first, browser_scope(1, "provider", "oidc:subject-b"));
        assert_ne!(first, browser_scope(1, "", "device:subject-a"));
    }

    #[test]
    fn f32_saved_charts_keep_independent_titles_groups_and_mixed_series() {
        let layout = json!({
            "version": 2,
            "titles": {"chart:outdoor": "Betrieb", "custom:1": "Betrieb"},
            "custom": {"custom:1": ["controller/1115", "report/kwh/hot_water"]},
            "chart_series": {"chart:outdoor": ["controller/1115", "1/1/5003", "1/1/1001", "1007/1/1049", "3/1/4191"], "cost": ["report/chf/total", "report/chf/circuit_1_1", "report/chf/hot_water"], "consumption": ["report/kwh/tariff_high", "report/kwh/tariff_low"]},
            "chart_x": {"chart:outdoor": "1/1/5003", "custom:1": null, "cost": "report/kwh/total"},
            "chart_groups": {"custom:1": "power"}, "order": {"power": ["custom:1"]}
        });
        assert_eq!(serde_json::from_str::<Value>(&checked_layout(&layout).unwrap()).unwrap(), layout);
        let legacy = json!({"version": 1, "custom": {"custom:1": ["1/1/1001"]}, "hidden": ["chart:outdoor"]});
        assert_eq!(serde_json::from_str::<Value>(&checked_layout(&legacy).unwrap()).unwrap(), legacy);
        for invalid in [
            json!({"titles":{"custom:1":false}}), json!({"titles":{"custom:1":"  "}}),
            json!({"chart_series":{"chart:outdoor":["invalid"]}}), json!({"chart_series":{"chart:outdoor":["controller/1115","controller/1115"]}}),
            json!({"custom":{"custom:1":["bad/device/code"]}}),
            json!({"chart_series":{"cost":["report/kwh/fees"]}}),
            json!({"chart_series":{"cost":["report/chf/hot_water","report/chf/hot_water"]}}),
            json!({"chart_x":{"cost":"report/kwh/unknown"}}),
            json!({"chart_x":{"chart:outdoor":"1/1/0"}}), json!({"chart_x":{"custom:":null}}),
            json!({"chart_groups":{"custom:1":"now"}}), json!({"chart_groups":{"custom:1":17}}),
            json!({"chart_groups":{"custom:1":"made-up"}}),
            json!({"circuits":{"3/1":{"role":"pool"}}}), json!({"circuits":{"1/1":{"role":"electric"}}}),
            json!({"unit_names":{"unknown":"Garten"}}), json!({"unit_names":{"1/1":"duplicate circuit preference"}}),
            json!({"unit_names":{"3/1":"\n"}}), json!({"unit_names":{"99/9":"Name"}}),
        ] {
            assert!(checked_layout(&invalid).is_err(), "invalid chart configuration accepted: {invalid}");
        }
        let circuits = json!({"circuits":{"1/1":{"role":"house","name":"Altbau"},"1/2":{"role":"pool","name":"Becken"},"1/3":{"role":"building"}}});
        assert!(checked_layout(&circuits).is_ok());
        assert!(checked_layout(&json!({"unit_names":{"controller":"Regelung West","3/1":"Speicher West"}})).is_ok());
    }

    #[test]
    fn dashboard_saves_titles_and_ordered_readings_on_value_cards() {
        for card in ["outdoor", "hot_water", "cost", "grid", "pump:1007/1", "circuit:1/2", "value:controller/1115"] {
            let layout = json!({"titles":{(card):"Meine Messwerte"}, "chart_series":{(card):["1/2/1001","controller/1115"]}});
            assert_eq!(serde_json::from_str::<Value>(&checked_layout(&layout).unwrap()).unwrap(), layout);
            assert!(checked_layout(&json!({"custom":{(card):["controller/1115"]}})).is_err());
            assert!(checked_layout(&json!({"chart_groups":{(card):"power"}})).is_err());
        }
        for card in ["unknown", "value:x", "value:controller/999999", "circuit:1007/1", "pump:1/1", "circuit:1/99"] {
            assert!(checked_layout(&json!({"titles":{(card):"Titel"}})).is_err());
        }
        assert!(checked_layout(&json!({"chart_series":{"outdoor":["controller/1115","controller/1115"]}})).is_err());
    }

    #[test]
    fn dashboard_order_accepts_all_card_types_and_rejects_duplicates() {
        let layout = json!({"version": 3, "order": {"dashboard": ["value:1/1/5003", "custom:1", "outdoor", "pump:1007/1", "chart:outdoor"]}});
        assert_eq!(serde_json::from_str::<Value>(&checked_layout(&layout).unwrap()).unwrap(), layout);
        for invalid in [json!("grid"), json!(["grid", "grid"]), json!([""]), json!([7]), json!(["custom:"])] {
            let layout = json!({"order": {"dashboard": invalid}});
            assert!(checked_layout(&layout).is_err(), "invalid profile accepted: {layout}");
            assert!(layout_shape(&layout).is_err(), "invalid browser export accepted: {layout}");
        }
        assert!(checked_layout(&json!({"order": []})).is_err());
        assert!(checked_layout(&json!({"order": {"power": false}})).is_err());
    }
}
