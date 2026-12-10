//! The HTTP and HTTPS client toward the SmartGuard: one request at a time, a minimum gap between
//! requests, a timeout on every request, and every failure classified.

use crate::trust::DeviceTrust;
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex;
use tokio::time::Instant;

/// The login of the SmartGuard, kept in memory only.
#[derive(Clone)]
pub struct Credentials {
    pub username: String,
    pub password: String,
}

impl Credentials {
    fn scope(&self) -> [u8; 32] {
        let mut hash = Sha256::new();
        hash.update(self.username.len().to_be_bytes());
        hash.update(self.username.as_bytes());
        hash.update(self.password.as_bytes());
        hash.finalize().into()
    }
}

#[derive(Clone)]
pub(crate) struct Observed {
    pub value: Value,
    pub at: i64,
    pub failure: Option<DeviceError>,
}

#[derive(Default)]
struct Connection {
    last: Option<Instant>,
    outage: Option<(Instant, DeviceError)>,
    /// A discovery still collecting documents must not restore a snapshot invalidated meanwhile.
    generation: u64,
    // The last 32 device logins with successful reads. SSO users share their configured service login.
    scopes: VecDeque<[u8; 32]>,
    observations: HashMap<[u8; 32], HashMap<String, Observed>>,
}

impl Connection {
    fn observation(&self, path: &str, scope: [u8; 32]) -> Option<&Observed> {
        self.observations.get(&scope)?.get(path)
    }

    fn remember(&mut self, path: String, scope: [u8; 32], observation: Observed) {
        self.scopes.retain(|owner| *owner != scope);
        self.scopes.push_back(scope);
        if self.scopes.len() > 32 {
            if let Some(oldest) = self.scopes.pop_front() {
                self.observations.remove(&oldest);
            }
        }
        self.observations.entry(scope).or_default().insert(path, observation);
    }

    fn forget_path(&mut self, path: &str, scope: [u8; 32]) {
        if let Some(entries) = self.observations.get_mut(&scope) {
            entries.remove(path);
        }
    }

    fn invalidate_discovery(&mut self, path: &str, scope: [u8; 32]) {
        if path.ends_with("/config") || path.ends_with("/datapoints/1101") {
            self.forget_path("discovery", scope);
        }
    }
}

impl std::fmt::Debug for Credentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Credentials {{ username: {:?}, password: <redacted> }}", self.username)
    }
}

/// Every way a device request can fail.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DeviceError {
    Unreachable { detail: String },
    Timeout { seconds: f64 },
    OfflineWrite,
    Trust { detail: String },
    Unauthorized,
    Forbidden,
    NotFound,
    NotImplemented,
    /// Status 416: the installation does not support the datapoint.
    NotAvailable,
    Rejected { status: u16, body: String },
    Status { status: u16 },
    InvalidResponse { detail: String },
}

impl DeviceError {
    pub(crate) fn transport_code(&self) -> Option<&'static str> {
        match self {
            Self::Unreachable { .. } => Some("device_unreachable"),
            Self::Timeout { .. } => Some("device_timeout"),
            _ => None,
        }
    }

    pub(crate) fn transport_failure(&self) -> bool {
        self.transport_code().is_some()
    }

    pub(crate) fn stops_capture(&self) -> bool {
        matches!(self, Self::Unauthorized | Self::Unreachable { .. } | Self::Timeout { .. } | Self::Trust { .. })
    }
}

/// The wait before a connection that failed to set up is tried once more.
const CONNECT_RETRY_DELAY: Duration = Duration::from_millis(500);

pub struct Device {
    url: String,
    client: reqwest::Client,
    /// Timeout of one request and the minimum gap between two; the settings dialog changes both.
    timing: std::sync::Mutex<(Duration, Duration)>,
    /// Wakes the requests that wait out the gap, so a changed gap applies at once.
    timing_changed: tokio::sync::Notify,
    connection: Mutex<Connection>,
    serial: std::sync::Mutex<Option<u64>>,
}

fn trust_detail(error: &(dyn std::error::Error + 'static)) -> Option<String> {
    let mut current: Option<&(dyn std::error::Error + 'static)> = Some(error);
    while let Some(e) = current {
        if let Some(tls) = e.downcast_ref::<rustls::Error>() {
            return match tls {
                rustls::Error::InvalidCertificate(_)
                | rustls::Error::NoCertificatesPresented
                | rustls::Error::UnsupportedNameType => Some(tls.to_string()),
                _ => None,
            };
        }
        if let Some(io) = e.downcast_ref::<std::io::Error>() {
            if let Some(inner) = io.get_ref() {
                if let Some(detail) = trust_detail(inner) {
                    return Some(detail);
                }
            }
        }
        current = e.source();
    }
    None
}

fn chain(error: &(dyn std::error::Error + 'static)) -> String {
    let mut parts = vec![error.to_string()];
    let mut current = error.source();
    while let Some(e) = current {
        parts.push(e.to_string());
        current = e.source();
    }
    parts.dedup();
    parts.join(": ")
}

impl Device {
    pub fn new(url: &str, trust: DeviceTrust, timeout: Duration, gap: Duration) -> Result<Device, String> {
        let tls = Arc::new(trust).client_config()?;
        let client = reqwest::Client::builder()
            .use_preconfigured_tls(tls)
            .pool_max_idle_per_host(0)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| format!("the HTTP client cannot be built: {e}"))?;
        Ok(Device {
            url: url.to_owned(),
            client,
            timing: std::sync::Mutex::new((timeout, gap)),
            timing_changed: tokio::sync::Notify::new(),
            connection: Mutex::new(Connection::default()),
            serial: std::sync::Mutex::new(None),
        })
    }

    /// Changes the timeout and the minimum gap for the following requests, also for those that
    /// wait out the gap right now.
    pub fn set_timing(&self, timeout: Duration, gap: Duration) {
        *self.timing.lock().expect("timing lock") = (timeout, gap);
        self.timing_changed.notify_waiters();
    }

    pub fn timing(&self) -> (Duration, Duration) {
        *self.timing.lock().expect("timing lock")
    }

    fn classify(&self, error: reqwest::Error, timeout: Duration) -> DeviceError {
        // the text of a request error holds its address, user information and query included
        let error = error.without_url();
        if let Some(detail) = trust_detail(&error) {
            return DeviceError::Trust { detail };
        }
        if error.is_timeout() {
            return DeviceError::Timeout { seconds: timeout.as_secs_f64() };
        }
        DeviceError::Unreachable { detail: chain(&error) }
    }

    /// Sends one request; waits for the previous one and the minimum gap.
    async fn send(&self, connection: &mut Connection, credentials: &Credentials, path: &str, body: Option<&Value>) -> Result<(u16, String), DeviceError> {
        // the requests queue on the lock in the order they come, one at a time to the device; the
        // one in front waits out the gap in effect, and a change of the gap wakes it to check again,
        // so it never waits longer than the current gap
        if body.is_some() && connection.outage.is_some() {
            return Err(DeviceError::OfflineWrite);
        }
        let timeout = loop {
            let changed = self.timing_changed.notified();
            let (timeout, gap) = self.timing();
            match connection.last {
                Some(previous) if Instant::now() < previous + gap => {
                    tokio::select! {
                        _ = tokio::time::sleep_until(previous + gap) => {}
                        _ = changed => {}
                    }
                }
                _ => break timeout,
            }
        };
        let url = format!("{}{}", self.url, path);
        let request = || {
            match body {
                None => self.client.get(&url),
                Some(value) => self
                    .client
                    .post(&url)
                    .header(reqwest::header::CONTENT_TYPE, "text/plain")
                    .body(serde_json::json!({ "value": value }).to_string()),
            }
            .basic_auth(&credentials.username, Some(&credentials.password))
            .timeout(timeout)
        };
        let result = async {
            // a connection that cannot be set up (name lookup, refused, unreachable) has sent nothing,
            // so it is tried once more, a write included; a connection that dropped later is not
            let response = match request().send().await {
                Ok(response) => response,
                Err(e) if e.is_connect() && trust_detail(&e).is_none() => {
                    let e = e.without_url();
                    tracing::warn!(path, error = %chain(&e), retry_after_ms = CONNECT_RETRY_DELAY.as_millis() as u64, "the connection to the SmartGuard failed; trying once more");
                    tokio::time::sleep(CONNECT_RETRY_DELAY).await;
                    request().send().await.map_err(|e| self.classify(e, timeout))?
                }
                Err(e) => return Err(self.classify(e, timeout)),
            };
            let status = response.status().as_u16();
            let text = match response.text().await {
                Ok(text) => text,
                // The status was received even if the connection dropped during its explanation.
                Err(_) if !(200..300).contains(&status) => String::new(),
                Err(error) => return Err(self.classify(error, timeout)),
            };
            Ok((status, text))
        }
        .await;
        connection.last = Some(Instant::now());
        match &result {
            Ok((status, _)) => {
                if (200..300).contains(status) {
                    connection.outage = None;
                }
                if *status == 401 || *status == 403 {
                    let scope = credentials.scope();
                    connection.observations.remove(&scope);
                    connection.scopes.retain(|owner| *owner != scope);
                    connection.generation += 1;
                } else if matches!(*status, 404 | 410 | 416 | 501) || (body.is_some() && (200..300).contains(status)) {
                    let scope = credentials.scope();
                    if connection.observation(path, scope).is_some() {
                        connection.invalidate_discovery(path, scope);
                    }
                    connection.forget_path(path, scope);
                }
            }
            Err(e) if path == crate::app::IDENTITY_PATH && e.transport_failure() =>
                connection.outage = Some((Instant::now(), e.clone())),
            Err(DeviceError::Trust { .. }) => {
                connection.observations.clear();
                connection.generation += 1;
            }
            _ => {}
        }
        result
    }

    fn status_error(status: u16, body: String) -> DeviceError {
        match status {
            401 => DeviceError::Unauthorized,
            403 => DeviceError::Forbidden,
            404 => DeviceError::NotFound,
            501 => DeviceError::NotImplemented,
            416 => DeviceError::NotAvailable,
            400..=499 => DeviceError::Rejected { status, body: body.chars().take(500).collect() },
            _ => DeviceError::Status { status },
        }
    }

    /// Reads a JSON object from the device.
    pub async fn get(&self, credentials: &Credentials, path: &str) -> Result<Value, DeviceError> {
        Ok(self.read(credentials, path, false).await?.value)
    }

    pub(crate) async fn read(&self, credentials: &Credentials, path: &str, allow_cache: bool) -> Result<Observed, DeviceError> {
        self.read_and_observe(credentials, path, allow_cache, |_| ()).await
    }

    /// Observe a fresh read before another request can read the same device path.
    pub(crate) async fn read_and_observe(
        &self, credentials: &Credentials, path: &str, allow_cache: bool, observe: impl FnOnce(&Value),
    ) -> Result<Observed, DeviceError> {
        let requested = Instant::now();
        let mut connection = self.connection.lock().await;
        let scope = credentials.scope();
        // Requests already queued when the identity probe detected an outage share its result.
        // Later requests, in particular a fresh reachability check, probe the device again.
        let queued_failure = connection.outage.as_ref().filter(|(since, _)| allow_cache && path != crate::app::IDENTITY_PATH && requested < *since);
        let response = match queued_failure {
            Some((_, error)) => Err(error.clone()),
            None => self.send(&mut connection, credentials, path, None).await,
        };
        let (status, text) = match response {
            Ok(response) => response,
            Err(error) => {
                if allow_cache && error.transport_failure() {
                    if let Some(observation) = connection.observation(path, scope) {
                        return Ok(Observed { failure: Some(error), ..observation.clone() });
                    }
                }
                return Err(error);
            }
        };
        let parsed = Self::parse_response(status, &text).and_then(|value| {
            if !value.is_object() || (path.contains("/datapoints/") && value.get("value").is_none()) {
                return Err(DeviceError::InvalidResponse { detail: format!("the device document at {path} is malformed") });
            }
            if path == crate::app::IDENTITY_PATH {
                crate::app::serial_of(&value)?;
            }
            Ok(value)
        });
        let value = match parsed {
            Ok(value) => value,
            Err(error) => {
                if matches!(error, DeviceError::InvalidResponse { .. }) {
                    connection.forget_path(path, scope);
                    connection.invalidate_discovery(path, scope);
                }
                return Err(error);
            }
        };
        if path == crate::app::IDENTITY_PATH {
            let serial = crate::app::serial_of(&value)?;
            if self.serial.lock().expect("device identity lock").replace(serial).is_some_and(|previous| previous != serial) {
                connection.observations.clear();
                connection.generation += 1;
            }
        }
        if connection.observation(path, scope).is_some_and(|old| old.value != value) {
            connection.invalidate_discovery(path, scope);
        }
        let observation = Observed { value, at: crate::recorder::unix_now(), failure: None };
        connection.remember(path.to_owned(), scope, observation.clone());
        observe(&observation.value);
        Ok(observation)
    }

    pub(crate) async fn offline(&self) -> bool {
        self.connection.lock().await.outage.is_some()
    }

    pub(crate) fn serial(&self) -> Option<u64> {
        *self.serial.lock().expect("device identity lock")
    }

    pub(crate) async fn discovery_generation(&self) -> u64 {
        self.connection.lock().await.generation
    }

    pub(crate) async fn remember_discovery(&self, credentials: &Credentials, serial: u64, generation: u64, observation: Observed) {
        let mut connection = self.connection.lock().await;
        if self.serial() == Some(serial) && connection.generation == generation {
            connection.remember("discovery".into(), credentials.scope(), observation);
        }
    }

    pub(crate) async fn last_discovery(&self, credentials: &Credentials, serial: u64, error: &DeviceError) -> Option<Observed> {
        let connection = self.connection.lock().await;
        if self.serial() != Some(serial) { return None; }
        let observation = connection.observation("discovery", credentials.scope())?;
        Some(Observed { failure: Some(error.clone()), ..observation.clone() })
    }

    pub(crate) async fn get_response(&self, credentials: &Credentials, path: &str) -> Result<(u16, String), DeviceError> {
        let mut connection = self.connection.lock().await;
        self.send(&mut connection, credentials, path, None).await
    }

    pub(crate) fn parse_response(status: u16, text: &str) -> Result<Value, DeviceError> {
        if status != 200 {
            return Err(Device::status_error(status, text.to_owned()));
        }
        serde_json::from_str(text).map_err(|e| DeviceError::InvalidResponse { detail: format!("{e}: {}", text.chars().take(200).collect::<String>()) })
    }

    /// Reads the `value` of a datapoint answer.
    pub async fn get_value(&self, credentials: &Credentials, path: &str) -> Result<Value, DeviceError> {
        let answer = self.get(credentials, path).await?;
        answer
            .get("value")
            .cloned()
            .ok_or_else(|| DeviceError::InvalidResponse { detail: format!("the answer has no field «value»: {answer}") })
    }

    /// Writes `{"value": …}` to a datapoint; any 2xx status counts as accepted.
    pub async fn post_value(&self, credentials: &Credentials, path: &str, value: &Value) -> Result<(), DeviceError> {
        let mut connection = self.connection.lock().await;
        let (status, text) = self.send(&mut connection, credentials, path, Some(value)).await?;
        if (200..300).contains(&status) {
            Ok(())
        } else {
            Err(Device::status_error(status, text))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn device(port: u16) -> Device {
        Device::new(&format!("http://127.0.0.1:{port}"), DeviceTrust::new(None), Duration::from_secs(3), Duration::ZERO).expect("device")
    }

    fn login() -> Credentials {
        Credentials { username: "installer".into(), password: "secret".into() }
    }

    #[tokio::test]
    async fn an_incomplete_error_body_keeps_the_devices_http_refusal() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let device = device(listener.local_addr().unwrap().port());
        let serving = tokio::spawn(async move {
            for answer in [
                "HTTP/1.1 200 OK\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{\"value\":1}",
                "HTTP/1.1 403 Forbidden\r\nContent-Length: 20\r\nConnection: close\r\n\r\nno",
            ] {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut request = [0; 2048];
                socket.read(&mut request).await.unwrap();
                socket.write_all(answer.as_bytes()).await.unwrap();
            }
        });
        let path = "/datapoints/1";
        assert_eq!(device.get_value(&login(), path).await.unwrap(), 1);
        assert!(matches!(device.read(&login(), path, true).await, Err(DeviceError::Forbidden)));
        serving.await.unwrap();
        assert!(device.read(&login(), path, true).await.is_err(), "the previous authorized value was removed");
    }

    #[tokio::test]
    async fn two_device_logins_retain_their_own_observation_for_the_same_address() {
        use axum::http::{HeaderMap, header};
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let device = device(listener.local_addr().unwrap().port());
        let app = axum::Router::new().route("/config", axum::routing::get(|headers: HeaderMap| async move {
            let first = headers[header::AUTHORIZATION] == "Basic YTp4"; // a:x
            axum::Json(serde_json::json!({ "label": if first { "first" } else { "second" } }))
        }));
        let (stop, stopped) = tokio::sync::oneshot::channel();
        let serving = tokio::spawn(async move {
            axum::serve(listener, app).with_graceful_shutdown(async move { let _ = stopped.await; }).await.unwrap();
        });
        let first = Credentials { username: "a".into(), password: "x".into() };
        let second = Credentials { username: "b".into(), password: "x".into() };
        for (login, label) in [(&first, "first"), (&second, "second")] {
            assert_eq!(device.get(login, "/config").await.unwrap()["label"], label);
        }
        stop.send(()).unwrap();
        serving.await.unwrap();
        for (login, label) in [(&first, "first"), (&second, "second")] {
            let cached = device.read(login, "/config", true).await.unwrap();
            assert_eq!(cached.value["label"], label);
            assert!(cached.failure.is_some());
        }
        let changed = Credentials { username: first.username, password: "changed".into() };
        assert!(device.read(&changed, "/config", true).await.is_err());
    }

    /// The longest any wait of these tests may last: the retry delay of 0.5 s plus a connection and an
    /// answer, with a wide margin for a loaded machine. A wait that passes it fails the test, so a test
    /// whose counterpart never answers or never connects ends red instead of holding the run.
    const TEST_LIMIT: Duration = Duration::from_secs(30);

    async fn bounded<T>(what: &str, work: impl std::future::Future<Output = T>) -> T {
        tokio::time::timeout(TEST_LIMIT, work).await.unwrap_or_else(|_| panic!("{what} did not end within {TEST_LIMIT:?}"))
    }

    async fn closed_port() -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        listener.local_addr().expect("address").port()
    }

    #[tokio::test]
    async fn a_connection_that_fails_to_set_up_is_tried_once_more() {
        let port = closed_port().await;
        // the device is reachable again before the second attempt, as after a transient lookup failure
        let serving = tokio::spawn(async move {
            tokio::time::sleep(CONNECT_RETRY_DELAY / 3).await;
            let listener = TcpListener::bind(("127.0.0.1", port)).await.expect("bind again");
            let (mut stream, _) = listener.accept().await.expect("accept");
            let mut request = [0u8; 2048];
            let _ = stream.read(&mut request).await;
            let body = r#"{"value":21.5}"#;
            let answer = format!("HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
            stream.write_all(answer.as_bytes()).await.expect("answer");
        });
        let value = bounded("the call", device(port).get_value(&login(), "/api/v1/1001/1/datapoints/5201")).await;
        // checked before the server task is awaited: a call that did not retry leaves that task waiting for a connection
        assert_eq!(value, Ok(serde_json::json!(21.5)));
        bounded("the server task", serving).await.expect("server task");
    }

    #[tokio::test]
    async fn the_retry_is_one_and_waits_before_it_is_made() {
        let port = closed_port().await;
        let started = Instant::now();
        let error = bounded("the call", device(port).get_value(&login(), "/api/v1/1001/1/datapoints/5201")).await.expect_err("nothing listens");
        assert!(matches!(error, DeviceError::Unreachable { .. }), "{error:?}");
        assert!(started.elapsed() >= CONNECT_RETRY_DELAY, "failed after {:?}", started.elapsed());
        assert!(started.elapsed() < CONNECT_RETRY_DELAY * 6, "failed after {:?}", started.elapsed());
    }

    thread_local! {
        /// What the events of this thread wrote; a test of the current-thread runtime reads its own.
        static LOGGED: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    struct Capture;

    impl std::io::Write for Capture {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            LOGGED.with(|logged| logged.borrow_mut().extend_from_slice(bytes));
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// One global subscriber; each emitting test thread writes to its own buffer.
    fn capture_logs() {
        static INSTALLED: std::sync::Once = std::sync::Once::new();
        INSTALLED.call_once(|| {
            let subscriber = tracing_subscriber::fmt().with_ansi(false).with_writer(|| Capture).finish();
            tracing::subscriber::set_global_default(subscriber).expect("no other subscriber is set in the unit tests");
        });
        LOGGED.with(|logged| logged.borrow_mut().clear());
    }

    #[tokio::test]
    async fn a_failed_call_names_no_user_information_or_query_of_the_address_in_its_error_or_its_log() {
        const MARKER: &str = "SECRETMARKER7391";
        capture_logs();
        let port = closed_port().await;
        let device = Device::new(&format!("http://user:{MARKER}@127.0.0.1:{port}?q={MARKER}"), DeviceTrust::new(None), Duration::from_secs(3), Duration::ZERO).expect("device");
        let error = bounded("the call", device.get_value(&login(), "/datapoints/1")).await.expect_err("nothing listens");
        let answer = crate::error::ApiError::device(error.clone());
        let DeviceError::Unreachable { detail } = &error else { panic!("{error:?}") };
        assert!(detail.to_lowercase().contains("refused"), "the cause stays readable: {detail}");
        for text in [format!("{error:?}"), answer.message.clone(), answer.params.to_string()] {
            assert!(!text.contains(MARKER), "the error names the address: {text}");
        }
        let log = String::from_utf8(LOGGED.with(|logged| logged.borrow().clone())).expect("log text");
        assert!(log.contains("trying once more"), "the retry is logged: {log}");
        assert!(!log.contains(MARKER), "the log names the address: {log}");
    }

    #[tokio::test]
    async fn a_connection_that_dropped_after_it_was_set_up_is_not_repeated() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let port = listener.local_addr().expect("address").port();
        let accepted = std::sync::Arc::new(AtomicU32::new(0));
        let counting = accepted.clone();
        tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else { return };
                counting.fetch_add(1, Ordering::SeqCst);
                drop(stream);
            }
        });
        let error = bounded("the call", device(port).post_value(&login(), "/api/v1/1001/1/datapoints/5201", &serde_json::json!(22))).await.expect_err("dropped");
        assert!(matches!(error, DeviceError::Unreachable { .. }), "{error:?}");
        assert_eq!(accepted.load(Ordering::SeqCst), 1, "a write that may have reached the device is sent once");
    }
}
