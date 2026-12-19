//! SmartGuard credentials and identity stored with the common in-memory sessions.

use crate::device::Credentials;
use live_server::sessions::MemorySessions;
use std::ops::Deref;
use std::time::Duration;

pub use live_server::sessions::RateLimit;
pub type Lookup = live_server::sessions::Lookup<()>;

/// What a request handler needs of its session.
#[derive(Clone, Debug)]
pub struct Active {
    pub id: String,
    pub credentials: Credentials,
    pub csrf: String,
    pub serial: u64,
    /// The name the interface shows: the SmartGuard username, or the name from OpenID Connect.
    pub user: String,
    /// Who signed in, kept apart by the way of the sign-in: `device:<SmartGuard username>` or
    /// `oidc:<subject>`; the key of the stored view of the user.
    pub identity: String,
    /// The ID token of an OpenID Connect sign-in, for the logout at the provider.
    pub id_token: Option<String>,
    /// Whether this user may change the operating settings.
    pub may_configure: bool,
}

/// The prefixes of `Active::identity`: a SmartGuard login, or the subject of an OpenID Connect sign-in.
pub const DEVICE_IDENTITY: &str = "device:";
pub const OIDC_IDENTITY: &str = "oidc:";

/// The identity of a sign-in with the SmartGuard login `username`.
pub fn device_identity(username: &str) -> String {
    format!("{DEVICE_IDENTITY}{username}")
}

pub use live_server::secrets::random_token;

pub struct Sessions(MemorySessions<Active, ()>);

impl Deref for Sessions {
    type Target = MemorySessions<Active, ()>;

    fn deref(&self) -> &Self::Target { &self.0 }
}

impl Sessions {
    pub fn new(idle: Option<Duration>, max_age: Option<Duration>) -> Self {
        Self(MemorySessions::new(idle, max_age))
    }

    pub fn create(&self, credentials: Credentials, serial: u64, user: String, id_token: Option<String>, may_configure: bool) -> Active {
        self.create_for(credentials, serial, user, None, id_token, may_configure)
    }

    pub fn create_for(&self, credentials: Credentials, serial: u64, user: String, subject: Option<String>, id_token: Option<String>, may_configure: bool) -> Active {
        let identity = subject.map_or_else(|| device_identity(&credentials.username), |subject| format!("{OIDC_IDENTITY}{subject}"));
        self.create_with(|id, csrf| Active { id, credentials, csrf, serial, user, identity, id_token, may_configure })
    }

    pub fn refuse(&self, id: &str) {
        self.revoke(id, ());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn credentials() -> Credentials {
        Credentials { username: "user".into(), password: "secret".into() }
    }

    #[test]
    fn session_lifecycle() {
        let sessions = Sessions::new(Some(Duration::from_secs(60)), Some(Duration::from_secs(600)));
        let active = sessions.create(credentials(), 51, "user".into(), None, true);
        assert_eq!(active.id.len(), 64);
        assert_ne!(active.id, active.csrf);
        assert_eq!(sessions.touch(&active.id).unwrap().serial, 51);
        sessions.remove(&active.id);
        assert_eq!(sessions.touch(&active.id).unwrap_err(), Lookup::Unknown);
    }


    #[test]
    fn idle_and_absolute_timeouts() {
        let idle = Sessions::new(Some(Duration::from_millis(30)), Some(Duration::from_secs(600)));
        let a = idle.create(credentials(), 1, "user".into(), None, true);
        std::thread::sleep(Duration::from_millis(60));
        assert_eq!(idle.touch(&a.id).unwrap_err(), Lookup::Expired);
        assert_eq!(idle.count(), 0);

        let absolute = Sessions::new(Some(Duration::from_secs(60)), Some(Duration::from_millis(50)));
        let b = absolute.create(credentials(), 1, "user".into(), None, true);
        std::thread::sleep(Duration::from_millis(20));
        assert!(absolute.touch(&b.id).is_ok());
        std::thread::sleep(Duration::from_millis(40));
        assert_eq!(absolute.touch(&b.id).unwrap_err(), Lookup::Expired);

        let swept = Sessions::new(Some(Duration::from_millis(10)), Some(Duration::from_secs(1)));
        swept.create(credentials(), 1, "user".into(), None, true);
        std::thread::sleep(Duration::from_millis(30));
        swept.sweep();
        assert_eq!(swept.count(), 0);
    }

    #[test]
    fn a_session_without_limits_never_expires_by_time() {
        let unlimited = Sessions::new(None, None);
        let a = unlimited.create(credentials(), 1, "user".into(), None, true);
        std::thread::sleep(Duration::from_millis(30));
        unlimited.sweep();
        assert_eq!(unlimited.count(), 1, "the sweep leaves it");
        assert!(unlimited.touch(&a.id).is_ok());
        // only an absolute timeout: idling ends nothing, the age does
        let absolute = Sessions::new(None, Some(Duration::from_millis(300)));
        let b = absolute.create(credentials(), 1, "user".into(), None, true);
        std::thread::sleep(Duration::from_millis(100));
        assert!(absolute.touch(&b.id).is_ok());
        std::thread::sleep(Duration::from_millis(250));
        assert_eq!(absolute.touch(&b.id).unwrap_err(), Lookup::Expired);
        // only an idle timeout: requests keep it, a pause ends it
        let idle = Sessions::new(Some(Duration::from_millis(300)), None);
        let c = idle.create(credentials(), 1, "user".into(), None, true);
        for _ in 0..4 {
            std::thread::sleep(Duration::from_millis(100));
            assert!(idle.touch(&c.id).is_ok(), "a request within the idle timeout keeps the session");
        }
        std::thread::sleep(Duration::from_millis(400));
        idle.sweep();
        assert_eq!(idle.touch(&c.id).unwrap_err(), Lookup::Expired, "the id stays known without an absolute timeout");
        // a limit set later applies to the sessions that exist
        unlimited.set_timeouts(Some(Duration::from_millis(10)), None);
        std::thread::sleep(Duration::from_millis(30));
        assert_eq!(unlimited.touch(&a.id).unwrap_err(), Lookup::Expired);
    }

    #[test]
    fn credentials_never_print() {
        assert!(!format!("{:?}", credentials()).contains("secret"));
    }

    #[test]
    fn a_swept_session_still_reads_as_expired() {
        let sessions = Sessions::new(Some(Duration::from_millis(20)), Some(Duration::from_millis(300)));
        let idle = sessions.create(credentials(), 1, "user".into(), None, true);
        std::thread::sleep(Duration::from_millis(50));
        sessions.sweep();
        assert_eq!(sessions.count(), 0, "the login leaves memory with the sweep");
        assert_eq!(sessions.touch(&idle.id).unwrap_err(), Lookup::Expired, "the login page names the expiry after the sweep");
        assert_eq!(sessions.touch(&idle.id).unwrap_err(), Lookup::Expired, "also on the next request");
        assert_eq!(sessions.touch("no-such-session").unwrap_err(), Lookup::Unknown);
        let ended = sessions.create(credentials(), 1, "user".into(), None, true);
        sessions.remove(&ended.id);
        assert_eq!(sessions.touch(&ended.id).unwrap_err(), Lookup::Unknown, "a logout is no expiry");
        // the id of an expired session is kept no longer than a session may last
        std::thread::sleep(Duration::from_millis(350));
        sessions.sweep();
        assert_eq!(sessions.touch(&idle.id).unwrap_err(), Lookup::Unknown);
    }

    #[test]
    fn a_refused_session_names_the_refusal_to_every_later_request() {
        let sessions = Sessions::new(Some(Duration::from_secs(60)), Some(Duration::from_millis(300)));
        let active = sessions.create(credentials(), 1, "user".into(), None, true);
        sessions.refuse(&active.id);
        sessions.refuse(&active.id);
        assert_eq!(sessions.count(), 0);
        for _ in 0..3 {
            assert_eq!(sessions.touch(&active.id).unwrap_err(), Lookup::Revoked(()), "a request answered after the refusal names it too");
        }
        sessions.sweep();
        assert_eq!(sessions.touch(&active.id).unwrap_err(), Lookup::Revoked(()), "also after the sweep");
        sessions.refuse("no-such-session");
        assert_eq!(sessions.touch("no-such-session").unwrap_err(), Lookup::Unknown);
        // the id is kept no longer than a session may last
        std::thread::sleep(Duration::from_millis(350));
        sessions.sweep();
        assert_eq!(sessions.touch(&active.id).unwrap_err(), Lookup::Unknown);
    }

    #[test]
    fn rate_limit_per_client() {
        let limit = RateLimit::new(std::num::NonZeroU32::new(2).unwrap(), Duration::from_millis(80));
        assert!(limit.attempt("a").is_ok());
        assert!(limit.attempt("a").is_ok());
        assert!(limit.attempt("a").is_err());
        assert!(limit.attempt("b").is_ok());
        std::thread::sleep(Duration::from_millis(100));
        assert!(limit.attempt("a").is_ok());
    }
}
