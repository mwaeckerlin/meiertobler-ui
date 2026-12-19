//! Last successful display reads of the verified browser session.
use leptos::prelude::*;
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};

#[derive(Clone, Deserialize, Serialize)]
pub(super) struct Entry {
    pub body: String,
    pub observed_at: f64,
}

// Relative time ranges in history requests produce a different URL every time. Bound both
// the number of these entries and the memory used by large history responses.
const MAX_ENTRIES: usize = 512;
const MAX_BYTES: usize = 12 * 1024 * 1024;
const MAX_PERSISTED_ENTRY_BYTES: usize = 2 * 1024 * 1024;

#[derive(Default)]
struct Memory {
    entries: VecDeque<(String, Entry)>,
    bytes: usize,
}

impl Memory {
    fn remove(&mut self, path: &str) {
        if let Some(index) = self.entries.iter().position(|(key, _)| key == path) {
            self.bytes -= self.entries.remove(index).unwrap().1.body.len();
        }
    }

    fn insert(&mut self, path: &str, entry: Entry) {
        self.remove(path);
        if entry.body.len() > MAX_BYTES { return; }
        self.bytes += entry.body.len();
        self.entries.push_back((path.to_owned(), entry));
        while self.entries.len() > MAX_ENTRIES || self.bytes > MAX_BYTES {
            self.bytes -= self.entries.pop_front().unwrap().1.body.len();
        }
    }
}

thread_local! {
    static MEMORY: RefCell<Memory> = RefCell::default();
    static SERVED: ArcRwSignal<HashMap<String, f64>> = ArcRwSignal::new(HashMap::new());
}

pub(super) fn device_path(path: &str) -> bool {
    if matches!(path, "/api/units" | "/api/device/identity" | "/api/device/versions") { return true; }
    let Some(tail) = path.strip_prefix("/api/units/") else { return false };
    let Some((unit, field)) = tail.rsplit_once('/') else { return false };
    let unit = if field == "config" { unit } else {
        let Some(unit) = unit.strip_suffix("/datapoints") else { return false };
        if field.parse::<u32>().is_err() { return false; }
        unit
    };
    catalogue::Unit::parse(unit).is_some()
}

pub(super) fn cacheable(path: &str) -> bool {
    let path = path.split('?').next().unwrap_or(path);
    device_path(path) || matches!(path,
        "/api/view" | "/api/history" | "/api/recorder" | "/api/units/inactive" | "/api/energy/report" | "/api/energy/settings" |
        "/api/operating" | "/api/changes" | "/api/changes/latest" | "/api/problems")
}

pub(super) fn key(path: &str) -> &str {
    path.strip_suffix("?renew=false").or_else(|| path.strip_suffix("&renew=false")).unwrap_or(path)
}

fn storage() -> impl Iterator<Item = web_sys::Storage> {
    web_sys::window().into_iter().flat_map(|window| [window.local_storage(), window.session_storage()])
        .filter_map(|storage| storage.ok().flatten())
}

fn prefix() -> String { format!("meiertobler-ui:{}:read-cache:", super::base()) }

fn storage_key(path: &str) -> Option<String> {
    if !cacheable(path) { return None; }
    let scope = super::SESSION.with(|session| session.with_untracked(|info| info.as_ref()?.cache_scope.clone()))?;
    Some(format!("{}{scope}:{path}", prefix()))
}

/// Authentication is checked by the backend before a scope is installed. A different login,
/// including a new login by the same user, removes the earlier session's data from this tab.
pub(super) fn switch(scope: Option<&str>) {
    MEMORY.with(|memory| *memory.borrow_mut() = Memory::default());
    SERVED.with(|served| served.set(HashMap::new()));
    let prefix = prefix();
    let keep = scope.map(|scope| format!("{prefix}{scope}:"));
    for storage in storage() {
        for i in (0..storage.length().unwrap_or_default()).rev() {
            if let Ok(Some(key)) = storage.key(i)
                && key.starts_with(&prefix) && !keep.as_ref().is_some_and(|namespace| key.starts_with(namespace)) {
                let _ = storage.remove_item(&key);
            }
        }
    }
}

fn persist(storage: &web_sys::Storage, key: &str, namespace: &str, json: &str) -> bool {
    if storage.set_item(key, json).is_ok() { return true; }
    let mut older = (0..storage.length().unwrap_or_default()).filter_map(|index| {
        let key = storage.key(index).ok()??;
        if !key.starts_with(namespace) { return None; }
        let body = storage.get_item(&key).ok()??;
        let entry: Entry = serde_json::from_str(&body).ok()?;
        Some((entry.observed_at, key))
    }).collect::<Vec<_>>();
    older.sort_by(|(a, _), (b, _)| a.total_cmp(b));
    for (_, old_key) in older {
        let _ = storage.remove_item(&old_key);
        if storage.set_item(key, json).is_ok() { return true; }
    }
    false
}

pub(super) fn store(path: &str, entry: Entry) {
    if let Some(key) = storage_key(path)
        && let Ok(json) = serde_json::to_string(&entry)
        && json.len() <= MAX_PERSISTED_ENTRY_BYTES
        && let Some(namespace) = key.strip_suffix(path) {
        let _ = storage().any(|storage| persist(&storage, &key, namespace, &json));
    }
    MEMORY.with(|memory| memory.borrow_mut().insert(path, entry));
}

pub(super) fn forget(path: &str) {
    MEMORY.with(|memory| memory.borrow_mut().remove(path));
    if let Some(key) = storage_key(path) {
        for storage in storage() { let _ = storage.remove_item(&key); }
    }
    served(path, None);
}

pub(super) fn last_at(path: &str) -> Option<f64> {
    MEMORY.with(|m| m.borrow().entries.iter().find(|(key, _)| key == path).map(|(_, v)| v.observed_at))
        .or_else(|| get(path).map(|v| v.observed_at))
}

pub(super) fn get(path: &str) -> Option<Entry> {
    MEMORY.with(|memory| memory.borrow().entries.iter().find(|(key, _)| key == path).map(|(_, v)| v.clone()))
        .or_else(|| {
            let key = storage_key(path)?;
            storage().find_map(|storage| {
                let data = storage.get_item(&key).ok()??;
                let entry = serde_json::from_str::<Entry>(&data).ok()
                    .filter(|entry| entry.observed_at.is_finite() && entry.observed_at > 0.0);
                if entry.is_none() { let _ = storage.remove_item(&key); }
                entry
            })
        })
}

pub(super) fn seed(path: &str, at: f64) {
    if !MEMORY.with(|memory| memory.borrow().entries.iter().any(|(key, _)| key == path)) {
        served(path, Some(at));
    }
}

pub(super) fn served(path: &str, at: Option<f64>) {
    SERVED.with(|served| {
        if served.with_untracked(|items| items.get(path).copied()) != at {
            served.update(|items| match at {
                Some(at) => { items.insert(path.into(), at); }
                None => { items.remove(path); }
            });
        }
    });
}

pub(super) fn cached_at(path: &str) -> Option<f64> {
    SERVED.with(|served| served.with(|items| items.get(path).copied()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_display_reads_persist_and_authentication_is_never_cached() {
        for path in ["/api/units", "/api/device/identity", "/api/units/controller/datapoints/1115", "/api/units/1/1/config"] {
            assert!(device_path(path));
        }
        for path in ["/api/session", "/api/login", "/api/auth", "/api/export/jobs", "/api/units/1/1/datapoints/session"] {
            assert!(!cacheable(path));
        }
        assert!(cacheable("/api/history?series=controller/1115"));
        assert!(cacheable("/api/view"));
        assert!(cacheable("/api/units/inactive?renew=false"));
        assert_eq!(key("/api/history?series=controller/1115&renew=false"), "/api/history?series=controller/1115");
        assert_eq!(key("/api/recorder?renew=false"), "/api/recorder");
        assert!(!device_path("/api/operating"));
    }
}
