//! Configuration from the environment; every value has its default except the trust of the device.

use crate::operating::{FIELDS, Operating};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

#[derive(Clone, Debug)]
pub struct Settings {
    pub device_url: String,
    pub ca_file: Option<PathBuf>,
    pub cert_sha256: Option<[u8; 32]>,
    pub tls_name: String,
    /// The operating settings from their variables or defaults, before the settings dialog.
    pub operating: Operating,
    /// The text of every operating variable that is set, for the sources the dialog shows.
    pub variables: BTreeMap<String, String>,
    /// Whether the settings dialog is on (`SETTINGS_DIALOG`); off, only the variables apply.
    pub settings_dialog: bool,
    pub login_limit: u32,
    pub login_window: Duration,
    pub client_address_header: Option<String>,
    pub recorder_username_file: Option<PathBuf>,
    pub recorder_password_file: Option<PathBuf>,
    pub database_url: Option<Secret>,
    pub database_url_file: Option<PathBuf>,
    pub database_password_file: Option<PathBuf>,
    /// How many reverse proxies in front of the service append to `CLIENT_ADDRESS_HEADER`.
    pub trusted_proxies: usize,
    /// Most points per series in one history answer.
    pub history_max_points: usize,
    /// The path prefix the service answers below, always with a leading and a trailing slash.
    pub base_path: String,
    pub cookie_secure: bool,
    pub public_url: Option<String>,
    pub oidc: Option<OidcSettings>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct OidcSettings {
    pub issuer: String,
    pub client_id: String,
    pub client_secret_file: PathBuf,
    pub scopes: String,
    pub required_group: Option<String>,
    /// Members of this group may change the operating settings; `None` lets every signed-in user.
    pub admin_group: Option<String>,
    /// The signing keys of the provider from a file, instead of its `jwks_uri`.
    pub jwks_file: Option<PathBuf>,
}

/// `/`, `/meiertobler/` or `meiertobler` become `/` and `/meiertobler/`.
pub fn normalize_base_path(text: &str) -> Option<String> {
    let inner = text.trim().trim_matches('/');
    let valid = inner.split('/').all(|segment| {
        !segment.is_empty() && segment != "." && segment != ".." && segment.chars().all(|c| c.is_ascii_alphanumeric() || "-._~".contains(c))
    });
    if inner.is_empty() {
        Some("/".into())
    } else if valid {
        Some(format!("/{inner}/"))
    } else {
        None
    }
}

fn parse_bool(text: &str) -> Option<bool> {
    match text.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Some(true),
        "false" | "0" | "no" | "off" => Some(false),
        _ => None,
    }
}

/// A configuration problem, phrased for the operator who reads the start log.
#[derive(Debug, PartialEq)]
pub struct SettingsError(pub String);

impl std::fmt::Display for SettingsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Parses `250ms`, `10s`, `30m`, `12h`, `30d`, `10y` or a plain number of seconds.
pub fn parse_duration(text: &str) -> Option<Duration> {
    let text = text.trim();
    let split = text.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(text.len());
    let (number, unit) = text.split_at(split);
    let number: f64 = number.parse().ok()?;
    let seconds = match unit.trim() {
        "ms" => number / 1000.0,
        "" | "s" => number,
        "m" => number * 60.0,
        "h" => number * 3600.0,
        "d" => number * 86400.0,
        "y" => number * 365.0 * 86400.0,
        _ => return None,
    };
    // longer than a thousand years is a typing error, and would overflow the time arithmetic
    (seconds.is_finite() && (0.0..=MAX_SECONDS).contains(&seconds)).then(|| Duration::from_secs_f64(seconds))
}

/// The longest duration a setting accepts: 1000 years.
pub const MAX_SECONDS: f64 = 1000.0 * 365.0 * 86400.0;

/// A value that must never reach a log: `Debug` shows only that it is set.
#[derive(Clone, PartialEq)]
pub struct Secret(pub String);

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("<redacted>")
    }
}

/// Parses a SHA-256 fingerprint written as 64 hex digits, with or without colons.
pub fn parse_fingerprint(text: &str) -> Option<[u8; 32]> {
    let digits: String = text.chars().filter(|c| *c != ':' && !c.is_whitespace()).collect();
    if digits.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&digits[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

/// The host part of an `https://host[:port][/…]` address.
pub fn url_host(url: &str) -> Option<&str> {
    let rest = url.strip_prefix("https://")?;
    let authority = rest.split('/').next()?;
    let host = if let Some(bracketed) = authority.strip_prefix('[') {
        bracketed.split(']').next()?
    } else {
        authority.rsplit_once(':').map_or(authority, |(host, _)| host)
    };
    (!host.is_empty()).then_some(host)
}

impl Settings {
    pub fn from_env() -> Result<Settings, SettingsError> {
        Settings::from_lookup(|name| std::env::var(name).ok().filter(|v| !v.trim().is_empty()))
    }

    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> Result<Settings, SettingsError> {
        let duration = |name: &str, default: &str| -> Result<Duration, SettingsError> {
            let text = get(name).unwrap_or_else(|| default.to_owned());
            parse_duration(&text).ok_or_else(|| {
                SettingsError(format!(
                    "{name}={text} is no duration of at most 1000y; write it like 250ms, 10s, 30m, 12h, 30d or 10y"
                ))
            })
        };
        let device_url = get("SMARTGUARD_URL").unwrap_or_else(|| "https://meier-tobler".into());
        let device_url = device_url.trim_end_matches('/').to_owned();
        let host = url_host(&device_url).ok_or_else(|| {
            SettingsError(format!("SMARTGUARD_URL={device_url} is no https address; the SmartGuard answers only https"))
        })?;
        let tls_name = get("SMARTGUARD_TLS_NAME").unwrap_or_else(|| host.to_owned());
        let ca_file = get("SMARTGUARD_CA_FILE").map(PathBuf::from);
        let cert_sha256 = match get("SMARTGUARD_CERT_SHA256") {
            None => None,
            Some(text) => Some(parse_fingerprint(&text).ok_or_else(|| {
                SettingsError(format!("SMARTGUARD_CERT_SHA256={text} is no SHA-256 fingerprint of 64 hex digits"))
            })?),
        };
        if ca_file.is_none() && cert_sha256.is_none() {
            return Err(SettingsError(
                "the certificate of the SmartGuard cannot be checked: set SMARTGUARD_CA_FILE to the PEM file of its CA, \
                 or SMARTGUARD_CERT_SHA256 to the SHA-256 fingerprint of its certificate, or both"
                    .into(),
            ));
        }
        let login_limit = match get("LOGIN_RATE_LIMIT") {
            None => 10,
            Some(text) => text.trim().parse().ok().filter(|n| *n > 0).ok_or_else(|| {
                SettingsError(format!("LOGIN_RATE_LIMIT={text} is no positive number of login attempts"))
            })?,
        };
        let recorder_username_file = get("SMARTGUARD_USERNAME_FILE").map(PathBuf::from);
        let recorder_password_file = get("SMARTGUARD_PASSWORD_FILE").map(PathBuf::from);
        if recorder_username_file.is_some() != recorder_password_file.is_some() {
            return Err(SettingsError(
                "the recorder needs both SMARTGUARD_USERNAME_FILE and SMARTGUARD_PASSWORD_FILE, or neither".into(),
            ));
        }
        let variables: BTreeMap<String, String> = FIELDS.iter().filter_map(|f| get(f.name).map(|v| (f.name.to_owned(), v))).collect();
        let mut settings = Settings {
            device_url,
            ca_file,
            cert_sha256,
            tls_name,
            operating: crate::operating::resolve(&variables, &BTreeMap::new())?,
            variables,
            settings_dialog: match get("SETTINGS_DIALOG") {
                None => true,
                Some(text) => parse_bool(&text).ok_or_else(|| SettingsError(format!("SETTINGS_DIALOG={text} is neither true nor false")))?,
            },
            login_limit,
            login_window: duration("LOGIN_RATE_WINDOW", "15m")?,
            client_address_header: get("CLIENT_ADDRESS_HEADER").map(|h| h.trim().to_ascii_lowercase()),
            recorder_username_file,
            recorder_password_file,
            database_url: get("DATABASE_URL").map(Secret),
            trusted_proxies: match get("TRUSTED_PROXIES") {
                None => 1,
                Some(text) => text.trim().parse().ok().filter(|n| *n > 0).ok_or_else(|| {
                    SettingsError(format!("TRUSTED_PROXIES={text} is no positive number of reverse proxies"))
                })?,
            },
            history_max_points: match get("HISTORY_MAX_POINTS") {
                None => 1000,
                Some(text) => text.trim().parse().ok().filter(|n| (10..=100_000).contains(n)).ok_or_else(|| {
                    SettingsError(format!("HISTORY_MAX_POINTS={text} is no number between 10 and 100000"))
                })?,
            },
            database_url_file: get("DATABASE_URL_FILE").map(PathBuf::from),
            database_password_file: get("DATABASE_PASSWORD_FILE").map(PathBuf::from),
            base_path: {
                let text = get("BASE_PATH").unwrap_or_else(|| "/".into());
                normalize_base_path(&text).ok_or_else(|| {
                    SettingsError(format!("BASE_PATH={text} is no path prefix; write it like /meiertobler/ with letters, digits, - . _ ~"))
                })?
            },
            cookie_secure: match get("SESSION_COOKIE_SECURE") {
                None => true,
                Some(text) => parse_bool(&text)
                    .ok_or_else(|| SettingsError(format!("SESSION_COOKIE_SECURE={text} is neither true nor false")))?,
            },
            public_url: get("PUBLIC_URL").map(|u| u.trim().trim_end_matches('/').to_owned()),
            oidc: None,
        };
        if settings.database_url.is_some() && settings.database_url_file.is_some() {
            return Err(SettingsError("set DATABASE_URL or DATABASE_URL_FILE, not both".into()));
        }
        if let Some(url) = &settings.public_url {
            let scheme_ok = url.starts_with("http://") || url.starts_with("https://");
            let rest = url.split_once("://").map(|(_, r)| r).unwrap_or_default();
            if !scheme_ok || rest.is_empty() || rest.contains('/') {
                return Err(SettingsError(format!(
                    "PUBLIC_URL={url} must be the origin the browser uses, like https://swarm-01, without a path; the path is BASE_PATH"
                )));
            }
        }
        if let Some(issuer) = get("OIDC_ISSUER_URL") {
            let missing: Vec<&str> = [("OIDC_CLIENT_ID", get("OIDC_CLIENT_ID")), ("OIDC_CLIENT_SECRET_FILE", get("OIDC_CLIENT_SECRET_FILE")), ("PUBLIC_URL", settings.public_url.clone())]
                .into_iter()
                .filter(|(_, v)| v.is_none())
                .map(|(name, _)| name)
                .collect();
            if !missing.is_empty() {
                return Err(SettingsError(format!("OIDC_ISSUER_URL is set, so {} must be set too", missing.join(" and "))));
            }
            if settings.recorder_username_file.is_none() {
                return Err(SettingsError(
                    "with OIDC_ISSUER_URL the service talks to the SmartGuard with one login: set SMARTGUARD_USERNAME_FILE and SMARTGUARD_PASSWORD_FILE"
                        .into(),
                ));
            }
            if !(issuer.starts_with("http://") || issuer.starts_with("https://")) {
                return Err(SettingsError(format!("OIDC_ISSUER_URL={issuer} is no http or https address")));
            }
            settings.oidc = Some(OidcSettings {
                issuer: issuer.trim().to_owned(),
                client_id: get("OIDC_CLIENT_ID").unwrap_or_default(),
                client_secret_file: PathBuf::from(get("OIDC_CLIENT_SECRET_FILE").unwrap_or_default()),
                scopes: get("OIDC_SCOPES").unwrap_or_else(|| "openid profile email".into()),
                required_group: get("OIDC_REQUIRED_GROUP").map(|g| g.trim().to_owned()),
                admin_group: get("OIDC_ADMIN_GROUP").map(|g| g.trim().to_owned()),
                jwks_file: get("OIDC_JWKS_FILE").map(PathBuf::from),
            });
        }
        Ok(settings)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn settings(pairs: &[(&str, &str)]) -> Result<Settings, SettingsError> {
        let map: HashMap<String, String> = pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        Settings::from_lookup(|name| map.get(name).cloned())
    }

    #[test]
    fn durations() {
        assert_eq!(parse_duration("250ms"), Some(Duration::from_millis(250)));
        assert_eq!(parse_duration("10"), Some(Duration::from_secs(10)));
        assert_eq!(parse_duration("30d"), Some(Duration::from_secs(30 * 86400)));
        assert_eq!(parse_duration("10y"), Some(Duration::from_secs(3650 * 86400)));
        assert_eq!(parse_duration("ten"), None);
        assert_eq!(parse_duration("5w"), None);
        assert_eq!(parse_duration("1001y"), None);
        assert_eq!(parse_duration("99999999999999999999999y"), None);
        let pin = "ab".repeat(32);
        let e = settings(&[("SMARTGUARD_CERT_SHA256", &pin), ("RECORDER_RAW_RETENTION", "1e30y")]).unwrap_err();
        assert!(e.0.contains("RECORDER_RAW_RETENTION"), "{e}");
    }

    #[test]
    fn database_address_never_prints() {
        let pin = "ab".repeat(32);
        let s = settings(&[("SMARTGUARD_CERT_SHA256", &pin), ("DATABASE_URL", "postgres://r:topsecret@db/h")]).unwrap();
        assert!(!format!("{s:?}").contains("topsecret"));
        assert_eq!(s.trusted_proxies, 1);
        assert_eq!(s.operating.history_max_points, 1000);
        assert_eq!(s.operating.settings_interval, Duration::from_secs(900));
        assert_eq!(s.operating.changes_retention, None, "the change log is kept without limit by default");
        assert!(s.settings_dialog, "the settings dialog is on by default");
        let s = settings(&[("SMARTGUARD_CERT_SHA256", &pin), ("CHANGES_RETENTION", "5y"), ("SETTINGS_DIALOG", "false")]).unwrap();
        assert_eq!(s.operating.changes_retention, Some(Duration::from_secs(5 * 365 * 86400)));
        assert_eq!(s.variables.get("CHANGES_RETENTION").map(String::as_str), Some("5y"));
        assert!(!s.settings_dialog);
        assert!(settings(&[("SMARTGUARD_CERT_SHA256", &pin), ("SETTINGS_INTERVAL", "0s")]).is_err());
        assert!(settings(&[("SMARTGUARD_CERT_SHA256", &pin), ("SETTINGS_DIALOG", "maybe")]).is_err());
        assert!(settings(&[("SMARTGUARD_CERT_SHA256", &pin), ("TRUSTED_PROXIES", "0")]).is_err());
    }

    #[test]
    fn trust_is_required_and_named() {
        let error = settings(&[]).unwrap_err();
        assert!(error.0.contains("SMARTGUARD_CA_FILE") && error.0.contains("SMARTGUARD_CERT_SHA256"), "{error}");
        let pin = "AB:".repeat(31) + "AB";
        let s = settings(&[("SMARTGUARD_CERT_SHA256", &pin)]).unwrap();
        assert_eq!(s.cert_sha256, Some([0xab; 32]));
        assert_eq!(s.device_url, "https://meier-tobler");
        assert_eq!(s.tls_name, "meier-tobler");
        assert_eq!(s.operating.min_gap, Duration::from_millis(250));
        assert_eq!(s.operating.device_timeout, Duration::from_secs(10));
        assert!(settings(&[("SMARTGUARD_CERT_SHA256", "abc")]).is_err());
    }

    #[test]
    fn device_address_must_be_https() {
        let error = settings(&[("SMARTGUARD_URL", "http://x"), ("SMARTGUARD_CA_FILE", "/ca.pem")]).unwrap_err();
        assert!(error.0.contains("https"));
        let s = settings(&[("SMARTGUARD_URL", "https://192.168.1.5:8443/"), ("SMARTGUARD_CA_FILE", "/ca.pem")]).unwrap();
        assert_eq!(s.device_url, "https://192.168.1.5:8443");
        assert_eq!(s.tls_name, "192.168.1.5");
        assert_eq!(url_host("https://[fe80::1]:443"), Some("fe80::1"));
    }

    #[test]
    fn base_path_and_cookie() {
        assert_eq!(normalize_base_path("/"), Some("/".into()));
        assert_eq!(normalize_base_path(""), Some("/".into()));
        assert_eq!(normalize_base_path("meiertobler"), Some("/meiertobler/".into()));
        assert_eq!(normalize_base_path("/home/meiertobler/"), Some("/home/meiertobler/".into()));
        assert_eq!(normalize_base_path("/a/../b"), None);
        assert_eq!(normalize_base_path("/a b/"), None);
        let pin = "ab".repeat(32);
        let s = settings(&[("SMARTGUARD_CERT_SHA256", &pin)]).unwrap();
        assert_eq!((s.base_path.as_str(), s.cookie_secure), ("/", true));
        let s = settings(&[("SMARTGUARD_CERT_SHA256", &pin), ("BASE_PATH", "/meiertobler"), ("SESSION_COOKIE_SECURE", "false")]).unwrap();
        assert_eq!((s.base_path.as_str(), s.cookie_secure), ("/meiertobler/", false));
        assert!(settings(&[("SMARTGUARD_CERT_SHA256", &pin), ("SESSION_COOKIE_SECURE", "maybe")]).is_err());
        assert!(settings(&[("SMARTGUARD_CERT_SHA256", &pin), ("PUBLIC_URL", "http://x/path")]).is_err());
    }

    #[test]
    fn oidc_needs_its_settings_and_the_device_login() {
        let pin = "ab".repeat(32);
        let base = [
            ("SMARTGUARD_CERT_SHA256", pin.as_str()),
            ("OIDC_ISSUER_URL", "http://swarm-01/auth/application/o/meiertobler/"),
        ];
        let e = settings(&base).unwrap_err();
        assert!(e.0.contains("OIDC_CLIENT_ID") && e.0.contains("OIDC_CLIENT_SECRET_FILE") && e.0.contains("PUBLIC_URL"), "{e}");
        let mut complete = base.to_vec();
        complete.extend([("OIDC_CLIENT_ID", "meiertobler"), ("OIDC_CLIENT_SECRET_FILE", "/run/secrets/oidc"), ("PUBLIC_URL", "http://swarm-01")]);
        let e = settings(&complete).unwrap_err();
        assert!(e.0.contains("SMARTGUARD_USERNAME_FILE") && e.0.contains("SMARTGUARD_PASSWORD_FILE"), "{e}");
        complete.extend([("SMARTGUARD_USERNAME_FILE", "/u"), ("SMARTGUARD_PASSWORD_FILE", "/p")]);
        let s = settings(&complete).unwrap();
        let oidc = s.oidc.unwrap();
        assert_eq!(oidc.scopes, "openid profile email");
        assert_eq!(oidc.required_group, None);
        assert_eq!(s.public_url.as_deref(), Some("http://swarm-01"));
    }

    #[test]
    fn recorder_needs_both_files() {
        let e = settings(&[("SMARTGUARD_CA_FILE", "/c"), ("SMARTGUARD_USERNAME_FILE", "/u")]).unwrap_err();
        assert!(e.0.contains("SMARTGUARD_PASSWORD_FILE"));
    }
}
