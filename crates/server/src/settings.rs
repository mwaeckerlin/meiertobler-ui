//! Configuration from the environment; every value has its default.

use crate::operating::{FIELDS, Operating};
use std::collections::BTreeMap;
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::time::Duration;

/// Variables of earlier versions that have no effect any more; the start logs each one that is set.
pub const REMOVED_VARIABLES: [&str; 2] = ["SMARTGUARD_CA_FILE", "SMARTGUARD_TLS_NAME"];

/// The port of the web interface inside the container; a port mapping changes it from outside.
pub const WEB_PORT: u16 = 8080;

/// The port reserved for `/metrics`, named in the messages and the documentation.
pub const RESERVED_METRICS_PORT: u16 = 8619;

/// The second listener that serves `/metrics` (`METRICS_PORT`) and the file of its bearer token.
#[derive(Clone, Debug, PartialEq)]
pub struct MetricsSettings {
    pub port: u16,
    pub token_file: PathBuf,
}

#[derive(Clone, Debug)]
pub struct Settings {
    pub device_url: String,
    /// Without a fingerprint the service trusts every certificate of the SmartGuard.
    pub cert_sha256: Option<[u8; 32]>,
    /// The variables of `REMOVED_VARIABLES` that are set.
    pub removed_variables: Vec<String>,
    /// The operating settings from their variables or defaults, before the settings dialog.
    pub operating: Operating,
    /// The text of every operating variable that is set, for the sources the dialog shows.
    pub variables: BTreeMap<String, String>,
    /// Whether the settings dialog is on (`SETTINGS_DIALOG`); off, only the variables apply.
    pub settings_dialog: bool,
    pub login_limit: NonZeroU32,
    pub login_window: Duration,
    pub client_address_header: Option<String>,
    /// The Docker secrets with the recorder login; where both are set, no sign-in becomes the recorder login.
    pub recorder_username_file: Option<PathBuf>,
    pub recorder_password_file: Option<PathBuf>,
    /// The database from the variable names of the other projects: `MYSQL_*` for MariaDB or
    /// MySQL, `POSTGRES_*` for PostgreSQL.
    pub database: Option<DatabaseVariables>,
    /// The directory of the volume that keeps the key for the stored recorder login (`DATA_DIR`).
    pub data_dir: PathBuf,
    /// How many reverse proxies in front of the service append to `CLIENT_ADDRESS_HEADER`.
    pub trusted_proxies: usize,
    /// Most points per series in one history answer.
    pub history_max_points: usize,
    /// The largest body of the POST of the export (`EXPORT_MAX_BODY_BYTES`): it carries the view
    /// of the browser, which has no limit of its own where the browser keeps it.
    pub export_body_limit: usize,
    /// The path prefix the service answers below, always with a leading and a trailing slash.
    pub base_path: String,
    pub cookie_secure: bool,
    pub public_url: Option<String>,
    pub oidc: Option<OidcSettings>,
    /// `/metrics` on a port of its own; `None` while `METRICS_PORT` is empty.
    pub metrics: Option<MetricsSettings>,
}

pub use live_server::config::SettingsError;
pub use live_server::database::DatabaseVariables;
pub use live_server::secrets::Secret;

pub use live_server::oidc::OidcSettings;

pub use live_server::config::normalize_base_path;

use live_server::config::{base_path_setting, boolean_setting, normalize_public_url, parse_port, validate_public_url};

pub use live_server::config::parse_duration;

pub use live_server::config::MAX_SECONDS;


/// Parses a SHA-256 fingerprint written as 64 hex digits, with or without colons.
pub fn parse_fingerprint(text: &str) -> Option<[u8; 32]> {
    let digits: String = text.chars().filter(|c| *c != ':' && !c.is_whitespace()).collect();
    // only hex digits are cut into pairs: a character of more than one byte would split the text inside it
    if digits.len() != 64 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&digits[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

pub use live_server::config::loggable_url;

pub use live_server::config::url_host;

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
        url_host(&device_url).ok_or_else(|| {
            SettingsError("SMARTGUARD_URL is no http or https address; write it like https://meier-tobler".into())
        })?;
        let removed_variables: Vec<String> =
            REMOVED_VARIABLES.iter().copied().filter(|name| get(name).is_some()).map(str::to_owned).collect();
        let cert_sha256 = match get("SMARTGUARD_CERT_SHA256") {
            None => None,
            Some(text) => Some(parse_fingerprint(&text).ok_or_else(|| {
                SettingsError(format!("SMARTGUARD_CERT_SHA256={text} is no SHA-256 fingerprint of 64 hex digits"))
            })?),
        };
        let login_limit = match get("LOGIN_RATE_LIMIT") {
            None => NonZeroU32::new(10).expect("the default login limit is positive"),
            Some(text) => text.trim().parse().map_err(|_| {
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
        for name in ["DATABASE_URL", "DATABASE_URL_FILE", "DATABASE_PASSWORD_FILE"] {
            if get(name).is_some() {
                return Err(SettingsError(format!(
                    "{name} is no longer read: name the database with MYSQL_HOST, MYSQL_DATABASE, MYSQL_USER and MYSQL_PASSWORD or MYSQL_PASSWORD_FILE (PostgreSQL: POSTGRES_HOST, POSTGRES_DB, POSTGRES_USER and POSTGRES_PASSWORD or POSTGRES_PASSWORD_FILE)"
                )));
            }
        }
        // a password in a plain variable shows in the container's environment: the login is given
        // either by signing in once in the interface or by Docker secrets
        for name in ["SMARTGUARD_USERNAME", "SMARTGUARD_PASSWORD"] {
            if get(name).is_some() {
                return Err(SettingsError(format!(
                    "{name} is no longer read: log in once in the interface, or set SMARTGUARD_USERNAME_FILE and SMARTGUARD_PASSWORD_FILE as Docker secrets"
                )));
            }
        }
        let variables = live_server::operating::variables_from_lookup(&FIELDS, &get);
        let mut settings = Settings {
            device_url,
            cert_sha256,
            removed_variables,
            operating: crate::operating::resolve(&variables, &BTreeMap::new())?,
            variables,
            settings_dialog: boolean_setting("SETTINGS_DIALOG", get("SETTINGS_DIALOG"), true)?,
            login_limit,
            login_window: duration("LOGIN_RATE_WINDOW", "15m")?,
            client_address_header: get("CLIENT_ADDRESS_HEADER").map(|h| h.trim().to_ascii_lowercase()),
            recorder_username_file,
            recorder_password_file,
            database: DatabaseVariables::from_lookup(&get, "meiertobler", "meiertobler").map_err(SettingsError)?,
            trusted_proxies: match get("TRUSTED_PROXIES") {
                None => 1,
                Some(text) => text.trim().parse().ok().filter(|n| *n > 0).ok_or_else(|| {
                    SettingsError(format!("TRUSTED_PROXIES={text} is no positive number of reverse proxies"))
                })?,
            },
            export_body_limit: match get("EXPORT_MAX_BODY_BYTES") {
                None => 16 * 1024 * 1024,
                Some(text) => text.trim().parse().ok().filter(|n| *n > 0).ok_or_else(|| {
                    SettingsError(format!("EXPORT_MAX_BODY_BYTES={text} is no positive number of bytes"))
                })?,
            },
            history_max_points: match get("HISTORY_MAX_POINTS") {
                None => 1000,
                Some(text) => text.trim().parse().ok().filter(|n| (10..=100_000).contains(n)).ok_or_else(|| {
                    SettingsError(format!("HISTORY_MAX_POINTS={text} is no number between 10 and 100000"))
                })?,
            },
            data_dir: PathBuf::from(get("DATA_DIR").unwrap_or_else(|| "/data".into())),
            base_path: base_path_setting(get("BASE_PATH"), "/meiertobler/")?,
            cookie_secure: boolean_setting("SESSION_COOKIE_SECURE", get("SESSION_COOKIE_SECURE"), true)?,
            public_url: get("PUBLIC_URL").map(normalize_public_url),
            oidc: None,
            metrics: match get("METRICS_PORT") {
                None => None,
                Some(text) => Some(MetricsSettings {
                    port: parse_port(&text).filter(|port| *port != WEB_PORT).ok_or_else(|| {
                        SettingsError(format!(
                            "METRICS_PORT={text} is no port from 1 to 65535 other than {WEB_PORT}, the port of the interface; the port reserved for the metrics is {RESERVED_METRICS_PORT}"
                        ))
                    })?,
                    token_file: PathBuf::from(get("METRICS_TOKEN_FILE").unwrap_or_else(|| crate::metrics::DEFAULT_TOKEN_FILE.into())),
                }),
            },
        };
        validate_public_url(settings.public_url.as_deref())?;
        settings.oidc = OidcSettings::from_lookup(
            &get,
            settings.public_url.as_deref(),
            || {
                if settings.recorder_username_file.is_some() { return Ok(()) }
                Err(SettingsError(
                    "with OIDC_ISSUER_URL the service talks to the SmartGuard with one login: set SMARTGUARD_USERNAME_FILE and SMARTGUARD_PASSWORD_FILE".into(),
                ))
            },
            |issuer| SettingsError(format!("OIDC_ISSUER_URL={issuer} is no http or https address")),
        )?;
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
        let s = settings(&[("SMARTGUARD_CERT_SHA256", &pin), ("POSTGRES_HOST", "db"), ("POSTGRES_PASSWORD", "topsecret")]).unwrap();
        assert!(!format!("{s:?}").contains("topsecret"));
        assert_eq!(s.trusted_proxies, 1);
        assert_eq!(s.operating.history_max_points, 1000);
        assert_eq!(s.export_body_limit, 16 * 1024 * 1024, "the body of the export is limited high by default");
        assert_eq!(settings(&[("SMARTGUARD_CERT_SHA256", &pin), ("EXPORT_MAX_BODY_BYTES", "1000")]).unwrap().export_body_limit, 1000);
        assert!(settings(&[("SMARTGUARD_CERT_SHA256", &pin), ("EXPORT_MAX_BODY_BYTES", "0")]).is_err());
        assert!(settings(&[("SMARTGUARD_CERT_SHA256", &pin), ("EXPORT_MAX_BODY_BYTES", "big")]).is_err());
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
    fn the_fingerprint_is_optional() {
        let s = settings(&[]).expect("the service starts without any certificate setting");
        assert_eq!(s.cert_sha256, None);
        assert!(s.removed_variables.is_empty());
        assert_eq!(s.device_url, "https://meier-tobler");
        assert_eq!(s.operating.min_gap, Duration::from_millis(250));
        assert_eq!(s.operating.device_timeout, Duration::from_secs(10));
        let pin = "AB:".repeat(31) + "AB";
        let s = settings(&[("SMARTGUARD_CERT_SHA256", &pin)]).unwrap();
        assert_eq!(s.cert_sha256, Some([0xab; 32]));
        assert!(settings(&[("SMARTGUARD_CERT_SHA256", "abc")]).is_err());
    }

    #[test]
    fn a_fingerprint_with_a_character_of_two_bytes_is_refused_without_a_panic() {
        // 64 bytes: 61 digits, é (two bytes) and a digit; cutting pairs at byte 60..62 would split the é
        let pin = format!("{}é0", "0".repeat(61));
        assert_eq!(pin.len(), 64);
        assert_eq!(parse_fingerprint(&pin), None);
        let error = settings(&[("SMARTGUARD_CERT_SHA256", &pin)]).expect_err("the fingerprint is no hex");
        assert!(error.0.contains("SMARTGUARD_CERT_SHA256"), "{}", error.0);
        // a sign is no hex digit either, and the valid forms stay valid
        assert_eq!(parse_fingerprint(&format!("+1{}", "00".repeat(31))), None);
        assert_eq!(parse_fingerprint(&("aB:".repeat(31) + "aB")), Some([0xab; 32]));
        assert_eq!(parse_fingerprint(&format!(" {} ", "AB".repeat(32))), Some([0xab; 32]));
    }

    #[test]
    fn removed_variables_are_named_and_do_not_stop_the_start() {
        let s = settings(&[("SMARTGUARD_CA_FILE", "/ca.pem"), ("SMARTGUARD_TLS_NAME", "4242")]).unwrap();
        assert_eq!(s.removed_variables, vec!["SMARTGUARD_CA_FILE", "SMARTGUARD_TLS_NAME"]);
        assert_eq!(s.cert_sha256, None);
        let s = settings(&[("SMARTGUARD_TLS_NAME", "4242")]).unwrap();
        assert_eq!(s.removed_variables, vec!["SMARTGUARD_TLS_NAME"]);
    }

    #[test]
    fn device_address_is_http_or_https() {
        let error = settings(&[("SMARTGUARD_URL", "ftp://x")]).unwrap_err();
        assert!(error.0.contains("http or https"), "{error}");
        let s = settings(&[("SMARTGUARD_URL", "https://192.168.1.5:8443/")]).unwrap();
        assert_eq!(s.device_url, "https://192.168.1.5:8443");
        let s = settings(&[("SMARTGUARD_URL", "http://meier-tobler")]).unwrap();
        assert_eq!(s.device_url, "http://meier-tobler");
        assert_eq!(url_host("https://[fe80::1]:443"), Some("fe80::1"));
        assert_eq!(url_host("http://meier-tobler:80/x"), Some("meier-tobler"));
    }

    #[test]
    fn an_address_in_a_log_line_has_no_user_information_query_or_fragment() {
        assert_eq!(loggable_url("https://user:SECRET@meier-tobler:8443/api/x?token=SECRET#SECRET"), "https://meier-tobler:8443/api/x");
        assert_eq!(loggable_url("http://SECRET@[fe80::1]:80"), "http://[fe80::1]:80");
        assert_eq!(loggable_url("http://swarm-01?q=SECRET"), "http://swarm-01");
        assert_eq!(loggable_url("https://meier-tobler"), "https://meier-tobler");
        assert_eq!(loggable_url("SECRET-no-scheme"), "<no address>");
        assert_eq!(loggable_url("SEC RET://x"), "<no address>");
    }

    #[test]
    fn a_rejected_address_is_named_by_its_setting_and_never_by_its_value() {
        let mut offenders: Vec<String> = Vec::new();
        for (name, value) in [("SMARTGUARD_URL", "ftp://user:SECRET@x/?q=SECRET#SECRET"), ("SMARTGUARD_URL", "SECRET"), ("PUBLIC_URL", "http://user:SECRET@host/path?q=SECRET#SECRET"), ("PUBLIC_URL", "SECRET")] {
            let error = settings(&[(name, value)]).expect_err("the address is refused");
            assert!(error.0.contains(name), "{error}");
            if error.0.contains("SECRET") {
                offenders.push(format!("{name} names its value: {error}"));
            }
        }
        assert!(offenders.is_empty(), "{}", offenders.join("\n"));
        // an address with user information, query and fragment is accepted as before
        let s = settings(&[("SMARTGUARD_URL", "http://user:SECRET@meier-tobler/?q=1#f"), ("PUBLIC_URL", "http://user:SECRET@swarm-01?q=1")]).unwrap();
        assert!(s.device_url.contains("SECRET"));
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
    fn metrics_are_off_until_a_port_is_named() {
        let s = settings(&[]).unwrap();
        assert_eq!(s.metrics, None, "an empty METRICS_PORT switches the metrics off");
        assert_eq!(settings(&[("METRICS_TOKEN_FILE", "/run/secrets/other")]).unwrap().metrics, None, "a token file alone switches nothing on");
        let on = settings(&[("METRICS_PORT", "8619")]).unwrap().metrics.unwrap();
        assert_eq!(on, MetricsSettings { port: 8619, token_file: PathBuf::from("/run/secrets/meiertobler_ui_metrics_token") });
        let named = settings(&[("METRICS_PORT", " 9100 "), ("METRICS_TOKEN_FILE", "/run/secrets/other")]).unwrap().metrics.unwrap();
        assert_eq!(named, MetricsSettings { port: 9100, token_file: PathBuf::from("/run/secrets/other") });
        for refused in ["0", "8080", "70000", "abc", "-1", "86.19"] {
            let e = settings(&[("METRICS_PORT", refused)]).unwrap_err();
            assert!(e.0.contains("METRICS_PORT") && e.0.contains("8619") && e.0.contains("8080"), "{e}");
        }
    }

    #[test]
    fn recorder_needs_both_files() {
        let e = settings(&[("SMARTGUARD_USERNAME_FILE", "/u")]).unwrap_err();
        assert!(e.0.contains("SMARTGUARD_PASSWORD_FILE"));
    }

    #[test]
    fn the_login_is_given_in_the_interface_or_by_docker_secrets_only() {
        for variables in [
            vec![("SMARTGUARD_USERNAME", "installer"), ("SMARTGUARD_PASSWORD", "Secret-1!")],
            vec![("SMARTGUARD_USERNAME", "installer")],
            vec![("SMARTGUARD_PASSWORD", "Secret-1!")],
            vec![("SMARTGUARD_USERNAME", "a"), ("SMARTGUARD_PASSWORD", "b"), ("SMARTGUARD_USERNAME_FILE", "/u"), ("SMARTGUARD_PASSWORD_FILE", "/p")],
        ] {
            let e = settings(&variables).unwrap_err();
            assert!(
                e.0.contains("log in once in the interface") && e.0.contains("SMARTGUARD_USERNAME_FILE and SMARTGUARD_PASSWORD_FILE as Docker secrets"),
                "{e}"
            );
            assert!(!e.0.contains("Secret-1!"), "the refusal never prints the password: {e}");
        }
        let s = settings(&[("SMARTGUARD_USERNAME_FILE", "/u"), ("SMARTGUARD_PASSWORD_FILE", "/p")]).unwrap();
        assert!(s.recorder_username_file.is_some() && s.recorder_password_file.is_some());
        assert!(settings(&[]).unwrap().recorder_username_file.is_none(), "without secrets the sign-in gives the login");
    }

    #[test]
    fn the_database_is_named_like_in_the_other_projects() {
        assert!(settings(&[]).unwrap().database.is_none(), "without MYSQL_HOST there is no database");
        let db = settings(&[("MYSQL_HOST", "meiertobler-ui-db"), ("MYSQL_PASSWORD", "p@ss word")]).unwrap().database.unwrap();
        assert_eq!((db.name.as_str(), db.user.as_str()), ("meiertobler", "meiertobler"), "the defaults");
        assert_eq!(db.address("p@ss word").unwrap(), "mysql://meiertobler:p%40ss%20word@meiertobler-ui-db/meiertobler");
        let named = settings(&[
            ("MYSQL_HOST", "db.example:3307"),
            ("MYSQL_DATABASE", "history"),
            ("MYSQL_USER", "recorder"),
            ("MYSQL_PASSWORD_FILE", "/run/secrets/meiertobler_db_password"),
        ])
        .unwrap()
        .database
        .unwrap();
        assert_eq!(named.address("x").unwrap(), "mysql://recorder:x@db.example:3307/history");
        assert!(named.password.is_none() && named.password_file.is_some());
        let postgres = settings(&[("POSTGRES_HOST", "postgres"), ("POSTGRES_DB", "h"), ("POSTGRES_USER", "u"), ("POSTGRES_PASSWORD", "x")])
            .unwrap()
            .database
            .unwrap();
        assert_eq!(postgres.address("x").unwrap(), "postgres://u:x@postgres/h");
        let both = settings(&[("MYSQL_HOST", "a"), ("POSTGRES_HOST", "b")]).unwrap_err();
        assert!(both.0.contains("not both"), "{both}");
        let none = settings(&[("MYSQL_HOST", "a")]).unwrap_err();
        assert!(none.0.contains("MYSQL_PASSWORD or MYSQL_PASSWORD_FILE"), "{none}");
        let twice = settings(&[("MYSQL_HOST", "a"), ("MYSQL_PASSWORD", "x"), ("MYSQL_PASSWORD_FILE", "/p")]).unwrap_err();
        assert!(twice.0.contains("MYSQL_PASSWORD or MYSQL_PASSWORD_FILE, not both"), "{twice}");
        for old in ["DATABASE_URL", "DATABASE_URL_FILE", "DATABASE_PASSWORD_FILE"] {
            let refused = settings(&[(old, "mysql://u:topsecret@h/d")]).unwrap_err();
            assert!(refused.0.contains(old) && refused.0.contains("MYSQL_HOST") && !refused.0.contains("topsecret"), "{refused}");
        }
        assert!(!format!("{:?}", settings(&[("MYSQL_HOST", "a"), ("MYSQL_PASSWORD", "Secret-1!")]).unwrap()).contains("Secret-1!"));
    }
}
