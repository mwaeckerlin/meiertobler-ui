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
    /// Who signed in, kept apart by the way of the sign-in: `device:<SmartGuard username>` or
    /// `oidc:<subject>`; the key of the stored view of the user.
    pub identity: String,
    /// The ID token of an OpenID Connect sign-in, for the logout at the provider.
    pub id_token: Option<String>,
    /// Whether this user may change the operating settings.
    pub may_configure: bool,
}

pub struct Sessions {
    map: Mutex<HashMap<String, Session>>,
    /// Idle and absolute timeout, `None` for no limit; the settings dialog changes both.
    timeouts: Mutex<(Option<Duration>, Option<Duration>)>,
    /// The ids of sessions that expired or that the SmartGuard refused, without their login, with
    /// the reason and the time: every later request of such a cookie names the same reason,
    /// whichever request is answered first, also after the sweep took the session out of memory.
    ended_ids: Mutex<HashMap<String, (Lookup, Instant)>>,
}

/// Why a cookie no longer opens a session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lookup {
    Unknown,
    Expired,
    /// The SmartGuard no longer accepts the login of the session.
    Refused,
}

/// The prefixes of `Active::identity`: a SmartGuard login, or the subject of an OpenID Connect sign-in.
pub const DEVICE_IDENTITY: &str = "device:";
pub const OIDC_IDENTITY: &str = "oidc:";

/// The identity of a sign-in with the SmartGuard login `username`.
pub fn device_identity(username: &str) -> String {
    format!("{DEVICE_IDENTITY}{username}")
}

pub fn random_token() -> String {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).expect("the operating system provides random numbers");
    crate::trust::hex(&bytes)
}

impl Sessions {
    pub fn new(idle: Option<Duration>, max_age: Option<Duration>) -> Sessions {
        Sessions { map: Mutex::new(HashMap::new()), timeouts: Mutex::new((idle, max_age)), ended_ids: Mutex::new(HashMap::new()) }
    }

    /// Changes the timeouts; they apply to every session from its next request on.
    pub fn set_timeouts(&self, idle: Option<Duration>, max_age: Option<Duration>) {
        *self.timeouts.lock().expect("timeout lock") = (idle, max_age);
    }

    /// Whether a timeout ended the session; a timeout without limit never does.
    fn expired(&self, session: &Session, now: Instant) -> bool {
        let (idle, max_age) = *self.timeouts.lock().expect("timeout lock");
        idle.is_some_and(|idle| now.duration_since(session.last) > idle) || max_age.is_some_and(|max_age| now.duration_since(session.created) > max_age)
    }

    /// A new session; `subject` is the subject of an OpenID Connect sign-in, `None` for a sign-in
    /// with the SmartGuard login.
    pub fn create(&self, credentials: Credentials, serial: u64, user: String, id_token: Option<String>, may_configure: bool) -> Active {
        self.create_for(credentials, serial, user, None, id_token, may_configure)
    }

    pub fn create_for(&self, credentials: Credentials, serial: u64, user: String, subject: Option<String>, id_token: Option<String>, may_configure: bool) -> Active {
        let now = Instant::now();
        let identity = match &subject {
            Some(subject) => format!("{OIDC_IDENTITY}{subject}"),
            None => device_identity(&credentials.username),
        };
        let active = Active { id: random_token(), credentials, csrf: random_token(), serial, user, identity, id_token, may_configure };
        let session = Session { active: active.clone(), created: now, last: now };
        self.map.lock().expect("session lock").insert(active.id.clone(), session);
        active
    }

    /// Finds a session and counts the request as activity.
    pub fn touch(&self, id: &str) -> Result<Active, Lookup> {
        self.lookup(id, true)
    }

    pub(crate) fn lookup(&self, id: &str, activity: bool) -> Result<Active, Lookup> {
        let now = Instant::now();
        let mut map = self.map.lock().expect("session lock");
        let Some(session) = map.get_mut(id) else {
            let ended = self.ended_ids.lock().expect("ended lock").get(id).map(|(reason, _)| *reason);
            return Err(ended.unwrap_or(Lookup::Unknown));
        };
        if self.expired(session, now) {
            map.remove(id);
            self.ended_ids.lock().expect("ended lock").insert(id.to_owned(), (Lookup::Expired, now));
            return Err(Lookup::Expired);
        }
        if activity { session.last = now; }
        Ok(session.active.clone())
    }

    /// Ends a session at the user's request; its id reads as unknown afterwards.
    pub fn remove(&self, id: &str) {
        self.map.lock().expect("session lock").remove(id);
    }

    /// Ends a session whose login the SmartGuard refused; its id reads as refused afterwards, so
    /// the requests still in flight name the refusal and not a missing session.
    pub fn refuse(&self, id: &str) {
        let mut map = self.map.lock().expect("session lock");
        if map.remove(id).is_some() {
            self.ended_ids.lock().expect("ended lock").insert(id.to_owned(), (Lookup::Refused, Instant::now()));
        }
    }

    /// Removes every expired session, so no credential stays in memory past its timeout, and
    /// keeps its id for as long as a session may last, so its next request reads as expired;
    /// without an absolute timeout a session may last without limit, and so is its id kept.
    pub fn sweep(&self) {
        let now = Instant::now();
        let mut map = self.map.lock().expect("session lock");
        let mut ended_ids = self.ended_ids.lock().expect("ended lock");
        let gone: Vec<String> = map.iter().filter(|(_, session)| self.expired(session, now)).map(|(id, _)| id.clone()).collect();
        for id in gone {
            map.remove(&id);
            ended_ids.insert(id, (Lookup::Expired, now));
        }
        let (_, max_age) = *self.timeouts.lock().expect("timeout lock");
        if let Some(max_age) = max_age {
            ended_ids.retain(|_, (_, at)| now.duration_since(*at) <= max_age);
        }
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
        let sessions = Sessions::new(Some(Duration::from_secs(60)), Some(Duration::from_secs(600)));
        let active = sessions.create(credentials(), 51, "user".into(), None, true);
        assert_eq!(active.id.len(), 64);
        assert_ne!(active.id, active.csrf);
        assert_eq!(sessions.touch(&active.id).unwrap().serial, 51);
        sessions.remove(&active.id);
        assert_eq!(sessions.touch(&active.id).unwrap_err(), Lookup::Unknown);
    }

    #[test]
    fn a_passive_status_read_does_not_renew_an_idle_session() {
        let sessions = Sessions::new(None, None);
        let active = sessions.create(credentials(), 1, "user".into(), None, true);
        let previous = Instant::now() - Duration::from_secs(5);
        sessions.map.lock().unwrap().get_mut(&active.id).unwrap().last = previous;
        sessions.lookup(&active.id, false).unwrap();
        assert_eq!(sessions.map.lock().unwrap()[&active.id].last, previous);
        sessions.touch(&active.id).unwrap();
        assert!(sessions.map.lock().unwrap()[&active.id].last > previous);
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
            assert_eq!(sessions.touch(&active.id).unwrap_err(), Lookup::Refused, "a request answered after the refusal names it too");
        }
        sessions.sweep();
        assert_eq!(sessions.touch(&active.id).unwrap_err(), Lookup::Refused, "also after the sweep");
        sessions.refuse("no-such-session");
        assert_eq!(sessions.touch("no-such-session").unwrap_err(), Lookup::Unknown);
        // the id is kept no longer than a session may last
        std::thread::sleep(Duration::from_millis(350));
        sessions.sweep();
        assert_eq!(sessions.touch(&active.id).unwrap_err(), Lookup::Unknown);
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
