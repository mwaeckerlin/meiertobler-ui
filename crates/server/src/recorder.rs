//! The history of readable catalogue datapoints in PostgreSQL, MariaDB or MySQL: raw samples for the raw
//! retention, 15-minute aggregates (minimum, average, maximum) for the aggregate retention.
//! The recorder stores a raw sample of a series when its value changes and at least every
//! keepalive; every reader holds a stored value as `Timing::held_until` says.
//! The SQL is the same for every server except the placeholder style.

use crate::app::{AppState, discover_units};
use crate::device::{Credentials, DeviceError};
use crate::metrics::{Observation, monitored_series};
use catalogue::graphs::{CoveredRun, Series, Timing, Timings, buckets, held_points, recorded_series};
use catalogue::{Catalogue, Unit, interpret};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::any::AnyPoolOptions;
use sqlx::{AnyConnection, AnyPool, AssertSqlSafe, Row};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Length of one aggregate bucket in seconds; written literally into the SQL below.
pub const BUCKET: i64 = 900;

/// Longest range served from raw samples; longer ranges come from the aggregates.
pub const RAW_RANGE: i64 = 2 * 86400;

/// Limit the work done in one exact-state request before reducing it to the response point budget.
const CIRCUIT_PAGE_SECONDS: i64 = catalogue::energy::zurich::DAY;

/// Version 2 added the settings history and change log; version 3 preserves aggregate coverage.
pub const SCHEMA_VERSION: i64 = 3;

/// Entries of the change log per page.
pub const CHANGES_PAGE: i64 = 50;

/// State codes are categorical. Keep the start of each observed state and every uncovered interval.
fn circuit_state_changes(samples: &[(i64, Option<f64>)], timings: &Timings, from: i64, to: i64, now: i64) -> Vec<Point> {
    let mut points: Vec<Point> = Vec::new();
    let mut push = |t, v| {
        if points.last().is_none_or(|last| last.v != v) {
            points.push(Point { t, v, min: None, max: None });
        }
    };
    let mut covered = from;
    for (index, &(at, value)) in samples.iter().enumerate().take_while(|(_, sample)| sample.0 < to) {
        let Some(value) = value else { continue };
        let until = timings.held_until(at, samples.get(index + 1).map(|sample| sample.0), now)
            .min(now.saturating_add(1)).min(to);
        let begin = at.max(from);
        if until <= begin { continue }
        if covered < begin { push(covered, None); }
        push(begin, Some(value));
        covered = until;
    }
    if covered < to { push(covered, None); }
    points
}

/// How often the aggregation and the retentions run.
const MAINTENANCE_INTERVAL: Duration = Duration::from_secs(3600);

/// The aggregation reads and writes one day of samples at a time.
const AGGREGATE_CHUNK: i64 = 86400;

pub fn unix_now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or_default()
}

fn seconds(duration: Duration) -> i64 {
    i64::try_from(duration.as_secs()).unwrap_or(i64::MAX)
}

fn raw_history(from: i64, to: i64, now: i64, retention: Option<Duration>) -> bool {
    to.saturating_sub(from) <= RAW_RANGE && retention.is_none_or(|duration| from >= now.saturating_sub(seconds(duration)))
}

/// A failure of the history database, with the statement's purpose and the driver's message.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct StoreError {
    pub message: String,
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "history database: {}", self.message)
    }
}

impl From<sqlx::Error> for StoreError {
    fn from(e: sqlx::Error) -> StoreError {
        StoreError { message: e.to_string() }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dialect {
    Postgres,
    MySql,
}

impl Dialect {
    pub fn of(url: &str) -> Result<Dialect, String> {
        let scheme = url.split_once("://").map(|(s, _)| s).unwrap_or_default();
        match scheme {
            "postgres" | "postgresql" => Ok(Dialect::Postgres),
            "mysql" | "mariadb" => Ok(Dialect::MySql),
            _ => Err("the database address must start with postgres://, postgresql://, mysql:// or mariadb://".into()),
        }
    }

    /// Turns the `?` placeholders of a statement into `$1`, `$2`, … for PostgreSQL.
    pub fn sql(&self, statement: &str) -> String {
        match self {
            Dialect::MySql => statement.to_owned(),
            Dialect::Postgres => {
                let mut out = String::with_capacity(statement.len() + 8);
                let mut n = 0;
                for c in statement.chars() {
                    if c == '?' {
                        n += 1;
                        out.push('$');
                        out.push_str(&n.to_string());
                    } else {
                        out.push(c);
                    }
                }
                out
            }
        }
    }
}

const SCHEMA: [&str; 8] = [
    "CREATE TABLE IF NOT EXISTS history_raw (series VARCHAR(64) NOT NULL, t BIGINT NOT NULL, v DOUBLE PRECISION, PRIMARY KEY (series, t))",
    "CREATE TABLE IF NOT EXISTS history_aggregate (series VARCHAR(64) NOT NULL, bucket BIGINT NOT NULL, vmin DOUBLE PRECISION, vavg DOUBLE PRECISION, vmax DOUBLE PRECISION, n BIGINT NOT NULL, PRIMARY KEY (series, bucket))",
    "CREATE TABLE IF NOT EXISTS history_meta (name VARCHAR(64) NOT NULL PRIMARY KEY, amount BIGINT NOT NULL)",
    // one row per value a setting held: first read (`since`) and last read (`seen`) of that value
    "CREATE TABLE IF NOT EXISTS settings_history (unit VARCHAR(16) NOT NULL, datapoint BIGINT NOT NULL, since BIGINT NOT NULL, seen BIGINT NOT NULL, reading VARCHAR(255) NOT NULL, PRIMARY KEY (unit, datapoint, since))",
    // a change through this tool has a user and `changed_after` empty; one seen by the recorder
    // happened between `changed_after` and `changed_at`
    // a change of a setting of this service has the part `service` or `energy` and datapoint 0;
    // `migrate` adds `username_encoding`, `actor_identity` and `items`, the changed settings of one save
    "CREATE TABLE IF NOT EXISTS change_log (change_id VARCHAR(64) NOT NULL PRIMARY KEY, unit VARCHAR(16) NOT NULL, datapoint BIGINT NOT NULL, setting VARCHAR(64), changed_after BIGINT, changed_at BIGINT NOT NULL, old_reading VARCHAR(255), new_reading VARCHAR(255) NOT NULL, origin VARCHAR(16) NOT NULL, username VARCHAR(255), outcome VARCHAR(16), requested_reading VARCHAR(255))",
    // the values of the settings dialog; they take precedence over the variables
    "CREATE TABLE IF NOT EXISTS operating_settings (name VARCHAR(64) NOT NULL PRIMARY KEY, setting_value VARCHAR(255) NOT NULL, changed_at BIGINT NOT NULL, username VARCHAR(255) NOT NULL)",
    // the SmartGuard login the recorder reads with; one row, the password encrypted with the key of the data volume
    "CREATE TABLE IF NOT EXISTS recorder_login (slot VARCHAR(16) NOT NULL PRIMARY KEY, username VARCHAR(1600) NOT NULL, sealed_password VARCHAR(1024) NOT NULL, changed_at BIGINT NOT NULL)",
    // the recorder interval and keepalive the raw samples from `since` on were stored with
    "CREATE TABLE IF NOT EXISTS recorder_timing (since BIGINT NOT NULL PRIMARY KEY, interval_seconds BIGINT NOT NULL, keepalive_seconds BIGINT NOT NULL)",
];

/// The place of `history_meta` in `SCHEMA`; the version check reads it before anything else is created.
const HISTORY_META: usize = 2;

/// The columns `migrate` adds to `change_log` after its first version, in the order of their kinds there.
pub const CHANGE_LOG_ADDED_COLUMNS: [&str; 3] = ["username_encoding", "actor_identity", "items"];

/// Every `CREATE TABLE` statement of the schema; the export checks its column list against them.
pub fn create_statements() -> Vec<&'static str> {
    SCHEMA.iter().chain(energy_store::SCHEMA.iter()).copied().chain([view_store::SCHEMA]).collect()
}

/// The only row of `recorder_login`.
const LOGIN_SLOT: &str = "recorder";

/// The setting name of the change log entries for the recorder login.
pub const RECORDER_LOGIN_SETTING: &str = "recorder_login";

/// The setting name of the password of the recorder login; the change log says only that it changed.
pub const RECORDER_PASSWORD_SETTING: &str = "recorder_password";

/// The part of the change log entries for the operating settings and the recorder login.
pub const SERVICE_UNIT: &str = "service";

/// The part of the entries of one save of the settings page: the operating settings, the energy
/// settings and the view of the user together.
pub const SETTINGS_UNIT: &str = "settings";

/// Where a change came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    /// Written through this tool, by the named user.
    Tool,
    /// Seen by the recorder: another app, the panel of the device or the device itself.
    Outside,
}

impl Origin {
    pub fn code(self) -> &'static str {
        match self {
            Origin::Tool => "tool",
            Origin::Outside => "outside",
        }
    }

    pub fn parse(code: &str) -> Option<Origin> {
        match code {
            "tool" => Some(Origin::Tool),
            "outside" => Some(Origin::Outside),
            _ => None,
        }
    }
}

/// The actor of a change seen by the recorder: nobody signed in to this tool made it.
pub const EXTERNAL_ACTOR: &str = "<external>";

/// Whether a change concerns the heat pump or a setting this service keeps for itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    /// A datapoint of the SmartGuard.
    Device,
    /// An operating setting, the recorder login or an energy setting; none reaches the device.
    Local,
}

impl Scope {
    /// The parts of the change log that hold the settings of this service.
    pub const LOCAL_UNITS: [&'static str; 3] = [SERVICE_UNIT, ENERGY_UNIT, SETTINGS_UNIT];

    pub fn of(unit: &str) -> Scope {
        if Scope::LOCAL_UNITS.contains(&unit) { Scope::Local } else { Scope::Device }
    }

    pub fn parse(code: &str) -> Option<Scope> {
        match code {
            "device" => Some(Scope::Device),
            "local" => Some(Scope::Local),
            _ => None,
        }
    }

    fn sql_condition(self) -> String {
        let operator = match self {
            Scope::Local => "IN",
            Scope::Device => "NOT IN",
        };
        let parameters = vec!["?"; Self::LOCAL_UNITS.len()].join(", ");
        format!("unit {operator} ({parameters})")
    }
}

/// How the user of a change signed in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SignIn {
    /// With a SmartGuard login.
    Device,
    /// Through OpenID Connect; the entry names the subject of the provider.
    Oidc,
}

/// Who changes something through this tool: the name the interface shows, and the identity of
/// the sign-in (`device:<SmartGuard username>` or `oidc:<subject>`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Actor {
    pub name: String,
    pub identity: String,
}

impl Actor {
    pub fn of(active: &crate::session::Active) -> Actor {
        Actor { name: active.user.clone(), identity: active.identity.clone() }
    }

    /// A user signed in with the SmartGuard login `username`.
    pub fn device(username: &str) -> Actor {
        Actor { name: username.to_owned(), identity: crate::session::device_identity(username) }
    }

    /// How the actor signed in, and the subject of an OpenID Connect sign-in.
    fn sign_in(identity: &str) -> (Option<SignIn>, Option<String>) {
        if let Some(subject) = identity.strip_prefix(crate::session::OIDC_IDENTITY) {
            (Some(SignIn::Oidc), Some(subject.to_owned()))
        } else if identity.starts_with(crate::session::DEVICE_IDENTITY) {
            (Some(SignIn::Device), None)
        } else {
            (None, None)
        }
    }
}

/// One changed setting of a save: where it belongs (`service`, `energy` or `view`), its name, its
/// complete old and new value, or for a password or token only that it changed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SettingItem {
    pub part: String,
    pub setting: String,
    pub old: Option<Value>,
    pub new: Option<Value>,
    /// The values are never stored; the change log says «changed».
    #[serde(default)]
    pub secret: bool,
}

impl SettingItem {
    pub fn value(part: &str, setting: &str, old: Option<Value>, new: Option<Value>) -> SettingItem {
        SettingItem { part: part.to_owned(), setting: setting.to_owned(), old, new, secret: false }
    }

    /// A password or token that changed; neither value reaches the change log.
    pub fn secret(part: &str, setting: &str) -> SettingItem {
        SettingItem { part: part.to_owned(), setting: setting.to_owned(), old: None, new: None, secret: true }
    }
}

/// The part of the items of the display level and the overview of the user.
pub const VIEW_PART: &str = "view";

/// Replaces every item with the overview arrangement of a user by the mark that it changed, so
/// another user never reads it; says whether an item was replaced.
pub fn hide_layouts<'a>(items: impl IntoIterator<Item = &'a mut SettingItem>) -> bool {
    let mut hidden = false;
    for item in items.into_iter().filter(|i| i.part == VIEW_PART && i.setting == "layout") {
        *item = SettingItem::secret(VIEW_PART, "layout");
        hidden = true;
    }
    hidden
}

/// The view of the user a save of the settings page stores.
pub struct ViewSave<'a> {
    pub level: &'a str,
    /// The changes of the overview as JSON text.
    pub layout: &'a str,
}

/// One save of the settings page: what changes, and the items of its entry in the change log.
#[derive(Default)]
pub struct LocalSave<'a> {
    /// The values of the settings dialog to store, or to remove with `None`.
    pub operating: Vec<(String, Option<String>)>,
    pub energy: Option<&'a crate::energy::EnergySettings>,
    pub view: Option<ViewSave<'a>>,
    pub items: Vec<SettingItem>,
}

/// What the read-back after a write through this tool showed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WriteOutcome {
    /// The device reports the written value.
    Confirmed,
    /// The device reports another value, for example a rounded one; the log holds that value.
    Differs,
    /// The read-back failed; the log holds the value that was sent.
    ReadbackFailed,
}

impl WriteOutcome {
    fn code(self) -> &'static str {
        match self {
            WriteOutcome::Confirmed => "confirmed",
            WriteOutcome::Differs => "differs",
            WriteOutcome::ReadbackFailed => "readback_failed",
        }
    }

    fn parse(code: &str) -> Option<WriteOutcome> {
        match code {
            "confirmed" => Some(WriteOutcome::Confirmed),
            "differs" => Some(WriteOutcome::Differs),
            "readback_failed" => Some(WriteOutcome::ReadbackFailed),
            _ => None,
        }
    }
}

/// One entry of the change log.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Change {
    pub unit: String,
    pub datapoint: u32,
    /// The heat pump or a setting of this service, after the part.
    pub scope: Scope,
    /// The setting of an entry of the part `service` or `energy` written before one save made one
    /// entry, and the recorder login.
    pub setting: Option<String>,
    /// The last read with the old value, for a change seen by the recorder.
    pub after: Option<i64>,
    pub at: i64,
    pub old: Option<Value>,
    pub new: Value,
    pub origin: Origin,
    /// The user of a change through this tool.
    pub username: Option<String>,
    /// The user of a change through this tool, `<external>` for a change seen by the recorder.
    pub actor: String,
    /// How the user signed in; `None` for a change seen by the recorder and for an entry written
    /// before the sign-in was recorded.
    pub sign_in: Option<SignIn>,
    /// The subject of the provider, for a user who signed in through OpenID Connect.
    pub subject: Option<String>,
    /// The read-back of a write through this tool.
    pub outcome: Option<WriteOutcome>,
    /// The value sent, where the read-back did not confirm it.
    pub requested: Option<Value>,
    /// Every setting one save of this service changed.
    pub items: Option<Vec<SettingItem>>,
    /// The identity of the sign-in, as stored.
    #[serde(skip)]
    pub identity: Option<String>,
}

impl Change {
    /// A change through this tool by `actor` at `at`, without values.
    fn by(actor: &Actor, unit: &str, datapoint: u32, at: i64) -> Change {
        let (sign_in, subject) = Actor::sign_in(&actor.identity);
        Change {
            unit: unit.to_owned(),
            datapoint,
            scope: Scope::of(unit),
            setting: None,
            after: None,
            at,
            old: None,
            new: Value::Null,
            origin: Origin::Tool,
            username: Some(actor.name.clone()),
            actor: actor.name.clone(),
            sign_in,
            subject,
            outcome: None,
            requested: None,
            items: None,
            identity: Some(actor.identity.clone()),
        }
    }

    /// A save of settings of this service: one entry with every changed setting.
    fn saved(actor: &Actor, unit: &str, setting: Option<&str>, at: i64, items: Vec<SettingItem>) -> Change {
        Change { setting: setting.map(str::to_owned), items: Some(items), ..Change::by(actor, unit, 0, at) }
    }
}

/// The columns of a change log row, in the order `change_of_row` reads them.
const CHANGE_COLUMNS: &str =
    "unit, datapoint, setting, changed_after, changed_at, old_reading, new_reading, origin, username, outcome, requested_reading, username_encoding, actor_identity, items";

fn change_of_row(r: &sqlx::any::AnyRow) -> Result<Change, sqlx::Error> {
    let unit: String = r.try_get(0)?;
    let origin = Origin::parse(&r.try_get::<String, _>(7)?).unwrap_or(Origin::Outside);
    let encoding: Option<String> = r.try_get(11)?;
    let username = r.try_get::<Option<String>, _>(8)?.map(|stored| decode_actor(&stored, encoding.as_deref()));
    let identity = r.try_get::<Option<String>, _>(12)?.map(|stored| decode_actor(&stored, Some(ACTOR_JSON)));
    let (sign_in, subject) = identity.as_deref().map(Actor::sign_in).unwrap_or_default();
    // a list that no longer reads counts as none; the entry keeps its other values
    let items = r.try_get::<Option<String>, _>(13)?.and_then(|text| serde_json::from_str(&text).ok());
    Ok(Change {
        scope: Scope::of(&unit),
        unit,
        datapoint: u32::try_from(r.try_get::<i64, _>(1)?).unwrap_or_default(),
        setting: r.try_get(2)?,
        after: r.try_get(3)?,
        at: r.try_get(4)?,
        old: r.try_get::<Option<String>, _>(5)?.as_deref().map(reading_value),
        new: reading_value(&r.try_get::<String, _>(6)?),
        origin,
        // a change through this tool without a stored user stays a change of this tool
        actor: match (origin, &username) {
            (Origin::Tool, user) => user.clone().unwrap_or_default(),
            (Origin::Outside, _) => EXTERNAL_ACTOR.to_owned(),
        },
        username,
        sign_in,
        subject,
        outcome: r.try_get::<Option<String>, _>(9)?.as_deref().and_then(WriteOutcome::parse),
        requested: r.try_get::<Option<String>, _>(10)?.as_deref().map(reading_value),
        items,
        identity,
    })
}

/// A part and datapoint the change log holds entries for.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct ChangeKey {
    pub unit: String,
    pub datapoint: u32,
}

/// Which entries of the change log a page lists; every filter left `None` lets all pass.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChangeFilter {
    pub unit: Option<String>,
    pub datapoint: Option<u32>,
    pub scope: Option<Scope>,
    pub origin: Option<Origin>,
}

/// A value bound to a placeholder of a filter.
enum Bound {
    Text(String),
    Number(i64),
}

/// Two readings of a setting are the same value: equal booleans, or numbers within 1e-6.
pub fn same_reading(a: &Value, b: &Value) -> bool {
    match (a.as_f64(), b.as_f64()) {
        (Some(x), Some(y)) => (x - y).abs() < 1e-6,
        _ => a == b,
    }
}

/// The key of a change log entry: the microseconds of its insertion, zero-padded so the text
/// sorts like the number, then random digits; two entries of one second keep their order.
fn change_key() -> String {
    let micros = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_micros()).unwrap_or_default();
    format!("{micros:020}-{}", &crate::session::random_token()[..16])
}

/// The value of `change_log.username_encoding` of a row whose user is stored as JSON text. A
/// row without it (every row written before the column existed) holds the name exactly as stored.
pub const ACTOR_JSON: &str = "json";

/// The user of a new change log row: JSON text, so a NUL character, which a PostgreSQL text
/// column refuses, and every other character is stored reversibly.
fn encode_actor(name: &str) -> String {
    Value::String(name.to_owned()).to_string()
}

/// The user of a row as its `username_encoding` says.
pub fn decode_actor(stored: &str, encoding: Option<&str>) -> String {
    match encoding {
        Some(ACTOR_JSON) => serde_json::from_str::<String>(stored).unwrap_or_else(|_| stored.to_owned()),
        _ => stored.to_owned(),
    }
}

fn reading_text(value: &Value) -> String {
    value.to_string()
}

fn reading_value(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or_else(|_| Value::String(text.to_owned()))
}

/// The newest stored sample of a series: time and value.
type Stored = (i64, Option<f64>);

pub struct Store {
    pool: AnyPool,
    dialect: Dialect,
    /// Held from reading or writing a setting until its change is stored, so a write through this
    /// tool and a read of the recorder never interleave and no change is logged twice.
    pub settings_lock: tokio::sync::Mutex<()>,
    /// Held by a save of the settings of this service from reading the values in effect until the
    /// new ones are stored, apart from `settings_lock`, so no save waits for the SmartGuard.
    pub local_lock: tokio::sync::Mutex<()>,
    pub energy: EnergyState,
    /// The newest stored sample of every series, read from the database at the start, so the
    /// recorder compares each reading without a query.
    last: std::sync::Mutex<HashMap<String, Stored>>,
    /// The time of the last round of `insert_changed`, for the spacing of the rounds.
    last_round: std::sync::Mutex<Option<i64>>,
    /// The rows of `recorder_timing`, read at the start.
    timings: std::sync::Mutex<Vec<(i64, Timing)>>,
    /// A new timing is recorded and the next round stores every series, so each has a sample of it.
    store_all: std::sync::atomic::AtomicBool,
}

/// A statement of this module with the placeholders of the store's dialect.
macro_rules! statement {
    ($store:expr, $sql:expr) => {
        sqlx::query(sqlx::AssertSqlSafe($store.dialect.sql(&$sql)))
    };
}

mod energy_store;
pub use energy_store::{ENERGY_CALCULATION, ENERGY_UNIT, EnergyState, RawDeletion};
mod view_store;
pub use view_store::{UserView, user_key};

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Resolution {
    Raw,
    Aggregate,
}

/// One point: time in seconds; `v` the value or average; `min` and `max` for aggregates.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Point {
    pub t: i64,
    pub v: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct History {
    pub resolution: Resolution,
    pub series: BTreeMap<String, Vec<Point>>,
    /// Series with uncovered intervals in a request for complete intervals, before thinning.
    pub incomplete: std::collections::BTreeSet<String>,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum QuarterData { Energy, Chart, WholeIntervals, CircuitStateIntervals }

fn average(group: &[Point]) -> Point {
    let n = group.len() as f64;
    Point {
        t: (group.iter().map(|p| i128::from(p.t)).sum::<i128>() / group.len() as i128) as i64,
        v: Some(group.iter().filter_map(|p| p.v).sum::<f64>() / n),
        min: group.iter().filter_map(|p| p.min.or(p.v)).reduce(f64::min),
        max: group.iter().filter_map(|p| p.max.or(p.v)).reduce(f64::max),
    }
}

/// Reduces only contiguous numeric runs. Even a budget smaller than the number of runs
/// cannot connect across an outage: select whole runs and keep real separators between them.
pub fn thin(points: Vec<Point>, max: usize) -> Vec<Point> {
    if points.len() <= max || max == 0 {
        return points;
    }
    let runs: Vec<_> = points.chunk_by(|a, b| a.v.is_some() == b.v.is_some()).collect();
    let mut out = Vec::with_capacity(max);
    if runs.len() > max {
        let values: Vec<_> = runs.iter().enumerate().filter(|(_, r)| r[0].v.is_some()).collect();
        let keep = usize::min(values.len(), max.div_ceil(2));
        for i in 0..keep {
            let index = if keep == 1 { values.len() - 1 } else { i * (values.len() - 1) / (keep - 1) };
            let (run, values) = values[index];
            if i > 0 { out.push(runs[run - 1][0].clone()); }
            out.push(average(values));
        }
        return out;
    }
    let mut lo = 1;
    let mut hi = points.len();
    while lo < hi {
        let width = lo + (hi - lo) / 2;
        let needed: usize = runs.iter().map(|r| if r[0].v.is_some() { r.len().div_ceil(width) } else { 1 }).sum();
        if needed > max { lo = width + 1; } else { hi = width; }
    }
    for run in runs {
        if run[0].v.is_none() { out.push(run[0].clone()); } else { out.extend(run.chunks(lo).map(average)); }
    }
    out
}

impl Store {
    /// The connection pool, for the export, which reads one snapshot on a connection of its own.
    pub fn pool(&self) -> &AnyPool {
        &self.pool
    }

    pub fn dialect(&self) -> Dialect {
        self.dialect
    }

    /// Connects and creates or upgrades the schema.
    pub async fn connect(url: &str) -> Result<Store, StoreError> {
        let dialect = Dialect::of(url).map_err(|message| StoreError { message })?;
        sqlx::any::install_default_drivers();
        let pool = AnyPoolOptions::new()
            .max_connections(4)
            .acquire_timeout(Duration::from_secs(30))
            .connect(url)
            .await
            .map_err(|e| StoreError { message: format!("cannot be reached: {e}") })?;
        let store = Store {
            pool,
            dialect,
            settings_lock: tokio::sync::Mutex::new(()),
            local_lock: tokio::sync::Mutex::new(()),
            energy: EnergyState::default(),
            last: Default::default(),
            last_round: Default::default(),
            timings: Default::default(),
            store_all: Default::default(),
        };
        store.migrate().await?;
        store.open_energy().await?;
        store.open_views().await?;
        store.load_last().await?;
        Ok(store)
    }

    /// The timings the raw samples were stored with; `fallback` where none is recorded.
    pub fn timings(&self, fallback: Timing) -> Timings {
        Timings::new(self.timings.lock().expect("timings lock").clone(), fallback)
    }

    /// Records the timing in effect from `t` on, where it differs from the last one; the next round
    /// of `insert_changed` then stores every series. Samples stored before the first recorded timing
    /// were stored every round. The recorder calls it at its start, before the maintenance reads a
    /// sample, and with every round.
    pub async fn record_timing(&self, t: i64, timing: &Timing) -> Result<(), StoreError> {
        let (latest, empty) = {
            let timings = self.timings.lock().expect("timings lock");
            (timings.last().map(|p| p.1), timings.is_empty())
        };
        if latest == Some(*timing) {
            return Ok(());
        }
        let mut rows = Vec::new();
        if empty {
            if let Some(first) = self.first_sample().await?.filter(|first| *first < t) {
                rows.push((first, Timing { interval: timing.interval, keepalive: timing.interval }));
            }
        }
        rows.push((t, *timing));
        let mut tx = self.pool.begin().await?;
        for (since, timing) in &rows {
            statement!(self, "INSERT INTO recorder_timing (since, interval_seconds, keepalive_seconds) VALUES (?, ?, ?)")
                .bind(*since)
                .bind(timing.interval)
                .bind(timing.keepalive)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        self.timings.lock().expect("timings lock").extend(rows);
        self.store_all.store(true, std::sync::atomic::Ordering::SeqCst);
        Ok(())
    }

    /// Reads the newest stored sample of every series and the recorded timings into memory.
    async fn load_last(&self) -> Result<(), StoreError> {
        let rows = sqlx::query("SELECT since, interval_seconds, keepalive_seconds FROM recorder_timing ORDER BY since").fetch_all(&self.pool).await?;
        let timings = rows
            .iter()
            .map(|r| Ok((r.try_get(0)?, Timing { interval: r.try_get(1)?, keepalive: r.try_get(2)? })))
            .collect::<Result<Vec<_>, sqlx::Error>>()?;
        *self.timings.lock().expect("timings lock") = timings;
        let rows = sqlx::query(
            "SELECT r.series, r.t, r.v FROM history_raw r JOIN (SELECT series, MAX(t) AS t FROM history_raw GROUP BY series) m ON r.series = m.series AND r.t = m.t",
        )
        .fetch_all(&self.pool)
        .await?;
        let mut last = HashMap::with_capacity(rows.len());
        for r in &rows {
            last.insert(r.try_get::<String, _>(0)?, (r.try_get(1)?, r.try_get(2)?));
        }
        *self.last.lock().expect("last values lock") = last;
        Ok(())
    }

    async fn migrate(&self) -> Result<(), StoreError> {
        // the version table comes first: a database of a newer program is refused before any
        // other table or column is touched
        sqlx::query(SCHEMA[HISTORY_META]).execute(&self.pool).await?;
        let version = {
            let mut connection = self.pool.acquire().await?;
            self.meta(&mut *connection, "schema_version").await?
        };
        if let Some(v) = version {
            if v > SCHEMA_VERSION {
                return Err(StoreError { message: format!("schema version {v} is newer than this program ({SCHEMA_VERSION})") });
            }
        }
        for statement in SCHEMA {
            sqlx::query(statement).execute(&self.pool).await?;
        }
        // the login form accepts a user name of 256 bytes, and the change log keeps it as JSON
        // text, which escapes a control character to six: the columns for the user and the
        // readings take 256 * 6 + 2 characters
        let widen: [&str; 4] = match self.dialect {
            Dialect::MySql => [
                "ALTER TABLE recorder_login MODIFY username VARCHAR(1600) NOT NULL",
                "ALTER TABLE change_log MODIFY username VARCHAR(1600) NULL",
                "ALTER TABLE change_log MODIFY old_reading VARCHAR(1600) NULL",
                "ALTER TABLE change_log MODIFY new_reading VARCHAR(1600) NOT NULL",
            ],
            Dialect::Postgres => [
                "ALTER TABLE recorder_login ALTER COLUMN username TYPE VARCHAR(1600)",
                "ALTER TABLE change_log ALTER COLUMN username TYPE VARCHAR(1600)",
                "ALTER TABLE change_log ALTER COLUMN old_reading TYPE VARCHAR(1600)",
                "ALTER TABLE change_log ALTER COLUMN new_reading TYPE VARCHAR(1600)",
            ],
        };
        for statement in widen {
            sqlx::query(statement).execute(&self.pool).await?;
        }
        // columns of the change log added after its first version; the rows before them keep NULL:
        // how the user is stored (without a value the name exactly as stored), the identity of the
        // sign-in as JSON text, and the settings one save changed as a JSON list, complete
        let schema = match self.dialect {
            Dialect::MySql => "DATABASE()",
            Dialect::Postgres => "current_schema()",
        };
        let list = match self.dialect {
            Dialect::MySql => "MEDIUMTEXT NULL",
            Dialect::Postgres => "TEXT NULL",
        };
        let columns = CHANGE_LOG_ADDED_COLUMNS.into_iter().zip(["VARCHAR(8) NULL", "VARCHAR(1600) NULL", list])
            .map(|(column, kind)| ("change_log", column, kind))
            .chain([("history_aggregate", "coverage_runs", list)]);
        for (table, column, kind) in columns {
            let present: i64 = sqlx::query(AssertSqlSafe(format!(
                "SELECT COUNT(*) FROM information_schema.columns WHERE table_schema = {schema} AND table_name = '{table}' AND column_name = '{column}'"
            )))
            .fetch_one(&self.pool)
            .await?
            .try_get(0)?;
            if present == 0 {
                match sqlx::query(AssertSqlSafe(format!("ALTER TABLE {table} ADD COLUMN {column} {kind}"))).execute(&self.pool).await {
                    // Another instance can finish the same column after our catalog read.
                    Err(sqlx::Error::Database(e)) if matches!(e.code().as_deref(), Some("42S21" | "42701")) => {}
                    result => { result?; }
                }
            }
        }
        let mut tx = self.pool.begin().await?;
        match version {
            None => {
                self.set_meta(&mut *tx,"schema_version", SCHEMA_VERSION, false).await?;
                self.set_meta(&mut *tx,"aggregated_until", 0, false).await?;
            }
            // the new tables of a newer version exist through CREATE TABLE IF NOT EXISTS above
            Some(v) if v < SCHEMA_VERSION => self.set_meta(&mut *tx, "schema_version", SCHEMA_VERSION, true).await?,
            Some(_) => {}
        }
        tx.commit().await?;
        Ok(())
    }

    async fn meta(&self, connection: &mut AnyConnection, name: &str) -> Result<Option<i64>, StoreError> {
        let row = statement!(self,"SELECT amount FROM history_meta WHERE name = ?").bind(name.to_owned()).fetch_optional(connection).await?;
        Ok(row.map(|r| r.try_get::<i64, _>(0)).transpose()?)
    }

    async fn set_meta(&self, connection: &mut AnyConnection, name: &str, amount: i64, exists: bool) -> Result<(), StoreError> {
        let statement = if exists {
            "UPDATE history_meta SET amount = ? WHERE name = ?"
        } else {
            "INSERT INTO history_meta (amount, name) VALUES (?, ?)"
        };
        statement!(self,statement).bind(amount).bind(name.to_owned()).execute(connection).await?;
        Ok(())
    }

    /// Stores the samples of one round at `t`, all of them.
    pub async fn insert(&self, t: i64, samples: &[(String, Option<f64>)]) -> Result<(), StoreError> {
        if samples.is_empty() {
            return Ok(());
        }
        let mut tx = self.pool.begin().await?;
        for (series, value) in samples {
            statement!(self,"INSERT INTO history_raw (series, t, v) VALUES (?, ?, ?)")
                .bind(series.clone())
                .bind(t)
                .bind(*value)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        let mut last = self.last.lock().expect("last values lock");
        for (series, value) in samples {
            if last.get(series).is_none_or(|(at, _)| *at <= t) {
                last.insert(series.clone(), (t, *value));
            }
        }
        Ok(())
    }

    /// Stores the readings of one round at `t` that `Timing::stores` keeps: a changed value, a new
    /// series, or an unchanged value whose next reading would come later than the keepalive after
    /// its last stored sample. Where the timing changed, it is recorded and every reading is
    /// stored, so each series has a sample of the new timing; until that insert succeeds, every
    /// round stores every reading. Returns how many are stored.
    pub async fn insert_changed(&self, t: i64, readings: &[(String, Option<f64>)], timing: &Timing) -> Result<usize, StoreError> {
        self.record_timing(t, timing).await?;
        let spacing = self.last_round.lock().expect("last round lock").replace(t).map_or(timing.interval, |before| t - before);
        let all = self.store_all.load(std::sync::atomic::Ordering::SeqCst);
        let kept: Vec<(String, Option<f64>)> = if all {
            readings.to_vec()
        } else {
            let last = self.last.lock().expect("last values lock");
            readings.iter().filter(|(series, value)| timing.stores(last.get(series).copied(), t, *value, spacing)).cloned().collect()
        };
        self.insert(t, &kept).await?;
        if all {
            self.store_all.store(false, std::sync::atomic::Ordering::SeqCst);
        }
        Ok(kept.len())
    }

    /// The hourly maintenance: stores the energy of the samples the raw retention deletes, then
    /// aggregates, deletes and applies the aggregate retention; `None` keeps the data without limit.
    /// `timing` applies to samples stored before any recorded timing.
    pub async fn maintain(&self, now: i64, raw_retention: Option<Duration>, aggregate_retention: Option<Duration>, timing: Timing) -> Result<(), StoreError> {
        let deletion = match raw_retention {
            Some(retention) => self.prepare_raw_deletion(now, now.saturating_sub(seconds(retention)), timing).await,
            None => Ok(None),
        };
        self.finish_maintenance(now, deletion, aggregate_retention, timing).await
    }

    /// Aggregates every complete bucket not yet aggregated, deletes the raw samples `deletion`
    /// names and applies the aggregate retention, in one transaction. A bucket is complete once no
    /// sample in it may still hold on; the history computes the newer ones from the raw samples.
    /// Where preparing the deletion failed, no sample is deleted, the rest runs, and the error is
    /// returned. The energy lock of the deletion is released after the commit, so a recalculation
    /// never reads samples that leave while it works.
    pub async fn finish_maintenance(
        &self,
        now: i64,
        deletion: Result<Option<RawDeletion<'_>>, StoreError>,
        aggregate_retention: Option<Duration>,
        timing: Timing,
    ) -> Result<(), StoreError> {
        let (deletion, energy_error) = match deletion {
            Ok(deletion) => (deletion, None),
            Err(error) => (None, Some(error)),
        };
        let timings = self.timings(timing);
        let open = timings.open_from(now);
        let current = open - open.rem_euclid(BUCKET);
        let mut connection = self.pool.acquire().await?;
        if self.dialect == Dialect::MySql {
            // the readings are stored meanwhile: without gap locks the deletion does not hold them up
            sqlx::raw_sql("SET TRANSACTION ISOLATION LEVEL READ COMMITTED").execute(&mut *connection).await?;
        }
        let mut tx = sqlx::Connection::begin(&mut *connection).await?;
        let done = self.meta(&mut *tx,"aggregated_until").await?.unwrap_or(0);
        if current > done {
            self.aggregate(&mut *tx, done, current, now, &timings).await?;
            self.set_meta(&mut *tx,"aggregated_until", current, true).await?;
        }
        if let Some(deletion) = &deletion {
            statement!(self,"DELETE FROM history_raw WHERE t < ?").bind(deletion.before).execute(&mut *tx).await?;
        }
        if let Some(retention) = aggregate_retention {
            statement!(self,"DELETE FROM history_aggregate WHERE bucket < ?")
                .bind(now.saturating_sub(seconds(retention)))
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        drop(deletion);
        energy_error.map_or(Ok(()), Err)
    }

    /// Writes the 15-minute buckets of `[from, to)` of every series, one day at a time, with the
    /// values held into them; a stretch without samples is skipped up to the next sample.
    async fn aggregate(&self, connection: &mut AnyConnection, from: i64, to: i64, now: i64, timings: &Timings) -> Result<(), StoreError> {
        let hold = timings.longest_hold();
        let mut start = from;
        while start < to {
            let end = (start + AGGREGATE_CHUNK).min(to);
            let rows = statement!(self, "SELECT series, t, v FROM history_raw WHERE t >= ? AND t < ? ORDER BY series, t")
                .bind(start - hold)
                .bind(end + hold)
                .fetch_all(&mut *connection)
                .await?;
            if rows.is_empty() {
                let next = statement!(self, "SELECT MIN(t) FROM history_raw WHERE t >= ?").bind(end + hold).fetch_one(&mut *connection).await?;
                match next.try_get::<Option<i64>, _>(0)? {
                    Some(next) => start = end.max(next - next.rem_euclid(BUCKET)),
                    None => break,
                }
                continue;
            }
            let mut samples: BTreeMap<String, Vec<(i64, Option<f64>)>> = BTreeMap::new();
            for r in &rows {
                samples.entry(r.try_get(0)?).or_default().push((r.try_get(1)?, r.try_get(2)?));
            }
            for (series, list) in &samples {
                for b in buckets(list, timings, BUCKET, start, end, now) {
                    let coverage = if b.runs.len() == 1 && b.runs[0].start == b.bucket && b.runs[0].end == b.bucket + BUCKET {
                        "[]".to_owned()
                    } else {
                        serde_json::to_string(&b.runs).map_err(|e| StoreError { message: format!("cannot encode aggregate coverage: {e}") })?
                    };
                    statement!(self, "INSERT INTO history_aggregate (series, bucket, vmin, vavg, vmax, n, coverage_runs) VALUES (?, ?, ?, ?, ?, ?, ?)")
                        .bind(series.clone())
                        .bind(b.bucket)
                        .bind(b.min)
                        .bind(b.avg)
                        .bind(b.max)
                        .bind(b.n)
                        .bind(coverage)
                        .execute(&mut *connection)
                        .await?;
                }
            }
            start = end;
        }
        Ok(())
    }

    /// The stored samples of one series within `[from, to)`.
    async fn series_samples(&self, connection: &mut AnyConnection, key: &str, from: i64, to: i64) -> Result<Vec<(i64, Option<f64>)>, StoreError> {
        let rows = statement!(self, "SELECT t, v FROM history_raw WHERE series = ? AND t >= ? AND t < ? ORDER BY t")
            .bind(key.to_owned())
            .bind(from)
            .bind(to)
            .fetch_all(connection)
            .await?;
        Ok(rows.iter().map(|r| Ok((r.try_get(0)?, r.try_get(1)?))).collect::<Result<Vec<_>, sqlx::Error>>()?)
    }

    async fn circuit_samples(&self, key: &str, from: i64, to: i64, limit: usize) -> Result<(Vec<(i64, Option<f64>)>, i64), StoreError> {
        let mut connection = self.pool.acquire().await?;
        let before = statement!(self, "SELECT t, v FROM history_raw WHERE series = ? AND t < ? ORDER BY t DESC LIMIT 1")
            .bind(key.to_owned()).bind(from).fetch_optional(&mut *connection).await?;
        let rows = statement!(self, "SELECT t, v FROM history_raw WHERE series = ? AND t >= ? AND t < ? ORDER BY t LIMIT ?")
            .bind(key.to_owned()).bind(from).bind(to)
            .bind(i64::try_from(limit).unwrap_or(i64::MAX).saturating_add(1))
            .fetch_all(&mut *connection).await?;
        let end = rows.get(limit).map(|row| row.try_get::<i64, _>(0)).transpose()?;
        let after = if end.is_none() {
            statement!(self, "SELECT t, v FROM history_raw WHERE series = ? AND t >= ? ORDER BY t LIMIT 1")
                .bind(key.to_owned()).bind(to).fetch_optional(&mut *connection).await?
        } else { None };
        let samples = before.into_iter().chain(rows).chain(after)
            .map(|row| Ok((row.try_get(0)?, row.try_get(1)?))).collect::<Result<_, sqlx::Error>>()?;
        Ok((samples, end.unwrap_or(to)))
    }

    /// The history of the series between `from` and `to`, at most `max_points` per series. Raw
    /// points and the buckets since the last aggregation show the stored values as they hold;
    /// `timing` applies to samples stored before any recorded timing.
    #[allow(clippy::too_many_arguments)]
    pub async fn history(
        &self,
        series: &[String],
        from: i64,
        to: i64,
        now: i64,
        raw_retention: Option<Duration>,
        max_points: usize,
        timing: &Timing,
    ) -> Result<History, StoreError> {
        self.history_in_window(series, from, to, now, raw_retention, max_points, timing, false).await
    }

    /// Whole intervals uses an exclusive end. Filter before reducing the number of points so
    /// neither a neighbouring quarter nor an overlapping historical run colours the report.
    #[allow(clippy::too_many_arguments)]
    pub async fn history_in_window(
        &self, series: &[String], from: i64, to: i64, now: i64, raw_retention: Option<Duration>,
        max_points: usize, timing: &Timing, whole_intervals: bool,
    ) -> Result<History, StoreError> {
        let raw = raw_history(from, to, now, raw_retention);
        self.read_history(series, from, to, now, max_points, timing, raw, whole_intervals, false).await
    }

    /// Return an unaveraged page of one circuit's states and the next timestamp to request.
    /// Use raw readings where they survive and split complete aggregate quarters between pages.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn circuit_history_page(
        &self, key: &str, cursor: i64, to: i64, now: i64, max_points: usize, timing: &Timing,
    ) -> Result<(History, Option<i64>), StoreError> {
        let raw_from = {
            let mut connection = self.pool.acquire().await?;
            statement!(self, "SELECT t FROM history_raw WHERE series = ? ORDER BY t LIMIT 1")
                .bind(key.to_owned()).fetch_optional(&mut *connection).await?
                .map(|row| row.try_get::<i64, _>(0)).transpose()?
                .map(|at| at - at.rem_euclid(BUCKET))
        };
        let raw = raw_from.is_some_and(|first| first <= cursor);
        let boundary = cursor.saturating_add(CIRCUIT_PAGE_SECONDS);
        let bound = to.min(boundary - boundary.rem_euclid(BUCKET))
            .min(raw_from.filter(|&first| first > cursor).unwrap_or(to));
        let (mut history, end) = if raw {
            let (samples, end) = self.circuit_samples(key, cursor, bound, max_points).await?;
            let points = circuit_state_changes(&samples, &self.timings(*timing), cursor, end, now);
            let incomplete = points.iter().any(|point| point.v.is_none()).then(|| key.to_owned()).into_iter().collect();
            (History { resolution: Resolution::Raw, series: [(key.to_owned(), points)].into(), incomplete }, end)
        } else {
            (self.read_history(&[key.to_owned()], cursor, bound, now, max_points, timing, false, true, true).await?, bound)
        };
        let points = history.series.get_mut(key).expect("requested circuit state series");
        let mut next = points.get(max_points).map(|point| point.t).or_else(|| (end < to).then_some(end));
        points.truncate(max_points);
        if next == Some(end) && end == bound && points.iter().all(|point| point.v.is_none()) {
            // Skip empty periods by using the first recorded sample or aggregate beyond this page.
            let mut connection = self.pool.acquire().await?;
            let sample = statement!(self, "SELECT t FROM history_raw WHERE series = ? AND t >= ? AND t < ? ORDER BY t LIMIT 1")
                .bind(key.to_owned()).bind(end).bind(to).fetch_optional(&mut *connection).await?
                .map(|row| row.try_get::<i64, _>(0)).transpose()?;
            let aggregate = if raw { None } else {
                statement!(self, "SELECT bucket FROM history_aggregate WHERE series = ? AND bucket >= ? AND bucket < ? ORDER BY bucket LIMIT 1")
                    .bind(key.to_owned()).bind(end).bind(to).fetch_optional(&mut *connection).await?
                    .map(|row| row.try_get::<i64, _>(0)).transpose()?
            };
            next = sample.into_iter().chain(aggregate).min().map(|at| at - at.rem_euclid(BUCKET));
        }
        Ok((history, next))
    }

    #[allow(clippy::too_many_arguments)]
    async fn read_history(
        &self, series: &[String], from: i64, to: i64, now: i64, max_points: usize, timing: &Timing,
        raw: bool, whole_intervals: bool, circuit_states: bool,
    ) -> Result<History, StoreError> {
        let timings = self.timings(*timing);
        let hold = timings.longest_hold();
        let mut connection = self.pool.acquire().await?;
        let aggregated_until = self.aggregated_until(&mut *connection).await?;
        let mut result = BTreeMap::new();
        let mut incomplete = std::collections::BTreeSet::new();
        for key in series {
            let mut points = if raw {
                let samples = self.series_samples(&mut *connection, key, from.saturating_sub(hold), to.saturating_add(hold + 1)).await?;
                let end = if whole_intervals { to.saturating_sub(1) } else { to };
                if whole_intervals && from < to {
                    // A series can begin late or expire in silence without an explicit null.
                    let mut covered_until = from;
                    for (i, (t, v)) in samples.iter().enumerate().take_while(|(_, (t, _))| *t < to) {
                        if v.is_none() { continue }
                        let until = timings.held_until(*t, samples.get(i + 1).map(|s| s.0), now);
                        if until <= from { continue }
                        if *t > covered_until { break }
                        covered_until = covered_until.max(until);
                    }
                    if covered_until < to { incomplete.insert(key.clone()); }
                }
                held_points(&samples, &timings, from, end, now).into_iter().map(|(t, v)| Point { t, v, min: None, max: None }).collect()
            } else {
                let mode = if circuit_states { QuarterData::CircuitStateIntervals }
                    else if whole_intervals { QuarterData::WholeIntervals } else { QuarterData::Chart };
                self.quarter_points(&mut *connection, key, from, to, now, aggregated_until, &timings, mode).await?
            };
            if whole_intervals && points.iter().any(|p| p.v.is_none()) { incomplete.insert(key.clone()); }
            if circuit_states && !raw {
                points.dedup_by(|next, previous| next.v == previous.v && next.min == previous.min && next.max == previous.max);
            }
            result.insert(key.clone(), if circuit_states { points } else { thin(points, max_points) });
        }
        Ok(History { resolution: if raw { Resolution::Raw } else { Resolution::Aggregate }, series: result, incomplete })
    }

    /// The quarters before the aggregation watermark come from storage, newer ones from raw samples.
    /// Charts receive a point per known covered run and a null between runs. Energy calculations
    /// use one time-weighted value per quarter, including those with multiple runs.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn quarter_points(
        &self,
        connection: &mut AnyConnection,
        key: &str,
        from: i64,
        to: i64,
        now: i64,
        aggregated_until: i64,
        timings: &Timings,
        mode: QuarterData,
    ) -> Result<Vec<Point>, StoreError> {
        let stored = statement!(self, "SELECT bucket, vavg, vmin, vmax, coverage_runs FROM history_aggregate WHERE series = ? AND bucket >= ? AND bucket <= ? AND bucket < ? ORDER BY bucket")
            .bind(key.to_owned())
            .bind(from.saturating_sub(BUCKET))
            .bind(to)
            .bind(aggregated_until)
            .fetch_all(&mut *connection)
            .await?;
        let mut points = Vec::new();
        let chart = mode != QuarterData::Energy;
        let whole = matches!(mode, QuarterData::WholeIntervals | QuarterData::CircuitStateIntervals);
        let mut last_end = whole.then_some(from);
        let mut add = |start: i64, end: i64, value: Option<f64>, min, max| {
            if whole && (start < from || end > to) { return }
            if chart && (value.is_some() || mode == QuarterData::CircuitStateIntervals)
                && let Some(t) = last_end.filter(|previous| *previous < start) {
                points.push(Point { t, v: None, min: None, max: None });
            }
            let t = if mode == QuarterData::CircuitStateIntervals { start } else { start + (end - start) / 2 };
            points.push(Point { t, v: value, min, max });
            last_end = value.map(|_| end);
        };
        let mut bucket = |start, value, min, max, runs: &[CoveredRun]| {
            // A legacy row knows only its quarter-hour statistics. A modern complete
            // bucket can use the same representation. Never split either into invented points.
            if !chart || runs.is_empty() {
                add(start, start + BUCKET, value, min, max);
            } else {
                for r in runs { add(r.start, r.end, Some(r.avg), Some(r.min), Some(r.max)); }
            }
        };
        for row in stored {
            let coverage: Option<String> = row.try_get(4)?;
            let runs = if chart && let Some(text) = coverage {
                serde_json::from_str::<Vec<CoveredRun>>(&text).map_err(|e| StoreError { message: format!("unreadable aggregate coverage for {key}: {e}") })?
            } else { Vec::new() };
            bucket(row.try_get::<i64, _>(0)?, row.try_get(1)?, row.try_get(2)?, row.try_get(3)?, &runs);
        }
        if mode != QuarterData::CircuitStateIntervals {
            let hold = timings.longest_hold();
            let recent_from = aggregated_until.max(if whole { from } else { from.saturating_sub(BUCKET) });
            let recent_to = if whole { to } else { to.saturating_add(1) };
            let samples = self.series_samples(&mut *connection, key, recent_from.saturating_sub(hold), to.saturating_add(hold + 1)).await?;
            for b in buckets(&samples, timings, BUCKET, recent_from, recent_to, now) {
                bucket(b.bucket, b.avg, b.min, b.max, &b.runs);
            }
        }
        if whole && let Some(t) = last_end.filter(|last| *last < to) {
            points.push(Point { t, v: None, min: None, max: None });
        }
        Ok(points)
    }

    /// The time up to which the aggregates are written.
    pub(crate) async fn aggregated_until(&self, connection: &mut AnyConnection) -> Result<i64, StoreError> {
        Ok(self.meta(connection, "aggregated_until").await?.unwrap_or(0))
    }

    /// The newest stored value of a setting: (since, seen, reading).
    async fn last_setting(&self, connection: &mut AnyConnection, unit: &str, datapoint: u32) -> Result<Option<(i64, i64, Value)>, StoreError> {
        let row = statement!(self, "SELECT since, seen, reading FROM settings_history WHERE unit = ? AND datapoint = ? ORDER BY since DESC LIMIT 1")
            .bind(unit.to_owned())
            .bind(i64::from(datapoint))
            .fetch_optional(connection)
            .await?;
        Ok(match row {
            Some(r) => Some((r.try_get(0)?, r.try_get(1)?, reading_value(&r.try_get::<String, _>(2)?))),
            None => None,
        })
    }

    async fn add_setting(&self, connection: &mut AnyConnection, unit: &str, datapoint: u32, since: i64, reading: &Value) -> Result<(), StoreError> {
        statement!(self, "INSERT INTO settings_history (unit, datapoint, since, seen, reading) VALUES (?, ?, ?, ?, ?)")
            .bind(unit.to_owned())
            .bind(i64::from(datapoint))
            .bind(since)
            .bind(since)
            .bind(reading_text(reading))
            .execute(connection)
            .await?;
        Ok(())
    }

    async fn add_change(&self, connection: &mut AnyConnection, change: &Change) -> Result<(), StoreError> {
        let items = change
            .items
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(|e| StoreError { message: format!("the changed settings cannot be written: {e}") })?;
        statement!(self, "INSERT INTO change_log (change_id, unit, datapoint, setting, changed_after, changed_at, old_reading, new_reading, origin, username, outcome, requested_reading, username_encoding, actor_identity, items) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)")
            .bind(change_key())
            .bind(change.unit.clone())
            .bind(i64::from(change.datapoint))
            .bind(change.setting.clone())
            .bind(change.after)
            .bind(change.at)
            .bind(change.old.as_ref().map(reading_text))
            .bind(reading_text(&change.new))
            .bind(change.origin.code().to_owned())
            .bind(change.username.as_deref().map(encode_actor))
            .bind(change.outcome.map(|o| o.code().to_owned()))
            .bind(change.requested.as_ref().map(reading_text))
            .bind(change.username.as_ref().map(|_| ACTOR_JSON.to_owned()))
            .bind(change.identity.as_deref().map(encode_actor))
            .bind(items)
            .execute(connection)
            .await?;
        Ok(())
    }

    /// A value the recorder read at `t`: the first read and every new value add a row of the
    /// settings history, a new value also an entry «outside this tool» in the change log; an
    /// unchanged value only moves the time of the last read. A read older than the newest stored
    /// value, which a write through this tool stored meanwhile, is dropped.
    pub async fn observe_setting(&self, t: i64, unit: &str, datapoint: u32, reading: &Value) -> Result<Option<Change>, StoreError> {
        let mut tx = self.pool.begin().await?;
        let change = match self.last_setting(&mut *tx, unit, datapoint).await? {
            None => {
                self.add_setting(&mut *tx, unit, datapoint, t, reading).await?;
                None
            }
            Some((since, _, _)) if since > t => None,
            Some((since, seen, old)) if same_reading(&old, reading) => {
                if t > seen {
                    statement!(self, "UPDATE settings_history SET seen = ? WHERE unit = ? AND datapoint = ? AND since = ?")
                        .bind(t)
                        .bind(unit.to_owned())
                        .bind(i64::from(datapoint))
                        .bind(since)
                        .execute(&mut *tx)
                        .await?;
                }
                None
            }
            Some((since, seen, old)) => {
                let at = t.max(since + 1);
                self.add_setting(&mut *tx, unit, datapoint, at, reading).await?;
                let change = Change {
                    unit: unit.to_owned(),
                    datapoint,
                    scope: Scope::of(unit),
                    setting: None,
                    after: Some(seen),
                    at,
                    old: Some(old),
                    new: reading.clone(),
                    origin: Origin::Outside,
                    username: None,
                    actor: EXTERNAL_ACTOR.to_owned(),
                    sign_in: None,
                    subject: None,
                    outcome: None,
                    requested: None,
                    items: None,
                    identity: None,
                };
                self.add_change(&mut *tx, &change).await?;
                Some(change)
            }
        };
        tx.commit().await?;
        Ok(change)
    }

    /// A write through this tool by `actor` at `t`: `value` is the value the read-back reported, or
    /// the value sent (`requested`) when the read-back failed. The value becomes the newest of the
    /// settings history, so the recorder does not log it again. A confirmed write of the value
    /// already stored is no change; an unconfirmed write is logged with its outcome in any case.
    #[allow(clippy::too_many_arguments)]
    pub async fn record_write(
        &self,
        t: i64,
        unit: &str,
        datapoint: u32,
        value: &Value,
        requested: &Value,
        actor: &Actor,
        outcome: WriteOutcome,
    ) -> Result<Option<Change>, StoreError> {
        let mut tx = self.pool.begin().await?;
        let last = self.last_setting(&mut *tx, unit, datapoint).await?;
        let change = match last {
            Some((since, seen, old)) if same_reading(&old, value) && outcome == WriteOutcome::Confirmed => {
                statement!(self, "UPDATE settings_history SET seen = ? WHERE unit = ? AND datapoint = ? AND since = ?")
                    .bind(t.max(seen))
                    .bind(unit.to_owned())
                    .bind(i64::from(datapoint))
                    .bind(since)
                    .execute(&mut *tx)
                    .await?;
                None
            }
            last => {
                let at = last.as_ref().map_or(t, |(since, _, _)| t.max(since + 1));
                // an unconfirmed write of the stored value leaves the history as it is
                if !last.as_ref().is_some_and(|(_, _, old)| same_reading(old, value)) {
                    self.add_setting(&mut *tx, unit, datapoint, at, value).await?;
                }
                let change = Change {
                    old: last.map(|(_, _, old)| old),
                    new: value.clone(),
                    outcome: Some(outcome),
                    requested: (outcome != WriteOutcome::Confirmed).then(|| requested.clone()),
                    ..Change::by(actor, unit, datapoint, at)
                };
                self.add_change(&mut *tx, &change).await?;
                Some(change)
            }
        };
        tx.commit().await?;
        Ok(change)
    }

    /// One page of the change log, newest first, of the entries the filter selects, with the
    /// number of matching entries.
    pub async fn changes(&self, filter: &ChangeFilter, page: i64) -> Result<(Vec<Change>, i64), StoreError> {
        let mut condition = String::from(" WHERE 1 = 1");
        let mut values: Vec<Bound> = Vec::new();
        if let Some(unit) = &filter.unit {
            condition.push_str(" AND unit = ?");
            values.push(Bound::Text(unit.clone()));
        }
        if let Some(datapoint) = filter.datapoint {
            condition.push_str(" AND datapoint = ?");
            values.push(Bound::Number(i64::from(datapoint)));
        }
        if let Some(scope) = filter.scope {
            condition.push_str(" AND ");
            condition.push_str(&scope.sql_condition());
            values.extend(Scope::LOCAL_UNITS.into_iter().map(|unit| Bound::Text(unit.to_owned())));
        }
        if let Some(origin) = filter.origin {
            condition.push_str(" AND origin = ?");
            values.push(Bound::Text(origin.code().to_owned()));
        }
        let mut connection = self.pool.acquire().await?;
        let mut count = statement!(self, format!("SELECT COUNT(*) FROM change_log{condition}"));
        let mut list = statement!(
            self,
            format!("SELECT {CHANGE_COLUMNS} FROM change_log{condition} ORDER BY changed_at DESC, change_id DESC LIMIT ? OFFSET ?")
        );
        for value in &values {
            (count, list) = match value {
                Bound::Text(text) => (count.bind(text.clone()), list.bind(text.clone())),
                Bound::Number(number) => (count.bind(*number), list.bind(*number)),
            };
        }
        let total: i64 = count.fetch_one(&mut *connection).await?.try_get(0)?;
        let rows = list.bind(CHANGES_PAGE).bind(page.max(0).saturating_mul(CHANGES_PAGE)).fetch_all(&mut *connection).await?;
        let entries = rows.iter().map(change_of_row).collect::<Result<Vec<_>, sqlx::Error>>()?;
        Ok((entries, total))
    }

    /// The datapoints and origins in the requested scope, independent of the other filters.
    pub async fn change_metadata(&self, scope: Option<Scope>) -> Result<(Vec<ChangeKey>, Vec<Origin>), StoreError> {
        let condition = scope.map_or_else(String::new, |scope| format!(" WHERE {}", scope.sql_condition()));
        let mut query = statement!(self, format!("SELECT DISTINCT unit, datapoint, origin FROM change_log{condition}"));
        if scope.is_some() {
            for unit in Scope::LOCAL_UNITS {
                query = query.bind(unit);
            }
        }
        let mut keys = BTreeSet::new();
        let mut origins = BTreeSet::new();
        for row in query.fetch_all(&self.pool).await? {
            keys.insert(ChangeKey { unit: row.try_get(0)?, datapoint: u32::try_from(row.try_get::<i64, _>(1)?).unwrap_or_default() });
            origins.insert(row.try_get::<String, _>(2)?);
        }
        Ok((keys.into_iter().collect(), origins.into_iter().filter_map(|origin| Origin::parse(&origin)).collect()))
    }

    /// The newest change of every datapoint of a part, in one query: the key of an entry starts
    /// with the time of its insertion, so the greatest key per datapoint is its newest entry.
    pub async fn latest_changes(&self, unit: &str) -> Result<Vec<Change>, StoreError> {
        let rows = statement!(
            self,
            format!(
                "SELECT {CHANGE_COLUMNS} FROM change_log WHERE change_id IN \
                 (SELECT MAX(change_id) FROM change_log WHERE unit = ? GROUP BY datapoint) ORDER BY datapoint"
            )
        )
        .bind(unit.to_owned())
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(change_of_row).collect::<Result<Vec<_>, sqlx::Error>>()?)
    }

    /// The values of the settings dialog, by the name of their variable.
    pub async fn dialog_values(&self) -> Result<BTreeMap<String, String>, StoreError> {
        let rows = sqlx::query("SELECT name, setting_value FROM operating_settings").fetch_all(&self.pool).await?;
        Ok(rows.iter().map(|r| Ok((r.try_get(0)?, r.try_get(1)?))).collect::<Result<BTreeMap<_, _>, sqlx::Error>>()?)
    }

    /// Stores one save of the settings page in one transaction: the values of the settings dialog
    /// (`None` removes a value, so the variable applies again), the energy settings, the view of the
    /// user, and one entry of the change log with every changed setting. Without a changed setting
    /// no entry is written. The energy settings are in effect once the transaction is committed.
    pub async fn save_settings(&self, t: i64, save: &LocalSave<'_>, actor: &Actor) -> Result<Option<Change>, StoreError> {
        let mut tx = self.pool.begin().await?;
        for (name, value) in &save.operating {
            statement!(self, "DELETE FROM operating_settings WHERE name = ?").bind(name.clone()).execute(&mut *tx).await?;
            if let Some(value) = value {
                statement!(self, "INSERT INTO operating_settings (name, setting_value, changed_at, username) VALUES (?, ?, ?, ?)")
                    .bind(name.clone())
                    .bind(value.clone())
                    .bind(t)
                    .bind(actor.name.clone())
                    .execute(&mut *tx)
                    .await?;
            }
        }
        if let Some(settings) = save.energy {
            self.write_energy_rows(&mut *tx, settings).await?;
        }
        if let Some(view) = &save.view {
            self.write_user_view(&mut *tx, t, &actor.identity, view.level, view.layout).await?;
        }
        let change = (!save.items.is_empty()).then(|| Change::saved(actor, SETTINGS_UNIT, None, t, save.items.clone()));
        if let Some(change) = &change {
            self.add_change(&mut *tx, change).await?;
        }
        tx.commit().await?;
        if let Some(settings) = save.energy {
            self.put_energy_in_effect(settings.clone());
        }
        Ok(change)
    }

    /// The stored login of the recorder: user name and encrypted password.
    pub async fn recorder_login(&self) -> Result<Option<(String, String)>, StoreError> {
        let row = statement!(self, "SELECT username, sealed_password FROM recorder_login WHERE slot = ?")
            .bind(LOGIN_SLOT.to_owned())
            .fetch_optional(&self.pool)
            .await?;
        let row = row.map(|r| Ok::<_, sqlx::Error>((r.try_get::<String, _>(0)?, r.try_get::<String, _>(1)?))).transpose()?;
        // the user name is stored as JSON text: PostgreSQL refuses a NUL character in a text column
        row.map(|(username, sealed)| {
            serde_json::from_str::<String>(&username)
                .map(|user| (user, sealed))
                .map_err(|e| StoreError { message: format!("the stored recorder login has no readable user name: {e}") })
        })
        .transpose()
    }

    /// Replaces the stored login of the recorder, or removes it with `None`, and logs one entry
    /// with the user names and, where a login is stored, that its password changed; no password
    /// reaches the change log.
    pub async fn set_recorder_login(&self, t: i64, old: Option<&str>, new: Option<(&str, &str)>, by: &Actor) -> Result<(), StoreError> {
        let mut tx = self.pool.begin().await?;
        statement!(self, "DELETE FROM recorder_login WHERE slot = ?").bind(LOGIN_SLOT.to_owned()).execute(&mut *tx).await?;
        if let Some((username, sealed)) = new {
            statement!(self, "INSERT INTO recorder_login (slot, username, sealed_password, changed_at) VALUES (?, ?, ?, ?)")
                .bind(LOGIN_SLOT.to_owned())
                .bind(Value::String(username.to_owned()).to_string())
                .bind(sealed.to_owned())
                .bind(t)
                .execute(&mut *tx)
                .await?;
        }
        let user = |name: Option<&str>| name.map(|n| Value::String(n.to_owned()));
        // a removal names the user that goes; a new or renewed login also a new password
        let mut items = vec![SettingItem::value(SERVICE_UNIT, RECORDER_LOGIN_SETTING, user(old), user(new.map(|(username, _)| username)))];
        if new.is_some() {
            items.push(SettingItem::secret(SERVICE_UNIT, RECORDER_PASSWORD_SETTING));
        }
        let change = Change::saved(by, SERVICE_UNIT, Some(RECORDER_LOGIN_SETTING), t, items);
        self.add_change(&mut *tx, &change).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Deletes settings history and change log entries older than the retention.
    pub async fn prune_changes(&self, now: i64, retention: Duration) -> Result<(), StoreError> {
        let before = now.saturating_sub(seconds(retention));
        let mut tx = self.pool.begin().await?;
        statement!(self, "DELETE FROM change_log WHERE changed_at < ?").bind(before).execute(&mut *tx).await?;
        statement!(self, "DELETE FROM settings_history WHERE seen < ?").bind(before).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Number of raw samples and aggregates, for tests and the system page.
    pub async fn counts(&self) -> Result<(i64, i64), StoreError> {
        let raw = sqlx::query("SELECT COUNT(*) FROM history_raw").fetch_one(&self.pool).await?;
        let aggregate = sqlx::query("SELECT COUNT(*) FROM history_aggregate").fetch_one(&self.pool).await?;
        Ok((raw.try_get(0)?, aggregate.try_get(0)?))
    }

    /// Removes every row; only the tests call it, on a database of their own.
    pub async fn clear(&self) -> Result<(), StoreError> {
        for statement in [
            "DELETE FROM history_raw",
            "DELETE FROM history_aggregate",
            "DELETE FROM settings_history",
            "DELETE FROM change_log",
            "DELETE FROM operating_settings",
            "DELETE FROM recorder_login",
            "DELETE FROM recorder_timing",
            "UPDATE history_meta SET amount = 0 WHERE name = 'aggregated_until'",
        ] {
            sqlx::query(statement).execute(&self.pool).await?;
        }
        self.last.lock().expect("last values lock").clear();
        *self.last_round.lock().expect("last round lock") = None;
        self.timings.lock().expect("timings lock").clear();
        self.store_all.store(false, std::sync::atomic::Ordering::SeqCst);
        self.clear_views().await?;
        self.clear_energy().await
    }
}

/// Why the last round of the recorder failed.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "source", rename_all = "snake_case")]
pub enum RecorderError {
    Device { error: DeviceError },
    Database { message: String },
}

/// What the recorder last did, for the system page.
#[derive(Clone, Debug, Default, Serialize)]
pub struct RecorderStatus {
    pub last_round: Option<i64>,
    /// The last time the recorder read every setting for the change log.
    pub last_settings_round: Option<i64>,
    pub last_maintenance: Option<i64>,
    pub last_error: Option<RecorderError>,
    pub series: Vec<String>,
}

pub fn read_secret(path: &Path) -> Result<String, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("the secret {} cannot be read: {e}", path.display()))?;
    let value = text.trim_end_matches(['\r', '\n']).to_owned();
    if value.is_empty() {
        return Err(format!("the secret {} is empty", path.display()));
    }
    Ok(value)
}

/// One sampling round: every series of every enabled unit, one value each, stored where it
/// changed or its keepalive is reached. The readings and failures go to the snapshot of the
/// metrics. Returns the number of values read.
pub async fn sample(state: &AppState, credentials: &Credentials, serial: u64, series: &[Series]) -> Result<usize, RecorderError> {
    let catalogue = Catalogue::embedded();
    let t = unix_now();
    let mut samples = Vec::with_capacity(series.len());
    let mut observed = BTreeMap::new();
    let mut live = BTreeMap::new();
    for s in series {
        let Some(dp) = catalogue.find(s.unit, s.id) else { continue };
        let observation = match state.device.get_value(credentials, &s.unit.datapoint_path(serial, s.id)).await {
            Ok(raw) => {
                let reading = interpret(dp, &raw);
                if matches!(reading, catalogue::Reading::Invalid { .. }) {
                    state.monitor.invalid_answer();
                } else if state.store.is_some() {
                    let shown = match &reading {
                        catalogue::Reading::Missing { .. } => catalogue::Reading::Missing { raw: serde_json::Value::Null },
                        reading => reading.clone(),
                    };
                    live.insert(s.key(), shown);
                }
                Observation::of(&reading)
            }
            Err(error @ (DeviceError::Unauthorized | DeviceError::Unreachable { .. } | DeviceError::Trust { .. } | DeviceError::Timeout { .. })) => {
                state.monitor.round_failed(&error);
                return Err(RecorderError::Device { error });
            }
            Err(error) => {
                state.monitor.read_failed(&error);
                if error == DeviceError::NotAvailable { Observation::Unavailable } else { Observation::Failed }
            }
        };
        samples.push((s.key(), observation.value()));
        observed.insert(*s, observation);
    }
    state.monitor.round_read(t, observed);
    if let Some(store) = &state.store {
        if let Err(error) = store.insert_changed(t, &samples, &state.operating().timing()).await {
            state.monitor.write_failed();
            return Err(RecorderError::Database { message: error.message });
        }
        state.monitor.written(t);
        state.live.send_replace(Some(Arc::new(crate::live::Update { serial, at: t, readings: live })));
    }
    Ok(samples.len())
}

/// The parts whose settings the recorder reads: the controller and every enabled part.
pub fn settings_units(enabled: &[Unit]) -> Vec<Unit> {
    let mut units = vec![Unit::Controller];
    units.extend(enabled.iter().copied().filter(|u| *u != Unit::Controller));
    units
}

/// One settings round: every writable datapoint of the parts, each read and stored while the
/// settings lock keeps writes through this tool out. Returns the number of changes seen.
pub async fn read_settings(state: &AppState, credentials: &Credentials, serial: u64, units: &[Unit]) -> Result<usize, RecorderError> {
    let Some(store) = &state.store else { return Ok(0) };
    let catalogue = Catalogue::embedded();
    let mut changes = 0;
    for unit in units {
        for dp in catalogue.datapoints_of(*unit).filter(|dp| dp.writable()) {
            let _guard = store.settings_lock.lock().await;
            let raw = match state.device.get_value(credentials, &unit.datapoint_path(serial, dp.id)).await {
                Ok(raw) => raw,
                Err(error @ (DeviceError::Unauthorized | DeviceError::Unreachable { .. } | DeviceError::Trust { .. } | DeviceError::Timeout { .. })) => {
                    return Err(RecorderError::Device { error });
                }
                Err(_) => continue,
            };
            // a missing or invalid answer is no value of the setting
            let catalogue::Reading::Value { value, .. } = interpret(dp, &raw) else { continue };
            let seen = store
                .observe_setting(unix_now(), &unit.key(), dp.id, &value)
                .await
                .map_err(|e| RecorderError::Database { message: e.message })?;
            changes += usize::from(seen.is_some());
        }
    }
    Ok(changes)
}

/// The hourly maintenance of the recorder: aggregation, the retentions, and before the raw
/// retention the energy of the samples it deletes.
pub async fn maintain(state: &AppState) {
    let Some(store) = &state.store else { return };
    let operating = state.operating();
    let mut result = store.maintain(unix_now(), operating.raw_retention, operating.aggregate_retention, operating.timing()).await;
    if let (Ok(()), Some(retention)) = (&result, operating.changes_retention) {
        result = store.prune_changes(unix_now(), retention).await;
    }
    let mut status = state.recorder_status.lock().expect("status lock");
    match result {
        Ok(()) => status.last_maintenance = Some(unix_now()),
        Err(error) => {
            tracing::error!(%error, "history maintenance failed");
            status.last_error = Some(RecorderError::Database { message: error.message });
        }
    }
}

/// Stores the energy of the quarter hours since the last run in a task of its own, so a long first
/// run over the whole history never delays a sampling round.
fn advance_energy(state: &Arc<AppState>) {
    let worker = state.clone();
    tokio::spawn(async move {
        let Some(store) = &worker.store else { return };
        if let Err(error) = store.advance_energy(unix_now(), worker.operating().timing()).await {
            tracing::error!(%error, "the energy of the last quarter hours cannot be stored");
            worker.recorder_status.lock().expect("status lock").last_error = Some(RecorderError::Database { message: error.message });
        }
    });
}

/// Starts the one-time upgrade after discovery has supplied the current circuit topology.
fn upgrade_energy(state: &Arc<AppState>) {
    let worker = state.clone();
    tokio::spawn(async move {
        let Some(store) = &worker.store else { return };
        match store.upgrade_energy(worker.operating().timing(), unix_now()).await {
            Ok(true) => tracing::info!(version = ENERGY_CALCULATION, "the stored energy is computed again with the current calculation"),
            Ok(false) => {}
            Err(error) => {
                tracing::error!(%error, "the stored energy cannot be computed again with the current calculation; the next start tries again");
                worker.recorder_status.lock().expect("status lock").last_error = Some(RecorderError::Database { message: error.message });
            }
        }
    });
}

fn unresolved_energy_topology(state: &Arc<AppState>, last_enabled: &[Unit]) {
    if let Some(store) = &state.store {
        let possible: Vec<Unit> = catalogue::FIXED_UNITS.into_iter().filter(|unit| unit.kind() == catalogue::UnitKind::Circuit)
            .chain(last_enabled.iter().copied().filter(|unit| unit.kind() == catalogue::UnitKind::HeatPump)).collect();
        store.note_energy_units(&possible);
    }
}

fn start_maintenance(state: &Arc<AppState>, maintained: &mut Option<tokio::time::Instant>, maintenance: &mut Option<tokio::task::JoinHandle<()>>) {
    if maintained.is_none_or(|at| at.elapsed() > MAINTENANCE_INTERVAL) && maintenance.as_ref().is_none_or(|job| job.is_finished()) {
        let worker = state.clone();
        *maintenance = Some(tokio::spawn(async move {
            maintain(&worker).await;
            advance_energy(&worker);
        }));
        *maintained = Some(tokio::time::Instant::now());
    }
}

/// Runs forever: maintains every hour, discovers the enabled units every hour, samples every
/// interval, and reads every setting every settings interval. The maintenance and the settings
/// round run beside the sampling, so neither delays a reading and the keepalive comes in time. It reads with the login in
/// `state.recorder_login`; without one, or while the SmartGuard refuses the stored one, it only
/// maintains the database and waits until a login is taken over.
pub async fn run(state: Arc<AppState>) {
    let mut plan: Option<(u64, Vec<Series>, tokio::time::Instant)> = None;
    let mut maintained: Option<tokio::time::Instant> = None;
    let mut maintenance: Option<tokio::task::JoinHandle<()>> = None;
    let mut settings_read: Option<tokio::time::Instant> = None;
    // a settings round under way; it answers whether it read every setting
    let mut settings_round: Option<tokio::task::JoinHandle<bool>> = None;
    let mut enabled: Vec<Unit> = Vec::new();
    let mut started: Option<tokio::time::Instant> = None;
    let mut energy_upgrade_started = false;
    // the timing in effect, and before it the one of the samples of an older version, is recorded
    // before the first maintenance reads a sample
    unresolved_energy_topology(&state, &enabled);
    if let Some(store) = &state.store {
        if let Err(error) = store.record_timing(unix_now(), &state.operating().timing()).await {
            tracing::error!(%error, "the timing of the recorder cannot be stored");
            state.recorder_status.lock().expect("status lock").last_error = Some(RecorderError::Database { message: error.message });
        }
    }
    loop {
        if state.recorder_credentials().is_none() {
            plan = None;
            started = None;
            state.monitor.forget_device();
            // the retentions do not need the login
            if maintained.is_none_or(|at| at.elapsed() > MAINTENANCE_INTERVAL) {
                maintain(&state).await;
                advance_energy(&state);
                maintained = Some(tokio::time::Instant::now());
            }
            tokio::select! {
                _ = state.recorder_wake.notified() => {}
                _ = tokio::time::sleep(MAINTENANCE_INTERVAL) => {}
            }
            continue;
        }
        // the interval in effect is read again on every round and whenever the dialog changes it
        while let Some(at) = started {
            let due = at + state.operating().recorder_interval;
            if tokio::time::Instant::now() >= due {
                break;
            }
            tokio::select! {
                _ = tokio::time::sleep_until(due) => break,
                _ = state.operating_changed.notified() => {}
            }
        }
        // the login may have been removed or renewed while the recorder waited
        let Some(credentials) = state.recorder_credentials() else { continue };
        started = Some(tokio::time::Instant::now());
        // a failed settings round is repeated with the next round
        if let Some(round) = settings_round.take_if(|r| r.is_finished()) {
            if !round.await.unwrap_or(false) {
                settings_read = None;
            }
        }
        if plan.as_ref().is_none_or(|(_, _, at)| at.elapsed() > MAINTENANCE_INTERVAL) {
            match discover_units(&state, &credentials).await {
                Ok(discovery) => {
                    enabled = discovery.enabled();
                    if let Some(store) = &state.store {
                        let units: Vec<Unit> = discovery.units.iter()
                            .filter(|unit| match unit.kind {
                                catalogue::UnitKind::Circuit => unit.config.as_ref().is_none_or(|config| config.enabled),
                                catalogue::UnitKind::HeatPump => unit.config.as_ref().is_some_and(|config| config.enabled),
                                _ => false,
                            })
                            .filter_map(|unit| Unit::parse(&unit.key)).collect();
                        store.note_energy_units(&units);
                    }
                    // Metrics add any required observations to the complete recording selection.
                    let series = if state.settings.metrics.is_some() {
                        monitored_series(Catalogue::embedded(), &enabled)
                    } else {
                        recorded_series(Catalogue::embedded(), &enabled)
                    };
                    state.recorder_status.lock().expect("status lock").series = series.iter().map(Series::key).collect();
                    plan = Some((discovery.serial, series, tokio::time::Instant::now()));
                }
                Err(error) => {
                    tracing::warn!(?error, "recorder cannot read the configuration of the SmartGuard");
                    state.monitor.round_failed(&error);
                    state.note_recorder_refusal(&credentials, &error);
                    state.recorder_status.lock().expect("status lock").last_error = Some(RecorderError::Device { error });
                    unresolved_energy_topology(&state, &enabled);
                    start_maintenance(&state, &mut maintained, &mut maintenance);
                    continue;
                }
            }
        }
        if !energy_upgrade_started {
            upgrade_energy(&state);
            energy_upgrade_started = true;
        }
        // Energy maintenance follows discovery; an existing maintenance is never started twice.
        start_maintenance(&state, &mut maintained, &mut maintenance);
        let (serial, series, _) = plan.as_ref().expect("plan exists after discovery");
        let result = sample(&state, &credentials, *serial, series).await;
        if result.is_ok()
            && state.store.is_some()
            && settings_round.is_none()
            && settings_read.is_none_or(|at| at.elapsed() >= state.operating().settings_interval)
        {
            let (worker, login, serial, units) = (state.clone(), credentials.clone(), *serial, settings_units(&enabled));
            settings_round = Some(tokio::spawn(async move {
                let result = read_settings(&worker, &login, serial, &units).await;
                let mut status = worker.recorder_status.lock().expect("status lock");
                match result {
                    Ok(_) => {
                        status.last_settings_round = Some(unix_now());
                        true
                    }
                    Err(error) => {
                        tracing::warn!(?error, "settings round failed");
                        status.last_error = Some(error);
                        false
                    }
                }
            }));
            settings_read = Some(tokio::time::Instant::now());
        }
        {
            let mut status = state.recorder_status.lock().expect("status lock");
            match &result {
                Ok(_) => {
                    status.last_round = Some(unix_now());
                    status.last_error = None;
                }
                Err(error) => status.last_error = Some(error.clone()),
            }
        }
        if let Err(error) = result {
            tracing::warn!(?error, "recorder round failed");
            if let RecorderError::Device { error } = &error {
                state.note_recorder_refusal(&credentials, error);
                plan = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn circuit_history_preserves_returns_to_a_state_and_expired_readings() {
        let samples = [(10, Some(1.)), (11, Some(2.)), (12, Some(1.)), (13, Some(1.)), (20, Some(2.))];
        let timings = Timings::single(Timing { interval: 1, keepalive: 2 });
        let points = circuit_state_changes(&samples, &timings, 9, 25, 30);
        assert_eq!(points.iter().map(|point| (point.t, point.v)).collect::<Vec<_>>(),
            [(9, None), (10, Some(1.)), (11, Some(2.)), (12, Some(1.)), (14, None), (20, Some(2.)), (21, None)]);
    }

    #[test]
    fn placeholders_per_dialect() {
        assert_eq!(Dialect::Postgres.sql("a = ? AND b = ?"), "a = $1 AND b = $2");
        assert_eq!(Dialect::MySql.sql("a = ? AND b = ?"), "a = ? AND b = ?");
        assert_eq!(Dialect::of("postgresql://x/y"), Ok(Dialect::Postgres));
        assert_eq!(Dialect::of("mariadb://x/y"), Ok(Dialect::MySql));
        assert!(Dialect::of("sqlite://x").is_err());
    }

    #[test]
    fn long_series_are_thinned() {
        let points: Vec<Point> = (0..2500).map(|i| Point { t: i, v: Some(i as f64), min: None, max: None }).collect();
        let thinned = thin(points, 1000);
        assert!(thinned.len() <= 1000, "{}", thinned.len());
        assert_eq!(thinned[0].min, Some(0.0));
        assert_eq!(thinned[0].max, Some(2.0));
        assert_eq!(thinned[0].v, Some(1.0));
        let short: Vec<Point> = (0..5).map(|i| Point { t: i, v: None, min: None, max: None }).collect();
        assert_eq!(thin(short.clone(), 1000), short);
    }

    #[test]
    fn a_small_plot_budget_keeps_separate_measurements_apart() {
        let points: Vec<_> = (0..101).map(|t| Point { t, v: (t % 2 == 0).then_some(t as f64), min: None, max: None }).collect();
        for budget in 1..=20 {
            let reduced = thin(points.clone(), budget);
            assert!(reduced.len() <= budget && !reduced.is_empty());
            assert!(reduced.windows(2).all(|pair| pair[0].v.is_some() != pair[1].v.is_some()));
            assert!(reduced.iter().all(|p| p.v == points[p.t as usize].v));
        }
    }

    #[test]
    fn secrets_lose_their_line_end() {
        let directory = std::env::temp_dir().join(format!("meiertobler-ui-secret-{}", crate::session::random_token()));
        std::fs::create_dir_all(&directory).unwrap();
        let file = directory.join("password");
        std::fs::write(&file, "pass word\n").unwrap();
        assert_eq!(read_secret(&file).unwrap(), "pass word");
        std::fs::write(&file, "\n").unwrap();
        assert!(read_secret(&file).is_err());
        std::fs::remove_dir_all(&directory).unwrap();
    }
}
