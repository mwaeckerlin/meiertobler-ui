//! The HTTP and HTTPS client toward the SmartGuard: one request at a time, a minimum gap between
//! requests, a timeout on every request, and every failure classified.

use crate::trust::DeviceTrust;
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::Mutex;
use tokio::time::Instant;

/// The login of the SmartGuard, kept in memory only.
#[derive(Clone)]
pub struct Credentials {
    pub username: String,
    pub password: String,
}

impl Credentials {
    pub(crate) fn scope(&self) -> [u8; 32] {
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
    pub at: f64,
    pub failure: Option<DeviceError>,
}

impl Observed {
    pub(crate) fn new(value: Value) -> Self {
        let at = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs_f64();
        Self { value, at, failure: None }
    }
}

#[derive(Default)]
struct Connection {
    last: Option<Instant>,
    https_confirmed: bool,
}

#[derive(Default)]
struct PathObservation {
    last: Option<Observed>,
    error: Option<(DeviceError, i64)>,
}

pub(crate) struct DatapointObservation {
    pub series: catalogue::graphs::Series,
    pub reading: Option<Observed>,
    pub error: Option<(DeviceError, i64)>,
}

#[derive(Default)]
struct Snapshot {
    /// A discovery still collecting documents must not restore a snapshot invalidated meanwhile.
    generation: u64,
    serial: Option<u64>,
    transport_failure: Option<DeviceError>,
    trust_failure: Option<DeviceError>,
    // SSO users share their configured service login.
    scopes: VecDeque<[u8; 32]>,
    observations: HashMap<[u8; 32], HashMap<String, PathObservation>>,
    refused: HashMap<[u8; 32], DeviceError>,
}

impl Snapshot {
    fn observation(&self, path: &str, scope: [u8; 32]) -> Option<&Observed> {
        self.observations.get(&scope)?.get(path)?.last.as_ref()
    }

    fn cached(&self, serial: u64, path: &str, scope: [u8; 32]) -> Result<Option<Observed>, DeviceError> {
        if self.serial != Some(serial) { return Ok(None); }
        if let Some(error) = self.trust_failure.as_ref().or_else(|| self.refused.get(&scope)) {
            return Err(error.clone());
        }
        let entry = self.observations.get(&scope).and_then(|entries| entries.get(path));
        let error = entry.and_then(|entry| entry.error.as_ref().map(|(error, _)| error)).or(self.transport_failure.as_ref());
        match (entry.and_then(|entry| entry.last.as_ref()), error) {
            (Some(last), None) => Ok(Some(last.clone())),
            (Some(last), Some(error)) if error.transport_failure() => Ok(Some(Observed { failure: Some(error.clone()), ..last.clone() })),
            (_, Some(error)) => Err(error.clone()),
            (None, None) => Ok(None),
        }
    }

    fn touch(&mut self, scope: [u8; 32]) {
        self.scopes.retain(|owner| *owner != scope);
        self.scopes.push_back(scope);
        if self.scopes.len() > 32 {
            if let Some(oldest) = self.scopes.pop_front() {
                self.observations.remove(&oldest);
                self.refused.remove(&oldest);
            }
        }
    }

    fn path(&mut self, path: &str, scope: [u8; 32]) -> &mut PathObservation {
        self.touch(scope);
        self.observations.entry(scope).or_default().entry(path.to_owned()).or_default()
    }

    fn remember(&mut self, path: &str, scope: [u8; 32], observation: Observed) {
        *self.path(path, scope) = PathObservation { last: Some(observation), error: None };
    }

    fn record_failure(&mut self, path: &str, scope: [u8; 32], error: &DeviceError) {
        match error {
            DeviceError::Unauthorized => {
                self.touch(scope);
                self.observations.remove(&scope);
                self.refused.insert(scope, error.clone());
                self.generation += 1;
            }
            DeviceError::Trust { .. } => {
                self.observations.clear();
                self.trust_failure = Some(error.clone());
                self.generation += 1;
            }
            error => {
                let invalidate = matches!(error, DeviceError::Forbidden | DeviceError::NotFound | DeviceError::NotAvailable
                    | DeviceError::NotImplemented | DeviceError::InvalidResponse { .. } | DeviceError::Rejected { status: 410, .. });
                if invalidate && self.observation(path, scope).is_some() {
                    self.invalidate_discovery(path, scope);
                }
                let entry = self.path(path, scope);
                if invalidate { entry.last = None; }
                entry.error = Some((error.clone(), crate::recorder::unix_now()));
            }
        }
    }

    fn forget_path(&mut self, path: &str, scope: [u8; 32]) {
        if let Some(entries) = self.observations.get_mut(&scope) {
            entries.remove(path);
        }
    }

    fn invalidate_discovery(&mut self, path: &str, scope: [u8; 32]) {
        if path.ends_with("/config") || path.ends_with("/datapoints/1101") {
            self.forget_path(crate::app::DISCOVERY_PATH, scope);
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
    https_probe: Option<(String, reqwest::Client)>,
    client: reqwest::Client,
    /// Timeout of one request and the minimum gap between two; the settings dialog changes both.
    timing: std::sync::Mutex<(Duration, Duration)>,
    /// Wakes the requests that wait out the gap, so a changed gap applies at once.
    timing_changed: tokio::sync::Notify,
    connection: Mutex<Connection>,
    snapshot: std::sync::Mutex<Snapshot>,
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

fn connection_refused(error: &(dyn std::error::Error + 'static)) -> bool {
    let mut current = Some(error);
    while let Some(cause) = current {
        if cause.downcast_ref::<std::io::Error>().is_some_and(|io| io.kind() == std::io::ErrorKind::ConnectionRefused) {
            return true;
        }
        current = cause.source();
    }
    false
}

fn smartguard_challenge(headers: &reqwest::header::HeaderMap) -> bool {
    headers.get_all(reqwest::header::WWW_AUTHENTICATE).iter().filter_map(|value| value.to_str().ok()).any(|value| {
        let Some((scheme, params)) = value.trim().split_once(char::is_whitespace) else { return false };
        scheme.eq_ignore_ascii_case("Basic") && params.split(',').any(|param| {
            param.split_once('=').is_some_and(|(name, value)| {
                name.trim().eq_ignore_ascii_case("realm") && value.trim().eq_ignore_ascii_case("\"SmartGuard\"")
            })
        })
    })
}

async fn log_connect_retry(path: &str, error: reqwest::Error) {
    let error = error.without_url();
    tracing::warn!(path, error = %chain(&error), retry_after_ms = CONNECT_RETRY_DELAY.as_millis() as u64, "the connection to the SmartGuard failed; trying once more");
    tokio::time::sleep(CONNECT_RETRY_DELAY).await;
}

impl Device {
    pub fn new(url: &str, trust: DeviceTrust, timeout: Duration, gap: Duration) -> Result<Device, String> {
        let mut parsed = reqwest::Url::parse(url).map_err(|_| "the SmartGuard address is invalid".to_owned())?;
        let pinned = trust.has_pin();
        let https = if parsed.scheme() == "http" && parsed.port().is_none() {
            parsed.set_scheme("https").map_err(|_| "the SmartGuard address cannot use HTTPS".to_owned())?;
            parsed.set_password(None).map_err(|_| "the SmartGuard address has no host".to_owned())?;
            parsed.set_username("").map_err(|_| "the SmartGuard address has no host".to_owned())?;
            parsed.set_query(None);
            parsed.set_fragment(None);
            Some(parsed.as_str().trim_end_matches('/').to_owned())
        } else {
            None
        };
        if pinned && parsed.scheme() == "http" {
            tracing::warn!("SMARTGUARD_CERT_SHA256 has no effect on an explicit plain HTTP port");
        }
        let tls = Arc::new(trust).client_config()?;
        let client_builder = |tls| reqwest::Client::builder()
            .use_preconfigured_tls(tls)
            .pool_max_idle_per_host(0)
            .redirect(reqwest::redirect::Policy::none());
        let client_error = |error: reqwest::Error| format!("the HTTP client cannot be built: {error}");
        let url = if pinned { https.as_deref().unwrap_or(url) } else { url }.to_owned();
        // Only a direct connection can tell whether the controller's HTTPS port is closed.
        let https_probe = https.filter(|_| !pinned).map(|url| {
            client_builder(tls.clone()).no_proxy().build().map(|client| (url, client))
        }).transpose().map_err(client_error)?;
        let client = client_builder(tls).build().map_err(client_error)?;
        Ok(Device {
            url,
            https_probe,
            client,
            timing: std::sync::Mutex::new((timeout, gap)),
            timing_changed: tokio::sync::Notify::new(),
            connection: Mutex::new(Connection::default()),
            snapshot: std::sync::Mutex::new(Snapshot::default()),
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

    async fn wait_for_device(&self, last: Option<Instant>) -> Duration {
        loop {
            let changed = self.timing_changed.notified();
            let (timeout, gap) = self.timing();
            match last {
                Some(previous) if Instant::now() < previous + gap => {
                    tokio::select! {
                        _ = tokio::time::sleep_until(previous + gap) => {}
                        _ = changed => {}
                    }
                }
                _ => return timeout,
            }
        }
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

    async fn request_base(&self, connection: &mut Connection) -> Result<&str, DeviceError> {
        let Some((https, probe)) = &self.https_probe else { return Ok(&self.url) };
        if connection.https_confirmed {
            return Ok(https);
        }

        let timeout = self.wait_for_device(connection.last).await;
        let path = crate::app::IDENTITY_PATH;
        let url = format!("{https}{path}");
        // Some SmartGuard firmware answers HTTP but accepts authenticated requests only over TLS.
        // Probe with no credentials and remember the selected transport for reads and writes.
        let request = || probe.get(&url).timeout(timeout).send();
        let response = match request().await {
            Err(error) if error.is_connect() && !connection_refused(&error) && trust_detail(&error).is_none() => {
                log_connect_retry(path, error).await;
                request().await
            }
            response => response,
        };
        let result = match response {
            Ok(response) => {
                let status = response.status();
                let is_smartguard = match status {
                    reqwest::StatusCode::OK => response.json::<Value>().await
                        .is_ok_and(|identity| crate::app::serial_of(&identity).is_ok()),
                    reqwest::StatusCode::UNAUTHORIZED => smartguard_challenge(response.headers()),
                    _ => false,
                };
                if is_smartguard {
                    connection.https_confirmed = true;
                    tracing::warn!("using HTTPS for the SmartGuard; set SMARTGUARD_CERT_SHA256 to check its certificate");
                    Ok(https.as_str())
                } else {
                    Err(DeviceError::InvalidResponse {
                        detail: format!("the HTTPS endpoint did not identify itself as a SmartGuard (status {})", status.as_u16()),
                    })
                }
            }
            Err(error) if error.is_connect() && connection_refused(&error) => Ok(self.url.as_str()),
            Err(error) => Err(self.classify(error, timeout)),
        };
        connection.last = Some(Instant::now());
        result
    }

    /// Sends one request; waits for the previous one and the minimum gap.
    async fn send(&self, connection: &mut Connection, credentials: &Credentials, path: &str, body: Option<&Value>) -> Result<(u16, String), DeviceError> {
        // the requests queue on the lock in the order they come, one at a time to the device; the
        // one in front waits out the gap in effect, and a change of the gap wakes it to check again,
        // so it never waits longer than the current gap
        if body.is_some() && self.offline() {
            return Err(DeviceError::OfflineWrite);
        }
        let result = async {
            let base = self.request_base(connection).await?;
            let timeout = self.wait_for_device(connection.last).await;
            let url = format!("{base}{path}");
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
            // a connection that cannot be set up (name lookup, refused, unreachable) has sent nothing,
            // so it is tried once more, a write included; a connection that dropped later is not
            let response = match request().send().await {
                Ok(response) => response,
                Err(e) if e.is_connect() && trust_detail(&e).is_none() => {
                    log_connect_retry(path, e).await;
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
        let mut snapshot = self.snapshot.lock().expect("device snapshot lock");
        match &result {
            Ok((status, _)) => {
                if (200..300).contains(status) {
                    snapshot.trust_failure = None;
                }
                if *status == 401 {
                    snapshot.record_failure(path, credentials.scope(), &DeviceError::Unauthorized);
                } else if body.is_some() && (200..300).contains(status) {
                    let scope = credentials.scope();
                    snapshot.invalidate_discovery(path, scope);
                    snapshot.forget_path(path, scope);
                }
            }
            Err(error) if error.transport_failure() || matches!(error, DeviceError::Trust { .. }) => {
                if path == crate::app::IDENTITY_PATH && error.transport_failure() {
                    snapshot.transport_failure = Some(error.clone());
                }
                snapshot.record_failure(path, credentials.scope(), error);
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
        Ok(self.read_and_observe(credentials, path, |_| ()).await?.value)
    }

    /// Observe a fresh read before another request can read the same device path.
    pub(crate) async fn read_and_observe(
        &self, credentials: &Credentials, path: &str, observe: impl FnOnce(&Value),
    ) -> Result<Observed, DeviceError> {
        let mut connection = self.connection.lock().await;
        let scope = credentials.scope();
        let (status, text) = self.send(&mut connection, credentials, path, None).await?;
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
                if error != DeviceError::Unauthorized {
                    self.snapshot.lock().expect("device snapshot lock").record_failure(path, scope, &error);
                }
                return Err(error);
            }
        };
        let observation = Observed::new(value);
        {
            let mut snapshot = self.snapshot.lock().expect("device snapshot lock");
            if path == crate::app::IDENTITY_PATH {
                let serial = crate::app::serial_of(&observation.value)?;
                snapshot.transport_failure = None;
                snapshot.refused.remove(&scope);
                if snapshot.serial.replace(serial).is_some_and(|previous| previous != serial) {
                    snapshot.observations.clear();
                    snapshot.generation += 1;
                }
            }
            if snapshot.observation(path, scope).is_some_and(|old| old.value != observation.value) {
                snapshot.invalidate_discovery(path, scope);
            }
            snapshot.remember(path, scope, observation.clone());
        }
        observe(&observation.value);
        Ok(observation)
    }

    pub(crate) fn offline(&self) -> bool {
        self.snapshot.lock().expect("device snapshot lock").transport_failure.is_some()
    }

    pub(crate) fn serial(&self) -> Option<u64> {
        self.snapshot.lock().expect("device snapshot lock").serial
    }

    pub(crate) fn access_error(&self, scope: [u8; 32]) -> Option<DeviceError> {
        let snapshot = self.snapshot.lock().expect("device snapshot lock");
        snapshot.refused.get(&scope).or(snapshot.trust_failure.as_ref()).cloned()
    }

    /// Distinguishes a failed address from a device that can no longer be observed in this round.
    pub(crate) async fn check_observation(&self, credentials: &Credentials, serial: u64, error: Option<&DeviceError>) -> Result<(), DeviceError> {
        if let Some(error) = error {
            if error.transport_failure() {
                self.get(credentials, crate::app::IDENTITY_PATH).await?;
            } else if error.stops_capture() {
                return Err(error.clone());
            }
        }
        self.check_serial(serial)
    }

    fn check_serial(&self, serial: u64) -> Result<(), DeviceError> {
        if self.serial().is_some_and(|current| current != serial) {
            return Err(DeviceError::InvalidResponse { detail: "the SmartGuard serial number has changed".into() });
        }
        Ok(())
    }

    pub(crate) fn discovery_generation(&self) -> u64 {
        self.snapshot.lock().expect("device snapshot lock").generation
    }

    pub(crate) fn remember_discovery(&self, credentials: &Credentials, serial: u64, generation: u64, observation: Observed) {
        let mut snapshot = self.snapshot.lock().expect("device snapshot lock");
        if snapshot.serial == Some(serial) && snapshot.generation == generation {
            snapshot.remember(crate::app::DISCOVERY_PATH, credentials.scope(), observation);
        }
    }

    pub(crate) fn cached(&self, credentials: &Credentials, serial: u64, path: &str) -> Result<Option<Observed>, DeviceError> {
        self.snapshot.lock().expect("device snapshot lock").cached(serial, path, credentials.scope())
    }

    pub(crate) fn datapoint_observations(&self, credentials: &Credentials, serial: u64) -> Vec<DatapointObservation> {
        use catalogue::{Unit, graphs::Series};
        let snapshot = self.snapshot.lock().expect("device snapshot lock");
        if snapshot.serial != Some(serial) { return Vec::new(); }
        let prefix = Unit::Controller.device_base(serial);
        snapshot.observations.get(&credentials.scope()).into_iter().flatten().filter_map(|(path, entry)| {
            let (unit, id) = path.strip_prefix(&prefix)?.split_once("/datapoints/")?;
            let unit = if unit.is_empty() { Unit::Controller } else { Unit::parse(unit.strip_prefix('/')?)? };
            Some(DatapointObservation {
                series: Series::new(unit, id.parse().ok()?), reading: entry.last.clone(), error: entry.error.clone(),
            })
        }).collect()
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
        self.get_observed_value(credentials, path).await.map(|(value, _)| value)
    }

    pub(crate) async fn get_observed_value(&self, credentials: &Credentials, path: &str) -> Result<(Value, f64), DeviceError> {
        let observation = self.read_and_observe(credentials, path, |_| ()).await?;
        observation.value
            .get("value")
            .cloned()
            .map(|value| (value, observation.at))
            .ok_or_else(|| DeviceError::InvalidResponse { detail: format!("the answer has no field «value»: {}", observation.value) })
    }

    /// Writes `{"value": …}` to a datapoint; any 2xx status counts as accepted.
    pub async fn post_value(&self, credentials: &Credentials, serial: u64, path: &str, value: &Value) -> Result<(), DeviceError> {
        let mut connection = self.connection.lock().await;
        self.check_serial(serial)?;
        if self.access_error(credentials.scope()) == Some(DeviceError::Unauthorized) { return Err(DeviceError::Unauthorized); }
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

    fn device_with_probe(port: u16, probe_url: String) -> Device {
        let mut device = Device::new("http://127.0.0.1", DeviceTrust::new(None), Duration::from_secs(3), Duration::ZERO).unwrap();
        device.url = format!("http://127.0.0.1:{port}");
        device.https_probe.as_mut().unwrap().0 = probe_url;
        device
    }

    #[test]
    fn a_standard_http_address_can_upgrade_and_an_explicit_http_port_stays_plain() {
        let make = |url, pin| Device::new(url, DeviceTrust::new(pin), Duration::from_secs(3), Duration::ZERO).unwrap();
        for url in ["http://smartguard.local", "http://smartguard.local:80", "http://probe:secret@smartguard.local/?q=1#fragment"] {
            let standard = make(url, None);
            assert_eq!(standard.https_probe.as_ref().map(|(url, _)| url.as_str()), Some("https://smartguard.local"));
            let pinned = make(url, Some([0; 32]));
            assert!(pinned.https_probe.is_none());
            assert_eq!(pinned.url, "https://smartguard.local");
        }
        for pin in [None, Some([0; 32])] {
            let plain = make("http://smartguard.local:8080", pin);
            assert!(plain.https_probe.is_none());
            assert_eq!(plain.url, "http://smartguard.local:8080");
        }
    }

    #[test]
    fn the_https_probe_recognizes_the_smartguard_basic_realm() {
        use reqwest::header::{HeaderMap, HeaderValue, WWW_AUTHENTICATE};
        let mut headers = HeaderMap::new();
        headers.append(WWW_AUTHENTICATE, HeaderValue::from_static("Basic realm=\"Other\""));
        assert!(!smartguard_challenge(&headers));
        headers.append(WWW_AUTHENTICATE, HeaderValue::from_static("basic  realm = \"SmartGuard\", charset=\"UTF-8\""));
        assert!(smartguard_challenge(&headers));
    }

    #[tokio::test]
    async fn http_address_prefers_https_without_sending_credentials_to_http() {
        let fake = smartguard_fake::start_local(smartguard_fake::FakeConfig {
            username: login().username,
            password: login().password,
            tls_name: "4242".into(),
            slow: Duration::ZERO,
        }).await.unwrap();
        let plain = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let unexpected = TcpListener::bind("127.0.0.1:0").await.unwrap();
        // First exercise an unexpected probe response, then use the TLS simulator.
        let mut device = device_with_probe(plain.local_addr().unwrap().port(), format!("http://{}", unexpected.local_addr().unwrap()));
        let serve = tokio::spawn(async move {
            let (mut socket, _) = unexpected.accept().await.unwrap();
            let mut request = [0; 2048];
            socket.read(&mut request).await.unwrap();
            socket.write_all(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await.unwrap();
        });
        let path = crate::app::IDENTITY_PATH;
        assert!(matches!(device.get(&login(), path).await, Err(DeviceError::InvalidResponse { .. })));
        serve.await.unwrap();
        device.https_probe.as_mut().unwrap().0 = format!("https://{}", fake.device_address);
        assert!(device.get(&login(), path).await.unwrap().get("serialNumber").is_some());
        let denied = Credentials { password: "wrong".into(), ..login() };
        assert_eq!(device.get(&denied, path).await.unwrap_err(), DeviceError::Unauthorized);
        assert!(device.connection.lock().await.https_confirmed);
        assert!(tokio::time::timeout(Duration::from_millis(30), plain.accept()).await.is_err());
        let requests = fake.requests();
        assert_eq!(requests.len(), 3, "one probe and both login attempts reached the TLS server");
        assert!(requests[0].user.is_none(), "the transport probe is anonymous");
    }

    #[tokio::test]
    async fn http_address_still_works_when_the_https_port_is_closed() {
        let closed = tokio::net::TcpSocket::new_v4().unwrap();
        closed.bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let device = device_with_probe(listener.local_addr().unwrap().port(), format!("https://{}", closed.local_addr().unwrap()));
        let serve = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = [0; 2048];
            socket.read(&mut request).await.unwrap();
            socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{\"value\":1}").await.unwrap();
        });
        assert_eq!(device.get_value(&login(), "/datapoints/1").await.unwrap(), 1);
        assert!(!device.connection.lock().await.https_confirmed);
        serve.await.unwrap();
    }

    #[tokio::test]
    async fn an_incomplete_error_body_keeps_the_devices_http_refusal() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let device = device(listener.local_addr().unwrap().port());
        let serving = tokio::spawn(async move {
            for answer in [
                "HTTP/1.1 200 OK\r\nContent-Length: 18\r\nConnection: close\r\n\r\n{\"serialNumber\":1}",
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
        device.get(&login(), crate::app::IDENTITY_PATH).await.unwrap();
        assert_eq!(device.get_value(&login(), path).await.unwrap(), 1);
        assert_eq!(device.get_value(&login(), path).await.unwrap_err(), DeviceError::Forbidden);
        serving.await.unwrap();
        assert!(matches!(device.cached(&login(), 1, path), Err(DeviceError::Forbidden)), "the previous authorized value was removed");
    }

    #[tokio::test]
    async fn two_device_logins_retain_their_own_observation_for_the_same_address() {
        use axum::http::{HeaderMap, header};
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let device = device(listener.local_addr().unwrap().port());
        let app = axum::Router::new().route(crate::app::IDENTITY_PATH, axum::routing::get(|| async {
            axum::Json(serde_json::json!({ "serialNumber": 1 }))
        })).route("/config", axum::routing::get(|headers: HeaderMap| async move {
            let first = headers[header::AUTHORIZATION] == "Basic YTp4"; // a:x
            axum::Json(serde_json::json!({ "label": if first { "first" } else { "second" } }))
        }));
        let (stop, stopped) = tokio::sync::oneshot::channel();
        let serving = tokio::spawn(async move {
            axum::serve(listener, app).with_graceful_shutdown(async move { let _ = stopped.await; }).await.unwrap();
        });
        let first = Credentials { username: "a".into(), password: "x".into() };
        let second = Credentials { username: "b".into(), password: "x".into() };
        device.get(&first, crate::app::IDENTITY_PATH).await.unwrap();
        for (login, label) in [(&first, "first"), (&second, "second")] {
            assert_eq!(device.get(login, "/config").await.unwrap()["label"], label);
        }
        stop.send(()).unwrap();
        serving.await.unwrap();
        assert!(device.get(&first, crate::app::IDENTITY_PATH).await.unwrap_err().transport_failure());
        for (login, label) in [(&first, "first"), (&second, "second")] {
            let cached = device.cached(login, 1, "/config").unwrap().unwrap();
            assert_eq!(cached.value["label"], label);
            assert!(cached.failure.is_some());
        }
        let changed = Credentials { username: first.username, password: "changed".into() };
        assert!(device.cached(&changed, 1, "/config").is_err());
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
        let answer = crate::error::device(error.clone());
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
        let error = bounded("the call", device(port).post_value(&login(), 1, "/api/v1/1001/1/datapoints/5201", &serde_json::json!(22))).await.expect_err("dropped");
        assert!(matches!(error, DeviceError::Unreachable { .. }), "{error:?}");
        assert_eq!(accepted.load(Ordering::SeqCst), 1, "a write that may have reached the device is sent once");
    }
}
