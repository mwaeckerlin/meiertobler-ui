//! User-defined names for stable data sources. An empty edit restores the source name.
use crate::board::{LabelDrafts, LabelEdits};
use crate::view::{layout, update_layout};
use leptos::prelude::*;
use std::collections::BTreeMap;

thread_local! {
    static LABELS: ArcMemo<BTreeMap<String, String>> = ArcMemo::new(|_| layout().labels);
}

pub fn label(key: &str, fallback: String) -> String {
    alias(key).unwrap_or(fallback)
}

fn alias(key: &str) -> Option<String> {
    LABELS.with(|labels| labels.with(|names| names.get(key).cloned()))
}

pub fn install(default: fn(&str) -> Option<String>) {
    provide_context(LabelEdits(Callback::new(save)));
    provide_context(LabelDrafts(Callback::new(move |key: String| alias(&key).or_else(|| default(&key)))));
}

fn save((key, text): (String, String)) {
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

/// A dashboard keeps its label editor mounted while live measurements redraw its cards.
#[derive(Clone, Copy)]
pub struct LabelInteraction {
    deferred: StoredValue<bool>,
    redraw: Trigger,
}

impl LabelInteraction {
    pub fn watch() -> Self {
        let interaction = Self { deferred: StoredValue::new(false), redraw: Trigger::new() };
        let after_edit = move || {
            if interaction.deferred.try_get_value() == Some(true) {
                request_animation_frame(move || {
                    if !Self::editing() && interaction.deferred.try_update_value(std::mem::take) == Some(true) {
                        interaction.redraw.notify();
                    }
                });
            }
        };
        let blur = window_event_listener(leptos::ev::focusout, move |_| after_edit());
        let focus = window_event_listener(leptos::ev::focusin, move |_| after_edit());
        on_cleanup(move || { blur.remove(); focus.remove(); });
        interaction
    }

    fn editing() -> bool {
        document().active_element().is_some_and(|field| field.matches("[data-label-input]").unwrap_or(false))
    }

    pub fn defer_redraw(self) -> bool {
        self.redraw.track();
        if !Self::editing() { return false; }
        self.deferred.set_value(true);
        true
    }
}
