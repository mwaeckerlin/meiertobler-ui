//! Read-only WebSocket transport for application live views.

pub mod startup;

use axum::extract::{WebSocketUpgrade, ws::{Message, WebSocket}};
use axum::http::{HeaderMap, Uri, header, uri::Authority};
use std::collections::BTreeSet;
use std::net::Ipv6Addr;
use std::time::Duration;
use tokio::sync::watch;

const KEEPALIVE: Duration = Duration::from_secs(20);
const SEND_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(PartialEq, Eq)]
struct Origin {
    secure: bool,
    host: String,
    port: u16,
}

impl Origin {
    fn from_authority(authority: &Authority, secure: bool) -> Option<Self> {
        let host = authority.host();
        if authority.as_str().contains('@') || host.is_empty() { return None; }
        if let Some(address) = host.strip_prefix('[').and_then(|host| host.strip_suffix(']')) {
            address.parse::<Ipv6Addr>().ok()?;
        } else if !host.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-')) {
            return None;
        }
        let port = if authority.as_str() == host { if secure { 443 } else { 80 } } else { authority.port_u16()? };
        (port != 0).then(|| Self { secure, host: host.to_ascii_lowercase(), port })
    }

    fn from_uri(uri: &Uri) -> Option<Self> {
        Self::from_authority(uri.authority()?, secure_scheme(uri)?)
    }

    fn public(url: Option<&str>) -> Option<Self> {
        Self::from_uri(&url?.parse().ok()?)
    }

    fn endpoint(&self, base_path: &str) -> String {
        let scheme = if self.secure { "wss" } else { "ws" };
        format!("{scheme}://{}:{}{}/api/live", self.host, self.port, base_path.trim_end_matches('/'))
    }
}

fn secure_scheme(uri: &Uri) -> Option<bool> {
    match uri.scheme_str() {
        Some("https" | "wss") => Some(true),
        Some("http" | "ws") => Some(false),
        _ => None,
    }
}

fn request_authority(uri: &Uri, headers: &HeaderMap) -> Option<Authority> {
    if let Some(authority) = uri.authority() { return Some(authority.clone()); }
    let mut hosts = headers.get_all(header::HOST).iter();
    let host = hosts.next()?.to_str().ok()?.parse().ok()?;
    hosts.next().is_none().then_some(host)
}

fn request_scheme(uri: &Uri, authority: &Authority, public: Option<&Origin>) -> Option<bool> {
    secure_scheme(uri).or_else(|| {
        let public = public?;
        (Origin::from_authority(authority, public.secure).as_ref() == Some(public)).then_some(public.secure)
    })
}

/// `Origin` is required even with the session cookie and token. A configured public URL also
/// covers proxies that replace the Host header before forwarding the upgrade.
pub fn same_origin(request: &Uri, headers: &HeaderMap, public_url: Option<&str>) -> bool {
    let same_site = headers.get("sec-fetch-site");
    if same_site.is_some_and(|site| site != "same-origin") { return false; }
    let mut origins = headers.get_all(header::ORIGIN).iter();
    let Some(uri) = origins.next().and_then(|value| value.to_str().ok()).and_then(|value| value.parse::<Uri>().ok()) else { return false; };
    if origins.next().is_some() || uri.path() != "/" || uri.query().is_some() || !matches!(uri.scheme_str(), Some("http" | "https")) { return false; }
    let Some(origin) = Origin::from_uri(&uri) else { return false; };
    let public = Origin::public(public_url);
    if public.as_ref() == Some(&origin) { return true; }
    let Some(authority) = request_authority(request, headers) else { return false; };
    // A TLS-terminating proxy can leave a relative URI, with no indication of the browser
    // scheme except its same-origin Fetch Metadata. Ordinary direct HTTP also works without it.
    let secure = request_scheme(request, &authority, public.as_ref()).unwrap_or_else(|| same_site.is_some() && origin.secure);
    Origin::from_authority(&authority, secure).as_ref() == Some(&origin)
}

/// CSP implementations differ on whether `'self'` includes WebSockets. Name only the endpoint
/// on the document's own authority and on an explicitly configured proxy origin.
pub fn socket_sources(request: &Uri, headers: &HeaderMap, public_url: Option<&str>, base_path: &str) -> String {
    let public = Origin::public(public_url);
    let mut sources = BTreeSet::new();
    if let Some(public) = &public { sources.insert(public.endpoint(base_path)); }
    if let Some(authority) = request_authority(request, headers) {
        let scheme = request_scheme(request, &authority, public.as_ref());
        for secure in [false, true].into_iter().filter(|secure| scheme.is_none_or(|expected| expected == *secure)) {
            if let Some(origin) = Origin::from_authority(&authority, secure) { sources.insert(origin.endpoint(base_path)); }
        }
    }
    sources.into_iter().map(|source| format!(" {source}")).collect()
}

pub fn constant_time_equal(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// The browser offers the application protocol followed by the authenticated session's token.
pub fn csrf_protocol(headers: &HeaderMap, protocol: &str, token: &str) -> bool {
    let mut protocols = headers.get(header::SEC_WEBSOCKET_PROTOCOL).and_then(|value| value.to_str().ok()).unwrap_or_default().split(',').map(str::trim);
    protocols.next() == Some(protocol)
        && protocols.next().is_some_and(|candidate| constant_time_equal(candidate.as_bytes(), token.as_bytes()))
}

/// Echoes the application protocol alone and limits inbound frames for a read-only connection.
pub fn configure_upgrade(upgrade: WebSocketUpgrade, protocol: &'static str) -> WebSocketUpgrade {
    upgrade.protocols([protocol]).max_frame_size(256).max_message_size(256)
}

async fn send(socket: &mut WebSocket, message: Message) -> bool {
    tokio::time::timeout(SEND_TIMEOUT, socket.send(message)).await.is_ok_and(|result| result.is_ok())
}

/// Sends the latest snapshot and subsequent watch updates while the session remains valid.
pub async fn serve<T: Send + Sync>(
    mut socket: WebSocket,
    mut updates: watch::Receiver<T>,
    valid: impl Fn() -> bool,
    mut payload: impl FnMut(&T) -> Option<String>,
) {
    let mut keepalive = tokio::time::interval_at(tokio::time::Instant::now() + KEEPALIVE, KEEPALIVE);
    loop {
        if !valid() { return; }
        let text = payload(&updates.borrow_and_update());
        if let Some(text) = text {
            if !send(&mut socket, Message::Text(text.into())).await { return; }
        }
        loop {
            tokio::select! {
                changed = updates.changed() => {
                    if changed.is_err() { return; }
                    break;
                }
                message = socket.recv() => if !matches!(message, Some(Ok(Message::Ping(_) | Message::Pong(_)))) { return; },
                _ = keepalive.tick() => {
                    if !valid() || !send(&mut socket, Message::Ping(Default::default())).await { return; }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(host: &str, origin: &str, site: Option<&str>) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, host.parse().unwrap());
        headers.insert(header::ORIGIN, origin.parse().unwrap());
        if let Some(site) = site { headers.insert("sec-fetch-site", site.parse().unwrap()); }
        headers
    }

    #[test]
    fn the_socket_requires_the_request_origin_or_the_configured_public_origin() {
        let path = Uri::from_static("/api/live");
        let proxy = Some("https://SMARTGUARD.local:443/heating/");
        assert!(same_origin(&path, &headers("internal:8080", "https://smartguard.local", None), proxy));
        assert!(!same_origin(&path, &headers("internal:8080", "http://smartguard.local", None), proxy));
        assert!(!same_origin(&path, &headers("internal:8080", "https://smartguard.local:8443", None), proxy));
        assert!(!same_origin(&path, &headers("internal:8080", "https://smartguard.local", Some("cross-site")), proxy));
        let direct = headers("127.0.0.1:34239", "http://127.0.0.1:34239", None);
        assert!(same_origin(&path, &direct, Some("http://localhost:8467")));
        assert!(same_origin(&path, &headers("example.test", "http://EXAMPLE.test:80", None), None));
        assert!(!same_origin(&path, &headers("example.test", "https://example.test", None), None));
        assert!(same_origin(&path, &headers("example.test", "https://example.test", Some("same-origin")), None));
        assert!(!same_origin(&Uri::from_static("http://example.test/api/live"), &headers("example.test", "https://example.test", Some("same-origin")), None));
    }

    #[test]
    fn the_policy_allows_only_the_named_websocket_endpoint() {
        let direct = Uri::from_static("http://127.0.0.1:34239/heating/");
        assert_eq!(socket_sources(&direct, &HeaderMap::new(), None, "/heating/"), " ws://127.0.0.1:34239/heating/api/live");
        let proxy = headers("internal:8080", "https://smartguard.local", None);
        let sources = socket_sources(&Uri::from_static("/heating/"), &proxy, Some("https://SMARTGUARD.local:443/heating/"), "/heating/");
        assert!(sources.split_whitespace().any(|source| source == "wss://smartguard.local:443/heating/api/live"));
        assert!(!sources.contains('*'));
        let untrusted = headers("*", "http://example.test", None);
        assert!(socket_sources(&Uri::from_static("/"), &untrusted, None, "/").is_empty());
    }
}
