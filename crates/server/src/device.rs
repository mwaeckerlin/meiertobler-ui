//! The HTTPS client toward the SmartGuard: one request at a time, a minimum gap between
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
    Rejected { status: u16, body: String },
    Status { status: u16 },
    InvalidResponse { detail: String },
}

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
            .https_only(true)
            .pool_max_idle_per_host(0)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| format!("the HTTPS client cannot be built: {e}"))?;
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
        let request = match body {
            None => self.client.get(&url),
            Some(value) => self
                .client
                .post(&url)
                .header(reqwest::header::CONTENT_TYPE, "text/plain")
                .body(serde_json::json!({ "value": value }).to_string()),
        }
        .basic_auth(&credentials.username, Some(&credentials.password))
        .timeout(timeout);
        let result = async {
            let response = request.send().await.map_err(|e| self.classify(e, timeout))?;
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
            400..=499 => DeviceError::Rejected { status, body: body.chars().take(500).collect() },
            _ => DeviceError::Status { status },
        }
    }

    /// Reads a JSON object from the device.
    pub async fn get(&self, credentials: &Credentials, path: &str) -> Result<Value, DeviceError> {
        let (status, text) = self.send(credentials, path, None).await?;
        if status != 200 {
            return Err(Device::status_error(status, text));
        }
        serde_json::from_str(&text).map_err(|e| DeviceError::InvalidResponse { detail: format!("{e}: {}", text.chars().take(200).collect::<String>()) })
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
