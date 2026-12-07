//! Sign-in through OpenID Connect: authorization code flow with PKCE, state bound to the
//! browser by a cookie, nonce, and the ID token checked against the issuer's JWKS.

use crate::recorder::read_secret;
use crate::session::random_token;
use crate::settings::OidcSettings;
use base64::Engine;
use jsonwebtoken::jwk::JwkSet;
use jsonwebtoken::{Algorithm, DecodingKey, Validation, decode, decode_header};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How long a started sign-in may take until the callback.
const FLOW_TIMEOUT: Duration = Duration::from_secs(600);
/// How long the discovery document and the keys are kept before they are read again.
const PROVIDER_CACHE: Duration = Duration::from_secs(3600);
/// Timeout of every request to the identity provider.
const PROVIDER_TIMEOUT: Duration = Duration::from_secs(20);
/// Most sign-ins started and not yet finished; the oldest gives way to a new one.
pub const MAX_PENDING: usize = 1000;
/// The signature algorithms of an ID token; never HMAC, whose key would be the client secret.
pub const ALGORITHMS: [Algorithm; 8] = [
    Algorithm::RS256,
    Algorithm::RS384,
    Algorithm::RS512,
    Algorithm::PS256,
    Algorithm::PS384,
    Algorithm::PS512,
    Algorithm::ES256,
    Algorithm::ES384,
];

/// Why a sign-in failed; the code reaches the login page as its reason.
#[derive(Clone, Debug, PartialEq)]
pub enum OidcError {
    /// The provider cannot be reached or sent something unreadable.
    Provider(String),
    /// The callback does not belong to a sign-in this browser started.
    State,
    /// The provider answered with an error, for example a refused authorization.
    Denied(String),
    /// The ID token fails a check.
    Token(String),
    /// The user lacks the required group.
    Group,
}

impl OidcError {
    pub fn code(&self) -> &'static str {
        match self {
            OidcError::Provider(_) => "oidc_unreachable",
            OidcError::State => "oidc_state",
            OidcError::Denied(_) => "oidc_denied",
            OidcError::Token(_) => "oidc_token",
            OidcError::Group => "oidc_group",
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
struct Discovery {
    issuer: String,
    authorization_endpoint: String,
    token_endpoint: String,
    jwks_uri: String,
    end_session_endpoint: Option<String>,
}

#[derive(Clone)]
struct Provider {
    discovery: Discovery,
    keys: JwkSet,
    read: Instant,
}

struct Pending {
    flow: String,
    verifier: String,
    nonce: String,
    started: Instant,
}

/// Who signed in.
#[derive(Clone, Debug, PartialEq)]
pub struct Identity {
    pub name: String,
    /// The `sub` claim: the identifier of the user at the provider, which never changes.
    pub subject: String,
    pub id_token: String,
    /// Member of `OIDC_ADMIN_GROUP`, or every user when that group is not set.
    pub may_configure: bool,
}

#[derive(Deserialize)]
struct Claims {
    sub: String,
    nonce: Option<String>,
    azp: Option<String>,
    preferred_username: Option<String>,
    email: Option<String>,
    groups: Option<Vec<String>>,
}

pub struct Oidc {
    settings: OidcSettings,
    secret: String,
    redirect_uri: String,
    http: reqwest::Client,
    provider: tokio::sync::Mutex<Option<Provider>>,
    pending: Mutex<HashMap<String, Pending>>,
}

fn same_issuer(a: &str, b: &str) -> bool {
    a.trim_end_matches('/') == b.trim_end_matches('/')
}

/// Whether a user may change the operating settings: a member of `OIDC_ADMIN_GROUP`, or every
/// signed-in user when that group is not set. The name of the group must match exactly.
pub fn may_configure(admin_group: Option<&str>, groups: Option<&[String]>) -> bool {
    match admin_group {
        None => true,
        Some(group) => groups.unwrap_or_default().iter().any(|g| g == group),
    }
}

/// The PKCE code challenge of a verifier (S256).
pub fn challenge(verifier: &str) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

impl Oidc {
    pub fn new(settings: OidcSettings, public_url: &str, base_path: &str) -> Result<Oidc, String> {
        let secret = read_secret(&settings.client_secret_file)?;
        let http = reqwest::Client::builder()
            .timeout(PROVIDER_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| format!("the HTTP client of the identity provider cannot be built: {e}"))?;
        Ok(Oidc {
            redirect_uri: format!("{public_url}{base_path}auth/callback"),
            settings,
            secret,
            http,
            provider: tokio::sync::Mutex::new(None),
            pending: Mutex::new(HashMap::new()),
        })
    }

    async fn fetch<T: for<'de> Deserialize<'de>>(&self, url: &str) -> Result<T, OidcError> {
        let response = self.http.get(url).send().await.map_err(|e| OidcError::Provider(format!("{url}: {e}")))?;
        if !response.status().is_success() {
            return Err(OidcError::Provider(format!("{url} answers {}", response.status())));
        }
        response.json().await.map_err(|e| OidcError::Provider(format!("{url}: {e}")))
    }

    /// The discovery document and the keys, read again after an hour or on `refresh`.
    async fn provider(&self, refresh: bool) -> Result<Provider, OidcError> {
        let mut cached = self.provider.lock().await;
        if let Some(provider) = cached.as_ref().filter(|p| !refresh && p.read.elapsed() < PROVIDER_CACHE) {
            return Ok(provider.clone());
        }
        let url = format!("{}/.well-known/openid-configuration", self.settings.issuer.trim_end_matches('/'));
        let discovery: Discovery = self.fetch(&url).await?;
        if !same_issuer(&discovery.issuer, &self.settings.issuer) {
            return Err(OidcError::Provider(format!(
                "the discovery document names the issuer {}, OIDC_ISSUER_URL is {}",
                discovery.issuer, self.settings.issuer
            )));
        }
        let keys: JwkSet = match &self.settings.jwks_file {
            Some(file) => {
                let text = std::fs::read_to_string(file)
                    .map_err(|e| OidcError::Provider(format!("OIDC_JWKS_FILE {}: {e}", file.display())))?;
                serde_json::from_str(&text).map_err(|e| OidcError::Provider(format!("OIDC_JWKS_FILE {}: {e}", file.display())))?
            }
            None => self.fetch(&discovery.jwks_uri).await?,
        };
        let provider = Provider { discovery, keys, read: Instant::now() };
        *cached = Some(provider.clone());
        Ok(provider)
    }

    /// Starts a sign-in: the address of the authorization endpoint and the value of the flow cookie.
    pub async fn start(&self) -> Result<(String, String), OidcError> {
        let provider = self.provider(false).await?;
        let (state, flow, verifier, nonce) = (random_token(), random_token(), random_token(), random_token());
        let mut url = reqwest::Url::parse(&provider.discovery.authorization_endpoint)
            .map_err(|e| OidcError::Provider(format!("authorization endpoint: {e}")))?;
        url.query_pairs_mut()
            .append_pair("response_type", "code")
            .append_pair("client_id", &self.settings.client_id)
            .append_pair("redirect_uri", &self.redirect_uri)
            .append_pair("scope", &self.settings.scopes)
            .append_pair("state", &state)
            .append_pair("nonce", &nonce)
            .append_pair("code_challenge", &challenge(&verifier))
            .append_pair("code_challenge_method", "S256");
        let mut pending = self.pending.lock().expect("pending lock");
        pending.retain(|_, p| p.started.elapsed() < FLOW_TIMEOUT);
        if pending.len() >= MAX_PENDING {
            if let Some(oldest) = pending.iter().min_by_key(|(_, p)| p.started).map(|(k, _)| k.clone()) {
                pending.remove(&oldest);
            }
        }
        pending.insert(state, Pending { flow: flow.clone(), verifier, nonce, started: Instant::now() });
        Ok((url.to_string(), flow))
    }

    /// Ends a sign-in: checks state and flow cookie, exchanges the code, verifies the ID token.
    pub async fn finish(&self, query: &HashMap<String, String>, flow: Option<&str>) -> Result<Identity, OidcError> {
        let state = query.get("state").ok_or(OidcError::State)?;
        let pending = self.pending.lock().expect("pending lock").remove(state).ok_or(OidcError::State)?;
        if pending.started.elapsed() > FLOW_TIMEOUT || flow != Some(pending.flow.as_str()) {
            return Err(OidcError::State);
        }
        if let Some(error) = query.get("error") {
            return Err(OidcError::Denied(error.clone()));
        }
        let code = query.get("code").ok_or_else(|| OidcError::Denied("no code".into()))?;
        let provider = self.provider(false).await?;
        let response = self
            .http
            .post(&provider.discovery.token_endpoint)
            .form(&[
                ("grant_type", "authorization_code"),
                ("code", code.as_str()),
                ("redirect_uri", self.redirect_uri.as_str()),
                ("client_id", self.settings.client_id.as_str()),
                ("client_secret", self.secret.as_str()),
                ("code_verifier", pending.verifier.as_str()),
            ])
            .send()
            .await
            .map_err(|e| OidcError::Provider(format!("token endpoint: {e}")))?;
        let status = response.status();
        let body: Value = response.json().await.map_err(|e| OidcError::Provider(format!("token endpoint: {e}")))?;
        if !status.is_success() {
            return Err(OidcError::Denied(format!("token endpoint {status}: {}", body.get("error").unwrap_or(&Value::Null))));
        }
        let id_token = body.get("id_token").and_then(Value::as_str).ok_or_else(|| OidcError::Token("no id_token".into()))?;
        let claims = self.verify(id_token, &provider).await?;
        if claims.nonce.as_deref() != Some(pending.nonce.as_str()) {
            return Err(OidcError::Token("the nonce does not match".into()));
        }
        if claims.azp.as_deref().is_some_and(|azp| azp != self.settings.client_id) {
            return Err(OidcError::Token("the token was issued to another client (azp)".into()));
        }
        if let Some(group) = &self.settings.required_group {
            if !claims.groups.iter().flatten().any(|g| g == group) {
                return Err(OidcError::Group);
            }
        }
        let may_configure = may_configure(self.settings.admin_group.as_deref(), claims.groups.as_deref());
        let subject = claims.sub.clone();
        let name = claims.preferred_username.or(claims.email).unwrap_or(claims.sub);
        Ok(Identity { name, subject, id_token: id_token.to_owned(), may_configure })
    }

    async fn verify(&self, token: &str, provider: &Provider) -> Result<Claims, OidcError> {
        let header = decode_header(token).map_err(|e| OidcError::Token(format!("header: {e}")))?;
        if !ALGORITHMS.contains(&header.alg) {
            return Err(OidcError::Token(format!("the algorithm {:?} is not accepted", header.alg)));
        }
        let find = |keys: &JwkSet| match &header.kid {
            Some(kid) => keys.find(kid).cloned(),
            None => keys.keys.first().cloned(),
        };
        let key = match find(&provider.keys) {
            Some(key) => key,
            None => find(&self.provider(true).await?.keys).ok_or_else(|| OidcError::Token("no key of the issuer signs this token".into()))?,
        };
        let decoding = DecodingKey::from_jwk(&key).map_err(|e| OidcError::Token(format!("key: {e}")))?;
        let mut validation = Validation::new(header.alg);
        validation.set_issuer(&[provider.discovery.issuer.as_str()]);
        validation.set_audience(&[self.settings.client_id.as_str()]);
        validation.leeway = 60;
        decode::<Claims>(token, &decoding, &validation).map(|data| data.claims).map_err(|e| OidcError::Token(e.to_string()))
    }

    /// Where the browser goes after the local logout, when the provider offers it.
    pub async fn logout_url(&self, id_token: Option<&str>) -> Option<String> {
        let provider = self.provider(false).await.ok()?;
        let mut url = reqwest::Url::parse(provider.discovery.end_session_endpoint.as_deref()?).ok()?;
        if let Some(token) = id_token {
            url.query_pairs_mut().append_pair("id_token_hint", token);
        }
        Some(url.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_challenge_of_rfc_7636() {
        assert_eq!(challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
    }

    #[test]
    fn the_admin_group_decides_who_may_change_the_settings() {
        let groups = vec!["Home".to_owned(), "Admins".to_owned()];
        assert!(may_configure(Some("Admins"), Some(&groups)), "a member may");
        assert!(!may_configure(Some("Admins"), Some(&groups[..1])), "a user outside the group may not");
        assert!(!may_configure(Some("Admins"), None), "a token without groups may not");
        assert!(!may_configure(Some("admins"), Some(&groups)), "the name matches exactly");
        assert!(may_configure(None, None), "without OIDC_ADMIN_GROUP every signed-in user may");
    }

    #[test]
    fn issuers_compare_without_trailing_slash() {
        assert!(same_issuer("http://swarm-01/auth/application/o/meiertobler/", "http://swarm-01/auth/application/o/meiertobler"));
        assert!(!same_issuer("http://a/o/x/", "http://b/o/x/"));
    }

    #[test]
    fn hmac_is_never_accepted() {
        assert!(!ALGORITHMS.contains(&Algorithm::HS256));
        assert!(ALGORITHMS.contains(&Algorithm::RS256));
    }

    #[test]
    fn pending_sign_ins_are_bounded() {
        let directory = std::env::temp_dir().join(format!("meiertobler-ui-oidc-{}", random_token()));
        std::fs::create_dir_all(&directory).unwrap();
        let secret = directory.join("secret");
        std::fs::write(&secret, "s").unwrap();
        let jwks = directory.join("jwks.json");
        std::fs::write(&jwks, r#"{"keys":[]}"#).unwrap();
        let settings = OidcSettings {
            issuer: "http://127.0.0.1:1/o/x/".into(),
            client_id: "x".into(),
            client_secret_file: secret,
            scopes: "openid".into(),
            required_group: None,
            admin_group: None,
            jwks_file: Some(jwks),
        };
        let oidc = Oidc::new(settings, "http://127.0.0.1:2", "/").unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let discovery = Discovery {
            issuer: "http://127.0.0.1:1/o/x/".into(),
            authorization_endpoint: "http://127.0.0.1:1/authorize/".into(),
            token_endpoint: "http://127.0.0.1:1/token/".into(),
            jwks_uri: "http://127.0.0.1:1/jwks/".into(),
            end_session_endpoint: None,
        };
        runtime.block_on(async {
            *oidc.provider.lock().await = Some(Provider { discovery, keys: JwkSet { keys: vec![] }, read: Instant::now() });
            for _ in 0..MAX_PENDING + 5 {
                oidc.start().await.unwrap();
            }
        });
        assert_eq!(oidc.pending.lock().unwrap().len(), MAX_PENDING);
        std::fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn error_codes_reach_the_login_page() {
        assert_eq!(OidcError::State.code(), "oidc_state");
        assert_eq!(OidcError::Group.code(), "oidc_group");
        assert_eq!(OidcError::Denied("access_denied".into()).code(), "oidc_denied");
    }
}
