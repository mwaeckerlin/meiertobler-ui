//! The HTTP and HTTPS client toward the SmartGuard: one request at a time, a minimum gap between
//! requests, a timeout on every request, and every failure classified.

use crate::trust::DeviceTrust;
use serde::Serialize;
use serde_json::Value;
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
    last: Mutex<Option<Instant>>,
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
            last: Mutex::new(None),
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
    async fn send(&self, credentials: &Credentials, path: &str, body: Option<&Value>) -> Result<(u16, String), DeviceError> {
        // the requests queue on the lock in the order they come, one at a time to the device; the
        // one in front waits out the gap in effect, and a change of the gap wakes it to check again,
        // so it never waits longer than the current gap
        let mut last = self.last.lock().await;
        let timeout = loop {
            let changed = self.timing_changed.notified();
            let (timeout, gap) = self.timing();
            match *last {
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
            let text = response.text().await.map_err(|e| self.classify(e, timeout))?;
            Ok((status, text))
        }
        .await;
        *last = Some(Instant::now());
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
        let (status, text) = self.get_response(credentials, path).await?;
        Self::parse_response(status, &text)
    }

    pub(crate) async fn get_response(&self, credentials: &Credentials, path: &str) -> Result<(u16, String), DeviceError> {
        self.send(credentials, path, None).await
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
        let (status, text) = self.send(credentials, path, Some(value)).await?;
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
