//! Sessions in server memory and the login rate limit per client address.

use crate::device::Credentials;
use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub struct Session {
    active: Active,
    created: Instant,
    last: Instant,
}

/// What a request handler needs of its session.
#[derive(Clone, Debug)]
pub struct Active {
    pub id: String,
    pub credentials: Credentials,
    pub csrf: String,
    pub serial: u64,
    /// The name the interface shows: the SmartGuard username, or the name from OpenID Connect.
    pub user: String,
    /// The ID token of an OpenID Connect sign-in, for the logout at the provider.
    pub id_token: Option<String>,
}

pub struct Sessions {
    map: Mutex<HashMap<String, Session>>,
    idle: Duration,
    max_age: Duration,
}

/// Why a cookie no longer opens a session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lookup {
    Unknown,
    Expired,
}

pub fn random_token() -> String {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).expect("the operating system provides random numbers");
    crate::trust::hex(&bytes)
}

impl Sessions {
    pub fn new(idle: Duration, max_age: Duration) -> Sessions {
        Sessions { map: Mutex::new(HashMap::new()), idle, max_age }
    }

    fn expired(&self, session: &Session, now: Instant) -> bool {
        now.duration_since(session.last) > self.idle || now.duration_since(session.created) > self.max_age
    }

    pub fn create(&self, credentials: Credentials, serial: u64, user: String, id_token: Option<String>) -> Active {
        let now = Instant::now();
        let active = Active { id: random_token(), credentials, csrf: random_token(), serial, user, id_token };
        let session = Session { active: active.clone(), created: now, last: now };
        self.map.lock().expect("session lock").insert(active.id.clone(), session);
        active
    }

    /// Finds a session and counts the request as activity.
    pub fn touch(&self, id: &str) -> Result<Active, Lookup> {
        let now = Instant::now();
        let mut map = self.map.lock().expect("session lock");
        let Some(session) = map.get_mut(id) else {
            return Err(Lookup::Unknown);
        };
        if self.expired(session, now) {
            map.remove(id);
            return Err(Lookup::Expired);
        }
        session.last = now;
        Ok(session.active.clone())
    }

    pub fn remove(&self, id: &str) {
        self.map.lock().expect("session lock").remove(id);
    }

    /// Removes every expired session, so no credential stays in memory past its timeout.
    pub fn sweep(&self) {
        let now = Instant::now();
        let mut map = self.map.lock().expect("session lock");
        map.retain(|_, session| !self.expired(session, now));
    }

    pub fn count(&self) -> usize {
        self.map.lock().expect("session lock").len()
    }
}

pub struct RateLimit {
    attempts: Mutex<HashMap<String, VecDeque<Instant>>>,
    limit: u32,
    window: Duration,
}

impl RateLimit {
    pub fn new(limit: u32, window: Duration) -> RateLimit {
        RateLimit { attempts: Mutex::new(HashMap::new()), limit, window }
    }

    /// Counts one attempt; `Err` carries the seconds until the next attempt is allowed.
    pub fn attempt(&self, client: &str) -> Result<(), u64> {
        let now = Instant::now();
        let mut attempts = self.attempts.lock().expect("rate limit lock");
        attempts.retain(|_, list| list.back().is_some_and(|last| now.duration_since(*last) < self.window));
        let list = attempts.entry(client.to_owned()).or_default();
        while list.front().is_some_and(|first| now.duration_since(*first) >= self.window) {
            list.pop_front();
        }
        if list.len() as u32 >= self.limit {
            let first = *list.front().expect("a full list has a first entry");
            return Err((self.window - now.duration_since(first)).as_secs().max(1));
        }
        list.push_back(now);
        Ok(())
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
        let sessions = Sessions::new(Duration::from_secs(60), Duration::from_secs(600));
        let active = sessions.create(credentials(), 51, "user".into(), None);
        assert_eq!(active.id.len(), 64);
        assert_ne!(active.id, active.csrf);
        assert_eq!(sessions.touch(&active.id).unwrap().serial, 51);
        sessions.remove(&active.id);
        assert_eq!(sessions.touch(&active.id).unwrap_err(), Lookup::Unknown);
    }

    #[test]
    fn idle_and_absolute_timeouts() {
        let idle = Sessions::new(Duration::from_millis(30), Duration::from_secs(600));
        let a = idle.create(credentials(), 1, "user".into(), None);
        std::thread::sleep(Duration::from_millis(60));
        assert_eq!(idle.touch(&a.id).unwrap_err(), Lookup::Expired);
        assert_eq!(idle.count(), 0);

        let absolute = Sessions::new(Duration::from_secs(60), Duration::from_millis(50));
        let b = absolute.create(credentials(), 1, "user".into(), None);
        std::thread::sleep(Duration::from_millis(20));
        assert!(absolute.touch(&b.id).is_ok());
        std::thread::sleep(Duration::from_millis(40));
        assert_eq!(absolute.touch(&b.id).unwrap_err(), Lookup::Expired);

        let swept = Sessions::new(Duration::from_millis(10), Duration::from_secs(1));
        swept.create(credentials(), 1, "user".into(), None);
        std::thread::sleep(Duration::from_millis(30));
        swept.sweep();
        assert_eq!(swept.count(), 0);
    }

    #[test]
    fn credentials_never_print() {
        assert!(!format!("{:?}", credentials()).contains("secret"));
    }

    #[test]
    fn rate_limit_per_client() {
        let limit = RateLimit::new(2, Duration::from_millis(80));
        assert!(limit.attempt("a").is_ok());
        assert!(limit.attempt("a").is_ok());
        assert!(limit.attempt("a").is_err());
        assert!(limit.attempt("b").is_ok());
        std::thread::sleep(Duration::from_millis(100));
        assert!(limit.attempt("a").is_ok());
    }
}
