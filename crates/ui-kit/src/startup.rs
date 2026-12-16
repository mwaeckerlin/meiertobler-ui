use crate::text::t;
use leptos::prelude::*;

pub fn show(visible: Signal<bool>, failure: Signal<Option<String>>) {
    Effect::new(move |_| {
        let Some(document) = web_sys::window().and_then(|window| window.document()) else { return };
        let Some(shell) = document.get_element_by_id("startup") else { return };
        if !visible.get() {
            let _ = shell.set_attribute("hidden", "");
            return;
        }
        let _ = shell.remove_attribute("hidden");
        if let Some(status) = document.get_element_by_id("startup-status") {
            let (state, role, label) = match failure.get() {
                Some(failure) => ("failed", "alert", failure),
                None => ("loading", "status", t("app.starting")),
            };
            let _ = shell.set_attribute("data-state", state);
            let _ = status.set_attribute("role", role);
            status.set_text_content(Some(&label));
        }
        if let Ok(Some(retry)) = shell.query_selector("button") {
            retry.set_text_content(Some(&t("ui.view.retry")));
        }
    });
}
