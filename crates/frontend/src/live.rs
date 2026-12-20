//! Readings, availability and history invalidation from the recorder, for the current signed-in session.

use catalogue::{Reading, Unit, graphs::Series};
use leptos::prelude::*;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use ui_kit::live::Connection;

const PROTOCOL: &str = "smartguard-live";
const MINIMUM_ROUND_TIMEOUT_SECONDS: f64 = 30.0;

#[derive(Deserialize)]
struct LiveUpdate {
    at: i64,
    readings: BTreeMap<String, Reading>,
    #[serde(default)]
    unavailable: BTreeSet<String>,
    #[serde(default)]
    refresh: bool,
}

thread_local! {
    static SOCKET: Connection = Connection::new();
    static LATEST: ArcRwSignal<Option<LiveUpdate>> = ArcRwSignal::new(None);
    static METADATA: ArcRwSignal<u64> = ArcRwSignal::new(0);
}

pub(crate) fn metadata() -> u64 { METADATA.with(|metadata| metadata.get()) }

/// The latest complete round. Following this signal never reads the SmartGuard.
pub(crate) fn round() -> Option<i64> {
    LATEST.with(|latest| latest.with(|update| update.as_ref().map(|update| update.at)))
}

pub(crate) fn is_fresh(max_age_seconds: f64) -> bool {
    let deadline = max_age_seconds.max(MINIMUM_ROUND_TIMEOUT_SECONDS);
    SOCKET.with(|socket| socket.is_fresh(deadline))
}

pub(crate) fn updates() -> Memo<(Option<i64>, Option<u64>)> {
    Memo::new(move |_| {
        let fallback = crate::status::round_number();
        (round(), (!is_fresh(crate::status::interval())).then_some(fallback))
    })
}

pub(crate) fn readings() -> Option<(i64, BTreeMap<String, Reading>)> {
    LATEST.with(|latest| latest.with(|update| update.as_ref().map(|update| (update.at, update.readings.clone()))))
}

pub(crate) fn supplies(unit: Unit, id: u32) -> bool {
    let key = Series::new(unit, id).key();
    LATEST.with(|latest| latest.with(|update| update.as_ref().is_some_and(|update| {
        update.readings.contains_key(&key) || update.unavailable.contains(&key)
    })))
}

/// For a streamed datapoint, prefer a newer confirmed reading from the shared snapshot.
pub(crate) fn reading(unit: Unit, id: u32) -> Option<Reading> {
    let key = Series::new(unit, id).key();
    LATEST.with(|latest| latest.with(|update| {
        let update = update.as_ref()?;
        let reading = update.readings.get(&key)?;
        // Keep the caller's refresh cadence while consulting the shared snapshot.
        untrack(|| {
            if let Some((answer, _)) = crate::state::last_known(unit, id).filter(|(_, at)| *at > update.at as f64) {
                return (crate::state::cached_at(unit, id).is_none() && crate::state::read_failure(unit, id).is_none())
                    .then_some(answer.reading);
            }
            Some(reading.clone())
        })
    }))
}

pub(crate) fn stop() {
    SOCKET.with(|socket| socket.stop());
    LATEST.with(|latest| latest.set(None));
    METADATA.with(|metadata| metadata.set(0));
}

pub(crate) fn connect(token: String) {
    let generation = crate::state::generation();
    SOCKET.with(|socket| socket.connect::<LiveUpdate>(&crate::state::url("api/live"), PROTOCOL, token, move |update| {
        if !crate::state::is_current(generation) { return; }
        if update.refresh {
            crate::state::load_units(true);
            METADATA.with(|metadata| metadata.update(|count| *count = count.wrapping_add(1)));
        }
        if update.readings.is_empty() && update.unavailable.is_empty() { return; }
        LATEST.with(|latest| {
            if latest.with_untracked(|previous| previous.as_ref().is_some_and(|previous| previous.at >= update.at)) { return; }
            crate::state::remember_round(update.at, &update.readings, &update.unavailable);
            latest.set(Some(update));
        });
    }));
}
