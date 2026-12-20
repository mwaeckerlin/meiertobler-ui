//! SmartGuard display endpoints and the namespace of their browser cache.
use leptos::prelude::*;
use ui_kit::read_cache::ReadCache;
pub(super) use ui_kit::read_cache::Entry;

thread_local! {
    static CACHE: ReadCache = ReadCache::new(
        || format!("meiertobler-ui:{}:read-cache:", super::base()),
        || super::SESSION.with(|session| session.with_untracked(|info| info.as_ref()?.cache_scope.clone())),
        cacheable,
    );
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

pub(super) fn switch(scope: Option<&str>) { CACHE.with(|cache| cache.switch(scope)); }
pub(super) fn store(path: &str, entry: Entry) { CACHE.with(|cache| cache.store(path, entry)); }
pub(super) fn forget(path: &str) { CACHE.with(|cache| cache.forget(path)); }
pub(super) fn last_at(path: &str) -> Option<f64> { CACHE.with(|cache| cache.last_at(path)) }
pub(super) fn get(path: &str) -> Option<Entry> { CACHE.with(|cache| cache.get(path)) }
pub(super) fn seed(path: &str, at: f64) { CACHE.with(|cache| cache.seed(path, at)); }
pub(super) fn served(path: &str, at: Option<f64>) { CACHE.with(|cache| cache.served(path, at)); }
pub(super) fn cached_at(path: &str) -> Option<f64> { CACHE.with(|cache| cache.cached_at(path)) }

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
