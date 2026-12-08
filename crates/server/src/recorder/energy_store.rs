//! The energy of the heat pumps per 15 minutes and the energy settings in the history database.
//! The buckets are computed from the raw samples once they are complete and kept without limit,
//! so the costs of a period stay after its raw samples leave with their retention.

use super::{Store, StoreError};
use crate::energy::{
    self, Assignment, Consumer, Context, EnergyRow, EnergySettings, FeeAllocation, Plan, Report, Samples, Step, zurich,
};
use catalogue::graphs::{CIRCUIT_STATE, OUTDOOR, POWER_ELECTRICAL, Series, Timing, Timings};
use catalogue::projection::FIT_DAYS;
use catalogue::{FIXED_UNITS, Unit, UnitKind};
use serde::{Deserialize, Serialize};
use sqlx::{AnyConnection, AssertSqlSafe, Row};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

/// The part of the change log entries for the energy settings.
pub const ENERGY_UNIT: &str = "energy";

/// Version 7 attributes shared heating and cooling to the eligible circuits and archives
/// their observed cooling rates for use after the corresponding raw data expires.
pub const ENERGY_CALCULATION: i64 = 7;

/// The buckets are computed and written one day at a time.
const CHUNK: i64 = 86400;

const HOUR: i64 = 3600;

/// The key of a series of every circuit.
fn circuit_keys(id: u32) -> Vec<String> {
    FIXED_UNITS.into_iter().filter(|u| u.kind() == UnitKind::Circuit).map(|u| Series::new(u, id).key()).collect()
}

pub(super) const SCHEMA: [&str; 4] = [
    "CREATE TABLE IF NOT EXISTS energy_quarter (bucket BIGINT NOT NULL, consumer VARCHAR(32) NOT NULL, amount DOUBLE PRECISION NOT NULL, covered BIGINT NOT NULL, PRIMARY KEY (bucket, consumer))",
    // the row `options` holds the allocation of the fees and the assignment, a row `period:<date>` each tariff period
    "CREATE TABLE IF NOT EXISTS energy_settings (name VARCHAR(64) NOT NULL PRIMARY KEY, document TEXT NOT NULL)",
    "CREATE TABLE IF NOT EXISTS energy_model_topology (id INTEGER NOT NULL PRIMARY KEY, signature VARCHAR(96) NOT NULL, since_time BIGINT NOT NULL)",
    "CREATE TABLE IF NOT EXISTS energy_pause (t BIGINT NOT NULL PRIMARY KEY, a DOUBLE PRECISION, b DOUBLE PRECISION, c DOUBLE PRECISION)",
];

/// The energy settings in effect and the state of the calculation, beside the store.
#[derive(Default)]
pub struct EnergyState {
    settings: std::sync::Mutex<EnergySettings>,
    /// Latest discovery of enabled heat pumps and potentially active circuits.
    units: std::sync::Mutex<Vec<Unit>>,
    /// The recalculations that run after a change of the assignment.
    pub recalculating: AtomicUsize,
    /// Held while buckets are computed and written, so the hourly run and a recalculation never interleave.
    lock: tokio::sync::Mutex<()>,
    /// Held from reading the settings in effect until the new ones are stored and in effect.
    change: tokio::sync::Mutex<()>,
    /// Counts bucket writes and topology changes, invalidating earlier fit data.
    generation: AtomicU64,
    /// The stored buckets the projection is fitted to, of one state of the stored buckets.
    fit: std::sync::Mutex<Option<FitData>>,
}

#[cfg(test)]
mod topology_tests {
    use super::*;

    #[test]
    fn changed_circuit_topology_invalidates_the_fit_and_equal_topology_keeps_it() {
        let state = EnergyState::default();
        let fit = |generation| FitData { generation, until: 0, assignment: Assignment::default(), from: 0, rows: Arc::new(Vec::new()), outdoor: Arc::new(BTreeMap::new()) };
        *state.fit.lock().unwrap() = Some(fit(0));
        state.note_units(&[Unit::sub(1, 1)]);
        assert_eq!(state.generation.load(Ordering::SeqCst), 1);
        assert!(state.fit.lock().unwrap().is_none());
        *state.fit.lock().unwrap() = Some(fit(1));
        state.note_units(&[Unit::sub(1, 1), Unit::sub(1, 1)]);
        assert_eq!(state.generation.load(Ordering::SeqCst), 1);
        assert!(state.fit.lock().unwrap().is_some());
        state.note_units(&[Unit::sub(1, 1), Unit::sub(1, 2)]);
        assert_eq!(state.generation.load(Ordering::SeqCst), 2);
        assert!(state.fit.lock().unwrap().is_none());
    }
}

impl EnergyState {
    fn note_units(&self, units: &[Unit]) {
        let mut next = units.to_vec();
        next.sort_unstable();
        next.dedup();
        let changed = {
            let mut current = self.units.lock().expect("energy units lock");
            if *current == next { false } else { *current = next; true }
        };
        if changed {
            self.generation.fetch_add(1, Ordering::SeqCst);
            self.fit.lock().expect("energy fit lock").take();
        }
    }
}

/// The stored buckets of the `FIT_DAYS` days before `until` and the hourly outdoor temperature of
/// that time, read once per state of the stored buckets: their writes (`generation`), their
/// watermark `until` and the assignment that decided them.
#[derive(Clone)]
struct FitData {
    generation: u64,
    until: i64,
    assignment: Assignment,
    from: i64,
    rows: Arc<Vec<EnergyRow>>,
    outdoor: Arc<BTreeMap<i64, f64>>,
}

/// The energy lock, held from storing the energy of the samples before `before` until the raw
/// retention has deleted them, so no recalculation reads samples that leave while it works.
pub struct RawDeletion<'a> {
    _guard: tokio::sync::MutexGuard<'a, ()>,
    /// The raw samples before this time may leave.
    pub before: i64,
}

/// The first bucket boundary at or after `t`.
fn ceil_bucket(t: i64) -> i64 {
    t + (energy::QUARTER - t.rem_euclid(energy::QUARTER)) % energy::QUARTER
}

#[derive(Serialize, Deserialize)]
struct Options {
    fee_allocation: FeeAllocation,
    assignment: Assignment,
}

fn unreadable(name: &str, error: serde_json::Error) -> StoreError {
    StoreError { message: format!("the stored energy setting {name} cannot be read: {error}") }
}

fn unwritable(name: &str, error: serde_json::Error) -> StoreError {
    StoreError { message: format!("the energy setting {name} cannot be written: {error}") }
}

impl Store {
    /// Creates the tables of the energy costs and reads the stored settings.
    pub(super) async fn open_energy(&self) -> Result<(), StoreError> {
        for statement in SCHEMA {
            sqlx::query(statement).execute(&self.pool).await?;
        }
        let settings = self.load_energy_settings().await?;
        *self.energy.settings.lock().expect("energy settings lock") = settings;
        Ok(())
    }

    async fn load_energy_settings(&self) -> Result<EnergySettings, StoreError> {
        let rows = sqlx::query("SELECT name, document FROM energy_settings").fetch_all(&self.pool).await?;
        let mut settings = EnergySettings::default();
        for row in &rows {
            let name: String = row.try_get(0)?;
            let document: String = row.try_get(1)?;
            if name == "options" {
                let options: Options = serde_json::from_str(&document).map_err(|e| unreadable(&name, e))?;
                settings.fee_allocation = options.fee_allocation;
                settings.assignment = options.assignment;
            } else if name.starts_with("period:") {
                settings.periods.push(serde_json::from_str(&document).map_err(|e| unreadable(&name, e))?);
            }
        }
        settings.periods.sort_by(|a, b| a.valid_from.cmp(&b.valid_from));
        Ok(settings)
    }

    /// The energy settings in effect.
    pub fn energy_settings(&self) -> EnergySettings {
        self.energy.settings.lock().expect("energy settings lock").clone()
    }

    /// Supplies the recorder's topology without another database or device query.
    pub fn note_energy_units(&self, units: &[Unit]) {
        self.energy.note_units(units);
    }

    /// Held from reading the energy settings in effect until the new ones are stored and in effect,
    /// so of two saves at once the second names the values of the first as the old ones.
    pub async fn energy_change_lock(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.energy.change.lock().await
    }

    /// Replaces the stored energy settings within the transaction of a save.
    pub(super) async fn write_energy_rows(&self, connection: &mut AnyConnection, settings: &EnergySettings) -> Result<(), StoreError> {
        let encode = |name: &str, value: Result<String, serde_json::Error>| value.map_err(|e| unwritable(name, e));
        let options = encode("options", serde_json::to_string(&Options { fee_allocation: settings.fee_allocation.clone(), assignment: settings.assignment.clone() }))?;
        sqlx::query("DELETE FROM energy_settings").execute(&mut *connection).await?;
        statement!(self, "INSERT INTO energy_settings (name, document) VALUES (?, ?)").bind("options".to_owned()).bind(options).execute(&mut *connection).await?;
        for period in &settings.periods {
            let name = format!("period:{}", period.valid_from);
            let document = encode(&name, serde_json::to_string(period))?;
            statement!(self, "INSERT INTO energy_settings (name, document) VALUES (?, ?)").bind(name).bind(document).execute(&mut *connection).await?;
        }
        Ok(())
    }

    /// Puts stored energy settings into effect, after the transaction that stored them.
    pub(super) fn put_energy_in_effect(&self, settings: EnergySettings) {
        *self.energy.settings.lock().expect("energy settings lock") = settings;
    }

    /// The stored buckets of `[from, to)`.
    pub async fn energy_rows(&self, from: i64, to: i64) -> Result<Vec<EnergyRow>, StoreError> {
        if to <= from {
            return Ok(Vec::new());
        }
        let rows = statement!(self, "SELECT bucket, consumer, amount, covered FROM energy_quarter WHERE bucket >= ? AND bucket < ? ORDER BY bucket, consumer")
            .bind(from)
            .bind(to)
            .fetch_all(&self.pool)
            .await?;
        rows.iter()
            .map(|r| {
                let code: String = r.try_get(1)?;
                let (consumer, candidates) = EnergyRow::parse_storage_code(&code).ok_or_else(|| StoreError { message: format!("energy_quarter holds the unknown consumer {code}") })?;
                Ok(EnergyRow { bucket: r.try_get(0)?, consumer, candidates, amount: r.try_get(2)?, covered: r.try_get(3)? })
            })
            .collect()
    }

    /// Replaces the buckets of `[from, to)` with `rows` and, with `advance`, moves the time up to
    /// which buckets are stored to `to`, in one transaction.
    async fn replace_energy(&self, from: i64, to: i64, rows: &[EnergyRow], pauses: &[energy::PauseRate], advance: bool) -> Result<(), StoreError> {
        let mut tx = self.pool.begin().await?;
        for &(end, rates) in pauses {
            statement!(self, "DELETE FROM energy_pause WHERE t = ?").bind(end).execute(&mut *tx).await?;
            statement!(self, "INSERT INTO energy_pause (t, a, b, c) VALUES (?, ?, ?, ?)")
                .bind(end).bind(rates[0]).bind(rates[1]).bind(rates[2]).execute(&mut *tx).await?;
        }
        let previous = self.meta(&mut *tx, "energy_pause_until").await?;
        if previous.is_none_or(|t| t < to) {
            self.set_meta(&mut *tx, "energy_pause_until", to, previous.is_some()).await?;
        }
        statement!(self, "DELETE FROM energy_quarter WHERE bucket >= ? AND bucket < ?").bind(from).bind(to).execute(&mut *tx).await?;
        for row in rows {
            statement!(self, "INSERT INTO energy_quarter (bucket, consumer, amount, covered) VALUES (?, ?, ?, ?)")
                .bind(row.bucket)
                .bind(row.storage_code())
                .bind(row.amount)
                .bind(row.covered)
                .execute(&mut *tx)
                .await?;
        }
        if advance {
            let exists = self.meta(&mut *tx, "energy_until").await?.is_some();
            self.set_meta(&mut *tx, "energy_until", to, exists).await?;
        }
        tx.commit().await?;
        // after the commit, so a fit read before it never carries the new count
        self.energy.generation.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    /// The raw samples of the given series within `[from, to)`.
    pub async fn energy_samples(&self, keys: &[String], from: i64, to: i64) -> Result<Samples, StoreError> {
        let mut samples = Samples::new();
        if keys.is_empty() || to <= from {
            return Ok(samples);
        }
        let placeholders = vec!["?"; keys.len()].join(", ");
        let mut query = statement!(self, format!("SELECT series, t, v FROM history_raw WHERE series IN ({placeholders}) AND t >= ? AND t < ? ORDER BY series, t"));
        for key in keys {
            query = query.bind(key.clone());
        }
        let rows = query.bind(from).bind(to).fetch_all(&self.pool).await?;
        for r in &rows {
            let series: String = r.try_get(0)?;
            samples.entry(series).or_default().push((r.try_get(1)?, r.try_get(2)?));
        }
        Ok(samples)
    }

    /// The newest stored sample of each of the given series that has one: one query per series,
    /// which the primary key (series, t) answers without reading the other samples.
    pub async fn newest_samples(&self, keys: &[String]) -> Result<BTreeMap<String, (i64, Option<f64>)>, StoreError> {
        let mut newest = BTreeMap::new();
        let mut connection = self.pool.acquire().await?;
        for key in keys {
            let row = statement!(self, "SELECT t, v FROM history_raw WHERE series = ? ORDER BY t DESC LIMIT 1")
                .bind(key.clone())
                .fetch_optional(&mut *connection)
                .await?;
            if let Some(r) = row {
                newest.insert(key.clone(), (r.try_get(0)?, r.try_get(1)?));
            }
        }
        Ok(newest)
    }

    /// The circuits of `enabled` and every circuit with a stored state 5003.
    pub async fn report_circuits(&self, enabled: &[Unit]) -> Result<Vec<Unit>, StoreError> {
        let mut circuits: BTreeSet<Unit> = enabled.iter().copied().filter(|u| u.kind() == UnitKind::Circuit).collect();
        let stored = self.newest_samples(&circuit_keys(CIRCUIT_STATE)).await?;
        circuits.extend(stored.keys().filter_map(|key| Series::parse(key)).map(|s| s.unit));
        Ok(circuits.into_iter().collect())
    }

    /// The mean outdoor temperature 1115 of every hour of the ranges, by the start of the hour: the
    /// mean of its quarter hours with a value, read as the history reads them, from the aggregates
    /// and the raw samples since the last aggregation. Ranges that overlap are read together.
    async fn hourly_outdoor(&self, mut ranges: Vec<(i64, i64)>, now: i64, timings: &Timings) -> Result<BTreeMap<i64, f64>, StoreError> {
        let key = Series::new(Unit::Controller, OUTDOOR).key();
        ranges.retain(|(from, to)| from < to);
        ranges.sort_unstable();
        let mut joined: Vec<(i64, i64)> = Vec::new();
        for (from, to) in ranges {
            match joined.last_mut() {
                Some(last) if from <= last.1 => last.1 = last.1.max(to),
                _ => joined.push((from, to)),
            }
        }
        let mut connection = self.pool.acquire().await?;
        let aggregated_until = self.aggregated_until(&mut *connection).await?;
        // per hour: sum and number of the quarter hour means
        let mut sums: BTreeMap<i64, (f64, u32)> = BTreeMap::new();
        for (from, to) in joined {
            let from = from - from.rem_euclid(HOUR);
            for point in self.quarter_points(&mut *connection, &key, from, to, now, aggregated_until, timings, super::QuarterData::Energy).await? {
                let bucket = point.t - super::BUCKET / 2;
                if let (Some(v), true) = (point.v, bucket >= from && bucket < to) {
                    let sum = sums.entry(bucket - bucket.rem_euclid(HOUR)).or_default();
                    *sum = (sum.0 + v, sum.1 + 1);
                }
            }
        }
        Ok(sums.into_iter().map(|(hour, (sum, n))| (hour, sum / f64::from(n))).collect())
    }

    /// The stored buckets the projection is fitted to and their hourly outdoor temperature, read
    /// again only where a bucket was written, the watermark moved or the assignment changed since.
    async fn fit_data(&self, until: i64, assignment: &Assignment, now: i64, timings: &Timings) -> Result<FitData, StoreError> {
        let generation = self.energy.generation.load(Ordering::SeqCst);
        let cached = self.energy.fit.lock().expect("fit lock").clone();
        if let Some(data) = cached.filter(|d| d.generation == generation && d.until == until && d.assignment == *assignment) {
            return Ok(data);
        }
        let from = now - FIT_DAYS * zurich::DAY;
        let from = from - from.rem_euclid(energy::QUARTER);
        let data = FitData {
            generation,
            until,
            assignment: assignment.clone(),
            from,
            rows: Arc::new(self.energy_rows(from, until).await?),
            outdoor: Arc::new(self.hourly_outdoor(vec![(from, until)], now, timings).await?),
        };
        *self.energy.fit.lock().expect("fit lock") = Some(data.clone());
        Ok(data)
    }

    /// The time up to which the buckets are stored.
    pub async fn energy_until(&self) -> Result<Option<i64>, StoreError> {
        let mut connection = self.pool.acquire().await?;
        self.meta(&mut *connection, "energy_until").await
    }

    /// The time of the first raw sample.
    pub(super) async fn first_sample(&self) -> Result<Option<i64>, StoreError> {
        let row = sqlx::query(AssertSqlSafe("SELECT MIN(t) FROM history_raw".to_owned())).fetch_one(&self.pool).await?;
        Ok(row.try_get::<Option<i64>, _>(0)?)
    }

    /// The time of the first sample of a series the calculation reads, at or after `t`.
    async fn next_sample(&self, t: i64) -> Result<Option<i64>, StoreError> {
        let keys = energy::candidate_series();
        let placeholders = vec!["?"; keys.len()].join(", ");
        let mut query = statement!(self, format!("SELECT MIN(t) FROM history_raw WHERE series IN ({placeholders}) AND t >= ?"));
        for key in keys {
            query = query.bind(key);
        }
        Ok(query.bind(t).fetch_one(&self.pool).await?.try_get::<Option<i64>, _>(0)?)
    }

    async fn compute_energy(&self, plan: &Plan, from: i64, to: i64) -> Result<Vec<EnergyRow>, StoreError> {
        Ok(self.energy_and_pauses(plan, from, to).await?.0)
    }

    /// A pause ending at or before the first retained running reading may have begun before
    /// retention. Later pauses can be classified afresh under the new hot-water threshold.
    async fn invalidate_retained_pauses(&self) -> Result<(), StoreError> {
        let keys: Vec<_> = energy::candidate_series().into_iter()
            .filter(|key| Series::parse(key).is_some_and(|s| s.id == POWER_ELECTRICAL)).collect();
        let placeholders = vec!["?"; keys.len()].join(", ");
        let mut tx = self.pool.begin().await?;
        let mut query = statement!(self, format!("SELECT MIN(t) FROM history_raw WHERE series IN ({placeholders}) AND v > 0"));
        for key in keys { query = query.bind(key); }
        let first_run: Option<i64> = query.fetch_one(&mut *tx).await?.try_get(0)?;
        if let Some(first_run) = first_run {
            statement!(self, "DELETE FROM energy_pause WHERE t > ?").bind(first_run).execute(&mut *tx).await?;
            if self.meta(&mut *tx, "energy_pause_until").await?.is_some_and(|t| t > first_run) {
                self.set_meta(&mut *tx, "energy_pause_until", first_run, true).await?;
            }
        }
        tx.commit().await?;
        Ok(())
    }

    async fn energy_and_pauses(&self, plan: &Plan, from: i64, to: i64) -> Result<(Vec<EnergyRow>, Vec<energy::PauseRate>), StoreError> {
        let keys = energy::candidate_series();
        let start = from - plan.margin();
        let samples = self.energy_samples(&keys, start, to + plan.margin()).await?;
        if !samples.keys().any(|key| Series::parse(key).is_some_and(|s| s.id == POWER_ELECTRICAL)) {
            return Ok((energy::compute(&samples, plan, from, to), Vec::new()));
        }
        let Some(first) = self.first_sample().await? else { return Ok((Vec::new(), Vec::new())) };
        let archived_until = {
            let mut conn = self.pool.acquire().await?;
            self.meta(&mut *conn, "energy_pause_until").await?.unwrap_or(first)
        };
        let boundary = start.min(archived_until);
        let mut history = BTreeMap::new();
        // One scarce third-circuit observation can precede many two-circuit observations.
        for pair in ["a + b", "a + c", "b + c", "a + b + c"] {
            let query = format!("SELECT t, a, b, c FROM energy_pause WHERE t < ? AND ({pair}) > 0 ORDER BY t DESC LIMIT 20");
            for row in statement!(self, query).bind(boundary).fetch_all(&self.pool).await? {
                history.insert(row.try_get::<i64, _>(0)?, [row.try_get(1)?, row.try_get(2)?, row.try_get(3)?]);
            }
        }
        for row in statement!(self, "SELECT t, a, b, c FROM energy_pause WHERE t >= ? AND t < ? ORDER BY t")
            .bind(boundary).bind(to).fetch_all(&self.pool).await? {
            history.insert(row.try_get::<i64, _>(0)?, [row.try_get(1)?, row.try_get(2)?, row.try_get(3)?]);
        }
        // Include the warm running sample before a possible pause straddling the boundary.
        let power_keys: Vec<_> = keys.iter().filter(|key| Series::parse(key).is_some_and(|s| s.id == POWER_ELECTRICAL)).collect();
        let placeholders = vec!["?"; power_keys.len()].join(", ");
        let query = format!("SELECT MAX(t) FROM history_raw WHERE series IN ({placeholders}) AND t < ? AND v > 0");
        let mut query = statement!(self, query);
        for key in power_keys { query = query.bind(key.clone()); }
        let previous_run: Option<i64> = query.bind(boundary).fetch_one(&self.pool).await?.try_get(0)?;
        let raw_start = previous_run.unwrap_or(boundary).saturating_sub(plan.margin()).max(first);
        let earlier = if raw_start < start {
            let mut calibration = self.energy_samples(&keys, raw_start, start).await?;
            for (key, values) in &samples {
                calibration.entry(key.clone()).or_default().extend_from_slice(values);
            }
            energy::compute_with_pauses(&calibration, plan, from, from, &[]).1
        } else { Vec::new() };
        history.extend(earlier.iter().copied());
        let archived: Vec<_> = history.into_iter().collect();
        let (rows, observed) = energy::compute_with_pauses(&samples, plan, from, to, &archived);
        let mut finished: BTreeMap<_, _> = earlier.into_iter().collect();
        finished.extend(observed);
        Ok((rows, finished.into_iter().filter(|(t, _)| *t >= boundary && *t < to).collect()))
    }

    fn plan_with(&self, assignment: &Assignment, timings: catalogue::graphs::Timings, now: i64, enabled: &[Unit]) -> Plan {
        let mut plan = Plan::new(assignment, timings, now);
        for &unit in self.energy.units.lock().expect("energy units lock").iter().chain(enabled) {
            match unit.kind() {
                UnitKind::Circuit => plan.circuits.push(unit),
                UnitKind::HeatPump => plan.pumps.push(unit),
                _ => {}
            }
        }
        plan
    }

    /// The plan of the calculation at `now`, with the recorded timings; `timing` where none is recorded.
    fn plan(&self, timing: Timing, now: i64) -> Plan {
        self.plan_with(&self.energy_settings().assignment, self.timings(timing), now, &[])
    }

    /// Computes and stores the complete buckets since the last run, one day at a time; the first run
    /// starts at the first raw sample. The buckets from `Plan::settled` on stay open, because a
    /// sample stored now or still to come may change them; the report computes them fresh.
    /// A run that finds another one, or a recalculation, at work leaves the buckets to it.
    pub async fn advance_energy(&self, now: i64, timing: Timing) -> Result<(), StoreError> {
        let Ok(_guard) = self.energy.lock.try_lock() else { return Ok(()) };
        let plan = self.plan(timing, now);
        self.store_energy_up_to(&plan, plan.settled()).await
    }

    /// Takes the energy lock for the raw retention, stores the energy of the samples before `cutoff`
    /// and returns the lock with the time before which the retention may delete. While a
    /// recalculation or another run holds the lock, nothing waits and no sample is deleted, because
    /// a recalculation reads samples it has not reached yet; they go at the next run. An error
    /// keeps every sample.
    pub async fn prepare_raw_deletion(&self, now: i64, cutoff: i64, timing: Timing) -> Result<Option<RawDeletion<'_>>, StoreError> {
        let Ok(guard) = self.energy.lock.try_lock() else { return Ok(None) };
        let before = self.store_energy_before(now, cutoff, timing).await?;
        Ok(Some(RawDeletion { _guard: guard, before }))
    }

    /// Stores the buckets that read the samples before `cutoff`, as far as they are settled, and
    /// returns the time before which samples may leave: the longest hold before `cutoff`, so the
    /// sample that holds into the kept time stays, or a margin before the stored buckets end where
    /// those end earlier, so every sample an open bucket reads stays. No bucket from the settled
    /// time on becomes final. The caller holds the energy lock.
    async fn store_energy_before(&self, now: i64, cutoff: i64, timing: Timing) -> Result<i64, StoreError> {
        let plan = self.plan(timing, now);
        let target = ceil_bucket(cutoff + plan.margin()).min(plan.settled());
        self.store_energy_up_to(&plan, target).await?;
        let stored = self.energy_until().await?.unwrap_or(target);
        Ok((cutoff - plan.timings.longest_hold()).min(stored - plan.margin()))
    }

    /// Computes and stores the buckets from the watermark up to `current`, one day per transaction
    /// with its watermark; the caller holds the energy lock.
    async fn store_energy_up_to(&self, plan: &Plan, current: i64) -> Result<(), StoreError> {
        let until = self.energy_until().await?;
        let start = match until {
            Some(until) => until,
            None => match self.first_sample().await? {
                Some(first) => first - first.rem_euclid(energy::QUARTER),
                None => current,
            },
        };
        let mut from = start;
        while from < current {
            let to = (from + CHUNK).min(current);
            let (rows, pauses) = self.energy_and_pauses(plan, from, to).await?;
            if !rows.is_empty() || !pauses.is_empty() {
                self.replace_energy(from, to, &rows, &pauses, true).await?;
                from = to;
                continue;
            }
            // a day without energy needs no transaction; the days up to the next sample are skipped,
            // and the watermark follows below
            match self.next_sample(to).await? {
                Some(next) => from = to.max(next - next.rem_euclid(energy::QUARTER)),
                None => break,
            }
        }
        // the watermark reaches `current`; an empty history starts the stored buckets there
        if start < current || until.is_none() {
            self.replace_energy(current, current, &[], &[], true).await?;
        }
        Ok(())
    }

    /// Computes the stored buckets again with the assignment in effect, from the first raw sample
    /// on. Where stored buckets reach back before the first raw sample, the retention deleted the
    /// samples before it, and the rules of a bucket read up to a margin before it: the
    /// recalculation then starts a margin after the first sample, and the buckets before keep
    /// their stored rows. A bucket the samples now cover less than its stored rows did keeps them too.
    pub async fn recalculate_energy(&self, timing: Timing, now: i64) -> Result<(), StoreError> {
        let _guard = self.energy.lock.lock().await;
        let (Some(until), Some(first)) = (self.energy_until().await?, self.first_sample().await?) else { return Ok(()) };
        let plan = self.plan(timing, now);
        let stored_from = sqlx::query(AssertSqlSafe("SELECT MIN(bucket) FROM energy_quarter".to_owned())).fetch_one(&self.pool).await?.try_get::<Option<i64>, _>(0)?;
        let first_bucket = first - first.rem_euclid(energy::QUARTER);
        let start = match stored_from {
            Some(stored) if stored < first_bucket => ceil_bucket(first + plan.margin()),
            _ => first_bucket,
        };
        self.invalidate_retained_pauses().await?;
        let covered = |rows: &[EnergyRow]| {
            let mut seconds: BTreeMap<(i64, Consumer), i64> = BTreeMap::new();
            for row in rows {
                // Coverage of a heater switch cannot replace missing electrical-power readings.
                let source = if row.consumer.heater() { row.consumer } else { Consumer::Other };
                let entry = seconds.entry((row.bucket, source)).or_default();
                *entry = (*entry).max(row.covered);
            }
            seconds
        };
        let mut from = start;
        while from < until {
            let to = (from + CHUNK).min(until);
            let (fresh, pauses) = self.energy_and_pauses(&plan, from, to).await?;
            let stored = self.energy_rows(from, to).await?;
            let (before, after) = (covered(&stored), covered(&fresh));
            let keep: BTreeSet<i64> =
                before.iter().filter(|(key, seconds)| after.get(*key).copied().unwrap_or(0) < **seconds).map(|((bucket, _), _)| *bucket).collect();
            let rows: Vec<EnergyRow> =
                fresh.into_iter().filter(|r| !keep.contains(&r.bucket)).chain(stored.into_iter().filter(|r| keep.contains(&r.bucket))).collect();
            self.replace_energy(from, to, &rows, &pauses, false).await?;
            from = to;
        }
        Ok(())
    }

    /// Computes the stored buckets again once where an older calculation than `ENERGY_CALCULATION`
    /// stored them, as `recalculate_energy` does, and records the version only after it succeeded.
    /// Without stored buckets only the version is recorded. Returns whether it computed again.
    pub async fn upgrade_energy(&self, timing: Timing, now: i64) -> Result<bool, StoreError> {
        let version = {
            let mut connection = self.pool.acquire().await?;
            self.meta(&mut *connection, "energy_calculation").await?
        };
        if version.is_some_and(|v| v >= ENERGY_CALCULATION) {
            return Ok(false);
        }
        let stored = sqlx::query(AssertSqlSafe("SELECT MIN(bucket) FROM energy_quarter".to_owned())).fetch_one(&self.pool).await?.try_get::<Option<i64>, _>(0)?.is_some();
        if stored {
            self.energy.recalculating.fetch_add(1, Ordering::Relaxed);
            let result = self.recalculate_energy(timing, now).await;
            self.energy.recalculating.fetch_sub(1, Ordering::Relaxed);
            result?;
        }
        let mut connection = self.pool.acquire().await?;
        self.set_meta(&mut *connection, "energy_calculation", ENERGY_CALCULATION, version.is_some()).await?;
        Ok(stored)
    }

    /// The costs of the local days `from_day` to `to_day` with the energy of the time without
    /// recorded values projected, after now included: the stored buckets, and the buckets since the last run computed
    /// from the raw samples. The models are fitted to the stored buckets of the last `FIT_DAYS`
    /// days, as `fit_data` keeps them, and the fresh buckets since, with the outdoor temperature of
    /// that time; before the first hourly run to the fresh buckets of the range alone. The report
    /// lists the circuits of `enabled` and every circuit with a stored state.
    pub async fn energy_report(&self, from_day: i64, to_day: i64, step: Step, now: i64, timing: Timing, enabled: &[Unit]) -> Result<Report, StoreError> {
        let settings = self.energy_settings();
        let (start, end) = (zurich::midnight(from_day), zurich::midnight(to_day + 1));
        let (rows, context) = self.energy_inputs(&settings, start, end, now, timing, enabled).await?;
        Ok(energy::report_projected(&rows, &settings, from_day, to_day, step, now, &context))
    }

    /// `energy_report` over an exact interval, grouped by the requested step. A
    /// start or an end inside a quarter hour takes that quarter hour from the raw samples as far as
    /// the stretch reaches; where the raw samples of a stored one are gone, nothing of it counts as
    /// measured and its time is projected.
    pub async fn energy_report_window(&self, interval: std::ops::Range<i64>, step: Step, now: i64, timing: Timing, enabled: &[Unit]) -> Result<Report, StoreError> {
        let (start, end) = (interval.start, interval.end);
        let settings = self.energy_settings();
        let (start_bucket, end_bucket) = (start - start.rem_euclid(energy::QUARTER), end - end.rem_euclid(energy::QUARTER));
        let (rows, context) = self.energy_inputs(&settings, start_bucket, end, now, timing, enabled).await?;
        let plan = self.plan_with(&settings.assignment, self.timings(timing), now, enabled);
        let stored = |bucket: i64| rows.iter().any(|r| r.bucket == bucket);
        let mut edges = Vec::new();
        // each cut quarter hour from the raw samples over its part inside the stretch alone
        if start > start_bucket && start < now {
            let whole = self.compute_energy(&plan, start_bucket, (start_bucket + energy::QUARTER).min(now)).await?;
            let part = self.compute_energy(&plan, start, (start_bucket + energy::QUARTER).min(end).min(now)).await?;
            edges.push(energy::edge(start_bucket, stored(start_bucket), &whole, part));
        }
        // an end at or after now: the buckets up to now come from the raw samples already
        if end > end_bucket && end < now && end_bucket >= start {
            let whole = self.compute_energy(&plan, end_bucket, (end_bucket + energy::QUARTER).min(now)).await?;
            let part = self.compute_energy(&plan, end_bucket.max(start), end).await?;
            edges.push(energy::edge(end_bucket, stored(end_bucket), &whole, part));
        }
        let rows = energy::clip(rows, edges, end);
        Ok(energy::report_interval(&rows, &settings, interval, step, now, &context))
    }

    /// The buckets of `[from, end)` up to now and the context of their projection, as
    /// `energy_report` describes them.
    async fn energy_inputs(&self, settings: &EnergySettings, from: i64, end: i64, now: i64, timing: Timing, enabled: &[Unit]) -> Result<(Vec<EnergyRow>, Context), StoreError> {
        // up to now: a sample holds no further than the present
        let to = end.min(now);
        let timings = self.timings(timing);
        let plan = self.plan_with(&settings.assignment, timings.clone(), now, enabled);
        let (rows, fit, outdoor) = match self.energy_until().await? {
            Some(until) => {
                let data = self.fit_data(until, &settings.assignment, now, &timings).await?;
                let mut rows = self.energy_rows(from, to.min(until)).await?;
                let mut fit = (*data.rows).clone();
                // the fresh buckets since the watermark serve the report and the fit alike
                let mut start = until;
                while start < now {
                    let end = (start + CHUNK).min(now);
                    for row in self.compute_energy(&plan, start, end).await? {
                        if row.bucket >= from && row.bucket < to {
                            rows.push(row.clone());
                        }
                        if row.bucket >= data.from {
                            fit.push(row);
                        }
                    }
                    start = end;
                }
                // the hour of the watermark again in full, the time since it, and the range before the fitted time
                let mut outdoor = (*data.outdoor).clone();
                outdoor.extend(self.hourly_outdoor(vec![(until, now), (from, to.min(data.from))], now, &timings).await?);
                (rows, fit, outdoor)
            }
            // before the first hourly run nothing is stored, and nothing lies before the first sample
            None => {
                let mut rows = Vec::new();
                if let Some(first) = self.first_sample().await? {
                    let mut start = from.max(first - first.rem_euclid(energy::QUARTER));
                    while start < to {
                        let end = (start + CHUNK).min(to);
                        rows.extend(self.compute_energy(&plan, start, end).await?);
                        start = end;
                    }
                }
                let outdoor = self.hourly_outdoor(vec![(from, to)], now, &timings).await?;
                (rows.clone(), rows, outdoor)
            }
        };
        let circuits = self.report_circuits(enabled).await?;
        Ok((energy::allocate_archived(rows, &circuits), Context { fit: energy::allocate_archived(fit, &circuits), outdoor, circuits, ..Default::default() }))
    }

    /// Removes the buckets and the settings; only the tests call it, through `clear`.
    pub(super) async fn clear_energy(&self) -> Result<(), StoreError> {
        for statement in [
            "DELETE FROM energy_quarter",
            "DELETE FROM energy_pause",
            "DELETE FROM history_meta WHERE name = 'energy_pause_until'",
            "DELETE FROM energy_settings",
            "DELETE FROM energy_model_topology",
            "DELETE FROM history_meta WHERE name = 'energy_until'",
            "DELETE FROM history_meta WHERE name = 'energy_calculation'",
        ] {
            sqlx::query(statement).execute(&self.pool).await?;
        }
        *self.energy.settings.lock().expect("energy settings lock") = EnergySettings::default();
        self.energy.generation.fetch_add(1, Ordering::SeqCst);
        *self.energy.fit.lock().expect("fit lock") = None;
        Ok(())
    }
}
