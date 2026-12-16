//! The latest completed recorder round, shared with signed-in browsers.

use crate::app::{AppState, session_activity};
use crate::error::ApiError;
use axum::extract::{State, WebSocketUpgrade, ws::WebSocket};
use axum::http::{HeaderMap, Uri};
use axum::response::Response;
use catalogue::Reading;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use tokio::sync::watch;

const PROTOCOL: &str = "smartguard-live";

#[derive(Serialize)]
pub(crate) struct Update {
    #[serde(skip)]
    pub serial: u64,
    pub at: i64,
    pub readings: BTreeMap<String, Reading>,
    pub unavailable: BTreeSet<String>,
}

pub(crate) type Updates = watch::Sender<Option<Arc<Update>>>;

pub(crate) async fn connect(State(state): State<Arc<AppState>>, uri: Uri, headers: HeaderMap, upgrade: WebSocketUpgrade) -> Result<Response, ApiError> {
    if !live_server::same_origin(&uri, &headers, state.settings.public_url.as_deref()) { return Err(ApiError::csrf()); }
    let active = session_activity(&state, &headers, |_| false)?;
    if !live_server::csrf_protocol(&headers, PROTOCOL, &active.csrf) { return Err(ApiError::csrf()); }
    Ok(live_server::configure_upgrade(upgrade, PROTOCOL)
        .on_upgrade(move |socket| updates(socket, state, active.id, active.serial)))
}

async fn updates(socket: WebSocket, state: Arc<AppState>, session: String, serial: u64) {
    let valid = || state.device.serial().is_none_or(|current| current == serial)
        && state.sessions.lookup(&session, false).is_ok();
    live_server::serve(socket, state.live.subscribe(), valid, |current| {
        current.as_ref().filter(|update| update.serial == serial)
            .map(|update| serde_json::to_string(&**update).expect("the recorder update is serializable"))
    }).await;
}
