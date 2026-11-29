//! The history of the graph datapoints in PostgreSQL, MariaDB or MySQL: raw samples for the raw
//! retention, 15-minute aggregates (minimum, average, maximum) for the aggregate retention.
//! The SQL is the same for every server except the placeholder style.

use crate::app::{AppState, discover_units};
use crate::device::{Credentials, DeviceError};
use catalogue::graphs::{Series, recorded_series};
use catalogue::{Catalogue, Unit, interpret};
use serde::Serialize;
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

/// Version of the schema that `migrate` creates.
pub const SCHEMA_VERSION: i64 = 1;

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

const SCHEMA: [&str; 3] = [
    "CREATE TABLE IF NOT EXISTS history_raw (series VARCHAR(64) NOT NULL, t BIGINT NOT NULL, v DOUBLE PRECISION, PRIMARY KEY (series, t))",
    "CREATE TABLE IF NOT EXISTS history_aggregate (series VARCHAR(64) NOT NULL, bucket BIGINT NOT NULL, vmin DOUBLE PRECISION, vavg DOUBLE PRECISION, vmax DOUBLE PRECISION, n BIGINT NOT NULL, PRIMARY KEY (series, bucket))",
    "CREATE TABLE IF NOT EXISTS history_meta (name VARCHAR(64) NOT NULL PRIMARY KEY, amount BIGINT NOT NULL)",
];

/// The 15-minute buckets of raw samples, the same statement for storing and for the right edge.
const BUCKETS: &str = "SELECT series, t - MOD(t, 900), MIN(v), AVG(v), MAX(v), COUNT(v) FROM history_raw";

pub struct Store {
    pool: AnyPool,
    dialect: Dialect,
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
        let store = Store { pool, dialect };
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

    /// Aggregates every complete bucket not yet aggregated, then applies both retentions.
    pub async fn maintain(&self, now: i64, raw_retention: Duration, aggregate_retention: Duration) -> Result<(), StoreError> {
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
        statement!(self,"DELETE FROM history_raw WHERE t < ?").bind(now.saturating_sub(seconds(raw_retention))).execute(&mut *tx).await?;
        statement!(self,"DELETE FROM history_aggregate WHERE bucket < ?")
            .bind(now.saturating_sub(seconds(aggregate_retention)))
            .execute(&mut *tx)
            .await?;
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
        raw_retention: Duration,
        max_points: usize,
    ) -> Result<History, StoreError> {
        let span = to.saturating_sub(from);
        let raw = span <= RAW_RANGE && from >= now.saturating_sub(seconds(raw_retention));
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

    /// Number of raw samples and aggregates, for tests and the system page.
    pub async fn counts(&self) -> Result<(i64, i64), StoreError> {
        let raw = sqlx::query("SELECT COUNT(*) FROM history_raw").fetch_one(&self.pool).await?;
        let aggregate = sqlx::query("SELECT COUNT(*) FROM history_aggregate").fetch_one(&self.pool).await?;
        Ok((raw.try_get(0)?, aggregate.try_get(0)?))
    }

    /// Removes every row; only the tests call it, on a database of their own.
    pub async fn clear(&self) -> Result<(), StoreError> {
        for statement in ["DELETE FROM history_raw", "DELETE FROM history_aggregate", "UPDATE history_meta SET amount = 0 WHERE name = 'aggregated_until'"] {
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

async fn maintain(state: &AppState) {
    let Some(store) = &state.store else { return };
    let settings = &state.settings;
    let result = store.maintain(unix_now(), settings.raw_retention, settings.aggregate_retention).await;
    let mut status = state.recorder_status.lock().expect("status lock");
    match result {
        Ok(()) => status.last_maintenance = Some(unix_now()),
        Err(error) => {
            tracing::error!(%error, "history maintenance failed");
            status.last_error = Some(RecorderError::Database { message: error.message });
        }
    }
}

/// Runs forever: maintains every hour, discovers the enabled units every hour, samples every interval.
pub async fn run(state: Arc<AppState>, credentials: Credentials) {
    let mut ticker = tokio::time::interval(state.settings.recorder_interval);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut plan: Option<(u64, Vec<Series>, tokio::time::Instant)> = None;
    let mut maintained: Option<tokio::time::Instant> = None;
    loop {
        ticker.tick().await;
        // the retentions do not wait for the device
        if maintained.is_none_or(|at| at.elapsed() > MAINTENANCE_INTERVAL) {
            maintain(&state).await;
            maintained = Some(tokio::time::Instant::now());
        }
        if plan.as_ref().is_none_or(|(_, _, at)| at.elapsed() > MAINTENANCE_INTERVAL) {
            match discover_units(&state, &credentials).await {
                Ok(discovery) => {
                    let enabled: Vec<Unit> = discovery.enabled();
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
        let result = sample(&state, &credentials, *serial, series).await;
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
