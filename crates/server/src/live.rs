//! The latest completed recorder round, shared with signed-in browsers.

use crate::app::{AppState, session_activity};
use crate::error::ApiError;
use axum::extract::{State, WebSocketUpgrade, ws::WebSocket};
use axum::http::{HeaderMap, Uri};
use axum::response::Response;
use catalogue::Reading;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex};
use tokio::sync::watch;

const PROTOCOL: &str = "smartguard-live";

#[derive(Serialize)]
pub(crate) struct Update {
    #[serde(skip)]
    pub serial: u64,
    pub at: i64,
    pub refresh: bool,
    pub readings: BTreeMap<String, Reading>,
    /// The same decimal observation times as in the HTTP response headers.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub observed_at: BTreeMap<String, String>,
    pub unavailable: BTreeSet<String>,
}

type Channel = watch::Sender<Option<Update>>;

#[derive(Default)]
pub(crate) struct Updates(Mutex<HashMap<[u8; 32], Channel>>);

impl Updates {
    fn subscribe(&self, scope: [u8; 32]) -> watch::Receiver<Option<Update>> {
        let mut channels = self.0.lock().expect("live channels lock");
        channels.retain(|_, channel| channel.receiver_count() > 0);
        channels.entry(scope).or_insert_with(|| watch::channel(None).0).subscribe()
    }

    pub(crate) fn publish(&self, scope: [u8; 32], update: Update) {
        let mut channels = self.0.lock().expect("live channels lock");
        channels.retain(|_, channel| channel.receiver_count() > 0);
        if let Some(channel) = channels.get(&scope) {
            channel.send_replace(Some(update));
        }
    }
}

pub(crate) async fn connect(State(state): State<Arc<AppState>>, uri: Uri, headers: HeaderMap, upgrade: WebSocketUpgrade) -> Result<Response, ApiError> {
    if !live_server::same_origin(&uri, &headers, state.settings.public_url.as_deref()) { return Err(ApiError::csrf()); }
    let active = session_activity(&state, &headers, |_| false)?;
    if !live_server::csrf_protocol(&headers, PROTOCOL, &active.csrf) { return Err(ApiError::csrf()); }
    Ok(live_server::configure_upgrade(upgrade, PROTOCOL)
        .on_upgrade(move |socket| updates(socket, state, active.id, active.serial, active.credentials.scope())))
}

async fn updates(socket: WebSocket, state: Arc<AppState>, session: String, serial: u64, scope: [u8; 32]) {
    let valid = || state.device.serial().is_none_or(|current| current == serial)
        && state.sessions.lookup(&session, false).is_ok()
        && state.device.access_error(scope).is_none();
    live_server::serve(socket, state.live.subscribe(scope), valid, |current| {
        current.as_ref().filter(|update| update.serial == serial)
            .map(|update| serde_json::to_string(update).expect("the recorder update is serializable"))
    }).await;
}
