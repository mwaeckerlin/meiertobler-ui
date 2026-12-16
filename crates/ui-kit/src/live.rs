//! A same-origin WebSocket for session updates, with cancellation and reconnect.

use futures_util::{StreamExt, future::{AbortHandle, Abortable}};
use gloo_net::websocket::{Message, futures::WebSocket};
use gloo_timers::future::TimeoutFuture;
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::de::DeserializeOwned;
use std::cell::RefCell;
use std::future::Future;

const RETRY_MIN_MS: u32 = 1_000;
const RETRY_MAX_MS: u32 = 30_000;

/// Load a page's data, then coalesce live invalidations while a read is in progress.
/// Only the first read represents navigation and may renew the session.
pub fn watch<T, F>(track: impl Fn() + 'static, read: impl Fn(bool) -> F + Copy + 'static) -> RwSignal<Option<T>>
where
    T: Send + Sync + 'static,
    F: Future<Output = T> + 'static,
{
    let answer = RwSignal::new(None);
    let first = StoredValue::new(true);
    let reading = StoredValue::new(false);
    let queued = StoredValue::new(false);
    Effect::new(move |_| {
        track();
        if reading.get_value() {
            queued.set_value(true);
            return;
        }
        reading.set_value(true);
        let mut initial = first.get_value();
        first.set_value(false);
        spawn_local(async move {
            loop {
                if answer.try_set(Some(read(initial).await)).is_some() {
                    return;
                }
                if !queued.get_value() {
                    reading.set_value(false);
                    return;
                }
                queued.set_value(false);
                initial = false;
            }
        });
    });
    answer
}

pub struct Connection {
    abort: RefCell<Option<AbortHandle>>,
    received_at: ArcRwSignal<Option<f64>>,
}

impl Default for Connection {
    fn default() -> Self {
        Self { abort: RefCell::new(None), received_at: ArcRwSignal::new(None) }
    }
}

impl Connection {
    pub fn new() -> Self {
        Self::default()
    }

    /// Replace any previous socket. The server selects `protocol`; the session token is offered
    /// as the second subprotocol so it stays out of the URL.
    pub fn connect<T: DeserializeOwned + 'static>(
        &self, path: &str, protocol: &'static str, token: String, mut on_update: impl FnMut(T) + 'static,
    ) {
        self.stop();
        let Some(address) = socket_address(path) else { return };
        let (abort, cancelled) = AbortHandle::new_pair();
        *self.abort.borrow_mut() = Some(abort.clone());
        let received_at = self.received_at.clone();
        spawn_local(async move {
            let _ = Abortable::new(async move {
                let mut delay = RETRY_MIN_MS;
                loop {
                    if let Ok(mut socket) = WebSocket::open_with_protocols(&address, &[protocol, &token]) {
                        while let Some(Ok(Message::Text(text))) = socket.next().await {
                            if abort.is_aborted() { return; }
                            let Ok(update) = serde_json::from_str::<T>(&text) else { continue };
                            received_at.set(Some(js_sys::Date::now() / 1000.0));
                            delay = RETRY_MIN_MS;
                            on_update(update);
                        }
                    }
                    if abort.is_aborted() { return; }
                    received_at.set(None);
                    TimeoutFuture::new(delay).await;
                    delay = (delay * 2).min(RETRY_MAX_MS);
                }
            }, cancelled).await;
        });
    }

    /// Close the socket and cancel its reconnect delay when the session ends.
    pub fn stop(&self) {
        if let Some(abort) = self.abort.borrow_mut().take() { abort.abort(); }
        self.received_at.set(None);
    }

    /// Whether the current socket delivered a valid update within the given time.
    pub fn is_fresh(&self, max_age_seconds: f64) -> bool {
        self.received_at.with(|received| received.is_some_and(|at| {
            js_sys::Date::now() / 1000.0 - at <= max_age_seconds
        }))
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.stop();
    }
}

fn socket_address(path: &str) -> Option<String> {
    let page = web_sys::Url::new(&web_sys::window()?.location().href().ok()?).ok()?;
    let address = web_sys::Url::new_with_base(path, &page.href()).ok()?;
    if address.origin() != page.origin() || !address.username().is_empty() || !address.password().is_empty() {
        return None;
    }
    let scheme = match page.protocol().as_str() {
        "https:" => "wss:",
        "http:" => "ws:",
        _ => return None,
    };
    address.set_protocol(scheme);
    (address.protocol() == scheme).then(|| address.href())
}
