//! The history of the graph datapoints in PostgreSQL, MariaDB or MySQL: raw samples for the raw
//! retention, 15-minute aggregates (minimum, average, maximum) for the aggregate retention.
//! The SQL is the same for every server except the placeholder style.

use crate::app::{AppState, discover_units};
use crate::device::{Credentials, DeviceError};
use catalogue::graphs::{Series, recorded_series};
use catalogue::{Catalogue, Unit, interpret};
use serde::Serialize;
use serde_json::Value;
use sqlx::any::AnyPoolOptions;
use sqlx::{AnyConnection, AnyPool, AssertSqlSafe, Row};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Length of one aggregate bucket in seconds; written literally into the SQL below.
pub const BUCKET: i64 = 900;

/// Longest range served from raw samples; longer ranges come from the aggregates.
pub const RAW_RANGE: i64 = 2 * 86400;

/// Version of the schema that `migrate` creates; 2 adds the settings history and the change log.
pub const SCHEMA_VERSION: i64 = 2;

/// Entries of the change log per page.
pub const CHANGES_PAGE: i64 = 50;

/// How often the aggregation and the retentions run.
const MAINTENANCE_INTERVAL: Duration = Duration::from_secs(3600);

pub fn unix_now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or_default()
}

fn seconds(duration: Duration) -> i64 {
    i64::try_from(duration.as_secs()).unwrap_or(i64::MAX)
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
            _ => Err("DATABASE_URL must start with postgres://, postgresql://, mysql:// or mariadb://".into()),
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

const SCHEMA: [&str; 6] = [
    "CREATE TABLE IF NOT EXISTS history_raw (series VARCHAR(64) NOT NULL, t BIGINT NOT NULL, v DOUBLE PRECISION, PRIMARY KEY (series, t))",
    "CREATE TABLE IF NOT EXISTS history_aggregate (series VARCHAR(64) NOT NULL, bucket BIGINT NOT NULL, vmin DOUBLE PRECISION, vavg DOUBLE PRECISION, vmax DOUBLE PRECISION, n BIGINT NOT NULL, PRIMARY KEY (series, bucket))",
    "CREATE TABLE IF NOT EXISTS history_meta (name VARCHAR(64) NOT NULL PRIMARY KEY, amount BIGINT NOT NULL)",
    // one row per value a setting held: first read (`since`) and last read (`seen`) of that value
    "CREATE TABLE IF NOT EXISTS settings_history (unit VARCHAR(16) NOT NULL, datapoint BIGINT NOT NULL, since BIGINT NOT NULL, seen BIGINT NOT NULL, reading VARCHAR(255) NOT NULL, PRIMARY KEY (unit, datapoint, since))",
    // a change through this tool has a user and `changed_after` empty; one seen by the recorder
    // happened between `changed_after` and `changed_at`
    // a change of an operating setting has the part `service`, datapoint 0 and the setting's name
    "CREATE TABLE IF NOT EXISTS change_log (change_id VARCHAR(64) NOT NULL PRIMARY KEY, unit VARCHAR(16) NOT NULL, datapoint BIGINT NOT NULL, setting VARCHAR(64), changed_after BIGINT, changed_at BIGINT NOT NULL, old_reading VARCHAR(255), new_reading VARCHAR(255) NOT NULL, origin VARCHAR(16) NOT NULL, username VARCHAR(255), outcome VARCHAR(16), requested_reading VARCHAR(255))",
    // the values of the settings dialog; they take precedence over the variables
    "CREATE TABLE IF NOT EXISTS operating_settings (name VARCHAR(64) NOT NULL PRIMARY KEY, setting_value VARCHAR(255) NOT NULL, changed_at BIGINT NOT NULL, username VARCHAR(255) NOT NULL)",
];

/// The part of the change log entries for the operating settings.
pub const SERVICE_UNIT: &str = "service";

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
    fn code(self) -> &'static str {
        match self {
            Origin::Tool => "tool",
            Origin::Outside => "outside",
        }
    }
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
    /// The operating setting, for an entry of the part `service`.
    pub setting: Option<String>,
    /// The last read with the old value, for a change seen by the recorder.
    pub after: Option<i64>,
    pub at: i64,
    pub old: Option<Value>,
    pub new: Value,
    pub origin: Origin,
    pub username: Option<String>,
    /// The read-back of a write through this tool.
    pub outcome: Option<WriteOutcome>,
    /// The value sent, where the read-back did not confirm it.
    pub requested: Option<Value>,
}

/// The columns of a change log row, in the order `change_of_row` reads them.
const CHANGE_COLUMNS: &str = "unit, datapoint, setting, changed_after, changed_at, old_reading, new_reading, origin, username, outcome, requested_reading";

fn change_of_row(r: &sqlx::any::AnyRow) -> Result<Change, sqlx::Error> {
    let origin: String = r.try_get(7)?;
    Ok(Change {
        unit: r.try_get(0)?,
        datapoint: u32::try_from(r.try_get::<i64, _>(1)?).unwrap_or_default(),
        setting: r.try_get(2)?,
        after: r.try_get(3)?,
        at: r.try_get(4)?,
        old: r.try_get::<Option<String>, _>(5)?.as_deref().map(reading_value),
        new: reading_value(&r.try_get::<String, _>(6)?),
        origin: if origin == "tool" { Origin::Tool } else { Origin::Outside },
        username: r.try_get(8)?,
        outcome: r.try_get::<Option<String>, _>(9)?.as_deref().and_then(WriteOutcome::parse),
        requested: r.try_get::<Option<String>, _>(10)?.as_deref().map(reading_value),
    })
}

/// A part and datapoint the change log holds entries for.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct ChangeKey {
    pub unit: String,
    pub datapoint: u32,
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

fn reading_text(value: &Value) -> String {
    value.to_string()
}

fn reading_value(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or_else(|_| Value::String(text.to_owned()))
}

/// The 15-minute buckets of raw samples, the same statement for storing and for the right edge.
const BUCKETS: &str = "SELECT series, t - MOD(t, 900), MIN(v), AVG(v), MAX(v), COUNT(v) FROM history_raw";

pub struct Store {
    pool: AnyPool,
    dialect: Dialect,
    /// Held from reading or writing a setting until its change is stored, so a write through this
    /// tool and a read of the recorder never interleave and no change is logged twice.
    pub settings_lock: tokio::sync::Mutex<()>,
}

/// A statement of this module with the placeholders of the store's dialect.
macro_rules! statement {
    ($store:expr, $sql:expr) => {
        sqlx::query(AssertSqlSafe($store.dialect.sql(&$sql)))
    };
}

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
}

/// Averages a series into at most `max` points, keeping minimum and maximum of each group.
pub fn thin(points: Vec<Point>, max: usize) -> Vec<Point> {
    if points.len() <= max || max == 0 {
        return points;
    }
    let per = points.len().div_ceil(max);
    points
        .chunks(per)
        .map(|group| {
            let values: Vec<f64> = group.iter().filter_map(|p| p.v).collect();
            let low = group.iter().filter_map(|p| p.min.or(p.v)).reduce(f64::min);
            let high = group.iter().filter_map(|p| p.max.or(p.v)).reduce(f64::max);
            Point {
                t: group.iter().map(|p| p.t).sum::<i64>() / group.len() as i64,
                v: (!values.is_empty()).then(|| values.iter().sum::<f64>() / values.len() as f64),
                min: low,
                max: high,
            }
        })
        .collect()
}

/// The database address from `DATABASE_URL` or the secret file `DATABASE_URL_FILE`, with the
/// password of `DATABASE_PASSWORD_FILE` inserted where that is set.
pub fn database_url(value: Option<String>, file: Option<&Path>, password_file: Option<&Path>) -> Result<Option<String>, String> {
    let url = match (value, file) {
        (Some(_), Some(_)) => return Err("set DATABASE_URL or DATABASE_URL_FILE, not both".into()),
        (Some(url), None) => url,
        (None, Some(file)) => read_secret(file)?,
        (None, None) if password_file.is_some() => {
            return Err("DATABASE_PASSWORD_FILE is set, but neither DATABASE_URL nor DATABASE_URL_FILE".into());
        }
        (None, None) => return Ok(None),
    };
    match password_file {
        None => Ok(Some(url)),
        Some(file) => with_password(&url, &read_secret(file)?).map(Some),
    }
}

/// Inserts a password, URL-encoded, into a database address that holds none.
pub fn with_password(url: &str, password: &str) -> Result<String, String> {
    let mut parsed = reqwest::Url::parse(url).map_err(|e| format!("the database address is no URL: {e}"))?;
    if parsed.password().is_some() {
        return Err("the database address already holds a password and DATABASE_PASSWORD_FILE is set too; keep only one of them".into());
    }
    if parsed.username().is_empty() {
        return Err("the database address names no user, so DATABASE_PASSWORD_FILE has no user to belong to".into());
    }
    parsed.set_password(Some(password)).map_err(|_| "the database address cannot carry a password".to_owned())?;
    Ok(parsed.to_string())
}

impl Store {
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
        let store = Store { pool, dialect, settings_lock: tokio::sync::Mutex::new(()) };
        store.migrate().await?;
        Ok(store)
    }

    async fn migrate(&self) -> Result<(), StoreError> {
        for statement in SCHEMA {
            sqlx::query(statement).execute(&self.pool).await?;
        }
        let mut tx = self.pool.begin().await?;
        match self.meta(&mut *tx,"schema_version").await? {
            None => {
                self.set_meta(&mut *tx,"schema_version", SCHEMA_VERSION, false).await?;
                self.set_meta(&mut *tx,"aggregated_until", 0, false).await?;
            }
            Some(v) if v > SCHEMA_VERSION => {
                return Err(StoreError { message: format!("schema version {v} is newer than this program ({SCHEMA_VERSION})") });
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

    pub async fn insert(&self, t: i64, samples: &[(String, Option<f64>)]) -> Result<(), StoreError> {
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
        Ok(())
    }

    /// Aggregates every complete bucket not yet aggregated, then applies both retentions; `None`
    /// keeps the data without limit.
    pub async fn maintain(&self, now: i64, raw_retention: Option<Duration>, aggregate_retention: Option<Duration>) -> Result<(), StoreError> {
        let current = now - now.rem_euclid(BUCKET);
        let mut tx = self.pool.begin().await?;
        let done = self.meta(&mut *tx,"aggregated_until").await?.unwrap_or(0);
        if current > done {
            statement!(self,&format!(
                "INSERT INTO history_aggregate (series, bucket, vmin, vavg, vmax, n) {BUCKETS} WHERE t >= ? AND t < ? GROUP BY series, t - MOD(t, 900)"
            ))
            .bind(done)
            .bind(current)
            .execute(&mut *tx)
            .await?;
            self.set_meta(&mut *tx,"aggregated_until", current, true).await?;
        }
        if let Some(retention) = raw_retention {
            statement!(self,"DELETE FROM history_raw WHERE t < ?").bind(now.saturating_sub(seconds(retention))).execute(&mut *tx).await?;
        }
        if let Some(retention) = aggregate_retention {
            statement!(self,"DELETE FROM history_aggregate WHERE bucket < ?")
                .bind(now.saturating_sub(seconds(retention)))
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// The history of the series between `from` and `to`, at most `max_points` per series.
    pub async fn history(
        &self,
        series: &[String],
        from: i64,
        to: i64,
        now: i64,
        raw_retention: Option<Duration>,
        max_points: usize,
    ) -> Result<History, StoreError> {
        let span = to.saturating_sub(from);
        let raw = span <= RAW_RANGE && raw_retention.is_none_or(|r| from >= now.saturating_sub(seconds(r)));
        let mut connection = self.pool.acquire().await?;
        let aggregated_until = self.meta(&mut *connection,"aggregated_until").await?.unwrap_or(0);
        let mut result = BTreeMap::new();
        for key in series {
            let points = if raw {
                statement!(self,"SELECT t, v FROM history_raw WHERE series = ? AND t >= ? AND t <= ? ORDER BY t")
                    .bind(key.clone())
                    .bind(from)
                    .bind(to)
                    .fetch_all(&mut *connection)
                    .await?
                    .iter()
                    .map(|r| Ok(Point { t: r.try_get(0)?, v: r.try_get(1)?, min: None, max: None }))
                    .collect::<Result<Vec<_>, sqlx::Error>>()?
            } else {
                let stored = statement!(self, "SELECT bucket, vavg, vmin, vmax FROM history_aggregate WHERE series = ? AND bucket >= ? AND bucket <= ? AND bucket < ? ORDER BY bucket")
                    .bind(key.clone())
                    .bind(from.saturating_sub(BUCKET))
                    .bind(to)
                    .bind(aggregated_until)
                    .fetch_all(&mut *connection)
                    .await?;
                // the buckets since the last aggregation come straight from the raw samples
                let recent = statement!(self, "SELECT bucket, vavg, vmin, vmax FROM (SELECT t - MOD(t, 900) AS bucket, AVG(v) AS vavg, MIN(v) AS vmin, MAX(v) AS vmax FROM history_raw WHERE series = ? AND t >= ? AND t <= ? GROUP BY t - MOD(t, 900)) recent ORDER BY bucket")
                    .bind(key.clone())
                    .bind(aggregated_until.max(from.saturating_sub(BUCKET)))
                    .bind(to)
                    .fetch_all(&mut *connection)
                    .await?;
                stored
                    .iter()
                    .chain(recent.iter())
                    .map(|r| Ok(Point { t: r.try_get::<i64, _>(0)? + BUCKET / 2, v: r.try_get(1)?, min: r.try_get(2)?, max: r.try_get(3)? }))
                    .collect::<Result<Vec<_>, sqlx::Error>>()?
            };
            result.insert(key.clone(), thin(points, max_points));
        }
        Ok(History { resolution: if raw { Resolution::Raw } else { Resolution::Aggregate }, series: result })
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
        statement!(self, "INSERT INTO change_log (change_id, unit, datapoint, setting, changed_after, changed_at, old_reading, new_reading, origin, username, outcome, requested_reading) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)")
            .bind(change_key())
            .bind(change.unit.clone())
            .bind(i64::from(change.datapoint))
            .bind(change.setting.clone())
            .bind(change.after)
            .bind(change.at)
            .bind(change.old.as_ref().map(reading_text))
            .bind(reading_text(&change.new))
            .bind(change.origin.code().to_owned())
            .bind(change.username.clone())
            .bind(change.outcome.map(|o| o.code().to_owned()))
            .bind(change.requested.as_ref().map(reading_text))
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
                    setting: None,
                    after: Some(seen),
                    at,
                    old: Some(old),
                    new: reading.clone(),
                    origin: Origin::Outside,
                    username: None,
                    outcome: None,
                    requested: None,
                };
                self.add_change(&mut *tx, &change).await?;
                Some(change)
            }
        };
        tx.commit().await?;
        Ok(change)
    }

    /// A write through this tool by `user` at `t`: `value` is the value the read-back reported, or
    /// the value sent (`requested`) when the read-back failed. The value becomes the newest of the
    /// settings history, so the recorder does not log it again. A confirmed write of the value
    /// already stored is no change; an unconfirmed write is logged with its outcome in any case.
    pub async fn record_write(
        &self,
        t: i64,
        unit: &str,
        datapoint: u32,
        value: &Value,
        requested: &Value,
        user: &str,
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
                    unit: unit.to_owned(),
                    datapoint,
                    setting: None,
                    after: None,
                    at,
                    old: last.map(|(_, _, old)| old),
                    new: value.clone(),
                    origin: Origin::Tool,
                    username: Some(user.to_owned()),
                    outcome: Some(outcome),
                    requested: (outcome != WriteOutcome::Confirmed).then(|| requested.clone()),
                };
                self.add_change(&mut *tx, &change).await?;
                Some(change)
            }
        };
        tx.commit().await?;
        Ok(change)
    }

    /// One page of the change log, newest first, optionally of one part and one datapoint, with
    /// the number of matching entries.
    pub async fn changes(&self, unit: Option<&str>, datapoint: Option<u32>, page: i64) -> Result<(Vec<Change>, i64), StoreError> {
        let mut filter = String::from(" WHERE 1 = 1");
        if unit.is_some() {
            filter.push_str(" AND unit = ?");
        }
        if datapoint.is_some() {
            filter.push_str(" AND datapoint = ?");
        }
        let mut connection = self.pool.acquire().await?;
        let mut count = statement!(self, format!("SELECT COUNT(*) FROM change_log{filter}"));
        let mut list = statement!(
            self,
            format!("SELECT {CHANGE_COLUMNS} FROM change_log{filter} ORDER BY changed_at DESC, change_id DESC LIMIT ? OFFSET ?")
        );
        if let Some(u) = unit {
            count = count.bind(u.to_owned());
            list = list.bind(u.to_owned());
        }
        if let Some(d) = datapoint {
            count = count.bind(i64::from(d));
            list = list.bind(i64::from(d));
        }
        let total: i64 = count.fetch_one(&mut *connection).await?.try_get(0)?;
        let rows = list.bind(CHANGES_PAGE).bind(page.max(0).saturating_mul(CHANGES_PAGE)).fetch_all(&mut *connection).await?;
        let entries = rows.iter().map(change_of_row).collect::<Result<Vec<_>, sqlx::Error>>()?;
        Ok((entries, total))
    }

    /// Every part and datapoint the change log holds entries for, for the filters.
    pub async fn change_keys(&self) -> Result<Vec<ChangeKey>, StoreError> {
        let rows = sqlx::query("SELECT DISTINCT unit, datapoint FROM change_log").fetch_all(&self.pool).await?;
        let mut keys = rows
            .iter()
            .map(|r| Ok(ChangeKey { unit: r.try_get(0)?, datapoint: u32::try_from(r.try_get::<i64, _>(1)?).unwrap_or_default() }))
            .collect::<Result<Vec<_>, sqlx::Error>>()?;
        keys.sort();
        Ok(keys)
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

    /// Stores a value of the settings dialog, or removes it with `None` so the variable applies
    /// again, and logs the change of the value in effect with its user.
    pub async fn set_dialog_value(&self, t: i64, name: &str, value: Option<&str>, old: &str, new: &str, user: &str) -> Result<Change, StoreError> {
        let mut tx = self.pool.begin().await?;
        statement!(self, "DELETE FROM operating_settings WHERE name = ?").bind(name.to_owned()).execute(&mut *tx).await?;
        if let Some(value) = value {
            statement!(self, "INSERT INTO operating_settings (name, setting_value, changed_at, username) VALUES (?, ?, ?, ?)")
                .bind(name.to_owned())
                .bind(value.to_owned())
                .bind(t)
                .bind(user.to_owned())
                .execute(&mut *tx)
                .await?;
        }
        let change = Change {
            unit: SERVICE_UNIT.into(),
            datapoint: 0,
            setting: Some(name.to_owned()),
            after: None,
            at: t,
            old: Some(Value::String(old.to_owned())),
            new: Value::String(new.to_owned()),
            origin: Origin::Tool,
            username: Some(user.to_owned()),
            outcome: None,
            requested: None,
        };
        self.add_change(&mut *tx, &change).await?;
        tx.commit().await?;
        Ok(change)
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
            "UPDATE history_meta SET amount = 0 WHERE name = 'aggregated_until'",
        ] {
            sqlx::query(statement).execute(&self.pool).await?;
        }
        Ok(())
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

/// One sampling round: every series of every enabled unit, one value each.
pub async fn sample(state: &AppState, credentials: &Credentials, serial: u64, series: &[Series]) -> Result<usize, RecorderError> {
    let catalogue = Catalogue::embedded();
    let t = unix_now();
    let mut samples = Vec::with_capacity(series.len());
    for s in series {
        let Some(dp) = catalogue.find(s.unit, s.id) else { continue };
        match state.device.get_value(credentials, &s.unit.datapoint_path(serial, s.id)).await {
            Ok(raw) => samples.push((s.key(), interpret(dp, &raw).number())),
            Err(error @ (DeviceError::Unauthorized | DeviceError::Unreachable { .. } | DeviceError::Trust { .. } | DeviceError::Timeout { .. })) => {
                return Err(RecorderError::Device { error });
            }
            Err(_) => samples.push((s.key(), None)),
        }
    }
    if let Some(store) = &state.store {
        store.insert(t, &samples).await.map_err(|e| RecorderError::Database { message: e.message })?;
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

async fn maintain(state: &AppState) {
    let Some(store) = &state.store else { return };
    let operating = state.operating();
    let mut result = store.maintain(unix_now(), operating.raw_retention, operating.aggregate_retention).await;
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

/// Runs forever: maintains every hour, discovers the enabled units every hour, samples every
/// interval, and reads every setting every settings interval.
pub async fn run(state: Arc<AppState>, credentials: Credentials) {
    let mut plan: Option<(u64, Vec<Series>, tokio::time::Instant)> = None;
    let mut maintained: Option<tokio::time::Instant> = None;
    let mut settings_read: Option<tokio::time::Instant> = None;
    let mut enabled: Vec<Unit> = Vec::new();
    let mut started: Option<tokio::time::Instant> = None;
    loop {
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
        started = Some(tokio::time::Instant::now());
        // the retentions do not wait for the device
        if maintained.is_none_or(|at| at.elapsed() > MAINTENANCE_INTERVAL) {
            maintain(&state).await;
            maintained = Some(tokio::time::Instant::now());
        }
        if plan.as_ref().is_none_or(|(_, _, at)| at.elapsed() > MAINTENANCE_INTERVAL) {
            match discover_units(&state, &credentials).await {
                Ok(discovery) => {
                    enabled = discovery.enabled();
                    let series = recorded_series(Catalogue::embedded(), &enabled);
                    state.recorder_status.lock().expect("status lock").series = series.iter().map(Series::key).collect();
                    plan = Some((discovery.serial, series, tokio::time::Instant::now()));
                }
                Err(error) => {
                    tracing::warn!(?error, "recorder cannot read the configuration of the SmartGuard");
                    state.recorder_status.lock().expect("status lock").last_error = Some(RecorderError::Device { error });
                    continue;
                }
            }
        }
        let (serial, series, _) = plan.as_ref().expect("plan exists after discovery");
        let mut result = sample(&state, &credentials, *serial, series).await;
        if result.is_ok() && state.store.is_some() && settings_read.is_none_or(|at| at.elapsed() >= state.operating().settings_interval) {
            let units = settings_units(&enabled);
            result = read_settings(&state, &credentials, *serial, &units).await.map(|_| series.len());
            if result.is_ok() {
                settings_read = Some(tokio::time::Instant::now());
                state.recorder_status.lock().expect("status lock").last_settings_round = Some(unix_now());
            }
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
            if matches!(error, RecorderError::Device { .. }) {
                plan = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn secrets_lose_their_line_end() {
        let directory = std::env::temp_dir().join(format!("meiertobler-ui-secret-{}", crate::session::random_token()));
        std::fs::create_dir_all(&directory).unwrap();
        let file = directory.join("password");
        std::fs::write(&file, "pass word\n").unwrap();
        assert_eq!(read_secret(&file).unwrap(), "pass word");
        assert_eq!(database_url(None, Some(&file), None).unwrap(), Some("pass word".into()));
        assert!(database_url(Some("x".into()), Some(&file), None).is_err());
        let url = database_url(Some("postgres://recorder@db/history".into()), None, Some(&file)).unwrap().unwrap();
        assert_eq!(url, "postgres://recorder:pass%20word@db/history");
        let with = database_url(Some("mysql://recorder:secret@db/history".into()), None, Some(&file)).unwrap_err();
        assert!(with.contains("already holds a password") && !with.contains("secret"), "{with}");
        assert!(database_url(None, None, Some(&file)).is_err());
        assert_eq!(with_password("mysql://r@db/h", "a@b:c/d").unwrap(), "mysql://r:a%40b%3Ac%2Fd@db/h");
        std::fs::write(&file, "\n").unwrap();
        assert!(read_secret(&file).is_err());
        std::fs::remove_dir_all(&directory).unwrap();
    }
}
