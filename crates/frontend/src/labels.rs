use catalogue::{Catalogue, graphs::Series};
use leptos::prelude::*;
use std::collections::BTreeMap;
use ui_kit::view::{layout, update_layout};

thread_local! {
    static LABELS: ArcMemo<BTreeMap<String, String>> = ArcMemo::new(|_| layout().labels);
}

pub fn label(key: &str, fallback: String) -> String {
    alias(key).unwrap_or(fallback)
}

fn alias(key: &str) -> Option<String> {
    LABELS.with(|labels| labels.with(|names| names.get(key).cloned()))
}

pub fn draft(key: String) -> Option<String> {
    alias(&key).or_else(|| {
        let series = Series::parse(&key)?;
        Catalogue::embedded().find(series.unit, series.id).map(crate::format::datapoint_name)
    })
}

pub fn save((key, text): (String, String)) {
    let text = text.trim();
    if text.chars().any(char::is_control) { return; }
    if LABELS.with(|labels| labels.with_untracked(|names| names.get(&key).map_or("", String::as_str) == text)) {
        return;
    }
    update_layout(|view| {
        if text.is_empty() {
            view.labels.remove(&key);
        } else {
            view.labels.insert(key, text.to_owned());
        }
    });
}
