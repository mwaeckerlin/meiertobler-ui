//! Readings and history invalidation from the recorder, for the current signed-in session.

use catalogue::{Reading, Unit, graphs::Series};
use futures_util::{StreamExt, future::{AbortHandle, Abortable}};
use gloo_net::websocket::{Message, futures::WebSocket};
use gloo_timers::future::TimeoutFuture;
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::Deserialize;
use std::{cell::{Cell, RefCell}, collections::BTreeMap};

const PROTOCOL: &str = "smartguard-live";
const MINIMUM_ROUND_TIMEOUT_SECONDS: f64 = 30.0;

#[derive(Deserialize)]
struct Update {
    at: i64,
    readings: BTreeMap<String, Reading>,
}

thread_local! {
    static SOCKET: RefCell<Option<AbortHandle>> = const { RefCell::new(None) };
    static CONNECTED: ArcRwSignal<bool> = ArcRwSignal::new(false);
    static RECEIVED_AT: Cell<Option<f64>> = const { Cell::new(None) };
    static LATEST: ArcRwSignal<Option<Update>> = ArcRwSignal::new(None);
}

/// The latest complete round. Following this signal never reads the SmartGuard.
pub(crate) fn round() -> Option<i64> {
    LATEST.with(|latest| latest.with(|update| update.as_ref().map(|update| update.at)))
}

pub(crate) fn connected() -> bool {
    CONNECTED.with(|connected| connected.get())
}

/// Whether the open connection delivered a recorder update recently. The round's own time marks
/// when recording started, which can be well before the browser receives the completed round.
pub(crate) fn is_fresh(max_age_seconds: f64) -> bool {
    // A recorder round can take longer than its configured interval while it reads the device.
    let deadline = max_age_seconds.max(MINIMUM_ROUND_TIMEOUT_SECONDS);
    connected() && RECEIVED_AT.with(|received| received.get()
        .is_some_and(|at| js_sys::Date::now() / 1000.0 - at <= deadline))
}

pub(crate) fn readings() -> Option<(i64, BTreeMap<String, Reading>)> {
    LATEST.with(|latest| latest.with(|update| update.as_ref().map(|update| (update.at, update.readings.clone()))))
}

pub(crate) fn reading(unit: Unit, id: u32) -> Option<Reading> {
    let key = Series::new(unit, id).key();
    LATEST.with(|latest| latest.with(|update| {
        let update = update.as_ref()?;
        if crate::state::last_known(unit, id).is_some_and(|(_, at)| at > update.at as f64) { return None; }
        update.readings.get(&key).cloned()
    }))
}

pub(crate) fn stop() {
    if let Some(socket) = SOCKET.with(|socket| socket.borrow_mut().take()) { socket.abort(); }
    RECEIVED_AT.with(|received| received.set(None));
    CONNECTED.with(|connected| connected.set(false));
    LATEST.with(|latest| latest.set(None));
}

pub(crate) fn connect(token: String) {
    let location = window().location();
    let Ok(href) = location.href() else { return; };
    let Ok(address) = web_sys::Url::new_with_base(&crate::state::url("api/live"), &href) else { return; };
    let scheme = if address.protocol() == "https:" { "wss:" } else { "ws:" };
    let _ = address.set_protocol(scheme);
    let address = address.href();
    let (abort, cancelled) = AbortHandle::new_pair();
    SOCKET.with(|socket| *socket.borrow_mut() = Some(abort));
    let generation = crate::state::generation();
    spawn_local(async move {
        let _ = Abortable::new(async move {
            let mut delay = 1000;
            while crate::state::is_current(generation) {
                if let Ok(mut socket) = WebSocket::open_with_protocols(&address, &[PROTOCOL, &token]) {
                    while let Some(Ok(Message::Text(text))) = socket.next().await {
                        if !crate::state::is_current(generation) { return; }
                        let Ok(update) = serde_json::from_str::<Update>(&text) else { continue; };
                        RECEIVED_AT.with(|received| received.set(Some(js_sys::Date::now() / 1000.0)));
                        CONNECTED.with(|connected| connected.set(true));
                        delay = 1000;
                        LATEST.with(|latest| {
                            if latest.with_untracked(|previous| previous.as_ref().is_some_and(|previous| previous.at >= update.at)) { return; }
                            crate::state::remember_round(update.at, &update.readings);
                            latest.set(Some(update));
                        });
                    }
                }
                CONNECTED.with(|connected| connected.set(false));
                TimeoutFuture::new(delay).await;
                delay = (delay * 2).min(30_000);
            }
        }, cancelled).await;
    });
}
